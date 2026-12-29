use std::process::Command;

use didakt::discovery::{
    ArrivalBatch, ArrivalCompletion, ArrivalFilter, ArrivalRequest, DiscoveryError, OpenAlexFilter,
    OpenAlexQuota,
};

use super::*;

const WAIT_LIMIT: Duration = Duration::from_secs(5);
const POLL_INTERVAL: Duration = Duration::from_millis(5);
const PDF: &[u8] = include_bytes!("../fixtures/graphics-pages.pdf");

fn subscriptions(profile: &Path, subjects: &[&str]) {
    let directory = profile.join("library/workspace");
    fs::create_dir_all(&directory).unwrap();
    let following = subjects
        .iter()
        .map(|key| (*key, None::<()>))
        .collect::<std::collections::BTreeMap<_, _>>();
    let data = serde_json::json!({
        "stars": {},
        "following": following,
    });
    fs::write(directory.join("discover-favorites.json"), data.to_string()).unwrap();
}

fn launch(profile: &Path) -> Workspace {
    let mut workspace =
        Workspace::with_profile(profile.join("library"), profile.join("pdf")).unwrap();
    open_inbox(&mut workspace);
    workspace
}

fn arrival(work: &str, title: &str) -> Paper {
    let digest = blake3::hash(PDF).to_string();
    Paper {
        id: PaperId::OpenAlex {
            openalex_id: work.into(),
            pdf_digest: digest,
        },
        title: title.into(),
        authors: vec!["Fixture author".into()],
        summary: "Offline arrival".into(),
        categories: vec!["subfield:1702".into()],
        pdf_url: "offline".into(),
        pdf_check_failed: false,
        published_at: Some(OffsetDateTime::now_utc()),
        publication: None,
    }
}

fn next(workspace: &mut Workspace) -> ArrivalRequest {
    let start = Instant::now();
    loop {
        workspace.poll();
        if let Some(request) = workspace.take_arrival_request() {
            return request;
        }

        assert!(
            start.elapsed() < WAIT_LIMIT,
            "{}",
            render(workspace, 100, 26)
        );
        thread::sleep(POLL_INTERVAL);
    }
}

fn deliver(workspace: &mut Workspace, request: &ArrivalRequest, batch: ArrivalBatch) {
    assert!(workspace.finish_arrivals(ArrivalCompletion {
        generation: request.generation,
        result: Ok(batch),
    }));
}

fn key(workspace: &mut Workspace, code: KeyCode) {
    press(workspace, code, KeyModifiers::NONE);
}

#[test]
fn checklist_combines_matching_papers_and_pages_only_selected_subjects() {
    let profile = tempfile::tempdir().unwrap();
    let root = profile.path();
    subscriptions(root, &["field:11", "field:17", "field:27"]);
    let favorites = root.join("library/workspace/discover-favorites.json");
    let original = fs::read(&favorites).unwrap();
    let mut workspace = launch(root);

    let excluded = next(&mut workspace);
    assert_eq!(
        excluded.filter,
        ArrivalFilter::OpenAlex(OpenAlexFilter::Field("11"))
    );
    deliver(
        &mut workspace,
        &excluded,
        ArrivalBatch {
            papers: vec![arrival("W1", "Excluded paper")],
            next: Some(2),
            ..ArrivalBatch::default()
        },
    );

    let computing = next(&mut workspace);
    assert_eq!(
        computing.filter,
        ArrivalFilter::OpenAlex(OpenAlexFilter::Field("17"))
    );
    deliver(
        &mut workspace,
        &computing,
        ArrivalBatch {
            papers: vec![arrival("W2", "Shared paper")],
            next: Some(7),
            ..ArrivalBatch::default()
        },
    );

    let medicine = next(&mut workspace);
    assert_eq!(
        medicine.filter,
        ArrivalFilter::OpenAlex(OpenAlexFilter::Field("27"))
    );
    deliver(
        &mut workspace,
        &medicine,
        ArrivalBatch {
            matched_known: vec!["W2".into()],
            papers: vec![arrival("W3", "Clinical study")],
            ..ArrivalBatch::default()
        },
    );
    wait(&mut workspace, |app| {
        render(app, 141, 35).contains("Clinical study")
    });

    key(&mut workspace, KeyCode::Char('s'));
    let picker = render(&workspace, 141, 35);
    assert!(picker.contains("☑ All subjects"), "{picker}");
    assert_eq!(picker.matches("☐").count(), 3, "{picker}");
    click_label(&mut workspace, 141, 35, "Computer Science");
    for letter in "medicine".chars() {
        key(&mut workspace, KeyCode::Char(letter));
    }
    key(&mut workspace, KeyCode::Char(' '));
    click_label(&mut workspace, 141, 35, "Apply");

    let filtered = render(&workspace, 141, 35);
    assert!(filtered.contains("3 new papers"), "{filtered}");
    assert!(filtered.contains("2 subjects ▾"), "{filtered}");
    assert_eq!(filtered.matches("Shared paper").count(), 1, "{filtered}");
    assert!(filtered.contains("Clinical study"), "{filtered}");
    assert!(!filtered.contains("Excluded paper"), "{filtered}");

    key(&mut workspace, KeyCode::Char('s'));
    let reopened = render(&workspace, 58, 18);
    assert!(reopened.contains("Search by name or code"), "{reopened}");
    assert!(reopened.contains("☐ All subjects"), "{reopened}");
    click_label(&mut workspace, 58, 18, "☐ All subjects");
    click_label(&mut workspace, 58, 18, "Cancel");
    assert!(render(&workspace, 58, 18).contains("2 subjects ▾"));

    key(&mut workspace, KeyCode::End);
    key(&mut workspace, KeyCode::Enter);
    let more = next(&mut workspace);
    assert_eq!(more.filter, computing.filter);
    assert_eq!(more.start, 7);
    drop(workspace);
    assert_eq!(fs::read(&favorites).unwrap(), original);

    subscriptions(root, &["field:11", "field:17", "field:27", "field:31"]);
    let mut restarted = launch(root);
    wait(&mut restarted, |app| {
        render(app, 141, 35).contains("2 subjects ▾")
    });
    assert!(!render(&restarted, 141, 35).contains("Excluded paper"));
    assert!(render(&restarted, 141, 35).contains("3 new papers"));
    key(&mut restarted, KeyCode::Char('s'));
    click_label(&mut restarted, 141, 35, "☐ All subjects");
    key(&mut restarted, KeyCode::Enter);
    drop(restarted);

    subscriptions(
        root,
        &["field:11", "field:17", "field:27", "field:31", "field:32"],
    );
    let mut all = launch(root);
    wait(&mut all, |app| {
        render(app, 141, 35).contains("Excluded paper")
    });
    assert!(render(&all, 141, 35).contains("3 new papers"));
    key(&mut all, KeyCode::Char('s'));
    let picker = render(&all, 141, 35);
    assert!(picker.contains("☑ All subjects"), "{picker}");
    assert_eq!(picker.matches("☐").count(), 5, "{picker}");
}

#[test]
fn mixed_checks_reuse_verified_editions_and_keep_selection_and_flags_after_restart() {
    let profile = tempfile::tempdir().unwrap();
    let root = profile.path();
    subscriptions(root, &["cs.AI", "field:17", "subfield:1702"]);
    let store = InboxStore::new(&root.join("library"));
    let mut workspace = launch(root);
    let field = next(&mut workspace);
    assert_eq!(
        field.filter,
        ArrivalFilter::OpenAlex(OpenAlexFilter::Field("17"))
    );

    let request = next_request(&mut workspace);
    assert_eq!(request.subject(), "cs.AI");
    assert!(workspace.take_inbox_request().is_none());
    let mut native = sample_paper();
    native.title = "Native paper".into();
    native.categories = vec!["cs.AI".into()];
    workspace.finish_inbox_coverage(CoverageCompletion {
        request,
        result: CoverageResult::Complete(vec![native]),
    });
    wait(&mut workspace, |app| {
        render(app, 95, 24).contains("▌│  Native paper")
    });

    let paper = arrival("W123", "Field survey");
    let digest = blake3::hash(PDF);
    let cache = root.join("pdf/inbox");
    fs::create_dir_all(&cache).unwrap();
    fs::write(cache.join(format!("openalex-W123-{digest}.pdf")), PDF).unwrap();
    deliver(
        &mut workspace,
        &field,
        ArrivalBatch {
            papers: vec![paper.clone()],
            next: Some(7),
            ..ArrivalBatch::default()
        },
    );

    let overlap = next(&mut workspace);
    assert_eq!(
        overlap.filter,
        ArrivalFilter::OpenAlex(OpenAlexFilter::Subfield("1702"))
    );
    assert!(overlap.known.contains("W123"));
    deliver(
        &mut workspace,
        &overlap,
        ArrivalBatch {
            matched_known: vec!["W123".into()],
            ..ArrivalBatch::default()
        },
    );
    wait(&mut workspace, |_| {
        store.load().unwrap().events()["W123"].subjects.len() == 2
    });
    let feed = render(&workspace, 95, 24);
    assert!(feed.contains("▌│  Native paper"), "{feed}");
    assert!(feed.contains("2 papers"), "{feed}");
    assert!(feed.contains("cs  Fixture author"), "{feed}");
    assert!(!feed.contains("field:17"), "{feed}");
    assert!(store.load().unwrap().events()["W123"].is_read());

    key(&mut workspace, KeyCode::Up);
    key(&mut workspace, KeyCode::Char('m'));
    wait(&mut workspace, |app| {
        render(app, 95, 24).contains("1 unread")
    });
    let observed = store.load().unwrap().events()["W123"].observed_at;
    drop(workspace);

    let mut workspace = launch(root);
    wait(&mut workspace, |app| {
        render(app, 58, 18).contains("Field survey")
    });
    assert!(workspace.take_arrival_request().is_none());
    key(&mut workspace, KeyCode::Char('p'));
    wait(&mut workspace, |app| {
        render(app, 58, 18).contains(['▀', '▄'])
    });
    key(&mut workspace, KeyCode::Esc);
    key(&mut workspace, KeyCode::Enter);
    wait(&mut workspace, |app| app.active_document().is_some());
    key(&mut workspace, KeyCode::Esc);
    assert!(render(&workspace, 58, 18).contains("▌│• Field survey"));

    key(&mut workspace, KeyCode::End);
    key(&mut workspace, KeyCode::Enter);
    let more = next(&mut workspace);
    assert_eq!((more.from, more.through), (field.from, field.through));
    assert_eq!(more.start, 7);
    deliver(
        &mut workspace,
        &more,
        ArrivalBatch {
            papers: vec![Paper {
                published_at: paper.published_at,
                ..arrival("W124", "Older result")
            }],
            ..ArrivalBatch::default()
        },
    );
    wait(&mut workspace, |app| {
        render(app, 95, 24).contains("▌│  Older result")
    });

    key(&mut workspace, KeyCode::Char('r'));
    let refresh = next(&mut workspace);
    assert_eq!(refresh.start, 0);
    assert!(refresh.from < field.through);
    let mut changed = paper.clone();
    changed.id = PaperId::OpenAlex {
        openalex_id: "W123".into(),
        pdf_digest: blake3::hash(b"other edition").to_string(),
    };
    deliver(
        &mut workspace,
        &refresh,
        ArrivalBatch {
            arrivals: [("W125".into(), refresh.through)].into(),
            papers: vec![
                changed,
                Paper {
                    published_at: paper.published_at,
                    ..arrival("W125", "Late publication")
                },
            ],
            ..ArrivalBatch::default()
        },
    );
    wait(&mut workspace, |app| {
        render(app, 95, 24).contains("2 unread")
    });

    let snapshot = store.load().unwrap();
    let original = &snapshot.events()["W123"];
    assert_eq!(original.observed_at, observed);
    assert_eq!(original.paper.id, paper.id);
    assert!(!original.is_read());
    assert!(snapshot.events()["W124"].is_read());
    assert!(!snapshot.events()["W125"].is_read());
}

