use super::*;
use crate::{openalex::Quota, pdf::PdfCache};
use serde_json::json;

fn request(key: &str) -> CitationRequest {
    let work: Work = serde_json::from_value(json!({
        "id": "https://openalex.org/W1",
        "title": "Research methods",
        "doi": "https://doi.org/10.1234/example"
    }))
    .unwrap();
    let mut paper = work.citation_record().unwrap();
    paper.id = PaperId::record(key).unwrap();

    CitationRequest {
        generation: 7,
        paper,
        direction: CitationDirection::References,
        page: 1,
    }
}

#[test]
fn directions_keep_native_ids_and_never_inherit_discovery_filters() {
    let mut query = request("W42");
    for (direction, filter, path) in [
        (CitationDirection::References, "cited_by:W42", "references"),
        (CitationDirection::CitedBy, "cites:W42", "citations"),
    ] {
        query.direction = direction;
        query.paper.id = PaperId::record("W42").unwrap();
        let url = page_url(&query).unwrap();
        assert!(
            url.query_pairs()
                .any(|(name, value)| name == "filter" && value == filter)
        );

        query.paper.id = PaperId::record("MED123").unwrap();
        assert!(
            page_url(&query)
                .unwrap()
                .path()
                .ends_with(&format!("/MED/123/{path}"))
        );
    }

    query.page = usize::MAX;
    assert!(page_url(&query).is_err());
    query.page = 1;
    query.paper.id = PaperId::Arxiv {
        arxiv_id: "2401.12345".to_owned(),
        version: 2u32.try_into().unwrap(),
    };
    assert!(page_url(&query).is_err());
}

#[test]
fn worker_delivers_explicit_and_unknown_pdf_status_for_the_requested_generation() {
    let root = tempfile::tempdir().unwrap();
    let shared = Rc::new(Shared::new(
        PdfCache::new(root.path().into()),
        reqwest::Client::new(),
        Quota::default(),
    ));
    let mut request = request("W42");
    let generation = request.generation;
    request.direction = CitationDirection::CitedBy;

    let page = serde_json::from_value(json!({
        "meta": {"count": 3},
        "results": [{
            "id": "https://openalex.org/W73",
            "title": "Headwater observations",
            "has_content": {"pdf": false},
            "locations": []
        }, {
            "id": "https://openalex.org/W74",
            "title": "Water quality",
            "locations": []
        }, {
            "id": "https://openalex.org/W75",
            "title": "Flood history",
            "has_content": {"pdf": false}
        }]
    }))
    .unwrap();
    shared
        .page_responses
        .borrow_mut()
        .push_back((page_url(&request).unwrap(), page));

    let (channel, worker) = Channel::new();
    channel.submit(request).unwrap();

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let tasks = tokio::task::LocalSet::new();
    tasks.spawn_local(worker.run(shared.clone()));
    let completion = tasks.block_on(&runtime, async {
        let delivery = async {
            loop {
                if let Some(completion) = channel.poll() {
                    return completion;
                }
                tokio::task::yield_now().await;
            }
        };

        tokio::time::timeout(Duration::from_secs(2), delivery)
            .await
            .expect("worker did not deliver a citation page")
    });

    assert_eq!(completion.generation, generation);
    let page = completion.result.unwrap();
    assert_eq!(page.provider, Provider::OpenAlex);
    assert_eq!(page.total, Some(3));
    assert_eq!(page.rows.len(), 3);

    let external = &page.rows[0];
    assert_eq!(external.paper.id.work_id(), "W73");
    assert_eq!(external.paper.title, "Headwater observations");
    assert_eq!(external.availability, CitationAvailability::External);

    let unknown = &page.rows[1];
    assert_eq!(unknown.paper.id.work_id(), "W74");
    assert_eq!(unknown.availability, CitationAvailability::Unchecked);

    let missing_locations = &page.rows[2];
    assert_eq!(missing_locations.paper.id.work_id(), "W75");
    assert_eq!(
        missing_locations.availability,
        CitationAvailability::Unchecked
    );

    assert!(shared.page_responses.borrow().is_empty());
    assert!(channel.poll().is_none());
}

#[test]
fn cancellation_and_disabling_a_source_suppress_buffered_results() {
    let (channel, worker) = Channel::new();
    for disabled in [false, true] {
        let request = request("W42");
        channel.submit(request.clone()).unwrap();
        worker
            .outgoing
            .send(CitationCompletion {
                generation: request.generation,
                result: Err(INVALID.into()),
            })
            .unwrap();

        if disabled {
            channel.cancel_disabled(Sources::ARXIV_EUROPE_PMC);
        } else {
            channel.cancel();
        }
        assert!(channel.poll().is_none());
    }
}

