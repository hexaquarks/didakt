use super::*;
use crate::{
    arxiv::parse_feed,
    discovery::{Client, OpenAlexFilter},
};

const ARXIV_AI: Route = Route::Arxiv(Some("cs.AI"));
const OPENALEX_AI: Route = Route::OpenAlex(Some(OpenAlexFilter::Subfield("1702")));

fn start(query: Query) -> (Discovery, Request) {
    let mut browse = Discovery {
        active_query: Some(query.clone()),
        results: Results::Loading,
        ..Discovery::default()
    };
    browse.request(Some((Fetch::Initial, query)));
    let request = browse.take_update().unwrap();

    (browse, request)
}

fn outage(generation: u64) -> Completion {
    Completion {
        generation,
        result: Err(DiscoveryError::Unavailable("Offline".into())),
    }
}

#[test]
fn outage_preserves_the_search_and_cannot_bounce_between_providers() {
    let mut browse = Discovery::default();
    browse.open_recent_subject("cs.AI");
    browse.text = "neural networks".into();
    browse.feed = Feed::BestMatch;
    browse.publication_window = PublicationWindow::Week;
    browse.hits.get_mut().paper_capacity = 2;
    browse.queue_query(false);

    let request = browse.take_update().unwrap();
    let original = request.query.unwrap();
    assert_eq!(original.route(), ARXIV_AI);
    assert!(browse.finish(outage(request.generation)));

    let recovery = browse.take_update().unwrap();
    let alternate = recovery.query.unwrap();
    assert_ne!(recovery.generation, request.generation);
    assert_eq!(alternate.route(), OPENALEX_AI);
    assert_eq!(alternate.terms, original.terms);
    assert_eq!(alternate.today, original.today);
    assert_eq!(alternate.window, original.window);
    assert_eq!(alternate.feed, original.feed);
    assert_eq!(alternate.verification_target, Some(2));
    assert_eq!(alternate.start, 0);

    assert!(!browse.finish(Completion {
        generation: request.generation,
        result: Ok(FeedResults::Papers(Vec::new())),
    }));
    assert!(matches!(browse.results, Results::Loading));

    let interrupted = browse.origin();
    browse.restore(interrupted);
    let resumed = browse.take_update().unwrap();
    assert_eq!(resumed.query.unwrap().route(), OPENALEX_AI);
    assert!(!browse.finish(outage(recovery.generation)));

    assert!(browse.finish(outage(resumed.generation)));
    assert!(matches!(browse.results, Results::Failed(_)));
    assert!(browse.take_update().is_none());
}

#[test]
fn recovered_verified_pages_keep_the_exact_edition_and_native_offset() {
    let mut browse = Discovery::default();
    browse.open_recent_subject("cs.AI");
    let request = browse.take_update().unwrap();
    assert!(browse.finish(outage(request.generation)));

    let recovery = browse.take_update().unwrap();
    let mut paper = parse_feed(include_str!("../../../tests/fixtures/arxiv/papers.xml"))
        .unwrap()
        .remove(0);
    let digest = blake3::hash(b"verified edition").to_hex();
    paper.id = PaperId::openalex("W123", &digest).unwrap();

    assert!(browse.finish(Completion {
        generation: recovery.generation,
        result: Ok(FeedResults::Readable {
            rank: 0,
            paper: Box::new(paper.clone())
        }),
    }));
    let next_offset = 4;
    assert!(browse.finish(Completion {
        generation: recovery.generation,
        result: Ok(FeedResults::Verified {
            next: Some(next_offset)
        }),
    }));

    browse.queue_query(false);
    assert!(browse.take_update().is_none());
    browse.remember_query();
    assert!(!browse.restore_query(&request.query.unwrap()));

    browse.approach_end(1);
    let next = browse.take_update().unwrap();
    let query = next.query.unwrap();
    assert_eq!(query.start, next_offset);
    assert_eq!(query.route(), OPENALEX_AI);
    assert!(browse.finish(outage(next.generation)));
    assert_eq!(browse.selected_paper(), Some(&paper));
    assert!(browse.take_update().is_none());
}