#[test]
fn large_following_drains_automatically_and_quota_does_not_block_arxiv() {
    let profile = tempfile::tempdir().unwrap();
    subscriptions(
        profile.path(),
        &[
            "field:11", "field:13", "field:17", "field:27", "field:31", "cs.AI",
        ],
    );
    let mut workspace = launch(profile.path());
    for _ in 0..3 {
        let request = next(&mut workspace);
        deliver(&mut workspace, &request, ArrivalBatch::default());
    }
    let request = next(&mut workspace);
    assert_eq!(
        request.filter,
        ArrivalFilter::OpenAlex(OpenAlexFilter::Field("27"))
    );
    workspace.update_inbox_quota(OpenAlexQuota {
        remaining: 0,
        retry_in: Some(Duration::from_secs(120)),
        estimated: false,
        ..OpenAlexQuota::default()
    });
    workspace.finish_arrivals(ArrivalCompletion {
        generation: request.generation,
        result: Err(DiscoveryError::Failed("429".into())),
    });
    let native = next_request(&mut workspace);
    workspace.finish_inbox_coverage(CoverageCompletion {
        request: native,
        result: CoverageResult::Complete(vec![sample_paper()]),
    });
    wait(&mut workspace, |app| {
        render(app, 92, 22).contains("Galaxies")
    });
    let feed = render(&workspace, 92, 22);
    assert!(feed.contains("OpenAlex limit. Retry in 2 min"), "{feed}");
    assert!(workspace.take_arrival_request().is_none());

    workspace.update_inbox_quota(OpenAlexQuota::default());
    let resumed = next(&mut workspace);
    assert_eq!(
        resumed.filter,
        ArrivalFilter::OpenAlex(OpenAlexFilter::Field("31"))
    );
    deliver(&mut workspace, &resumed, ArrivalBatch::default());
    wait_for_checks(&mut workspace);
    assert!(render(&workspace, 144, 43).contains("1 new paper"));
}

#[test]
fn startup_drains_large_follow_sets_once_and_reuses_the_completed_zero() {
    let profile = tempfile::tempdir().unwrap();
    let root = profile.path();
    let subjects = [
        "field:11", "field:12", "field:13", "field:14", "field:15", "field:16", "field:17",
        "field:18", "field:19", "field:20", "field:21", "field:22",
    ];
    subscriptions(root, &subjects);
    let open = || Workspace::with_profile(root.join("library"), root.join("pdf")).unwrap();
    let mut workspace = open();
    for subject in subjects {
        let request = next(&mut workspace);
        let ArrivalFilter::OpenAlex(OpenAlexFilter::Field(id)) = request.filter else {
            panic!("Expected a followed field");
        };
        assert_eq!(format!("field:{id}"), subject);
        assert!(!render(&workspace, 144, 43).contains("0 new papers"));
        deliver(&mut workspace, &request, ArrivalBatch::default());
    }

    wait(&mut workspace, |app| {
        render(app, 144, 43).contains("0 new papers")
    });
    assert!(workspace.take_arrival_request().is_none());
    drop(workspace);

    let mut restarted = open();
    wait(&mut restarted, |app| {
        render(app, 144, 43).contains("0 new papers")
    });
    assert!(restarted.take_arrival_request().is_none());
}

#[test]
fn concurrent_process_cannot_replace_a_newer_snapshot_or_reinstate_an_unfollow() {
    const CHILD_PROFILE: &str = "DIDAKT_INBOX_CHILD_PROFILE";
    if let Some(path) = std::env::var_os(CHILD_PROFILE) {
        let mut workspace = launch(Path::new(&path));
        let request = next(&mut workspace);
        deliver(
            &mut workspace,
            &request,
            ArrivalBatch {
                papers: vec![arrival("W7", "Committed first")],
                ..ArrivalBatch::default()
            },
        );
        wait(&mut workspace, |app| {
            render(app, 80, 20).contains("Committed first")
        });
        return;
    }

    let profile = tempfile::tempdir().unwrap();
    let root = profile.path();
    subscriptions(root, &["field:17"]);
    let mut workspace = launch(root);
    let held = next(&mut workspace);
    let status = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "arrivals::concurrent_process_cannot_replace_a_newer_snapshot_or_reinstate_an_unfollow",
        ])
        .env(CHILD_PROFILE, root)
        .status()
        .unwrap();
    assert!(status.success());

    deliver(
        &mut workspace,
        &held,
        ArrivalBatch {
            papers: vec![arrival("W8", "Stale")],
            ..ArrivalBatch::default()
        },
    );
    wait(&mut workspace, |app| {
        render(app, 80, 20).contains("Committed first")
    });
    key(&mut workspace, KeyCode::Char('r'));
    let held = next(&mut workspace);
    subscriptions(root, &[]);
    deliver(
        &mut workspace,
        &held,
        ArrivalBatch {
            papers: vec![arrival("W9", "Unfollowed")],
            ..ArrivalBatch::default()
        },
    );
    wait(&mut workspace, |app| {
        render(app, 80, 20).contains("Browse subjects")
    });
    let state = InboxStore::new(&root.join("library")).load().unwrap();
    assert_eq!(state.events().len(), 1);
    assert!(state.events().contains_key("W7"));
    assert!(state.checkpoint("field:17").is_none());
}

#[test]
fn failed_first_wave_continues_to_remaining_subjects_and_local_expansion_is_free() {
    let profile = tempfile::tempdir().unwrap();
    let root = profile.path();
    subscriptions(
        root,
        &["field:11", "field:13", "field:17", "field:27", "field:31"],
    );
    let mut workspace = launch(root);
    for field in ["11", "13", "17"] {
        let request = next(&mut workspace);
        assert_eq!(
            request.filter,
            ArrivalFilter::OpenAlex(OpenAlexFilter::Field(field))
        );
        workspace.finish_arrivals(ArrivalCompletion {
            generation: request.generation,
            result: Err(DiscoveryError::Unavailable("Offline fixture".into())),
        });
    }
    for (field, start) in [("27", 1), ("31", 5)] {
        let request = next(&mut workspace);
        assert_eq!(
            request.filter,
            ArrivalFilter::OpenAlex(OpenAlexFilter::Field(field))
        );
        let papers = (start..start + 4)
            .map(|number| arrival(&format!("W{number}"), &format!("Survey {number}")))
            .collect();
        deliver(
            &mut workspace,
            &request,
            ArrivalBatch {
                papers,
                next: Some(6),
                ..ArrivalBatch::default()
            },
        );
    }

    wait(&mut workspace, |app| {
        render(app, 100, 35).contains("8 papers")
    });
    assert!(workspace.take_arrival_request().is_none());
    assert!(render(&workspace, 100, 35).contains("Offline"));
    assert!(render(&workspace, 100, 35).contains("Load 3 more"));
    key(&mut workspace, KeyCode::Home);
    key(&mut workspace, KeyCode::Char('+'));
    let expanded = render(&workspace, 100, 35);
    assert!(expanded.contains("Survey 4"), "{expanded}");
    assert!(!expanded.contains("Load 3 more"), "{expanded}");
    assert!(workspace.take_arrival_request().is_none());

    key(&mut workspace, KeyCode::End);
    key(&mut workspace, KeyCode::Enter);
    let page = next(&mut workspace);
    assert_eq!(page.start, 6);
    deliver(&mut workspace, &page, ArrivalBatch::default());
    wait(&mut workspace, |app| {
        !render(app, 100, 35).contains("Checking")
    });
    key(&mut workspace, KeyCode::Char('r'));
    assert_eq!(
        next(&mut workspace).filter,
        ArrivalFilter::OpenAlex(OpenAlexFilter::Field("11"))
    );
}