#[test]
fn disabled_sources_are_rejected_before_lookup() {
    let client = crate::discovery::Client::start(None).unwrap();
    client.set_sources(Sources::ARXIV);

    for key in ["W42", "MED123"] {
        assert_eq!(
            client.submit_citations(request(key)),
            Err(DiscoveryError::Failed(
                "Citation source is disabled.".into()
            ))
        );
    }
}

#[test]
fn contradictory_totals_are_rejected_before_caching() {
    assert!(valid_page_size(2, 6, 1));
    assert!(!valid_page_size(2, 6, 2));
    assert!(!valid_page_size(1, 100, PAGE_SIZE + 1));

    let root = tempfile::tempdir().unwrap();
    let shared = Shared::new(
        PdfCache::new(root.path().into()),
        reqwest::Client::new(),
        Quota::default(),
    );
    let request = request("W42");
    let page = serde_json::from_value(json!({
        "meta": {"count": 1},
        "results": [
            {"id": "https://openalex.org/W1", "title": "First"},
            {"id": "https://openalex.org/W2", "title": "Second"}
        ]
    }))
    .unwrap();
    shared
        .page_responses
        .borrow_mut()
        .push_back((page_url(&request).unwrap(), page));

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let mut pages = LruCache::new(MAX_METADATA_PAGES);
    let result = runtime.block_on(lookup(&shared, &mut pages, &request));
    assert_eq!(result, Err(INVALID.into()));
    assert!(pages.is_empty());
}

#[test]
fn cached_metadata_rechecks_failed_and_removed_previews() {
    let root = tempfile::tempdir().unwrap();
    let shared = Shared::new(
        PdfCache::new(root.path().into()),
        reqwest::Client::new(),
        Quota::default(),
    );
    let mut request = request("W42");
    request.direction = CitationDirection::CitedBy;
    request.page = 2;
    let url = Url::parse("https://example.org/1.pdf").unwrap();
    let page = serde_json::from_value(json!({
        "meta": {"count": 6},
        "results": [{
            "id": "https://openalex.org/W1",
            "title": "Research",
            "language": "en",
            "has_content": {"pdf": true},
            "locations": [{"is_oa": true, "pdf_url": url.as_str()}]
        }]
    }))
    .unwrap();
    shared
        .page_responses
        .borrow_mut()
        .push_back((page_url(&request).unwrap(), page));
    let empty = tempfile::NamedTempFile::new_in(root.path()).unwrap();
    shared.pdf_responses.borrow_mut().insert(url.clone(), empty);

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let mut pages = LruCache::new(MAX_METADATA_PAGES);
    let first = runtime
        .block_on(lookup(&shared, &mut pages, &request))
        .unwrap();
    assert_eq!(first.rows[0].availability, CitationAvailability::Unchecked);
    assert!(shared.pdf_responses.borrow().is_empty());

    let file = tempfile::NamedTempFile::new_in(root.path()).unwrap();
    std::fs::write(
        file.path(),
        include_bytes!("../../../tests/fixtures/pixel-smoke.pdf"),
    )
    .unwrap();
    shared.pdf_responses.borrow_mut().insert(url.clone(), file);

    let retry = runtime
        .block_on(lookup(&shared, &mut pages, &request))
        .unwrap();
    assert!(retry.cached_age.is_some());
    assert_eq!(retry.total, Some(6));
    assert_eq!(retry.next, None);
    assert_eq!(retry.rows[0].availability, CitationAvailability::Readable);
    assert!(retry.rows[0].paper.id.has_pdf());

    let id = &retry.rows[0].paper.id;
    let preview = shared.cache.verified_preview(id).unwrap().unwrap();
    std::fs::remove_file(preview.path()).unwrap();

    let invalid = tempfile::NamedTempFile::new_in(root.path()).unwrap();
    shared.pdf_responses.borrow_mut().insert(url, invalid);
    let key = page_url(&request).unwrap();
    pages.get_mut(&key).unwrap().0 = Instant::now() - FRESH_FOR;
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert("Retry-After", "120".parse().unwrap());
    shared.quota.observe(
        reqwest::StatusCode::TOO_MANY_REQUESTS,
        &headers,
        super::super::FILTER_COST,
    );

    let stale = runtime
        .block_on(lookup(&shared, &mut pages, &request))
        .unwrap();
    assert!(stale.cached_age.unwrap() >= FRESH_FOR);
    assert_eq!(stale.rows[0].availability, CitationAvailability::Unchecked);
    assert_eq!(shared.pdf_responses.borrow().len(), 1);

    pages.get_mut(&key).unwrap().0 = Instant::now();
    let fresh = runtime
        .block_on(lookup(&shared, &mut pages, &request))
        .unwrap();
    assert_eq!(fresh.rows[0].availability, CitationAvailability::Unchecked);
    assert!(shared.pdf_responses.borrow().is_empty());
}