#[test]
fn missing_verifier_uses_only_a_reviewed_peer_before_results() {
    let client = Client::start(None).unwrap();
    let (mut browse, request) = start(Query::new(OPENALEX_AI, "vision").unwrap());
    let unavailable = client.submit(request).unwrap_err();
    assert!(browse.finish(unavailable));

    let next = browse.take_update().unwrap().query.unwrap();
    assert_eq!(next.route(), ARXIV_AI);
    assert_eq!(next.terms(), ["vision"]);

    assert!(browse.finish(outage(browse.generation)));
    assert!(matches!(browse.results, Results::Failed(_)));
    assert!(browse.take_update().is_none());
}

#[test]
fn cancellations_and_stale_failures_never_start_recovery() {
    let (mut browse, request) = start(Query::new(ARXIV_AI, "").unwrap());
    browse.request(None);
    assert!(!browse.finish(outage(request.generation)));

    let cancellation = browse.take_update().unwrap();
    assert!(cancellation.query.is_none());
    assert!(!browse.finish(outage(cancellation.generation)));
    assert!(browse.take_update().is_none());
}

#[test]
fn outages_never_broaden_global_single_source_or_unsupported_scopes() {
    let today = OffsetDateTime::now_utc().date();
    for (route, feed) in [
        (Route::global(), Feed::Recent),
        (Route::Doaj(None), Feed::BestMatch),
        (Route::Doaj(Some("doaj:linguistics")), Feed::Recent),
        (Route::global(), Feed::MostCited),
        (Route::Arxiv(Some("physics.acc-ph")), Feed::Recent),
        (
            Route::OpenAlex(Some(OpenAlexFilter::Topic("T11958"))),
            Feed::Recent,
        ),
        (ARXIV_AI, Feed::Hot),
    ] {
        let query = Query::for_feed(route, "beam", feed, PublicationWindow::Any, today).unwrap();
        let (mut browse, request) = start(query);
        assert!(browse.finish(outage(request.generation)));
        assert!(matches!(browse.results, Results::Failed(_)));
        assert!(browse.take_update().is_none());
    }
}

#[test]
fn empty_filtered_quota_and_failed_pdf_responses_stay_on_the_original_route() {
    let quota = DiscoveryError::http(reqwest::StatusCode::TOO_MANY_REQUESTS, "Limit".into());
    for result in [
        Ok(FeedResults::Verified { next: None }),
        Ok(FeedResults::Skipped { next: Some(1) }),
        Ok(FeedResults::Papers(Vec::new())),
        Ok(FeedResults::LastPage(Vec::new())),
        Ok(FeedResults::ScoresUnavailable),
        Ok(FeedResults::NoRankedMatches),
        Err(quota),
        Err(DiscoveryError::Failed("Rejected query".into())),
    ] {
        let (mut browse, request) = start(Query::new(OPENALEX_AI, "vision").unwrap());
        assert!(browse.finish(Completion {
            generation: request.generation,
            result,
        }));
        assert_eq!(browse.active_query, request.query);
        assert!(browse.take_update().is_none());
    }
}

#[test]
fn interrupted_pdf_retry_resumes_at_the_skipped_offset_without_switching() {
    let (mut browse, request) = start(Query::new(OPENALEX_AI, "vision").unwrap());
    let skipped = 6;
    assert!(browse.finish(Completion {
        generation: request.generation,
        result: Ok(FeedResults::Skipped {
            next: Some(skipped)
        }),
    }));

    browse.retry_page();
    let retry = browse.take_update().unwrap();
    let interrupted = browse.origin();
    browse.restore(interrupted);

    let resumed = browse.take_update().unwrap();
    assert_ne!(resumed.generation, retry.generation);
    let query = resumed.query.unwrap();
    assert_eq!(query.start, skipped);
    assert_eq!(query.route(), OPENALEX_AI);

    assert!(browse.finish(outage(resumed.generation)));
    assert!(matches!(browse.results, Results::Failed(_)));
    assert!(browse.take_update().is_none());
}

#[test]
fn returning_to_an_unanswered_primary_allows_only_the_fresh_request_to_recover() {
    let mut browse = Discovery::default();
    browse.open_recent_subject("cs.AI");
    let first = browse.take_update().unwrap();

    browse.open_scope(Some("astro-ph.GA"));
    let other = browse.take_update().unwrap();
    browse.open_scope(None);
    let resumed = browse.take_update().unwrap();
    assert_eq!(resumed.query, first.query);
    assert!(!browse.finish(outage(first.generation)));
    assert!(!browse.finish(outage(other.generation)));
    assert!(browse.take_update().is_none());

    assert!(browse.finish(outage(resumed.generation)));
    let recovery = browse.take_update().unwrap();
    assert_eq!(recovery.query.unwrap().route(), OPENALEX_AI);
    assert!(browse.finish(outage(recovery.generation)));
    assert!(browse.take_update().is_none());
}