fn fail_next_check(workspace: &mut Workspace) {
    let request = next(workspace);
    workspace.finish_arrivals(ArrivalCompletion {
        generation: request.generation,
        result: Err(DiscoveryError::Unavailable(
            "Could not reach the paper index".into(),
        )),
    });
}

#[test]
fn repository_picker_lists_both_followed_routes_for_a_shared_subject() {
    let profile = tempfile::tempdir().unwrap();
    subscriptions(profile.path(), &["hal:education", "psyarxiv:education"]);
    let mut workspace = launch(profile.path());
    fail_next_check(&mut workspace);
    fail_next_check(&mut workspace);
    wait(&mut workspace, |app| {
        let screen = render(app, 144, 43);
        screen.contains("Offline") && !screen.contains("Checking")
    });

    for name in ["HAL", "PsyArXiv"] {
        key(&mut workspace, KeyCode::Char('c'));
        for (width, height) in [(144, 43), (58, 18)] {
            let screen = render(&workspace, width, height);
            assert!(screen.contains(&format!("Offline for {name}")), "{screen}");
        }
    }

    key(&mut workspace, KeyCode::Char('s'));
    for (width, height) in [(144, 43), (58, 18)] {
        let screen = render(&workspace, width, height);
        assert!(screen.contains("soc.EDU HAL"), "{screen}");
        assert!(screen.contains("soc.EDU PsyArXiv"), "{screen}");
    }
}

#[test]
fn matching_offline_details_identify_each_provider_before_the_subject() {
    for (key_name, provider) in [
        ("doaj:agriculture-biology", "DOAJ"),
        ("epmc:agriculture", "Europe PMC"),
    ] {
        let profile = tempfile::tempdir().unwrap();
        subscriptions(profile.path(), &[key_name, "field:11"]);
        let mut workspace = launch(profile.path());
        fail_next_check(&mut workspace);
        fail_next_check(&mut workspace);
        wait(&mut workspace, |app| {
            let screen = render(app, 120, 28);
            screen.contains("Offline") && !screen.contains("Offline for")
        });

        key(&mut workspace, KeyCode::Char('c'));
        let first = render(&workspace, 120, 28);
        assert!(
            first.contains(&format!("Offline for {provider} / Agriculture & Biology")),
            "{first}"
        );
        assert!(render(&workspace, 58, 18).contains(&format!("Offline for {provider}")));

        key(&mut workspace, KeyCode::Char('c'));
        let second = render(&workspace, 120, 28);
        assert!(
            second.contains("Offline for OpenAlex / Agriculture & Biology"),
            "{second}"
        );
        assert!(render(&workspace, 58, 18).contains("Offline for OpenAlex"));
    }
}

#[test]
fn one_failed_route_keeps_the_plain_subject_name() {
    let profile = tempfile::tempdir().unwrap();
    subscriptions(profile.path(), &["epmc:agriculture", "field:11"]);
    let mut workspace = launch(profile.path());
    fail_next_check(&mut workspace);
    let other = next(&mut workspace);
    deliver(&mut workspace, &other, ArrivalBatch::default());

    wait(&mut workspace, |app| {
        let screen = render(app, 120, 28);
        screen.contains("Offline for Agriculture & Biology.") && !screen.contains("Checking")
    });
}

#[test]
fn openalex_pause_keeps_other_providers_checks_and_paging_available() {
    for (key_name, filter) in [
        (
            "epmc:cardiology",
            ArrivalFilter::EuropePmc("epmc:cardiology"),
        ),
        ("doaj:linguistics", ArrivalFilter::Doaj("doaj:linguistics")),
    ] {
        let profile = tempfile::tempdir().unwrap();
        subscriptions(profile.path(), &["field:17", key_name]);
        let mut workspace = launch(profile.path());
        wait(&mut workspace, |app| {
            render(app, 100, 26).contains("Checking 1 of 2")
        });

        workspace.update_inbox_quota(OpenAlexQuota {
            retry_in: Some(Duration::from_secs(60)),
            ..OpenAlexQuota::default()
        });
        let first = workspace.take_arrival_request().unwrap();
        assert_eq!(first.filter, filter);
        deliver(
            &mut workspace,
            &first,
            ArrivalBatch {
                next: Some(7),
                ..ArrivalBatch::default()
            },
        );

        wait(&mut workspace, |app| {
            render(app, 100, 26).contains("more across dates")
        });
        assert!(workspace.take_arrival_request().is_none());
        key(&mut workspace, KeyCode::End);
        key(&mut workspace, KeyCode::Enter);
        let page = next(&mut workspace);
        assert_eq!(page.filter, first.filter);
        assert_eq!(page.start, 7);
    }
}

#[test]
fn paused_and_failed_continuations_keep_their_window_and_rotate() {
    let profile = tempfile::tempdir().unwrap();
    subscriptions(profile.path(), &["field:17", "field:27"]);
    let mut workspace = launch(profile.path());
    for _ in 0..2 {
        let request = next(&mut workspace);
        deliver(
            &mut workspace,
            &request,
            ArrivalBatch {
                next: Some(7),
                ..ArrivalBatch::default()
            },
        );
    }
    wait(&mut workspace, |app| {
        render(app, 90, 22).contains("Partial results")
    });

    key(&mut workspace, KeyCode::End);
    key(&mut workspace, KeyCode::Char('+'));
    let paused = OpenAlexQuota {
        retry_in: Some(Duration::from_secs(60)),
        ..OpenAlexQuota::default()
    };
    workspace.update_inbox_quota(paused);
    key(&mut workspace, KeyCode::Enter);
    assert!(workspace.take_arrival_request().is_none());
    workspace.update_inbox_quota(OpenAlexQuota::default());
    assert!(workspace.take_arrival_request().is_none());

    key(&mut workspace, KeyCode::Enter);
    let first = next(&mut workspace);
    assert_eq!(first.start, 7);
    assert_eq!(
        first.filter,
        ArrivalFilter::OpenAlex(OpenAlexFilter::Field("17"))
    );
    workspace.finish_arrivals(ArrivalCompletion {
        generation: first.generation,
        result: Err(DiscoveryError::Unavailable("Offline".into())),
    });
    wait(&mut workspace, |app| {
        render(app, 90, 22).contains("Offline")
    });

    key(&mut workspace, KeyCode::Enter);
    let second = next(&mut workspace);
    assert_eq!(
        second.filter,
        ArrivalFilter::OpenAlex(OpenAlexFilter::Field("27"))
    );
    deliver(&mut workspace, &second, ArrivalBatch::default());
    wait(&mut workspace, |app| {
        !render(app, 90, 22).contains("Checking")
    });

    key(&mut workspace, KeyCode::Enter);
    let retry = next(&mut workspace);
    assert_eq!(retry.filter, first.filter);
    assert_eq!(retry.start, first.start);
    assert_eq!((retry.from, retry.through), (first.from, first.through));
}

#[test]
fn manual_refresh_rotates_after_failures_and_recovers_in_another_workspace() {
    let profile = tempfile::tempdir().unwrap();
    let root = profile.path();
    subscriptions(root, &["field:11", "field:13", "field:17", "field:27"]);
    let mut workspace = launch(root);
    for field in ["11", "13", "17"] {
        let request = next(&mut workspace);
        assert_eq!(
            request.filter,
            ArrivalFilter::OpenAlex(OpenAlexFilter::Field(field))
        );
        workspace.finish_arrivals(ArrivalCompletion {
            generation: request.generation,
            result: Err(DiscoveryError::Failed("Check failed".into())),
        });
    }
    let deferred = next(&mut workspace);
    assert_eq!(
        deferred.filter,
        ArrivalFilter::OpenAlex(OpenAlexFilter::Field("27"))
    );
    deliver(&mut workspace, &deferred, ArrivalBatch::default());
    wait(&mut workspace, |app| {
        !render(app, 90, 22).contains("Checking")
    });

    key(&mut workspace, KeyCode::Char('r'));
    for field in ["11", "13", "17", "27"] {
        let request = next(&mut workspace);
        assert_eq!(
            request.filter,
            ArrivalFilter::OpenAlex(OpenAlexFilter::Field(field))
        );
        if field == "17" {
            workspace.finish_arrivals(ArrivalCompletion {
                generation: request.generation,
                result: Err(DiscoveryError::Failed("Check failed".into())),
            });
        } else {
            deliver(&mut workspace, &request, ArrivalBatch::default());
        }
    }
    wait(&mut workspace, |app| {
        let screen = render(app, 90, 22);
        screen.contains("Check failed for Computer Science") && !screen.contains("Checking")
    });

    let mut other = Workspace::with_profile(root.join("library"), root.join("other-pdf")).unwrap();
    let request = next(&mut other);
    open_inbox(&mut other);
    assert_eq!(
        request.filter,
        ArrivalFilter::OpenAlex(OpenAlexFilter::Field("17"))
    );
    deliver(
        &mut other,
        &request,
        ArrivalBatch {
            papers: vec![arrival("W90", "Recovered")],
            ..ArrivalBatch::default()
        },
    );
    wait(&mut other, |app| render(app, 90, 22).contains("Recovered"));

    open_inbox(&mut workspace);
    wait(&mut workspace, |app| {
        let screen = render(app, 90, 22);
        screen.contains("Recovered") && !screen.contains("Check failed")
    });
}