#[test]
fn a_fresh_library_checks_only_a_bounded_batch_then_reuses_exact_editions() {
    let root = tempfile::tempdir().unwrap();
    let shared = Shared::new(
        PdfCache::new(root.path().into()),
        reqwest::Client::new(),
        Quota::default(),
    );
    let mut works = Vec::new();
    for index in 1..=PAGE_SIZE {
        let url = Url::parse(&format!("https://example.org/{index}.pdf")).unwrap();
        let file = tempfile::NamedTempFile::new_in(root.path()).unwrap();
        std::fs::write(
            file.path(),
            include_bytes!("../../../tests/fixtures/pixel-smoke.pdf"),
        )
        .unwrap();
        shared.pdf_responses.borrow_mut().insert(url.clone(), file);
        let work: Work = serde_json::from_value(json!({
            "id": format!("https://openalex.org/W{index}"),
            "title": "Same title",
            "language": "en",
            "has_content": {"pdf": true},
            "locations": [{"is_oa": true, "pdf_url": url.as_str()}]
        }))
        .unwrap();
        works.push(work);
    }

    let candidates = works.iter().collect::<Vec<_>>();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let rows = runtime.block_on(availability(&shared, &candidates, true));
    assert_eq!(
        shared.pdf_responses.borrow().len(),
        PAGE_SIZE - READABLE_TARGET
    );
    for (index, row) in rows.iter().enumerate() {
        assert_eq!(row.paper.id.work_id(), format!("W{}", index + 1));
        if index < READABLE_TARGET {
            assert_eq!(row.availability, CitationAvailability::Readable);
            assert!(row.paper.id.has_pdf());
            assert!(
                shared
                    .cache
                    .verified_preview(&row.paper.id)
                    .unwrap()
                    .is_some()
            );
        } else {
            assert_eq!(row.availability, CitationAvailability::Unchecked);
            assert!(!row.paper.id.has_pdf());
        }
    }
    assert_eq!(
        runtime.block_on(availability(&shared, &candidates, true)),
        rows
    );
}

#[test]
fn europe_pages_hydrate_only_matching_ids_and_preserve_the_index_total() {
    let root = tempfile::tempdir().unwrap();
    let shared = Shared::new(
        PdfCache::new(root.path().into()),
        reqwest::Client::new(),
        Quota::default(),
    );
    let request = request("MED456");
    let links = json!({
        "hitCount": 9,
        "referenceList": {"reference": [
            {"source":"MED", "id":"34"},
            {"source":"MED", "id":"34"},
            {"source":"MED", "id":"35"},
            {"title":"No identifier"},
            {"source":"MED", "id":"12 OR *"}
        ]}
    });
    let records = json!({
        "hitCount": 3,
        "resultList": {"result": [
            {"source":"MED","id":"35","title":"Unknown access","firstPublicationDate":"2012-01-01"},
            {"source":"MED","id":"99","title":"Shared title","firstPublicationDate":"2010-01-01"},
            {"source":"MED","id":"34","hasPDF":"N","title":"Shared title","firstPublicationDate":"2011-01-01"}
        ]}
    });

    let query = "(SRC:MED AND EXT_ID:34) OR (SRC:MED AND EXT_ID:35)";
    let mut search = Url::parse(europe::SEARCH).unwrap();
    search
        .query_pairs_mut()
        .append_pair("query", query)
        .append_pair("format", "json")
        .append_pair("resultType", "core")
        .append_pair("pageSize", &PAGE_SIZE.to_string())
        .append_pair("cursorMark", "*");
    shared.europe.responses.borrow_mut().extend([
        (page_url(&request).unwrap(), links.to_string().into_bytes()),
        (search, records.to_string().into_bytes()),
    ]);

    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let mut pages = LruCache::new(MAX_METADATA_PAGES);
    let page = runtime
        .block_on(lookup(&shared, &mut pages, &request))
        .unwrap();
    assert_eq!(page.total, Some(9));
    assert_eq!(page.next, Some(2));
    assert_eq!(page.rows.len(), 2);
    assert_eq!(page.rows[0].paper.id.work_id(), "MED34");
    assert_eq!(page.rows[0].availability, CitationAvailability::External);
    assert_eq!(page.rows[1].paper.id.work_id(), "MED35");
    assert_eq!(page.rows[1].availability, CitationAvailability::Unchecked);

    let cached = runtime
        .block_on(lookup(&shared, &mut pages, &request))
        .unwrap();
    assert!(cached.cached_age.is_some());
    assert_eq!(cached.rows, page.rows);
}

