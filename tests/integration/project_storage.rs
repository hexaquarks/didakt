use std::{fs, num::NonZeroU32, sync::Barrier, thread};

use didakt::{
    library::{Library, ReadingPosition},
    paper::{Paper, PaperId},
    projects::ProjectCommand,
    workspace::research::{QueueCommand, ResearchStore},
};

#[test]
fn simultaneous_project_adds_keep_both_writers_and_the_reading_queue() {
    let profile = tempfile::tempdir().unwrap();
    let path = profile.path().join("library");
    let library = Library::new(path.clone());
    let (first, second) = save_both_editions(&library);

    let store = ResearchStore::new(path.clone());
    let id = store
        .apply_project(ProjectCommand::Create {
            name: "Agent evaluations".into(),
            papers: Vec::new(),
        })
        .unwrap()
        .id;
    store
        .apply_queue(QueueCommand::Add {
            id: first.id.clone(),
            opened_at: None,
            queued_at: time::OffsetDateTime::UNIX_EPOCH,
        })
        .unwrap();

    let barrier = Barrier::new(2);
    thread::scope(|scope| {
        for paper in [&first, &second] {
            let path = path.clone();
            let barrier = &barrier;
            scope.spawn(move || {
                let browser = ResearchStore::new(path);
                barrier.wait();
                browser
                    .apply_project(ProjectCommand::Add {
                        id,
                        papers: vec![paper.id.clone()],
                    })
                    .unwrap();
            });
        }
    });

    let projects = ResearchStore::new(path).load_projects().unwrap();
    let papers = projects.get(id).unwrap().papers();
    assert!(papers.contains(&first.id));
    assert!(papers.contains(&second.id));
    assert_eq!(store.load_queue().unwrap().up_next()[0].id, first.id);
}

#[test]
fn journal_recovery_removes_active_and_archived_membership_and_keeps_the_resaved_edition() {
    let profile = tempfile::tempdir().unwrap();
    let path = profile.path().join("library");
    let library = Library::new(path.clone());
    let (first, second) = save_both_editions(&library);

    let store = ResearchStore::new(path.clone());
    let active = store
        .apply_project(ProjectCommand::Create {
            name: "Agent evaluations".into(),
            papers: vec![first.id.clone(), second.id.clone()],
        })
        .unwrap()
        .id;
    let archived = store
        .apply_project(ProjectCommand::Create {
            name: "Replication".into(),
            papers: vec![first.id.clone()],
        })
        .unwrap()
        .id;
    store
        .apply_project(ProjectCommand::Archive(archived))
        .unwrap();

    let pending = path.join("workspace/pending-library-unlink.json");
    fs::rename(path.join(format!("{}.json", first.id)), &pending).unwrap();
    library
        .save(
            first.clone(),
            ReadingPosition {
                page: 9,
                ..ReadingPosition::default()
            },
        )
        .unwrap();

    let projects = ResearchStore::new(path).load_projects().unwrap();
    assert_eq!(projects.get(active).unwrap().papers(), &[second.id]);
    let archived = projects.get(archived).unwrap();
    assert!(archived.is_archived());
    assert!(archived.papers().is_empty());
    assert!(!pending.exists());
    assert_eq!(library.load().unwrap().position(&first.id).unwrap().page, 9);
}

#[test]
fn a_journal_cannot_remove_links_from_the_same_live_bookmark() {
    let profile = tempfile::tempdir().unwrap();
    let directory = profile.path().join("library");
    let library = Library::new(directory.clone());
    let (first, second) = save_both_editions(&library);
    let store = ResearchStore::new(directory.clone());
    let project = store
        .apply_project(ProjectCommand::Create {
            name: "Preserve both editions".into(),
            papers: vec![first.id.clone(), second.id.clone()],
        })
        .unwrap()
        .id;

    let workspace = directory.join("workspace");
    let state = workspace.join("research.json");
    let before = fs::read(&state).unwrap();
    let journal = workspace.join("pending-library-unlink.json");
    let record = fs::read(directory.join(format!("{}.json", first.id))).unwrap();
    fs::write(&journal, &record).unwrap();

    assert!(store.load_projects().is_err());
    assert!(store.unlink_saved(&second.id).is_err());
    assert_eq!(fs::read(&state).unwrap(), before);
    assert_eq!(fs::read(&journal).unwrap(), record);

    fs::remove_file(journal).unwrap();
    let projects = store.load_projects().unwrap();
    assert_eq!(
        projects.get(project).unwrap().papers(),
        &[first.id, second.id]
    );
    assert_eq!(library.load().unwrap().entries().len(), 2);
}