#[test]
fn last_unread_keeps_feedback_and_requires_explicit_paging_in_both_scopes() {
    for (width, height) in [(141, 35), (58, 18)] {
        check_last_unread(width, height, None);
        check_last_unread(width, height, Some("Computer"));
    }
}

fn check_last_unread(width: u16, height: u16, subject: Option<&str>) {
    let profile = tempfile::tempdir().unwrap();
    subscriptions(
        profile.path(),
        &["field:11", "field:17", "field:27", "field:31"],
    );
    let mut workspace = launch(profile.path());

    for _ in 0..4 {
        let request = next(&mut workspace);
        deliver(&mut workspace, &request, ArrivalBatch::default());
    }
    wait(&mut workspace, |app| {
        !render(app, width, height).contains("Checking")
    });

    key(&mut workspace, KeyCode::Char('r'));
    let first = next(&mut workspace);
    deliver(&mut workspace, &first, ArrivalBatch::default());

    let science = next(&mut workspace);
    assert_eq!(
        science.filter,
        ArrivalFilter::OpenAlex(OpenAlexFilter::Field("17"))
    );
    deliver(
        &mut workspace,
        &science,
        ArrivalBatch {
            papers: vec![arrival("W17", "Final paper")],
            sample: Some(Default::default()),
            arrivals: [
                ("W17".into(), science.through),
                ("W99".into(), science.through),
            ]
            .into(),
            next: Some(7),
            ..ArrivalBatch::default()
        },
    );
    for _ in 0..2 {
        let request = next(&mut workspace);
        deliver(&mut workspace, &request, ArrivalBatch::default());
    }
    wait(&mut workspace, |app| {
        let screen = render(app, width, height);
        screen.contains("Final paper") && !screen.contains("Checking")
    });

    if let Some(label) = subject {
        key(&mut workspace, KeyCode::Char('s'));
        select_subject_match(&mut workspace, label);

        let filtered = render(&workspace, width, height);
        assert!(filtered.contains("Computer Science ▾"), "{filtered}");
    }

    key(&mut workspace, KeyCode::Char('f'));
    key(&mut workspace, KeyCode::Char('m'));
    wait(&mut workspace, |app| {
        render(app, width, height).contains("Marked read")
    });

    let empty = render(&workspace, width, height);
    assert!(empty.contains("Show all"), "{empty}");
    let action = "+  Load up to 6 more across dates";
    assert!(empty.contains(action), "{empty}");
    assert!(!empty.contains("Final paper"), "{empty}");
    key(&mut workspace, KeyCode::Enter);
    assert!(workspace.take_arrival_request().is_none());
    assert!(render(&workspace, width, height).contains("Marked read"));

    if subject.is_some() {
        key(&mut workspace, KeyCode::Char('+'));
    } else {
        click_label(
            &mut workspace,
            width,
            height,
            "Load up to 6 more across dates",
        );
    }
    let request = next(&mut workspace);
    assert_eq!(request.filter, science.filter);
    assert_eq!(request.start, 7);

    deliver(
        &mut workspace,
        &request,
        ArrivalBatch {
            papers: vec![arrival("W99", "Next paper")],
            arrivals: if request.continuation {
                Default::default()
            } else {
                [("W99".into(), request.through)].into()
            },
            ..ArrivalBatch::default()
        },
    );
    wait(&mut workspace, |app| {
        render(app, width, height).contains("▌│• Next paper")
    });
    let selected = render(&workspace, width, height);
    assert!(!selected.contains("Marked read"), "{selected}");
    if width == 141 {
        assert!(selected.contains("Offline arrival"), "{selected}");
    }

    key(&mut workspace, KeyCode::Char('f'));
    let restored = render(&workspace, width, height);
    assert!(restored.contains("Final paper"), "{restored}");
    assert!(!restored.contains("Marked read"), "{restored}");
}

#[test]
fn local_expansion_precedes_network_paging_on_the_same_day() {
    for (width, height) in [(141, 35), (58, 18)] {
        check_paging_actions(width, height, false);
        check_paging_actions(width, height, true);
    }
}

fn check_paging_actions(width: u16, height: u16, mouse: bool) {
    let profile = tempfile::tempdir().unwrap();
    subscriptions(profile.path(), &["field:17", "field:27"]);
    let mut workspace = launch(profile.path());

    for numbers in [1..=3, 4..=7] {
        let request = next(&mut workspace);
        let papers = numbers
            .map(|number| arrival(&format!("W{number}"), &format!("Survey {number}")))
            .collect();
        deliver(
            &mut workspace,
            &request,
            ArrivalBatch {
                papers,
                next: Some(7),
                ..ArrivalBatch::default()
            },
        );
    }

    wait(&mut workspace, |app| {
        render(app, 100, 35).contains("7 papers")
    });
    key(&mut workspace, KeyCode::End);
    let bottom = render(&workspace, width, height);
    assert_eq!(bottom.matches("Load 2 more").count(), 2, "{bottom}");
    assert!(
        bottom
            .lines()
            .any(|line| line.contains('▌') && line.contains("+  Load 2 more")),
        "{bottom}"
    );
    assert!(!bottom.contains("Load up to"), "{bottom}");

    if mouse {
        click_label(&mut workspace, width, height, "Load 2 more");
    } else {
        key(&mut workspace, KeyCode::Enter);
    }

    let expanded = render(&workspace, width, height);
    assert!(!expanded.contains("Load 2 more"), "{expanded}");
    assert!(workspace.take_arrival_request().is_none());

    key(&mut workspace, KeyCode::End);
    if mouse {
        click_label(&mut workspace, width, height, "Load up to 6 more");
    } else {
        key(&mut workspace, KeyCode::Enter);
    }
    assert_eq!(next(&mut workspace).start, 7);
}

#[test]
fn canceling_a_subject_choice_preserves_all_subjects() {
    let profile = tempfile::tempdir().unwrap();
    subscriptions(profile.path(), &["field:17", "field:27"]);
    let mut workspace = launch(profile.path());
    next(&mut workspace);

    key(&mut workspace, KeyCode::Char('s'));
    click_label(&mut workspace, 58, 18, "Computer Science");
    key(&mut workspace, KeyCode::Esc);
    assert!(render(&workspace, 141, 35).contains("All subjects ▾"));

    key(&mut workspace, KeyCode::Char('s'));
    let reopened = render(&workspace, 58, 18);
    assert!(reopened.contains("☑ All subjects"), "{reopened}");
    assert_eq!(reopened.matches("☐").count(), 2, "{reopened}");
    key(&mut workspace, KeyCode::Enter);
    assert!(render(&workspace, 141, 35).contains("All subjects ▾"));
}

#[test]
fn choosing_the_only_star_keeps_future_stars_unchecked() {
    let profile = tempfile::tempdir().unwrap();
    let root = profile.path();
    subscriptions(root, &["field:17"]);
    let mut workspace = launch(root);
    next(&mut workspace);

    key(&mut workspace, KeyCode::Char('s'));
    key(&mut workspace, KeyCode::Down);
    key(&mut workspace, KeyCode::Char(' '));
    key(&mut workspace, KeyCode::Enter);
    assert!(render(&workspace, 141, 35).contains("Computer Science ▾"));
    drop(workspace);

    subscriptions(root, &["field:17", "field:27"]);
    let mut restarted = launch(root);
    wait(&mut restarted, |app| {
        render(app, 141, 35).contains("Computer Science ▾")
    });
    key(&mut restarted, KeyCode::Char('s'));
    let picker = render(&restarted, 141, 35);
    assert!(picker.contains("☐ All subjects"), "{picker}");
    assert_eq!(picker.matches("☑").count(), 1, "{picker}");
}

#[test]
fn undoing_a_choice_keeps_future_stars_included_after_restart() {
    let profile = tempfile::tempdir().unwrap();
    let root = profile.path();
    subscriptions(root, &["field:17"]);
    let mut workspace = launch(root);
    next(&mut workspace);

    key(&mut workspace, KeyCode::Char('s'));
    key(&mut workspace, KeyCode::Down);
    key(&mut workspace, KeyCode::Char(' '));
    key(&mut workspace, KeyCode::Char(' '));
    key(&mut workspace, KeyCode::Enter);
    assert!(render(&workspace, 141, 35).contains("All subjects ▾"));
    drop(workspace);

    subscriptions(root, &["field:17", "field:27"]);
    let mut restarted = launch(root);
    next(&mut restarted);
    assert!(render(&restarted, 141, 35).contains("All subjects ▾"));
    key(&mut restarted, KeyCode::Char('s'));
    let picker = render(&restarted, 141, 35);
    assert!(picker.contains("☑ All subjects"), "{picker}");
    assert_eq!(picker.matches("☐").count(), 2, "{picker}");
}

#[test]
fn compact_paper_tags_keep_the_subject_filter_descriptive() {
    check_paper_tag(
        "1703",
        "topic:T11727",
        "cs.CTM",
        "Computational Theory and Mathematics",
    );
    check_paper_tag("1908", "topic:T12424", "geo.GPH", "Geophysics");
}