#[test]
fn quota_pause_uses_only_the_matching_stale_page_and_never_invents_zero() {
    let root = tempfile::tempdir().unwrap();
    let shared = Shared::new(
        PdfCache::new(root.path().into()),
        reqwest::Client::new(),
        Quota::default(),
    );
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert("Retry-After", "120".parse().unwrap());
    shared.quota.observe(
        reqwest::StatusCode::TOO_MANY_REQUESTS,
        &headers,
        super::super::FILTER_COST,
    );
    let request = request("W25");
    let url = Url::parse("https://example.org/expired.pdf").unwrap();
    let file = tempfile::NamedTempFile::new_in(root.path()).unwrap();
    std::fs::write(
        file.path(),
        include_bytes!("../../../tests/fixtures/pixel-smoke.pdf"),
    )
    .unwrap();
    shared.pdf_responses.borrow_mut().insert(url.clone(), file);

    let page = serde_json::from_value(json!({
        "meta": {"count": 1},
        "results": [{
            "id": "https://openalex.org/W30",
            "title": "Mountain runoff",
            "language": "en",
            "has_content": {"pdf": true},
            "locations": [{"is_oa": true, "pdf_url": url.as_str()}]
        }]
    }))
    .unwrap();
    let key = page_url(&request).unwrap();
    let mut pages = LruCache::new(MAX_METADATA_PAGES);
    pages.put(key.clone(), (Instant::now() - FRESH_FOR, page));

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let cached = runtime
        .block_on(lookup(&shared, &mut pages, &request))
        .unwrap();
    assert!(cached.cached_age.unwrap() >= FRESH_FOR);
    assert_eq!(cached.total, Some(1));
    assert_eq!(cached.rows.len(), 1);
    assert_eq!(cached.rows[0].paper.id.work_id(), "W30");
    assert!(
        shared.pdf_responses.borrow().contains_key(&url),
        "stale fallback attempted PDF verification"
    );
    assert_eq!(cached.rows[0].availability, CitationAvailability::Unchecked);

    let mut other_direction = request.clone();
    other_direction.direction = CitationDirection::CitedBy;
    assert!(
        runtime
            .block_on(lookup(&shared, &mut pages, &other_direction))
            .is_err()
    );

    // The same offer must be verifiable when the metadata is fresh.
    pages.get_mut(&key).unwrap().0 = Instant::now();
    let fresh = runtime
        .block_on(lookup(&shared, &mut pages, &request))
        .unwrap();
    assert_eq!(fresh.rows[0].availability, CitationAvailability::Readable);
    assert!(shared.pdf_responses.borrow().is_empty());
}

#[test]
fn repository_citation_lookup_requires_an_exact_doi_and_preserves_the_edition() {
    let root = tempfile::tempdir().unwrap();
    let shared = Shared::new(
        PdfCache::new(root.path().into()),
        reqwest::Client::new(),
        Quota::default(),
    );
    let mut query = request("HAL-hal-03148865");
    query.paper.id = PaperId::repository(
        query.paper.id.work_id(),
        std::num::NonZeroU32::new(2),
        &"b".repeat(64),
    )
    .unwrap();
    let original = query.paper.id.clone();
    assert_eq!(query.provider(), Ok(Provider::OpenAlex));
    assert!(page_url(&query).is_err());

    let resolver =
        Url::parse("https://api.openalex.org/works?filter=doi%3A10.1234%2Fexample&select=id%2Cdoi")
            .unwrap();
    let mapping = serde_json::from_value(json!({
        "meta": {"count": 1},
        "results": [{"id": "https://openalex.org/W42", "doi": "https://doi.org/10.1234/example"}]
    }))
    .unwrap();
    let target = page_url(&request("W42")).unwrap();
    let empty = serde_json::from_value(json!({"meta":{"count":0},"results":[]})).unwrap();
    shared
        .page_responses
        .borrow_mut()
        .extend([(resolver, mapping), (target, empty)]);

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let mut pages = LruCache::new(MAX_METADATA_PAGES);
    let page = runtime
        .block_on(lookup(&shared, &mut pages, &query))
        .unwrap();
    assert_eq!(page.total, Some(0));
    assert_eq!(query.paper.id, original);
    assert!(shared.page_responses.borrow().is_empty());

    let client = crate::discovery::Client::start(None).unwrap();
    client.set_sources(Sources::only(Provider::Repository(
        crate::discovery::Repository::Hal,
    )));
    assert_eq!(
        client.submit_citations(query.clone()),
        Err("Citation source is disabled.".into())
    );
    for invalid in ["", "10.1234/x|10.1000/y", "10.1234/x,cites:W42", "no DOI"] {
        query.paper.publication.as_mut().unwrap().doi = Some(invalid.into());
        assert!(query.provider().is_err(), "{invalid}");
    }
    query.paper.publication = None;
    assert!(query.provider().is_err());
}