#[test]
fn unavailable_sources_keep_stars_and_visible_subject_follows() {
    let client = Client::start(None).unwrap();
    let mut browse = Discovery::default();

    for (key, subscription) in [("bio.PS", Some("subfield:1110")), ("topic:T12618", None)] {
        browse.open_recent_subject(key);
        let index = browse.subject.unwrap();
        browse.tree.toggle_favorite(SubjectRow::catalog(index));

        let request = browse.take_update().unwrap();
        let unavailable = client.submit(request).unwrap_err();
        assert!(browse.finish(unavailable));
        assert!(matches!(browse.results, Results::Failed(_)));
        assert!(browse.take_update().is_none());
        assert_eq!(browse.take_follow_change().as_deref(), subscription);
    }

    browse.show_category_list(CategoryList::Favorites);
    let visible: Vec<_> = browse
        .tree
        .visible("")
        .iter()
        .map(|row| row.index)
        .collect();
    assert_eq!(visible.len(), 2);
    assert!(visible.contains(&browse.tree.index("bio.PS").unwrap()));
    assert!(visible.contains(&browse.tree.index("topic:T12618").unwrap()));
}

#[test]
fn reopening_a_dual_provider_favorite_keeps_the_star_on_the_loaded_route() {
    let library = tempfile::tempdir().unwrap();
    let mut tree = SubjectTree::with_profile(library.path());
    for key in ["subfield:1711", "eess.SP"] {
        tree.set_filter(key.into());
        tree.toggle_favorite(tree.cursor.unwrap());
    }
    drop(tree);

    let mut browse = Discovery {
        tree: SubjectTree::with_profile(library.path()),
        ..Discovery::default()
    };
    let key = browse.tree.preferred_favorite().unwrap();
    browse.open_recent_subject(key);
    let loaded = browse.take_update().unwrap().query.unwrap().route();
    assert_eq!(loaded, Route::Arxiv(Some("eess.SP")));

    let row = browse.tree.cursor.unwrap();
    assert_eq!(browse.tree.requested_route(row), Some(loaded));
    browse.tree.toggle_favorite(row);
    drop(browse);

    let tree = SubjectTree::with_profile(library.path());
    assert_eq!(tree.followed_codes().collect::<Vec<_>>(), ["subfield:1711"]);
}

#[test]
fn rapid_switches_reject_late_results_and_restore_only_matching_pages() {
    use crate::discovery::Sources;

    let mut browse = Discovery::default();
    browse.open_recent_subject("cs.AI");
    let original = browse.take_update().unwrap();
    let papers = parse_feed(include_str!("../../../tests/fixtures/arxiv/papers.xml")).unwrap();
    let selected = papers[1].clone();
    browse.finish(Completion {
        generation: original.generation,
        result: Ok(FeedResults::Papers(papers)),
    });
    browse.result_cursor = 1;

    browse.set_sources(Sources::OPEN_ALEX);
    let alternate = browse.take_update().unwrap();
    assert_eq!(alternate.query.unwrap().route(), OPENALEX_AI);
    assert!(browse.selected_paper().is_none());
    assert!(matches!(browse.results, Results::Loading));

    browse.set_sources(Sources::ALL);
    assert_eq!(browse.selected_paper(), Some(&selected));
    assert!(!browse.finish(outage(alternate.generation)));

    browse.set_sources(Sources::ARXIV);
    assert_eq!(browse.selected_paper(), Some(&selected));
    browse.queue_query(true);
    let retry = browse.take_update().unwrap();
    assert!(browse.finish(outage(retry.generation)));
    assert!(browse.take_update().is_none());
    assert!(matches!(browse.results, Results::Failed(_)));
}