fn check_paper_tag(subfield: &'static str, topic: &str, code: &str, name: &str) {
    let profile = tempfile::tempdir().unwrap();
    subscriptions(profile.path(), &[&format!("subfield:{subfield}")]);
    let mut workspace = launch(profile.path());
    let request = next(&mut workspace);
    assert_eq!(
        request.filter,
        ArrivalFilter::OpenAlex(OpenAlexFilter::Subfield(subfield))
    );

    let mut paper = arrival("W1703", "A bound for finite graphs");
    paper.categories = vec![topic.into()];
    deliver(
        &mut workspace,
        &request,
        ArrivalBatch {
            papers: vec![paper],
            ..ArrivalBatch::default()
        },
    );
    wait(&mut workspace, |app| {
        render(app, 58, 18).contains("A bound for finite graphs")
    });

    for (width, height) in [(141, 35), (58, 18)] {
        let screen = render(&workspace, width, height);
        assert!(
            screen.contains(&format!("{code}  Fixture author")),
            "{screen}"
        );
        assert!(screen.contains(&request.through.to_string()), "{screen}");
        assert!(!screen.contains("subfield:"), "{screen}");
        assert!(!screen.contains("topic:"), "{screen}");
    }

    key(&mut workspace, KeyCode::Char('s'));
    key(&mut workspace, KeyCode::Down);
    key(&mut workspace, KeyCode::Char(' '));
    key(&mut workspace, KeyCode::Enter);
    let filtered = render(&workspace, 141, 35);
    assert!(filtered.contains(&format!("{name} ▾")), "{filtered}");
    assert!(
        filtered.contains(&format!("{code}  Fixture author")),
        "{filtered}"
    );
}

#[test]
fn streamed_publication_days_keep_selection_through_filters_and_restart() {
    let profile = tempfile::tempdir().unwrap();
    let root = profile.path();
    subscriptions(root, &["field:17"]);
    let mut workspace = launch(root);
    let request = next(&mut workspace);
    let today = request.through;
    assert_eq!(request.from, today - time::Duration::days(2));

    let mut papers = Vec::new();
    for (key, title, age) in [
        ("W1", "Yesterday", 1),
        ("W2", "Today", 0),
        ("W3", "Two days ago", 2),
        ("W4", "Another today", 0),
    ] {
        let mut paper = arrival(key, title);
        let date = today - time::Duration::days(age);
        paper.published_at = Some(date.midnight().assume_utc());
        papers.push(paper.clone());

        deliver(
            &mut workspace,
            &request,
            ArrivalBatch {
                papers: vec![paper],
                partial: true,
                ..ArrivalBatch::default()
            },
        );
        wait(&mut workspace, |app| {
            render(app, 100, 35).contains("▌│  Yesterday")
        });
    }

    deliver(
        &mut workspace,
        &request,
        ArrivalBatch {
            papers,
            sample: Some(Default::default()),
            ..ArrivalBatch::default()
        },
    );
    wait(&mut workspace, |app| {
        let screen = render(app, 100, 35);
        screen.contains("2 papers") && !screen.contains("Checking")
    });
    let screen = render(&workspace, 100, 35);
    assert_eq!(screen.matches("1 paper").count(), 2, "{screen}");
    assert_eq!(screen.matches("2 papers").count(), 1, "{screen}");
    assert!(screen.contains("▌│  Yesterday"), "{screen}");

    key(&mut workspace, KeyCode::Char('f'));
    assert!(render(&workspace, 100, 35).contains("No unread papers"));
    key(&mut workspace, KeyCode::Char('f'));
    assert!(render(&workspace, 100, 35).contains("▌│  Yesterday"));
    drop(workspace);

    let mut reopened = launch(root);
    wait(&mut reopened, |app| {
        render(app, 100, 35).contains("▌│  Yesterday")
    });
    assert!(reopened.take_arrival_request().is_none());
}

#[test]
fn expanded_days_explain_exhaustion_and_unavailable_pdfs_separately() {
    let profile = tempfile::tempdir().unwrap();
    subscriptions(profile.path(), &["field:17"]);
    let mut workspace = launch(profile.path());
    let request = next(&mut workspace);
    let today = request.through;
    let yesterday = today.previous_day().unwrap();

    let mut sample = request.previous_sample.clone();
    sample.exhausted_days.extend([today, yesterday]);
    let mut batch = ArrivalBatch {
        sample: Some(sample),
        ..ArrivalBatch::default()
    };

    for (id, title, date) in [("W1", "Today", today), ("W2", "Yesterday", yesterday)] {
        let mut paper = arrival(id, title);
        paper.published_at = Some(date.midnight().assume_utc());
        batch.papers.push(paper);
    }
    batch.failed.insert("W3".into(), yesterday);
    deliver(&mut workspace, &request, batch);

    let complete = "✓  No more papers for this day";
    let unavailable = "!  No more to show (some PDFs unavailable)";
    wait(&mut workspace, |app| {
        render(app, 141, 35).contains("Some PDFs unavailable")
    });
    let screen = render(&workspace, 141, 35);
    let (first, second) = screen.split_once(complete).expect(&screen);
    assert!(first.contains("Today"), "{screen}");
    assert!(!first.contains(unavailable), "{screen}");
    assert!(second.contains("Yesterday"), "{screen}");
    assert!(second.contains(unavailable), "{screen}");
    assert!(!second.contains(complete), "{screen}");

    key(&mut workspace, KeyCode::End);
    let compact = render(&workspace, 58, 18);
    assert!(compact.contains(unavailable), "{compact}");

    for width in [46, 36] {
        let narrow = render(&workspace, width, 19);
        assert!(narrow.contains("!  No more. Some PDFs failed"), "{narrow}");
    }

    for width in [34, 31, 29] {
        let narrow = render(&workspace, width, 19);
        assert!(narrow.contains(" │   !  Some PDFs failed"), "{narrow}");
    }

    key(&mut workspace, KeyCode::Left);
    let closed = render(&workspace, 141, 35);
    assert!(closed.contains(complete), "{closed}");
    assert!(!closed.contains(unavailable), "{closed}");
}

#[test]
fn five_verified_papers_end_only_when_the_day_is_exhausted() {
    for (width, height) in [(141, 35), (58, 18)] {
        let profile = tempfile::tempdir().unwrap();
        subscriptions(profile.path(), &["field:17"]);
        let mut workspace = launch(profile.path());
        let request = next(&mut workspace);
        let papers = (1..=5)
            .map(|i| arrival(&format!("W{i}"), &format!("Paper {i}")))
            .collect();
        deliver(
            &mut workspace,
            &request,
            ArrivalBatch {
                papers,
                ..ArrivalBatch::default()
            },
        );
        wait(&mut workspace, |app| {
            render(app, 141, 35).contains("5 papers")
        });
        key(&mut workspace, KeyCode::End);
        let screen = render(&workspace, width, height);
        assert_eq!(
            screen.matches("No more papers for this day").count(),
            1,
            "{screen}"
        );
        assert!(!screen.contains("Load"), "{screen}");

        key(&mut workspace, KeyCode::Left);
        assert!(!render(&workspace, width, height).contains("No more papers for this day"));
        key(&mut workspace, KeyCode::Right);
        key(&mut workspace, KeyCode::Char('r'));
        let refresh = next(&mut workspace);
        assert!(!render(&workspace, 141, 35).contains("No more papers for this day"));

        let mut batch = ArrivalBatch {
            sample: Some(Default::default()),
            ..ArrivalBatch::default()
        };
        batch.failed.insert("W6".into(), refresh.through);
        deliver(&mut workspace, &refresh, batch);
        wait(&mut workspace, |app| {
            render(app, 141, 35).contains("Some PDFs unavailable")
        });
        let screen = render(&workspace, 141, 35);
        assert!(screen.contains("5 papers"), "{screen}");
        assert!(!screen.contains("No more papers for this day"), "{screen}");
        assert!(!screen.contains("Load up to"), "{screen}");
    }
}

fn day_spinners(screen: &str) -> Vec<Option<char>> {
    screen
        .lines()
        .filter(|line| line.contains(['▼', '▶']))
        .map(|line| line.chars().find(|glyph| LOADING_DOTS.contains(*glyph)))
        .collect()
}

fn select_subject_match(workspace: &mut Workspace, query: &str) {
    for letter in query.chars() {
        key(workspace, KeyCode::Char(letter));
    }

    key(workspace, KeyCode::Char(' '));
    key(workspace, KeyCode::Enter);
}

#[test]
fn startup_ignores_yesterday_and_keeps_today_across_subject_filters() {
    let profile = tempfile::tempdir().unwrap();
    let root = profile.path();
    let library = root.join("library");
    subscriptions(root, &["cs.AI", "field:17"]);

    let yesterday = OffsetDateTime::now_utc() - Span::days(1);
    let store = InboxStore::new(&library);
    store
        .update(|state| {
            state.follow("cs.AI", yesterday - Span::days(1));
            state.follow("field:17", yesterday);
            let request = state.refresh_request("cs.AI", yesterday).unwrap();
            let papers = (1..=270)
                .map(|index| {
                    let mut paper = sample_paper();
                    paper.id = PaperId::new(format!("2501.{index:05}"), 1.try_into().unwrap());
                    paper.categories = vec!["cs.AI".into()];
                    paper.published_at = Some(yesterday - Span::minutes(index));
                    paper
                })
                .collect();

            state.apply(
                CoverageCompletion {
                    request,
                    result: CoverageResult::Complete(papers),
                },
                yesterday,
            )
        })
        .unwrap();

    let mut workspace = Workspace::with_profile(library, root.join("pdf")).unwrap();
    let native = next_request(&mut workspace);
    let field = next(&mut workspace);
    let startup = render(&workspace, 144, 43);
    assert!(!startup.contains("cached"), "{startup}");
    assert!(!startup.contains("0 new papers"), "{startup}");

    let papers = (1..=10)
        .map(|index| arrival(&format!("W{index}"), "Computing"))
        .collect();
    deliver(
        &mut workspace,
        &field,
        ArrivalBatch {
            papers,
            next: Some(10),
            ..ArrivalBatch::default()
        },
    );
    let start = Instant::now();
    while !render(&workspace, 144, 43).contains("10 new papers") {
        workspace.poll();
        assert!(start.elapsed() < WAIT_LIMIT);
        thread::sleep(POLL_INTERVAL);
    }

    open_inbox(&mut workspace);
    key(&mut workspace, KeyCode::Char('s'));
    select_subject_match(&mut workspace, "cs.AI");
    let selected = render(&workspace, 144, 43);
    assert!(selected.contains("10 new papers"), "{selected}");
    assert!(selected.contains("270 unread"), "{selected}");
    assert!(!selected.contains("Computing"), "{selected}");

    assert!(workspace.finish_inbox_coverage(CoverageCompletion {
        request: native,
        result: CoverageResult::Offline("Disconnected".into()),
    }));
    let offline = render(&workspace, 144, 43);
    assert!(offline.contains("10 new papers"), "{offline}");
    assert!(offline.contains("Offline"), "{offline}");
}