#[test]
fn arxiv_doi_resolves_once_for_both_directions_and_versions() {
    let root = tempfile::tempdir().unwrap();
    let shared = Shared::new(
        PdfCache::new(root.path().into()),
        reqwest::Client::new(),
        Quota::default(),
    );
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let mut pages = LruCache::new(MAX_METADATA_PAGES);
    let mut query = request("W1");
    query.paper.id = PaperId::new("2401.12345", 2u32.try_into().unwrap());
    let original = query.paper.id.clone();
    assert_eq!(query.provider(), Ok(Provider::OpenAlex));

    let resolver = Url::parse(
        "https://api.openalex.org/works?filter=doi%3A10.48550%2FarXiv.2401.12345&select=id%2Cdoi",
    )
    .unwrap();
    let mapping = serde_json::from_value(json!({
        "meta": {"count": 1},
        "results": [{
            "id": "https://openalex.org/W42",
            "doi": "https://doi.org/10.48550/arxiv.2401.12345"
        }]
    }))
    .unwrap();
    shared
        .page_responses
        .borrow_mut()
        .push_back((resolver, mapping));

    let mut indexed = request("W42");
    for (direction, page, total) in [
        (CitationDirection::References, 1, 6),
        (CitationDirection::References, 2, 6),
        (CitationDirection::CitedBy, 1, 0),
    ] {
        query.direction = direction;
        query.page = page;
        indexed.direction = direction;
        indexed.page = page;
        let results = if total == 0 {
            json!([])
        } else {
            json!([{"id": "https://openalex.org/W30", "title": "Neighbor"}])
        };
        let links = serde_json::from_value(json!({
            "meta": {"count": total},
            "results": results
        }))
        .unwrap();
        shared
            .page_responses
            .borrow_mut()
            .push_back((page_url(&indexed).unwrap(), links));

        let response = runtime
            .block_on(lookup(&shared, &mut pages, &query))
            .unwrap();
        assert_eq!(response.provider, Provider::OpenAlex);
        assert_eq!(response.total, Some(total));
        assert_eq!(response.rows.is_empty(), total == 0);
        assert_eq!(query.paper.id, original);
        assert!(shared.page_responses.borrow().is_empty());
    }

    query.paper.id = PaperId::ArxivRecord {
        submission: "2401.12345".into(),
        version: std::num::NonZeroU32::MIN,
    };
    let cached = runtime
        .block_on(lookup(&shared, &mut pages, &query))
        .unwrap();
    assert_eq!(cached.total, Some(0));
    assert!(cached.cached_age.is_some());
}

#[test]
fn arxiv_rejects_missing_ambiguous_and_unrelated_matches() {
    let doi = "10.48550/arXiv.hep-th/9901001";
    let work = json!({"id": "https://openalex.org/W1", "doi": doi});
    for results in [
        json!([]),
        json!([work, work]),
        json!([{"id": "https://openalex.org/W1", "doi": "10.1234/journal"}]),
        json!([{"id": "https://openalex.org/W1"}]),
        json!([{"id": "https://example.org/W1", "doi": doi}]),
    ] {
        let page = serde_json::from_value(json!({
            "meta": {"count": results.as_array().unwrap().len()},
            "results": results
        }))
        .unwrap();
        assert!(matching_record(&page, doi).is_err());
    }

    let mut query = request("W1");
    query.paper.id = PaperId::new("hep-th/9901001", std::num::NonZeroU32::MIN);
    let client = crate::discovery::Client::start(None).unwrap();
    client.set_sources(Sources::ARXIV_EUROPE_PMC);
    assert_eq!(
        client.submit_citations(query.clone()),
        Err("Citation source is disabled.".into())
    );

    query.paper.id = PaperId::new("2401.12345|W1", std::num::NonZeroU32::MIN);
    assert!(query.provider().is_err());
}