#[test]
fn global_search_preserves_keywords_and_clears_unsupported_ranking() {
    use crate::discovery::Sources;

    let mut browse = Discovery {
        text: "neural networks".into(),
        feed: Feed::MostCited,
        ..Discovery::default()
    };
    browse.queue_query(false);
    let first = browse.take_update().unwrap();
    let origin = browse.origin();

    browse.set_sources(Sources::ARXIV);
    let replacement = browse.take_update().unwrap().query.unwrap();
    assert_eq!(replacement.route(), Route::Arxiv(None));
    assert_eq!(replacement.terms, first.query.unwrap().terms);
    assert_eq!(replacement.feed, Feed::Recent);
    assert_eq!(replacement.start, 0);
    assert!(!browse.finish(outage(first.generation)));

    browse.restore(origin);
    let restored = browse.take_update().unwrap().query.unwrap();
    assert_eq!(restored.route(), Route::Arxiv(None));
    browse.set_sources(Sources::ALL);
    let enabled = browse.take_update().unwrap().query.unwrap();
    assert_eq!(enabled.route(), Route::global());
}

#[test]
fn unavailable_subject_stays_scoped_until_its_source_returns() {
    use crate::discovery::Sources;

    let mut browse = Discovery::default();
    browse.open_recent_subject("field:17");
    let first = browse.take_update().unwrap();
    browse.set_sources(Sources::ARXIV);
    assert!(browse.take_update().unwrap().query.is_none());
    assert!(matches!(browse.results, Results::Idle));
    assert!(!browse.finish(outage(first.generation)));

    browse.set_sources(Sources::ALL);
    let restored = browse.take_update().unwrap();
    assert_eq!(restored.query, first.query);
}

#[test]
fn enabled_native_search_works_before_and_after_changing_sources() {
    use crate::discovery::Sources;

    for search_first in [false, true] {
        let mut browse = Discovery {
            pane: Pane::Categories,
            ..Discovery::default()
        };
        let key = "subfield:1708";
        let hardware = browse.tree.index(key).unwrap();

        if search_first {
            browse.tree.set_filter(key.into());
        }
        browse.set_sources(Sources::OPEN_ALEX);
        if !search_first {
            browse.tree.set_filter(key.into());
        }

        assert_eq!(browse.tree.cursor.unwrap().index, hardware);
        browse.handle_picker_key(KeyCode::Enter);
        let query = browse.take_update().unwrap().query.unwrap();
        assert_eq!(
            query.route(),
            Route::OpenAlex(Some(OpenAlexFilter::Subfield("1708")))
        );

        browse.tree.native_route = None;
        browse.tree.reveal_subject(hardware);
        browse.tree.set_filter(String::new());
        assert!(
            !browse
                .tree
                .visible("")
                .iter()
                .any(|row| row.index == hardware)
        );
    }
}

#[test]
fn disabling_the_fallback_invalidates_its_results_and_mouse_targets() {
    use crate::discovery::Sources;

    let mut browse = Discovery::default();
    browse.open_recent_subject("cs.AI");
    let request = browse.take_update().unwrap();
    assert!(browse.finish(outage(request.generation)));
    let fallback = browse.take_update().unwrap();
    assert_eq!(fallback.query.unwrap().route(), OPENALEX_AI);

    let hits = browse.hits.get_mut();
    let area = Rect::new(1, 1, 3, 1);
    hits.subject_rows.push(browse.tree.cursor.unwrap());
    hits.stars.push((area, 0));
    hits.papers.feed = area;
    hits.papers.sort_enabled = true;

    browse.set_sources(Sources::ARXIV);
    let resumed = browse.take_update().unwrap();
    assert_eq!(resumed.query.unwrap().route(), ARXIV_AI);
    assert!(!browse.finish(outage(fallback.generation)));
    assert!(matches!(browse.results, Results::Loading));

    let hits = browse.hits.get_mut();
    assert!(hits.stars.is_empty());
    assert!(hits.subject_rows.is_empty());
    assert!(!hits.papers.sort_enabled);
}

#[test]
fn clearing_a_filter_after_switching_providers_keeps_the_cursor_visible() {
    use crate::discovery::Sources;

    let mut browse = Discovery::default();
    browse.set_sources(Sources::OPEN_ALEX);
    let arts = SubjectRow::catalog(browse.tree.index("field:12").unwrap());
    assert!(browse.tree.visible("").contains(&arts));
    browse.tree.cursor = Some(arts);

    browse.apply_filter("Chemistry".into(), ListPosition::default());
    browse.set_sources(Sources::ARXIV);
    browse.apply_filter(String::new(), ListPosition::default());

    let visible = browse.tree.visible("");
    assert!(!visible.contains(&arts));
    assert!(visible.contains(&browse.tree.cursor.unwrap()));
}