#[test]
fn mixed_date_can_be_checking_before_its_first_openalex_paper() {
    let profile = tempfile::tempdir().unwrap();
    subscriptions(profile.path(), &["cs.AI", "field:17"]);
    let mut workspace = launch(profile.path());
    let field = next(&mut workspace);
    assert_eq!(
        field.filter,
        ArrivalFilter::OpenAlex(OpenAlexFilter::Field("17"))
    );

    let request = next_request(&mut workspace);
    let mut native = sample_paper();
    native.title = "Native paper".into();
    native.categories = vec!["cs.AI".into()];
    workspace.finish_inbox_coverage(CoverageCompletion {
        request,
        result: CoverageResult::Complete(vec![native]),
    });
    wait(&mut workspace, |app| {
        render(app, 95, 24).contains("Native paper")
    });

    let all = render(&workspace, 95, 24);
    assert!(!render(&workspace, 144, 43).contains("1 new paper"));
    assert!(matches!(day_spinners(&all).as_slice(), [Some(_)]), "{all}");

    key(&mut workspace, KeyCode::Char('s'));
    select_subject_match(&mut workspace, "cs.AI");
    let filtered = render(&workspace, 95, 24);
    assert!(filtered.contains("Native paper"), "{filtered}");
    assert_eq!(day_spinners(&filtered), [None], "{filtered}");
}

#[test]
fn date_counts_follow_the_active_subject_through_filter_changes() {
    let profile = tempfile::tempdir().unwrap();
    subscriptions(profile.path(), &["field:17", "field:27"]);
    let mut workspace = launch(profile.path());
    let science = next(&mut workspace);
    assert_eq!(
        science.filter,
        ArrivalFilter::OpenAlex(OpenAlexFilter::Field("17"))
    );
    deliver(
        &mut workspace,
        &science,
        ArrivalBatch {
            papers: vec![arrival("W1", "Computing")],
            ..ArrivalBatch::default()
        },
    );
    wait(&mut workspace, |app| {
        render(app, 141, 35).contains("Computing")
    });
    let queued = render(&workspace, 141, 35);
    assert_eq!(day_spinners(&queued), [None], "{queued}");

    let medicine = next(&mut workspace);
    assert_eq!(
        medicine.filter,
        ArrivalFilter::OpenAlex(OpenAlexFilter::Field("27"))
    );
    deliver(
        &mut workspace,
        &medicine,
        ArrivalBatch {
            papers: vec![arrival("W2", "Clinical study")],
            partial: true,
            ..ArrivalBatch::default()
        },
    );
    wait(&mut workspace, |app| {
        render(app, 141, 35).contains("2 papers")
    });
    let all = render(&workspace, 141, 35);
    assert!(!all.contains("2 new papers"), "{all}");
    assert!(matches!(day_spinners(&all).as_slice(), [Some(_)]), "{all}");

    key(&mut workspace, KeyCode::Char('s'));
    select_subject_match(&mut workspace, "Computer");

    let science = render(&workspace, 141, 35);
    assert!(science.contains("1 paper"), "{science}");
    assert!(!science.contains("1 new paper"), "{science}");
    assert_eq!(day_spinners(&science), [None], "{science}");

    // Reopening a single selection focuses it. Clear it before switching subjects.
    key(&mut workspace, KeyCode::Char('s'));
    key(&mut workspace, KeyCode::Char(' '));
    select_subject_match(&mut workspace, "Medicine");

    let medicine = render(&workspace, 141, 35);
    assert!(medicine.contains("1 paper"), "{medicine}");
    assert!(
        matches!(day_spinners(&medicine).as_slice(), [Some(_)]),
        "{medicine}"
    );
}

fn finish_offline(workspace: &mut Workspace, request: &ArrivalRequest) {
    assert!(workspace.finish_arrivals(ArrivalCompletion {
        generation: request.generation,
        result: Err(DiscoveryError::Unavailable("Offline fixture".into())),
    }));

    wait(workspace, |app| {
        render(app, 141, 35).contains("Offline fixture")
    });
}

#[test]
fn adjacent_days_page_independently_across_failure_and_restart() {
    let profile = tempfile::tempdir().unwrap();
    subscriptions(profile.path(), &["field:17"]);
    let mut workspace = launch(profile.path());
    let request = next(&mut workspace);
    let today = request.through;
    let yesterday = today.previous_day().unwrap();
    let mut older = arrival("W1", "Yesterday");
    older.published_at = Some(yesterday.midnight().assume_utc());

    let mut sample = request.previous_sample.clone();
    sample.from = Some(request.from);
    sample.complete_days.insert(request.from);
    sample.exhausted_days.insert(request.from);
    sample.day_offsets = vec![(today, 9), (yesterday, 3)];
    let batch = ArrivalBatch {
        sample: Some(sample),
        papers: vec![older, arrival("W2", "Today")],
        next: Some(9),
        ..ArrivalBatch::default()
    };
    deliver(&mut workspace, &request, batch);
    wait(&mut workspace, |app| {
        render(app, 141, 35).matches("Load up to 6 more").count() == 2
    });

    let idle = render(&workspace, 141, 35);
    assert_eq!(day_spinners(&idle), [None, None], "{idle}");
    assert_eq!(idle.matches("+  Load up to 6 more").count(), 2, "{idle}");

    key(&mut workspace, KeyCode::End);
    let screen = render(&workspace, 58, 18);
    assert!(
        screen
            .lines()
            .any(|line| line.contains('▌') && line.contains("+  Load up to 6 more")),
        "{screen}"
    );
    assert!(!screen.contains("No more papers for this day"), "{screen}");
    key(&mut workspace, KeyCode::Enter);
    let page = next(&mut workspace);
    assert_eq!(
        (page.from, page.through, page.start),
        (yesterday, yesterday, 3)
    );

    key(&mut workspace, KeyCode::Home);
    for (width, height) in [(141, 35), (58, 18)] {
        let active = render(&workspace, width, height);
        let frames = day_spinners(&active);
        let [None, Some(first)] = frames.as_slice() else {
            panic!("Only yesterday should animate:\n{active}");
        };
        wait(&mut workspace, |app| {
            let frames = day_spinners(&render(app, width, height));
            matches!(frames.as_slice(), [None, Some(next)] if next != first)
        });
    }

    finish_offline(&mut workspace, &page);
    let failed = render(&workspace, 141, 35);
    assert_eq!(day_spinners(&failed), [None, None], "{failed}");
    drop(workspace);

    let mut reopened = launch(profile.path());
    wait(&mut reopened, |app| {
        render(app, 141, 35).contains("Yesterday")
    });

    // Cached rows can appear before startup retries the failed subject.
    let refresh = next(&mut reopened);
    assert_eq!(
        (refresh.from, refresh.through, refresh.start),
        (request.from, today, 0)
    );
    finish_offline(&mut reopened, &refresh);

    key(&mut reopened, KeyCode::End);
    key(&mut reopened, KeyCode::Enter);
    let retry = next(&mut reopened);
    assert_eq!(
        (retry.from, retry.through, retry.start),
        (yesterday, yesterday, 3)
    );
    deliver(&mut reopened, &retry, ArrivalBatch::default());
    wait(&mut reopened, |app| {
        render(app, 141, 35).contains("No more papers for this day")
    });

    let done = render(&reopened, 141, 35);
    assert_eq!(day_spinners(&done), [None, None], "{done}");

    key(&mut reopened, KeyCode::Home);
    key(&mut reopened, KeyCode::Down);
    let screen = render(&reopened, 141, 35);
    let footer_column = |text: &str| {
        screen
            .lines()
            .find_map(|line| {
                let (prefix, _) = line.split_once(text)?;
                Some(prefix.chars().count())
            })
            .expect(&screen)
    };
    assert_eq!(
        footer_column("+  Load up to 6 more"),
        footer_column("✓  No more papers for this day"),
        "{screen}"
    );

    key(&mut reopened, KeyCode::Char('+'));
    let remaining = next(&mut reopened);
    assert_eq!(
        (remaining.from, remaining.through, remaining.start),
        (today, today, 9)
    );
}

fn wait_for_checks(workspace: &mut Workspace) {
    wait(workspace, |app| {
        let screen = render(app, 141, 35);
        !screen.contains("Checking") && !screen.contains("Preparing check")
    });
}