#[test]
fn invalid_or_missing_editions_do_not_publish_a_staged_project() {
    let profile = tempfile::tempdir().unwrap();
    let path = profile.path().join("library");
    let library = Library::new(path.clone());
    let first = paper(NonZeroU32::MIN);
    let unsaved = paper(NonZeroU32::new(2).unwrap());
    library
        .save(first.clone(), ReadingPosition::default())
        .unwrap();

    let store = ResearchStore::new(path.clone());
    let failed = store.apply_project(ProjectCommand::Create {
        name: "Agent evaluations".into(),
        papers: vec![first.id, unsaved.id],
    });
    assert_eq!(failed.unwrap_err().kind(), std::io::ErrorKind::NotFound);
    assert!(
        ResearchStore::new(path.clone())
            .load_projects()
            .unwrap()
            .records()
            .is_empty()
    );

    let research = path.join("workspace/research.json");
    fs::create_dir_all(&research).unwrap();
    let blocked = store.apply_project(ProjectCommand::Create {
        name: "Agent evaluations".into(),
        papers: Vec::new(),
    });
    assert!(blocked.is_err());
    fs::remove_dir(research).unwrap();
    assert!(store.load_projects().unwrap().records().is_empty());
}

fn save_both_editions(library: &Library) -> (Paper, Paper) {
    let first = paper(NonZeroU32::MIN);
    let second = paper(NonZeroU32::new(2).unwrap());

    for record in [&first, &second] {
        library
            .save(record.clone(), ReadingPosition::default())
            .unwrap();
    }

    (first, second)
}

fn paper(version: NonZeroU32) -> Paper {
    let id = PaperId::new("2611.34934", version);
    Paper {
        id,
        title: "Fixture paper".into(),
        authors: vec!["Fixture Author".into()],
        summary: String::new(),
        categories: vec!["cs.AI".into()],
        pdf_url: "offline".into(),
        pdf_check_failed: false,
        published_at: None,
        publication: None,
    }
}

#[cfg(unix)]
#[test]
fn a_failed_research_write_cannot_start_a_saved_removal() {
    use std::process::Command;

    use nix::sys::resource::{Resource::RLIMIT_FSIZE, getrlimit, setrlimit};

    const CHILD_LIBRARY: &str = "DIDAKT_LIMITED_UNLINK_LIBRARY";
    if let Some(directory) = std::env::var_os(CHILD_LIBRARY) {
        let directory = std::path::PathBuf::from(directory);
        let store = ResearchStore::new(directory.clone());
        let signal = directory.join("limited-writer");
        assert_eq!(fs::read(&signal).unwrap(), b"ready");

        // Restore the soft limit before the test runtime writes its coverage profile.
        let (soft, hard) = getrlimit(RLIMIT_FSIZE).unwrap();
        setrlimit(RLIMIT_FSIZE, 512, hard).unwrap();
        let result = store.unlink_saved(&paper(NonZeroU32::MIN).id);
        setrlimit(RLIMIT_FSIZE, soft, hard).unwrap();

        assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::FileTooLarge);
        fs::write(signal, b"rejected".repeat(256)).unwrap();
        return;
    }

    let profile = tempfile::tempdir().unwrap();
    let directory = profile.path().join("library");
    let library = Library::new(directory.clone());
    let (first, second) = save_both_editions(&library);
    let store = ResearchStore::new(directory.clone());
    let project = store
        .apply_project(ProjectCommand::Create {
            name: "Long-term study ".repeat(200),
            papers: vec![first.id.clone(), second.id.clone()],
        })
        .unwrap()
        .id;
    store
        .apply_queue(QueueCommand::Add {
            id: first.id.clone(),
            queued_at: time::OffsetDateTime::UNIX_EPOCH,
            opened_at: None,
        })
        .unwrap();
    let before = library.load().unwrap();
    let state = directory.join("workspace/research.json");
    let bytes = fs::read(&state).unwrap();

    let signal = directory.join("limited-writer");
    fs::write(&signal, b"ready").unwrap();

    // Ignore SIGXFSZ only in the child so an oversized write returns FileTooLarge.
    let output = Command::new("sh")
        .args(["-c", "trap '' XFSZ && exec \"$@\"", "limited-writer"])
        .arg(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "project_storage::a_failed_research_write_cannot_start_a_saved_removal",
        ])
        .env(CHILD_LIBRARY, &directory)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "Limited writer failed ({}): {}{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    // A larger write must work again after the simulated failure.
    assert_eq!(fs::read(signal).unwrap(), b"rejected".repeat(256));

    assert_eq!(library.load().unwrap().entries(), before.entries());
    assert_eq!(fs::read(&state).unwrap(), bytes);
    assert!(
        !directory
            .join("workspace/pending-library-unlink.json")
            .exists()
    );

    let reopened = ResearchStore::new(directory);
    assert_eq!(reopened.load_queue().unwrap().up_next()[0].id, first.id);
    let projects = reopened.load_projects().unwrap();
    assert_eq!(
        projects.get(project).unwrap().papers(),
        &[first.id.clone(), second.id.clone()]
    );

    reopened.unlink_saved(&first.id).unwrap();
    let projects = reopened.load_projects().unwrap();
    assert_eq!(projects.get(project).unwrap().papers(), &[second.id]);
    assert!(reopened.load_queue().unwrap().up_next().is_empty());
}

#[cfg(unix)]
#[test]
fn failed_state_replacement_preserves_the_previous_project_snapshot() {
    let profile = tempfile::tempdir().unwrap();
    let directory = profile.path().join("library");
    let store = ResearchStore::new(directory.clone());
    let id = store
        .apply_project(ProjectCommand::Create {
            name: "Agent evaluations".into(),
            papers: Vec::new(),
        })
        .unwrap()
        .id;
    let state_directory = directory.join("workspace");
    let state = state_directory.join("research.json");
    let original = fs::read(&state).unwrap();

    let original_permissions = fs::metadata(&state_directory).unwrap().permissions();
    let mut read_only = original_permissions.clone();
    read_only.set_readonly(true);
    fs::set_permissions(&state_directory, read_only).unwrap();
    let result = store.apply_project(ProjectCommand::Rename {
        id,
        name: "Replication".into(),
    });
    fs::set_permissions(&state_directory, original_permissions).unwrap();

    assert_eq!(
        result.unwrap_err().kind(),
        std::io::ErrorKind::PermissionDenied
    );
    assert_eq!(fs::read(state).unwrap(), original);
    assert_eq!(
        store.load_projects().unwrap().get(id).unwrap().name(),
        "Agent evaluations"
    );
}

#[test]
fn renaming_a_project_keeps_unrecognized_data_in_the_shared_file() {
    let profile = tempfile::tempdir().unwrap();
    let library = profile.path().join("library");
    let store = ResearchStore::new(library.clone());
    let id = store
        .apply_project(ProjectCommand::Create {
            name: "Draft".into(),
            papers: Vec::new(),
        })
        .unwrap()
        .id;

    let path = library.join("workspace/research.json");
    let mut state: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let metadata = serde_json::json!([{
        "text": "Keep this entry".repeat(1024),
        "source": { "page": 3 },
    }]);
    state["projects"][0]["metadata"] = metadata.clone();
    fs::write(&path, serde_json::to_vec(&state).unwrap()).unwrap();

    store
        .apply_project(ProjectCommand::Rename {
            id,
            name: "Final".into(),
        })
        .unwrap();

    let saved: serde_json::Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    let project = &saved["projects"][0];
    assert_eq!(project["name"], "Final");
    assert_eq!(project["metadata"], metadata);
}

#[test]
fn rediscovering_a_revised_doaj_pdf_keeps_resume_queue_and_project_on_the_saved_copy() {
    let profile = tempfile::tempdir().unwrap();
    let path = profile.path().join("library");
    let edition = |bytes: &[u8]| {
        let mut article = paper(NonZeroU32::MIN);
        article.id = PaperId::Doaj {
            doaj_id: "fedcba9876543210fedcba9876543210".into(),
            pdf_digest: blake3::hash(bytes).to_hex().to_string(),
        };
        article
    };
    let mut bytes = include_bytes!("../fixtures/pixel-smoke.pdf").to_vec();
    let original = edition(&bytes);
    bytes.push(b' ');
    let revised = edition(&bytes);
    let position = ReadingPosition {
        page: 2,
        pdf_scroll_row: 6,
        pdf_scroll_page_rows: 42,
    };
    let library = Library::new(path.clone());
    library.save(original.clone(), position).unwrap();

    let store = ResearchStore::new(path.clone());
    let project = store
        .apply_project(ProjectCommand::Create {
            name: "Readings".into(),
            papers: vec![original.id.clone()],
        })
        .unwrap()
        .id;
    store
        .apply_queue(QueueCommand::Add {
            id: original.id.clone(),
            opened_at: None,
            queued_at: time::OffsetDateTime::UNIX_EPOCH,
        })
        .unwrap();
    library.ensure_saved(revised.clone()).unwrap();

    let reopened = Library::new(path.clone());
    assert_eq!(reopened.load().unwrap().entries().len(), 2);
    let saved = reopened.ensure_saved(original).unwrap();
    assert_eq!(saved.position, position);
    let other = reopened.ensure_saved(revised).unwrap();
    assert_eq!(other.position, ReadingPosition::default());

    let research = ResearchStore::new(path);
    let projects = research.load_projects().unwrap();
    let papers = projects.get(project).unwrap().papers();
    assert!(papers.contains(&saved.paper.id));
    assert!(!papers.contains(&other.paper.id));
    assert_eq!(
        research.load_queue().unwrap().up_next()[0].id,
        saved.paper.id
    );
}