#[test]
fn manual_refresh_uses_the_applied_subjects_for_both_providers() {
    for (width, height) in [(141, 35), (58, 18)] {
        let profile = tempfile::tempdir().unwrap();
        let root = profile.path();
        subscriptions(root, &["cs.AI", "field:17", "subfield:2302"]);
        let store = InboxStore::new(&root.join("library"));
        let mut workspace = launch(root);

        // Drain the automatic check before measuring manual requests.
        let native = next_request(&mut workspace);
        assert_eq!(native.subject(), "cs.AI");
        workspace.finish_inbox_coverage(CoverageCompletion {
            request: native,
            result: CoverageResult::Complete(Vec::new()),
        });
        let computing = next(&mut workspace);
        deliver(&mut workspace, &computing, ArrivalBatch::default());
        let ecology = next(&mut workspace);
        assert_eq!(
            ecology.filter,
            ArrivalFilter::OpenAlex(OpenAlexFilter::Subfield("2302"))
        );
        deliver(&mut workspace, &ecology, ArrivalBatch::default());
        wait_for_checks(&mut workspace);
        let before = store.load().unwrap();

        key(&mut workspace, KeyCode::Char('s'));
        select_subject_match(&mut workspace, "Ecological");
        key(&mut workspace, KeyCode::Char('r'));
        let single = next(&mut workspace);
        assert_eq!(single.filter, ecology.filter);
        assert!(workspace.take_inbox_request().is_none());
        let screen = render(&workspace, width, height);
        assert!(screen.contains("Checking 1 of 1"), "{screen}");
        deliver(&mut workspace, &single, ArrivalBatch::default());
        wait_for_checks(&mut workspace);
        assert!(workspace.take_arrival_request().is_none());

        let after = store.load().unwrap();
        for subject in ["cs.AI", "field:17"] {
            assert_eq!(after.checkpoint(subject), before.checkpoint(subject));
        }
        assert!(after.checkpoint("subfield:2302") > before.checkpoint("subfield:2302"));

        // Refresh before polling the saved filter on startup.
        drop(workspace);
        let mut workspace = launch(root);
        key(&mut workspace, KeyCode::Char('r'));
        let restored = next(&mut workspace);
        assert_eq!(restored.filter, ecology.filter);
        assert!(workspace.take_inbox_request().is_none());
        deliver(&mut workspace, &restored, ArrivalBatch::default());
        wait_for_checks(&mut workspace);

        key(&mut workspace, KeyCode::Char('s'));
        select_subject_match(&mut workspace, "cs.AI");
        click_label(&mut workspace, width, height, "Refresh");
        let mixed = next(&mut workspace);
        assert_eq!(mixed.filter, ecology.filter);
        let native = next_request(&mut workspace);
        assert_eq!(native.subject(), "cs.AI");
        let screen = render(&workspace, width, height);
        assert!(screen.contains("Checking 1 of 2"), "{screen}");
        workspace.finish_inbox_coverage(CoverageCompletion {
            request: native,
            result: CoverageResult::Complete(Vec::new()),
        });
        deliver(&mut workspace, &mixed, ArrivalBatch::default());
        wait_for_checks(&mut workspace);
        assert!(workspace.take_arrival_request().is_none());
        assert!(workspace.take_inbox_request().is_none());

        key(&mut workspace, KeyCode::Char('s'));
        click_label(&mut workspace, width, height, "☐ All subjects");
        key(&mut workspace, KeyCode::Enter);
        click_label(&mut workspace, width, height, "Refresh");
        assert_eq!(next_request(&mut workspace).subject(), "cs.AI");
        let first = next(&mut workspace);
        assert_eq!(first.filter, computing.filter);
        deliver(&mut workspace, &first, ArrivalBatch::default());
        assert_eq!(next(&mut workspace).filter, ecology.filter);
    }
}

#[test]
fn changing_filters_during_refresh_keeps_requests_and_results_separate() {
    let profile = tempfile::tempdir().unwrap();
    subscriptions(profile.path(), &["cs.AI", "field:17", "subfield:2302"]);
    let mut workspace = launch(profile.path());
    let background = next_request(&mut workspace);
    for _ in 0..2 {
        let request = next(&mut workspace);
        deliver(&mut workspace, &request, ArrivalBatch::default());
    }
    wait(&mut workspace, |app| {
        render(app, 141, 35).contains("Checking 3 of 3")
    });

    key(&mut workspace, KeyCode::Char('s'));
    select_subject_match(&mut workspace, "Ecological");
    key(&mut workspace, KeyCode::Char('r'));

    // Switch before polling the storage worker. The first check still belongs to ecology.
    key(&mut workspace, KeyCode::Char('s'));
    key(&mut workspace, KeyCode::Char(' '));
    select_subject_match(&mut workspace, "Computer");
    key(&mut workspace, KeyCode::Char('r'));

    let ecology = next(&mut workspace);
    assert_eq!(
        ecology.filter,
        ArrivalFilter::OpenAlex(OpenAlexFilter::Subfield("2302"))
    );
    assert!(workspace.finish_inbox_coverage(CoverageCompletion {
        request: background,
        result: CoverageResult::Offline("Background unavailable".into()),
    }));
    assert!(workspace.finish_arrivals(ArrivalCompletion {
        generation: ecology.generation,
        result: Err(DiscoveryError::Failed("Ecology unavailable".into())),
    }));

    let computing = next(&mut workspace);
    assert_eq!(
        computing.filter,
        ArrivalFilter::OpenAlex(OpenAlexFilter::Field("17"))
    );
    let progress = render(&workspace, 141, 35);
    assert!(progress.contains("Checking 1 of 1"), "{progress}");
    assert!(!progress.contains("Retry"), "{progress}");
    deliver(&mut workspace, &computing, ArrivalBatch::default());
    wait_for_checks(&mut workspace);

    let done = render(&workspace, 141, 35);
    assert!(done.contains("Checked"), "{done}");
    assert!(!done.contains("unavailable"), "{done}");
    assert!(workspace.take_inbox_request().is_none());
    assert!(workspace.take_arrival_request().is_none());

    key(&mut workspace, KeyCode::Char('s'));
    key(&mut workspace, KeyCode::Char(' '));
    select_subject_match(&mut workspace, "Ecological");
    let failed = render(&workspace, 141, 35);
    assert!(failed.contains("Ecology unavailable"), "{failed}");
    assert!(!failed.contains("Background unavailable"), "{failed}");
}

#[test]
fn offline_summary_only_counts_cached_papers_in_the_applied_subjects() {
    let profile = tempfile::tempdir().unwrap();
    subscriptions(profile.path(), &["cs.AI", "cs.LG", "field:17"]);
    let mut workspace = launch(profile.path());

    let computing = next(&mut workspace);
    deliver(
        &mut workspace,
        &computing,
        ArrivalBatch {
            papers: vec![arrival("W1", "Cached paper")],
            ..ArrivalBatch::default()
        },
    );
    for _ in 0..2 {
        let request = next_request(&mut workspace);
        workspace.finish_inbox_coverage(CoverageCompletion {
            request,
            result: CoverageResult::Offline("Connection refused".into()),
        });
    }
    wait(&mut workspace, |app| {
        render(app, 141, 35).contains("Offline. Cached papers")
    });

    for subject in ["cs.AI", "cs.LG"] {
        key(&mut workspace, KeyCode::Char('s'));
        select_subject_match(&mut workspace, subject);
    }
    let filtered = render(&workspace, 141, 35);
    assert!(filtered.contains("Offline"), "{filtered}");
    assert!(!filtered.contains("Cached paper"), "{filtered}");
}

fn toggle_source(workspace: &mut Workspace, name: &str) {
    press(workspace, KeyCode::Char('x'), KeyModifiers::CONTROL);
    key(workspace, KeyCode::Char('s'));
    click_label(workspace, 96, 24, "Paper provider");
    click_label(workspace, 96, 24, name);
    click_label(workspace, 96, 24, "Apply");
}

fn seed_unseen_editions(root: &Path) {
    subscriptions(root, &["field:17"]);
    let mut workspace = launch(root);
    let request = next(&mut workspace);
    let batch = ArrivalBatch {
        papers: vec![arrival("W123", "Field survey")],
        ..ArrivalBatch::default()
    };

    deliver(&mut workspace, &request, batch);
    wait(&mut workspace, |app| {
        render(app, 110, 28).contains("Field survey")
    });
    drop(workspace);

    let store = InboxStore::new(&root.join("library"));
    save_edition_arrival(&store, edition_fixture_date(), "2501.00001");
    subscriptions(root, &["field:17", "astro-ph.GA"]);
}

#[test]
fn latest_count_tracks_provider_changes_across_early_visit_and_restart() {
    for hidden in ["arXiv", "OpenAlex"] {
        let profile = tempfile::tempdir().unwrap();
        let root = profile.path();
        seed_unseen_editions(root);

        let open = || Workspace::with_profile(root.join("library"), root.join("pdf")).unwrap();
        let mut workspace = open();

        // Leave What's New and restore both sources before polling the initial load.
        toggle_source(&mut workspace, hidden);
        open_inbox(&mut workspace);
        click_label(&mut workspace, 110, 28, "Saved papers");
        toggle_source(&mut workspace, hidden);

        wait(&mut workspace, |app| {
            render(app, 110, 28).contains("1 new paper")
        });
        drop(workspace);

        let mut reopened = open();
        wait(&mut reopened, |app| {
            render(app, 110, 28).contains("1 new paper")
        });

        toggle_source(&mut reopened, hidden);
        let sidebar = render(&reopened, 110, 28);
        assert!(!sidebar.contains("cached"), "{sidebar}");
        assert_eq!(
            sidebar.contains("1 new paper"),
            hidden != "OpenAlex",
            "{sidebar}"
        );
    }
}

#[test]
fn rapid_source_switches_cancel_checks_and_keep_subscriptions_across_restart() {
    let profile = tempfile::tempdir().unwrap();
    let root = profile.path();
    subscriptions(root, &["field:17", "cs.AI"]);
    let favorites = root.join("library/workspace/discover-favorites.json");
    let original = fs::read(&favorites).unwrap();
    let mut workspace = launch(root);
    let client = workspace.discovery_client().unwrap();
    let old_native = next_request(&mut workspace);
    let old_arrival = next(&mut workspace);

    toggle_source(&mut workspace, "☑ arXiv");
    assert!(workspace.take_inbox_cancellation().is_some());
    assert!(workspace.take_inbox_request().is_none());

    toggle_source(&mut workspace, "☐ arXiv");
    let native = next_request(&mut workspace);
    assert!(!workspace.finish_inbox_coverage(CoverageCompletion {
        request: old_native,
        result: CoverageResult::Complete(vec![sample_paper()]),
    }));

    toggle_source(&mut workspace, "☑ OpenAlex");
    assert!(workspace.take_arrival_cancellation());
    assert!(workspace.take_arrival_request().is_none());
    assert_eq!(
        client.submit_arrivals(old_arrival.clone()),
        Err(DiscoveryError::Failed("OpenAlex is disabled".into()))
    );
    assert!(workspace.finish_inbox_coverage(CoverageCompletion {
        request: native,
        result: CoverageResult::Complete(vec![sample_paper()]),
    }));

    toggle_source(&mut workspace, "☐ OpenAlex");
    let fresh = next(&mut workspace);
    assert!(!workspace.finish_arrivals(ArrivalCompletion {
        generation: old_arrival.generation,
        result: Ok(ArrivalBatch::default()),
    }));
    deliver(
        &mut workspace,
        &fresh,
        ArrivalBatch {
            papers: vec![arrival("W1", "Current OpenAlex arrival")],
            ..ArrivalBatch::default()
        },
    );
    wait(&mut workspace, |app| {
        render(app, 96, 24).contains("Current OpenAlex arrival")
    });

    toggle_source(&mut workspace, "☑ OpenAlex");
    assert!(!render(&workspace, 96, 24).contains("Current OpenAlex arrival"));
    drop(client);
    drop(workspace);

    let mut reopened = launch(root);
    let client = reopened.discovery_client().unwrap();
    assert_eq!(
        client.submit_arrivals(old_arrival),
        Err(DiscoveryError::Failed("OpenAlex is disabled".into()))
    );
    key(&mut reopened, KeyCode::Char('r'));
    next_request(&mut reopened);
    assert!(reopened.take_arrival_request().is_none());
    assert!(!render(&reopened, 96, 24).contains("Current OpenAlex arrival"));
    toggle_source(&mut reopened, "☐ OpenAlex");
    assert!(render(&reopened, 96, 24).contains("Current OpenAlex arrival"));
    assert_eq!(fs::read(favorites).unwrap(), original);
}

#[test]
fn shared_subject_stars_schedule_only_the_enabled_source_after_restart() {
    for by_mouse in [false, true] {
        let profile = tempfile::tempdir().unwrap();
        let root = profile.path();
        let mut workspace =
            Workspace::with_profile(root.join("library"), root.join("pdf")).unwrap();
        toggle_source(&mut workspace, "☑ arXiv");

        press(&mut workspace, KeyCode::Char('d'), KeyModifiers::CONTROL);
        key(&mut workspace, KeyCode::Char('f'));
        for letter in "cs.AI".chars() {
            key(&mut workspace, KeyCode::Char(letter));
        }
        key(&mut workspace, KeyCode::Enter);
        if by_mouse {
            click_label(&mut workspace, 120, 32, "s  Star");
        } else {
            key(&mut workspace, KeyCode::Char('s'));
        }

        let expected = ArrivalFilter::OpenAlex(OpenAlexFilter::Subfield("1702"));
        assert_eq!(next(&mut workspace).filter, expected);
        assert!(workspace.take_inbox_request().is_none());
        drop(workspace);

        let mut reopened = launch(root);
        assert_eq!(next(&mut reopened).filter, expected);
        assert!(reopened.take_inbox_request().is_none());
    }
}

fn choose_provider(workspace: &mut Workspace, name: &str, width: u16, height: u16) {
    render(workspace, width, height);
    key(workspace, KeyCode::Char('u'));
    key(workspace, KeyCode::Home);
    key(workspace, KeyCode::Char(' '));
    key(workspace, KeyCode::Right);
    key(workspace, KeyCode::Char(' '));
    if name != "OpenAlex" {
        click_label(workspace, width, height, &format!("☐ {name}"));
        click_label(workspace, width, height, "☑ OpenAlex");
    }
    click_label(workspace, width, height, "Apply");
}

#[test]
fn contextual_providers_cancel_in_flight_work_and_remain_independent_after_restart() {
    let profile = tempfile::tempdir().unwrap();
    let root = profile.path();
    subscriptions(root, &["field:17", "cs.AI"]);
    let mut workspace = launch(root);
    let native = next_request(&mut workspace);
    let arrival = next(&mut workspace);

    click_label(&mut workspace, 120, 28, "All enabled");
    click_label(&mut workspace, 120, 28, "Custom");
    click_label(&mut workspace, 120, 28, "☐ arXiv");
    click_label(&mut workspace, 120, 28, "☑ OpenAlex");
    click_label(&mut workspace, 120, 28, "Apply");
    assert!(workspace.take_arrival_cancellation());
    assert!(workspace.take_arrival_request().is_none());

    choose_provider(&mut workspace, "OpenAlex", 58, 18);
    assert!(workspace.take_inbox_cancellation().is_some());
    assert!(!workspace.finish_inbox_coverage(CoverageCompletion {
        request: native,
        result: CoverageResult::Complete(vec![sample_paper()]),
    }));
    assert!(!workspace.finish_arrivals(ArrivalCompletion {
        generation: arrival.generation,
        result: Ok(ArrivalBatch::default()),
    }));
    next(&mut workspace);

    press(&mut workspace, KeyCode::Char('d'), KeyModifiers::CONTROL);
    assert!(render(&workspace, 58, 18).contains("All enabled"));
    choose_provider(&mut workspace, "arXiv", 58, 18);
    drop(workspace);

    let mut reopened = launch(root);
    next(&mut reopened);
    assert!(reopened.take_inbox_request().is_none());
    assert!(render(&reopened, 58, 18).contains("OpenAlex"));
    key(&mut reopened, KeyCode::Char('s'));
    assert!(render(&reopened, 120, 28).contains("Computer Science"));
    key(&mut reopened, KeyCode::Esc);

    toggle_source(&mut reopened, "☑ OpenAlex");
    assert!(reopened.take_arrival_cancellation());
    for (width, height) in [(120, 28), (58, 18)] {
        let paused = render(&reopened, width, height);
        assert!(paused.contains("Provider disabled in Settings"), "{paused}");
        assert!(!paused.contains("Refresh"), "{paused}");
    }

    key(&mut reopened, KeyCode::Char('u'));
    let short = render(&reopened, 36, 7);
    for action in ["Apply", "Esc", "Cancel", "Space", "Toggle"] {
        assert!(short.contains(action), "{short}");
    }

    let disabled = render(&reopened, 58, 18);
    assert!(!disabled.contains("☑ OpenAlex"));
    assert!(disabled.contains("Unavailable"));
    key(&mut reopened, KeyCode::Esc);

    toggle_source(&mut reopened, "☐ OpenAlex");
    next(&mut reopened);
    press(&mut reopened, KeyCode::Char('d'), KeyModifiers::CONTROL);
    assert!(render(&reopened, 58, 18).contains("arXiv"));

    toggle_source(&mut reopened, "☑ arXiv");
    for (width, height) in [(120, 28), (58, 18)] {
        let paused = render(&reopened, width, height);
        assert_eq!(
            paused.matches("Provider disabled in Settings").count(),
            1,
            "{paused}"
        );
    }
}

#[test]
fn contextual_provider_change_clears_read_feedback_only_after_apply() {
    use didakt::workspace::inbox::EventId;

    let profile = tempfile::tempdir().unwrap();
    seed_unseen_editions(profile.path());
    let store = InboxStore::new(&profile.path().join("library"));
    store
        .update(|state| {
            assert!(state.set_read(&EventId::NewPaper("2501.00001".into()), true));
            assert!(state.set_read(&EventId::NewPaper("W123".into()), false));
        })
        .unwrap();

    let mut workspace = launch(profile.path());
    wait(&mut workspace, |app| {
        render(app, 120, 28).contains("Field survey")
    });

    choose_provider(&mut workspace, "OpenAlex", 120, 28);
    key(&mut workspace, KeyCode::Char('f'));
    key(&mut workspace, KeyCode::Char('m'));
    wait(&mut workspace, |app| {
        render(app, 120, 28).contains("Marked read")
    });

    key(&mut workspace, KeyCode::Char('u'));
    key(&mut workspace, KeyCode::Up);
    key(&mut workspace, KeyCode::Char(' '));
    key(&mut workspace, KeyCode::Esc);
    assert!(render(&workspace, 120, 28).contains("Marked read"));

    choose_provider(&mut workspace, "arXiv", 120, 28);
    let switched = render(&workspace, 120, 28);
    assert!(!switched.contains("Marked read"), "{switched}");
    assert!(switched.contains("No unread papers"), "{switched}");
}

#[test]
fn contextual_provider_save_failure_keeps_the_draft_and_allows_retry() {
    let profile = tempfile::tempdir().unwrap();
    let mut workspace = launch(profile.path());
    let path = profile
        .path()
        .join("library/workspace/editor-settings.json");
    fs::create_dir_all(&path).unwrap();

    choose_provider(&mut workspace, "arXiv", 144, 43);
    let error = render(&workspace, 144, 43);
    assert!(error.contains("Could not save settings"));
    assert!(error.contains("☑ arXiv"));
    assert!(error.contains("All enabled ▾"));

    fs::remove_dir(&path).unwrap();
    click_label(&mut workspace, 144, 43, "Apply");
    assert!(render(&workspace, 144, 43).contains("arXiv ▾"));
    assert!(path.is_file());
}
