use std::fs;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use didakt::assistant::{Answer, AnswerFuture, AssistantPrompt, AssistantTransport, Passage};
use didakt::discovery::{Completion, FeedResults};
use didakt::library::{Library, ReadingPosition};
use didakt::paper::{Paper, PaperId};
use didakt::paper_notes::PaperNotes;
use didakt::projects::{ProjectCommand, ProjectId};
use didakt::workspace::{Workspace, research::ResearchStore};
use ratatui::{Terminal, backend::TestBackend, layout::Rect, style::Modifier};
use tempfile::TempDir;
use time::OffsetDateTime;
use tokio::sync::oneshot;

const PDF: &[u8] = include_bytes!("fixtures/physical-pages.pdf");
const TIMEOUT: Duration = Duration::from_secs(5);
const EXPANDED_TREE_AREA: Rect = Rect::new(0, 0, 120, 32);
const NOTEBOOK_PROJECT: &str = "Agent audit";

#[test]
fn saved_record_reopens_details_and_rejects_queue_addition() {
    use didakt::workspace::research::QueueCommand;

    let profile = Profile::new();
    let mut paper = profile.paper(1);
    paper.id = PaperId::Record {
        record_id: "W42".into(),
    };
    paper.pdf_url.clear();
    paper.summary = "An abstract without a download".into();

    let library = Library::new(profile.library_dir());
    library.ensure_saved(paper.clone()).unwrap();
    library.ensure_saved(paper.clone()).unwrap();
    let saved = library.load().unwrap();
    assert_eq!(saved.entries().len(), 1);
    assert_eq!(saved.entries()[0].paper.id, paper.id);

    let result = ResearchStore::new(profile.library_dir()).apply_queue(QueueCommand::Add {
        id: paper.id.clone(),
        queued_at: OffsetDateTime::UNIX_EPOCH,
        opened_at: None,
    });
    assert!(result.is_err());

    let mut workspace = profile.workspace();
    press(&mut workspace, KeyCode::Tab);
    wait_for_text(&mut workspace, "Cached reading paper");
    click_label(&mut workspace, "Cached reading paper");
    press(&mut workspace, KeyCode::Char('n'));
    type_text(&mut workspace, "Observation");
    press(&mut workspace, KeyCode::Esc);
    wait_for_text(&mut workspace, "Notes  1 word");

    press(&mut workspace, KeyCode::Enter);
    wait_for_text(&mut workspace, "No readable PDF");
    assert!(screen(&workspace).contains("An abstract without a download"));
    assert!(!workspace.pdf_graphics_pending());
}

#[test]
fn queue_shortcut_does_not_capture_text_in_chat_notes_or_notebook() {
    use didakt::workspace::research::QueueCommand;

    let profile = Profile::new();
    let project = profile.create_notebook_project();
    let paper = profile.paper(1);
    Library::new(profile.library_dir())
        .save(paper.clone(), ReadingPosition::default())
        .unwrap();
    ResearchStore::new(profile.library_dir())
        .apply_queue(QueueCommand::Add {
            id: paper.id.clone(),
            queued_at: OffsetDateTime::UNIX_EPOCH,
            opened_at: None,
        })
        .unwrap();

    let mut workspace = profile.workspace();
    open(&mut workspace, paper);
    wait_for(&mut workspace, |workspace| {
        screen_at(workspace, 160, 28).contains("o  Open queue")
    });
    press(&mut workspace, KeyCode::Tab);
    press(&mut workspace, KeyCode::Tab);
    type_text(&mut workspace, "look");
    assert!(screen(&workspace).contains("look"));

    toggle_notes(&mut workspace);
    type_text(&mut workspace, "notes");
    assert!(screen(&workspace).contains("notes"));
    assert!(screen_at(&workspace, 160, 28).contains("o  Open queue"));

    let mut notebook = profile.workspace();
    open_notebook(&mut notebook);
    wait_for(&mut notebook, |workspace| {
        screen(workspace).contains("Write first note")
    });
    press(&mut notebook, KeyCode::Char('e'));
    type_text(&mut notebook, "notebook");
    press(&mut notebook, KeyCode::Esc);
    wait_for(&mut notebook, |_| {
        fs::read_to_string(profile.notebook_path(project))
            .as_deref()
            .is_ok_and(|text| text == "notebook")
    });
}

#[test]
fn project_notebook_reopens_saved_markdown_and_keeps_paper_notes_separate() {
    let profile = Profile::new();
    let project = profile.create_notebook_project();
    let path = profile.notebook_path(project);
    fs::write(profile.notes_path(1), "# Paper-only notes\n").unwrap();
    let mut workspace = profile.workspace();
    open_notebook(&mut workspace);

    wait_for(&mut workspace, |workspace| {
        screen(workspace).contains("Write first note")
    });
    press(&mut workspace, KeyCode::Char('e'));
    assert!(workspace.handle_paste("# Comparison\n\nBoth papers used the same budget.".into()));
    press(&mut workspace, KeyCode::Esc);
    wait_for(&mut workspace, |_| path.exists());
    wait_for(&mut workspace, |workspace| {
        screen(workspace).contains("e  Edit")
    });

    let mut restarted = profile.workspace();
    open_notebook(&mut restarted);
    wait_for(&mut restarted, |workspace| {
        screen(workspace).contains("Both papers used the same budget.")
    });
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        "# Comparison\n\nBoth papers used the same budget."
    );
    assert_eq!(
        fs::read_to_string(profile.notes_path(1)).unwrap(),
        "# Paper-only notes\n"
    );
}

#[test]
fn paper_identity_keeps_project_removal_feedback_out_of_the_remaining_reader() {
    let profile = Profile::new();
    let library = Library::new(profile.library_dir());
    let first = profile.paper(1);
    let second = profile.paper(2);
    for paper in [&first, &second] {
        library
            .save(paper.clone(), ReadingPosition::default())
            .unwrap();
    }

    fs::write(profile.notes_path(1), "First edition notes").unwrap();
    fs::write(profile.notes_path(2), "Second edition notes").unwrap();

    let store = ResearchStore::new(profile.library_dir());
    let project = store
        .apply_project(ProjectCommand::Create {
            name: NOTEBOOK_PROJECT.into(),
            papers: vec![first.id.clone(), second.id.clone()],
        })
        .unwrap()
        .id;

    let mut workspace = profile.workspace();
    open_notebook(&mut workspace);
    wait_for_text(&mut workspace, "Write first note");
    press(&mut workspace, KeyCode::Esc);
    wait_for_text(&mut workspace, "x  Remove");

    press(&mut workspace, KeyCode::End);
    press(&mut workspace, KeyCode::Char('x'));
    wait_for_text(&mut workspace, "Remove from project?");
    press(&mut workspace, KeyCode::Right);
    press(&mut workspace, KeyCode::Enter);
    wait_for_text(&mut workspace, "Removed from Agent audit");

    let projects = store.load_projects().unwrap();
    assert_eq!(
        projects.get(project).unwrap().papers(),
        std::slice::from_ref(&first.id)
    );

    open_notebook(&mut workspace);
    wait_for_text(&mut workspace, "Write first note");
    press(&mut workspace, KeyCode::Char('p'));
    wait_for_text(&mut workspace, "First edition notes");
    press(&mut workspace, KeyCode::Char('p'));
    wait_for_document(&mut workspace, &first.id);
    prefix(&mut workspace, 'p');

    for (width, height, title_row) in [(141, 35, 3), (58, 18, 2)] {
        let reader = screen_at(&workspace, width, height);

        // The text fallback for the bookmark can wrap the title onto a second line.
        let mut header = reader.lines().skip(title_row);
        let title = header.next().unwrap();
        let continuation = header.next().unwrap();
        let wrapped = title.contains("Cached reading") && continuation.contains("paper");
        assert!(title.contains(&first.title) || wrapped, "{reader}");

        assert_eq!(workspace.active_document().unwrap().0.id, first.id);
        assert!(!reader.contains("Removed from"), "{reader}");
    }
}

#[test]
fn project_notebooks_share_one_paper_note_without_sharing_synthesis() {
    let profile = Profile::new();
    let paper = profile.paper(1);
    Library::new(profile.library_dir())
        .save(paper.clone(), ReadingPosition::default())
        .unwrap();
    fs::write(profile.notes_path(1), "Original observation").unwrap();
    fs::write(profile.notes_path(2), "Other edition").unwrap();

    let store = ResearchStore::new(profile.library_dir());
    let create_project = |name: &str| {
        store
            .apply_project(ProjectCommand::Create {
                name: name.into(),
                papers: vec![paper.id.clone()],
            })
            .unwrap()
            .id
    };
    let audit = create_project(NOTEBOOK_PROJECT);
    let replication = create_project("Replication");

    let synthesis = "Audit only. [Evidence](didakt://arxiv/astro-ph%2F0601001/v1?p=2)";
    let notebook = profile.notebook_path(audit);
    fs::create_dir_all(notebook.parent().unwrap()).unwrap();
    fs::write(&notebook, synthesis).unwrap();

    let mut workspace = profile.workspace();
    open_notebook(&mut workspace);
    wait_for_text(&mut workspace, "Audit only");

    let short = screen_at(&workspace, 36, 7);
    assert!(short.contains("Audit only"), "{short}");

    let compact = screen_at(&workspace, 36, 10);
    for action in ["Edit", "Paper notes", "Sources", "Export", "Back"] {
        assert!(compact.contains(action), "{compact}");
    }

    press(&mut workspace, KeyCode::Char('p'));
    wait_for_text(&mut workspace, "Original observation");

    let results = screen(&workspace);
    assert!(!results.contains("Other edition"), "{results}");
    assert!(!results.contains("Audit only"), "{results}");

    press(&mut workspace, KeyCode::Char('e'));
    type_text(&mut workspace, "Shared ");
    press(&mut workspace, KeyCode::Esc);
    wait_for_text(&mut workspace, "Shared Original observation");

    press(&mut workspace, KeyCode::Esc);
    wait_for_text(&mut workspace, "Audit only");

    press(&mut workspace, KeyCode::Esc);
    wait_for_text(&mut workspace, "x  Remove");
    press(&mut workspace, KeyCode::Char('x'));
    assert!(screen(&workspace).contains("Remove from project?"));
    press(&mut workspace, KeyCode::Tab);
    press(&mut workspace, KeyCode::Enter);
    wait_for_text(&mut workspace, "No papers in this project");

    open_notebook(&mut workspace);
    wait_for_text(&mut workspace, "Audit only");

    press(&mut workspace, KeyCode::Char('p'));
    wait_for_text(&mut workspace, "No matching notes");
    press(&mut workspace, KeyCode::Esc);
    wait_for_text(&mut workspace, "Audit only");

    press(&mut workspace, KeyCode::Char('g'));
    assert!(screen(&workspace).contains("p. 2  Cached reading"));
    press(&mut workspace, KeyCode::Enter);
    wait_for_document(&mut workspace, &paper.id);
    assert_eq!(workspace.active_document().unwrap().2.page, 2);

    assert_eq!(fs::read_to_string(notebook).unwrap(), synthesis);
    drop(workspace);

    let mut workspace = profile.workspace();
    wait_for_text(&mut workspace, "Replication");

    // Replication is the last project before Activity and its notebook is the last child.
    press(&mut workspace, KeyCode::End);
    press(&mut workspace, KeyCode::Up);
    press(&mut workspace, KeyCode::Right);
    press(&mut workspace, KeyCode::End);
    press(&mut workspace, KeyCode::Up);
    press(&mut workspace, KeyCode::Enter);
    wait_for_text(&mut workspace, "Write first note");

    click_label(&mut workspace, "Paper notes");
    wait_for_text(&mut workspace, "Shared Original observation");

    press(&mut workspace, KeyCode::Char('e'));
    type_text(&mut workspace, "Updated ");
    press(&mut workspace, KeyCode::Esc);

    assert_eq!(
        fs::read_to_string(profile.notes_path(1)).unwrap(),
        "Updated Shared Original observation"
    );
    assert_eq!(
        fs::read_to_string(profile.notes_path(2)).unwrap(),
        "Other edition"
    );
    assert!(!profile.notebook_path(replication).exists());
}

#[test]
fn notebook_conflict_keeps_recovery_available_without_leaving_the_editor() {
    let profile = Profile::new();
    let project = profile.create_notebook_project();
    let path = profile.notebook_path(project);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, "Original").unwrap();

    let mut workspace = profile.workspace();
    open_notebook(&mut workspace);
    wait_for(&mut workspace, |workspace| {
        screen(workspace).contains("Original")
    });

    press(&mut workspace, KeyCode::Char('e'));
    let long_draft = format!("First paragraph\n\n{}", "More text\n\n".repeat(40));
    assert!(workspace.handle_paste(long_draft));
    fs::write(&path, "External result").unwrap();
    wait_for(&mut workspace, |workspace| {
        screen(workspace).contains("notebook changed on disk")
    });

    let editor = screen(&workspace);
    assert!(editor.contains("Ctrl+x y  Keep recovery copy"), "{editor}");
    assert!(!editor.contains("Preview"), "{editor}");

    prefix(&mut workspace, 'a');
    assert!(screen(&workspace).contains("k  Keep recovery copy"));
    press(&mut workspace, KeyCode::Char('k'));
    wait_for(&mut workspace, |workspace| {
        screen(workspace).contains("Draft kept")
    });
    assert_eq!(fs::read_to_string(path).unwrap(), "External result");
}

#[test]
fn notebook_conflict_keeps_editor_focus_and_recovers_local_bytes() {
    let profile = Profile::new();
    let (mut workspace, path) = edit_original_notebook(&profile);

    assert!(workspace.handle_paste("Local dr".into()));
    press(&mut workspace, KeyCode::Char('a'));
    assert!(workspace.handle_paste("ft ".into()));
    assert!(screen(&workspace).contains("Local draft"));

    let lock = fs::File::create(path.with_file_name(".notebook.lock")).unwrap();
    lock.try_lock().unwrap();
    prefix(&mut workspace, 'r');
    click_label_at(&mut workspace, "Saved papers", EXPANDED_TREE_AREA);
    wait_for(&mut workspace, |workspace| {
        screen(workspace).contains("notebook is locked by another process")
    });

    fs::write(&path, "External result").unwrap();
    lock.unlock().unwrap();
    prefix(&mut workspace, 'a');
    press(&mut workspace, KeyCode::Char('r'));
    wait_for(&mut workspace, |workspace| {
        screen(workspace).contains("notebook changed on disk")
    });

    let tiny = screen_at(&workspace, 36, 7);
    assert!(tiny.contains("Keep recovery copy"), "{tiny}");
    assert!(tiny.contains("Local draft"), "{tiny}");

    prefix(&mut workspace, 'a');
    for (width, height) in [(36, 7), (34, 12)] {
        let focused = screen_at(&workspace, width, height);
        assert!(focused.contains("r  Retry"), "{focused}");
        assert!(focused.contains("k  Keep recovery copy"), "{focused}");
    }

    press(&mut workspace, KeyCode::Right);
    let recovery = screen_at(&workspace, 36, 7);
    assert!(recovery.contains("k  Keep recovery copy"), "{recovery}");
    prefix(&mut workspace, 'a');

    assert!(workspace.handle_paste("continued ".into()));
    assert_eq!(fs::read_to_string(&path).unwrap(), "External result");

    prefix(&mut workspace, 'y');
    wait_for(&mut workspace, |workspace| {
        screen(workspace).contains("Draft kept")
    });

    let copy = notebook_recovery_copy(&path);
    assert_eq!(
        fs::read_to_string(&copy).unwrap(),
        "Local draft continued Original"
    );

    let compact = screen_at(&workspace, 55, 13);
    let copy_name = copy.file_name().unwrap().to_str().unwrap();
    assert!(compact.contains(copy_name), "{compact}");
    assert!(compact.contains("Beside notebook.md"), "{compact}");

    press(&mut workspace, KeyCode::Esc);
    wait_for(&mut workspace, |workspace| {
        screen(workspace).contains("External result")
    });
    assert_eq!(fs::read_to_string(path).unwrap(), "External result");
}

#[test]
fn notebook_autosaves_the_latest_keyboard_and_paste_edits_without_leaving_the_editor() {
    let profile = Profile::new();
    let project = profile.create_notebook_project();
    let path = profile.notebook_path(project);
    let mut workspace = profile.workspace();
    open_notebook(&mut workspace);
    wait_for(&mut workspace, |workspace| {
        screen(workspace).contains("Write first note")
    });
    press(&mut workspace, KeyCode::Char('e'));

    assert!(workspace.handle_paste("A finding".into()));
    press(&mut workspace, KeyCode::Char('!'));
    wait_for(&mut workspace, |_| {
        fs::read_to_string(&path)
            .as_deref()
            .is_ok_and(|text| text == "A finding!")
    });
    wait_for(&mut workspace, |workspace| {
        screen(workspace).contains("Ctrl+x g")
    });
    assert!(workspace.handle_paste(" More detail.".into()));
    wait_for(&mut workspace, |_| {
        fs::read_to_string(&path)
            .as_deref()
            .is_ok_and(|text| text == "A finding! More detail.")
    });
}

#[test]
fn a_held_notebook_autosave_can_be_retried_without_overwriting_an_external_edit() {
    let profile = Profile::new();
    let project = profile.create_notebook_project();
    let path = profile.notebook_path(project);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, "Original").unwrap();
    let lock = fs::File::create(path.with_file_name(".notebook.lock")).unwrap();
    lock.try_lock().unwrap();
    let mut workspace = profile.workspace();
    open_notebook(&mut workspace);
    wait_for(&mut workspace, |workspace| {
        screen(workspace).contains("Original")
    });
    press(&mut workspace, KeyCode::Char('e'));
    assert!(workspace.handle_paste("Local draft ".into()));

    wait_for(&mut workspace, |workspace| {
        screen(workspace).contains("notebook is locked by another process")
    });
    assert_eq!(fs::read_to_string(&path).unwrap(), "Original");
    fs::write(&path, "External").unwrap();
    lock.unlock().unwrap();
    click_label(&mut workspace, "Retry");
    wait_for(&mut workspace, |workspace| {
        screen(workspace).contains("notebook changed on disk")
    });
    assert!(screen(&workspace).contains("Local draft Original"));
    assert_eq!(fs::read_to_string(path).unwrap(), "External");
}

#[cfg(unix)]
#[test]
fn delayed_notebook_recovery_never_reopens_the_editor_against_old_bytes() {
    use std::io::Write;
    use std::process::Command;

    let (_profile, mut workspace, path, copy) = recovered_notebook();
    let external = "A newer version from the other session.";
    fs::remove_file(&path).unwrap();
    assert!(
        Command::new("mkfifo")
            .arg(&path)
            .status()
            .unwrap()
            .success()
    );

    let (opened, reader) = mpsc::channel();
    let fifo = path.clone();
    let writer = thread::spawn(move || {
        opened
            .send(fs::OpenOptions::new().write(true).open(fifo))
            .unwrap();
    });
    press(&mut workspace, KeyCode::Esc);
    let mut fifo = reader.recv_timeout(TIMEOUT).unwrap().unwrap();

    for _ in 0..3 {
        press(&mut workspace, KeyCode::Char('e'));
        prefix(&mut workspace, 'b');
    }
    let during_reload = screen(&workspace);
    let replacement = path.with_extension("external");
    fs::write(&replacement, external).unwrap();
    fs::rename(replacement, &path).unwrap();
    fifo.write_all(external.as_bytes()).unwrap();
    drop(fifo);
    writer.join().unwrap();

    assert!(
        during_reload.contains("Loading notebook"),
        "{during_reload}"
    );
    wait_for(&mut workspace, |workspace| {
        screen(workspace).contains(external)
    });
    press(&mut workspace, KeyCode::Char('e'));
    assert!(workspace.handle_paste("Reviewed ".into()));
    wait_for(&mut workspace, |_| {
        fs::read_to_string(&path).unwrap() == format!("Reviewed {external}")
    });
    assert_eq!(fs::read_to_string(copy).unwrap(), "Local draft Original");
}

#[test]
fn failed_notebook_recovery_reload_offers_retry_and_keeps_the_copy() {
    let (_profile, mut workspace, path, copy) = recovered_notebook();
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    press(&mut workspace, KeyCode::Esc);
    wait_for(&mut workspace, |workspace| {
        screen(workspace).contains("Could not load notebook")
    });
    press(&mut workspace, KeyCode::Char('e'));
    assert!(!workspace.handle_paste("Do not use the stale editor ".into()));

    fs::remove_dir(&path).unwrap();
    fs::write(&path, "External after Retry").unwrap();
    press(&mut workspace, KeyCode::Char('r'));
    wait_for(&mut workspace, |workspace| {
        screen(workspace).contains("External after Retry")
    });
    assert_eq!(fs::read_to_string(copy).unwrap(), "Local draft Original");
}

fn edit_original_notebook(profile: &Profile) -> (Workspace, PathBuf) {
    let project = profile.create_notebook_project();
    let path = profile.notebook_path(project);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, "Original").unwrap();

    let mut workspace = profile.workspace();
    open_notebook(&mut workspace);
    wait_for(&mut workspace, |workspace| {
        screen(workspace).contains("Original")
    });
    press(&mut workspace, KeyCode::Char('e'));

    (workspace, path)
}

fn notebook_recovery_copy(notebook: &Path) -> PathBuf {
    fs::read_dir(notebook.parent().unwrap())
        .unwrap()
        .map(Result::unwrap)
        .find(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with(".didakt-notebook-")
        })
        .expect("notebook recovery copy")
        .path()
}

fn recovered_notebook() -> (Profile, Workspace, PathBuf, PathBuf) {
    let profile = Profile::new();
    let (mut workspace, path) = edit_original_notebook(&profile);

    assert!(workspace.handle_paste("Local draft ".into()));
    fs::write(&path, "External").unwrap();

    wait_for(&mut workspace, |workspace| {
        screen(workspace).contains("notebook changed on disk")
    });

    prefix(&mut workspace, 'y');
    wait_for(&mut workspace, |workspace| {
        screen(workspace).contains("Draft kept")
    });

    let copy = notebook_recovery_copy(&path);

    (profile, workspace, path, copy)
}

#[test]
fn reopening_a_notebook_never_edits_an_old_snapshot_during_reload() {
    let profile = Profile::new();
    let (mut workspace, path) = edit_original_notebook(&profile);

    prefix(&mut workspace, 'r');
    click_label_at(&mut workspace, "Saved papers", EXPANDED_TREE_AREA);

    fs::write(&path, "External result").unwrap();
    open_notebook(&mut workspace);
    press(&mut workspace, KeyCode::Char('e'));
    assert!(!workspace.handle_paste("Should wait for reload ".into()));
    wait_for(&mut workspace, |workspace| {
        screen(workspace).contains("External result")
    });

    press(&mut workspace, KeyCode::Char('e'));
    assert!(workspace.handle_paste("Reviewed ".into()));
    press(&mut workspace, KeyCode::Esc);
    wait_for(&mut workspace, |_| {
        fs::read_to_string(&path).unwrap() == "Reviewed External result"
    });
}

#[test]
fn held_notebook_lock_retries_a_paper_note_capture_without_rewriting_the_note() {
    let profile = Profile::new();
    let project = profile.create_notebook_project();
    let path = profile.notebook_path(project);
    let directory = path.parent().unwrap();
    fs::create_dir_all(directory).unwrap();
    let lock = fs::File::create(directory.join(".notebook.lock")).unwrap();
    lock.try_lock().unwrap();

    let original = "# Methods\n\nOur note referenced [p. 2].\n";
    fs::write(profile.notes_path(1), original).unwrap();
    let mut workspace = profile.workspace();
    open(&mut workspace, profile.paper(1));
    toggle_notes(&mut workspace);
    prefix(&mut workspace, 'a');
    click_label(&mut workspace, "Send note excerpt to notebook");

    assert!(workspace.handle_paste("A focused excerpt [p. 2].".into()));
    press(&mut workspace, KeyCode::Tab);
    press(&mut workspace, KeyCode::Enter);
    press(&mut workspace, KeyCode::Down);
    press(&mut workspace, KeyCode::Enter);
    press(&mut workspace, KeyCode::Enter);
    press(&mut workspace, KeyCode::Tab);
    press(&mut workspace, KeyCode::Enter);
    wait_for(&mut workspace, |workspace| {
        screen(workspace).contains("Retry append")
    });
    assert!(!path.exists());

    lock.unlock().unwrap();
    press(&mut workspace, KeyCode::Enter);
    wait_for(&mut workspace, |workspace| {
        screen(workspace).contains("Open notebook")
    });
    let markdown = fs::read_to_string(path).unwrap();
    assert_eq!(markdown.matches("A focused excerpt").count(), 1);
    assert!(markdown.contains("didakt://arxiv/astro-ph%2F0601001/v1)"));
    assert!(!markdown.contains("?p="));
    assert_eq!(fs::read_to_string(profile.notes_path(1)).unwrap(), original);
    assert!(screen(&workspace).contains("Our note referenced"));
}

#[test]
fn notebook_vim_returns_to_insert_after_footer_sources_and_cited_page() {
    let profile = Profile::new();
    let project = profile.create_notebook_project();
    let paper = profile.paper(1);
    let path = profile.notebook_path(project);
    let markdown = "Draft\n\n[Source](didakt://arxiv/astro-ph%2F0601001/v1?p=2)";
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, markdown).unwrap();

    let mut workspace = profile.workspace();
    open_notebook(&mut workspace);
    wait_for_text(&mut workspace, "Draft");
    press(&mut workspace, KeyCode::Char('e'));
    change_notes_mode(&mut workspace, KeyCode::Right);
    assert!(screen(&workspace).contains("VIM NORMAL"));

    press(&mut workspace, KeyCode::Tab);
    let controls = screen(&workspace);
    assert!(!controls.contains("p  Preview"), "{controls}");
    assert!(!controls.contains("s  Save"), "{controls}");
    assert!(controls.contains("g  Sources"), "{controls}");

    type_text(&mut workspace, "ps");
    press(&mut workspace, KeyCode::Tab);
    assert!(screen(&workspace).contains("VIM NORMAL"));

    type_text(&mut workspace, "vl");
    assert!(screen(&workspace).contains("VIM VISUAL"));
    press(&mut workspace, KeyCode::Esc);
    type_text(&mut workspace, "0i");
    assert!(workspace.vim_insert_cursor());
    type_text(&mut workspace, "q?opg ");
    prefix(&mut workspace, 'b');
    type_text(&mut workspace, "more ");

    prefix(&mut workspace, 'a');
    assert!(!workspace.vim_insert_cursor());
    press(&mut workspace, KeyCode::Right);
    press(&mut workspace, KeyCode::Enter);
    assert!(!workspace.vim_insert_cursor());
    assert!(screen(&workspace).contains("❯ p. 2  Untitled paper"));
    press(&mut workspace, KeyCode::Esc);
    assert!(workspace.vim_insert_cursor());

    prefix(&mut workspace, 'g');
    assert!(!workspace.vim_insert_cursor());
    press(&mut workspace, KeyCode::Enter);
    wait_for_document(&mut workspace, &paper.id);
    assert_eq!(workspace.active_document().unwrap().2.page, 2);

    press(&mut workspace, KeyCode::Esc);
    wait_for_text(&mut workspace, "q?opg more Draft");
    press(&mut workspace, KeyCode::Esc);
    assert!(workspace.vim_insert_cursor());
    type_text(&mut workspace, "text ");
    press(&mut workspace, KeyCode::Esc);
    assert!(screen(&workspace).contains("VIM NORMAL"));
    press(&mut workspace, KeyCode::Esc);
    wait_for_text(&mut workspace, "e  Edit");
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        format!("q?opg more text {markdown}")
    );
}

fn save_citation_paper(profile: &Profile, version: u32) -> Paper {
    let mut paper = profile.paper(version);
    paper.title = format!("Study edition {version}");
    paper.authors = vec!["Olivia Chen".into(), "Aditi Rao".into()];
    Library::new(profile.library_dir())
        .save(paper.clone(), ReadingPosition::default())
        .unwrap();
    paper
}

fn select_citation_paper(workspace: &mut Workspace, paper: &Paper) {
    prefix(workspace, 'i');
    let compact = Rect::new(0, 0, 58, 18);
    click_label_at(workspace, &paper.title, compact);
    press(workspace, KeyCode::Enter);
    let location = screen_at(workspace, compact.width, compact.height);
    assert!(location.contains("Whole paper"), "{location}");
}

fn choose_page(workspace: &mut Workspace, digit: char) {
    press(workspace, KeyCode::Char(digit));
    press(workspace, KeyCode::Enter);
}

#[test]
fn notebook_picker_skips_metadata_records_and_keeps_readable_editions() {
    let profile = Profile::new();
    profile.create_notebook_project();
    let mut record = profile.paper(2);
    record.id = PaperId::Record {
        record_id: "W42".into(),
    };
    record.title = "Abstract only".into();
    record.pdf_url.clear();
    Library::new(profile.library_dir())
        .ensure_saved(record)
        .unwrap();

    let mut workspace = profile.workspace();
    open_notebook(&mut workspace);
    wait_for_text(&mut workspace, "Write first note");
    press(&mut workspace, KeyCode::Enter);
    prefix(&mut workspace, 'i');
    assert!(screen(&workspace).contains("No readable PDFs"));
    press(&mut workspace, KeyCode::Enter);
    assert!(!workspace.pdf_graphics_pending());
    press(&mut workspace, KeyCode::Esc);
    assert!(workspace.handle_paste("Draft".into()));
    workspace.finish_notes().unwrap();
    drop(workspace);

    let readable = save_citation_paper(&profile, 1);
    let mut workspace = profile.workspace();
    open_notebook(&mut workspace);
    wait_for_text(&mut workspace, "Draft");
    press(&mut workspace, KeyCode::Char('e'));
    prefix(&mut workspace, 'i');
    let picker = screen(&workspace);
    assert!(picker.contains(&readable.title), "{picker}");
    assert!(!picker.contains("Abstract only"), "{picker}");

    press(&mut workspace, KeyCode::Enter);
    let location = screen(&workspace);
    assert!(location.contains(&readable.title), "{location}");
    assert!(location.contains("Whole paper"), "{location}");
}

#[test]
fn notebook_opens_the_exact_edition_from_a_bracketed_citation() {
    let profile = Profile::new();
    let project = profile.create_notebook_project();
    let path = profile.notebook_path(project);
    save_citation_paper(&profile, 2);

    let mut paper = profile.paper(1);
    paper.title = "Atlas [x]".into();
    Library::new(profile.library_dir())
        .save(paper.clone(), ReadingPosition::default())
        .unwrap();

    let mut workspace = profile.workspace();
    open_notebook(&mut workspace);
    wait_for_text(&mut workspace, "Write first note");
    press(&mut workspace, KeyCode::Enter);
    select_citation_paper(&mut workspace, &paper);
    press(&mut workspace, KeyCode::Enter);
    wait_for(&mut workspace, |app| !screen(app).contains("Whole paper"));
    workspace.finish_notes().unwrap();

    let markdown = r"[Atlas \[x\], 1970](didakt://arxiv/astro-ph%2F0601001/v1)";
    assert_eq!(fs::read_to_string(&path).unwrap(), markdown);

    let mut reopened = profile.workspace();
    open_notebook(&mut reopened);
    wait_for_text(&mut reopened, "Atlas [x], 1970");
    click_label_at(&mut reopened, "[x]", Rect::new(0, 0, 58, 18));
    wait_for_document(&mut reopened, &paper.id);
    assert_eq!(fs::read_to_string(path).unwrap(), markdown);

    let mut export = profile.workspace();
    open_notebook(&mut export);
    wait_for_text(&mut export, "Atlas [x], 1970");
    press(&mut export, KeyCode::Char('g'));
    assert!(screen(&export).contains("Atlas [x]"));
    press(&mut export, KeyCode::Char('e'));
    assert!(screen(&export).contains("Bibliography format"));
    press(&mut export, KeyCode::Enter);
    assert!(screen(&export).contains("Save bibliography as"));

    let file = profile.0.path().join("atlas.bib");
    assert!(export.handle_paste(file.display().to_string()));
    press(&mut export, KeyCode::Enter);
    let expected = didakt::citation::format_set(&[&paper], didakt::citation::CitationStyle::Bibtex);
    assert_eq!(fs::read_to_string(file).unwrap(), format!("{expected}\n"));
}

#[test]
fn notebook_citations_validate_pages_and_export_only_live_editions_after_restart() {
    let profile = Profile::new();
    let first = save_citation_paper(&profile, 2);
    let second = save_citation_paper(&profile, 1);
    let uncited = save_citation_paper(&profile, 3);
    let project = ResearchStore::new(profile.library_dir())
        .apply_project(ProjectCommand::Create {
            name: NOTEBOOK_PROJECT.into(),
            papers: vec![uncited.id, first.id.clone()],
        })
        .unwrap()
        .id;
    let path = profile.notebook_path(project);
    let mut workspace = profile.workspace();
    open_notebook(&mut workspace);
    wait_for_text(&mut workspace, "Write first note");
    press(&mut workspace, KeyCode::Enter);
    assert!(workspace.handle_paste("See  draft".into()));
    press(&mut workspace, KeyCode::Home);
    for _ in 0..4 {
        press(&mut workspace, KeyCode::Right);
    }

    select_citation_paper(&mut workspace, &first);
    choose_page(&mut workspace, '0');
    assert!(screen(&workspace).contains("starting at 1"));
    press(&mut workspace, KeyCode::Backspace);
    choose_page(&mut workspace, '4');
    wait_for_text(&mut workspace, "Page 4 unavailable");
    press(&mut workspace, KeyCode::Backspace);
    choose_page(&mut workspace, '2');
    wait_for(&mut workspace, |app| !screen(app).contains("Whole paper"));
    assert!(workspace.handle_paste(" and ".into()));

    select_citation_paper(&mut workspace, &second);
    press(&mut workspace, KeyCode::Enter);
    assert!(workspace.handle_paste(" then ".into()));
    select_citation_paper(&mut workspace, &first);
    choose_page(&mut workspace, '1');
    wait_for(&mut workspace, |app| !screen(app).contains("Whole paper"));
    press(&mut workspace, KeyCode::End);
    let ignored = concat!(
        "\n\n[Broken](didakt://arxiv/bad/v0)\n\n",
        "~~[Deleted](didakt://arxiv/astro-ph%2F0601001/v3)~~\n\n",
        "`[Code](didakt://arxiv/astro-ph%2F0601001/v3)`\n",
        "didakt://arxiv/astro-ph%2F0601001/v3",
    );
    assert!(workspace.handle_paste(ignored.into()));
    workspace.finish_notes().unwrap();
    let expected = concat!(
        "See [Chen & Rao, 1970, p. 2](didakt://arxiv/astro-ph%2F0601001/v2?p=2)",
        " and [Chen & Rao, 1970](didakt://arxiv/astro-ph%2F0601001/v1)",
        " then [Chen & Rao, 1970, p. 1](didakt://arxiv/astro-ph%2F0601001/v2?p=1) draft",
    );
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        format!("{expected}{ignored}")
    );

    let mut reopened = profile.workspace();
    open_notebook(&mut reopened);
    wait_for_text(&mut reopened, "Edit");
    press(&mut reopened, KeyCode::Char('g'));
    let sources = screen_at(&reopened, 164, 32);
    assert!(sources.contains("1 broken"), "{sources}");
    assert!(sources.contains("3 links / 2 papers"), "{sources}");
    let locations = [
        "p. 2  Study edition 2",
        "p. 1  Study edition 2",
        "Study edition 1",
    ];
    let offsets = locations.map(|text| sources.find(text).unwrap());
    assert!(offsets.is_sorted(), "{sources}");
    press(&mut reopened, KeyCode::Char('e'));
    let export = screen(&reopened);
    assert!(export.contains("2 papers   1 unresolved"), "{export}");
    press(&mut reopened, KeyCode::Esc);
    assert!(screen(&reopened).contains("1 broken"));

    press(&mut reopened, KeyCode::Char('e'));
    press(&mut reopened, KeyCode::Enter);
    assert!(screen(&reopened).contains("Save bibliography as"));
    let file = profile.0.path().join("references.bib");
    assert!(reopened.handle_paste(file.display().to_string()));
    press(&mut reopened, KeyCode::Enter);
    let bibliography = fs::read_to_string(file).unwrap();
    assert_eq!(
        bibliography,
        format!(
            "{}\n",
            didakt::citation::format_set(
                &[&first, &second],
                didakt::citation::CitationStyle::Bibtex
            )
        )
    );
    press(&mut reopened, KeyCode::Enter);
    assert!(screen(&reopened).contains("1 broken"));
}

#[test]
fn repository_notebook_page_and_notes_keep_the_original_copy_after_replacement() {
    let profile = Profile::new();
    let project = profile.create_notebook_project();
    let library = Library::new(profile.library_dir());
    let notes = PaperNotes::with_profile(&profile.library_dir(), &profile.cache_dir());

    let save_copy = |bytes: &[u8]| {
        let digest = blake3::hash(bytes).to_string();
        let paper = Paper {
            id: PaperId::Repository {
                repository_id: "PSY-4gtzd".into(),
                version: std::num::NonZeroU32::new(1),
                pdf_digest: digest.clone(),
            },
            categories: vec!["psyarxiv:education".into()],
            title: "Reading practice".into(),
            pdf_url: "offline".into(),
            ..profile.paper(1)
        };
        let file = format!("repository-PSY-4gtzd.1-{digest}.pdf");
        fs::write(profile.cache_dir().join(file), bytes).unwrap();
        library.ensure_saved(paper.clone()).unwrap();
        paper
    };

    let original = save_copy(PDF);
    fs::write(notes.path(&original.id).unwrap(), "Page reference").unwrap();
    let mut workspace = profile.workspace();
    open_notebook(&mut workspace);
    wait_for_text(&mut workspace, "Write first note");
    press(&mut workspace, KeyCode::Enter);
    select_citation_paper(&mut workspace, &original);
    choose_page(&mut workspace, '2');
    wait_for_text(&mut workspace, "p. 2");
    workspace.finish_notes().unwrap();
    drop(workspace);

    let digest = blake3::hash(PDF);
    let link = fs::read_to_string(profile.notebook_path(project)).unwrap();
    assert!(
        link.contains(&format!("didakt://repository/PSY-4gtzd.1/{digest}?p=2")),
        "{link}"
    );

    let replacement = save_copy(&[PDF, b"\n"].concat());
    assert_eq!(notes.read(&replacement.id).unwrap(), None);
    let listed = notes.list().unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].paper.id, original.id);

    let mut restarted = profile.workspace();
    open_notebook(&mut restarted);
    wait_for_text(&mut restarted, "p. 2");
    click_label_at(&mut restarted, "p. 2", Rect::new(0, 0, 58, 18));
    wait_for_document(&mut restarted, &original.id);
    assert_eq!(restarted.active_document().unwrap().2.page, 2);
}

#[test]
fn notebook_sources_keep_identically_titled_editions_separate_at_both_widths() {
    let profile = Profile::new();
    let project = profile.create_notebook_project();
    let library = Library::new(profile.library_dir());
    let first = profile.paper(1);
    let second = profile.paper(2);
    for paper in [&first, &second] {
        library
            .save(paper.clone(), ReadingPosition::default())
            .unwrap();
    }

    let path = profile.notebook_path(project);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let links = concat!(
        "[Page](didakt://arxiv/astro-ph%2F0601001/v1?p=2) ",
        "[Whole](didakt://arxiv/astro-ph%2F0601001/v2)",
    );
    fs::write(&path, links).unwrap();

    let mut workspace = profile.workspace();
    open_notebook(&mut workspace);
    wait_for_text(&mut workspace, "Page Whole");
    press(&mut workspace, KeyCode::Char('g'));

    for (width, height) in [(164, 32), (58, 12)] {
        let sources = screen_at(&workspace, width, height);
        assert!(
            sources.contains("❯ p. 2  Cached reading paper"),
            "{sources}"
        );
        assert!(!sources.contains("0601001"), "{sources}");
        assert!(!sources.contains("Paper only"), "{sources}");
    }

    press(&mut workspace, KeyCode::Enter);
    wait_for_document(&mut workspace, &first.id);
    assert_eq!(workspace.active_document().unwrap().2.page, 2);
    press(&mut workspace, KeyCode::Esc);
    wait_for_text(&mut workspace, "2 links / 2 papers");
    press(&mut workspace, KeyCode::Down);

    for (width, height) in [(164, 32), (58, 12)] {
        let sources = screen_at(&workspace, width, height);
        assert!(sources.contains("❯ Cached reading paper"), "{sources}");
    }

    click_label_at(&mut workspace, "p. 2  Cached", Rect::new(0, 0, 58, 12));
    assert!(screen_at(&workspace, 58, 12).contains("❯ p. 2  Cached"));
    press(&mut workspace, KeyCode::Down);
    press(&mut workspace, KeyCode::Enter);
    wait_for_document(&mut workspace, &second.id);
    assert_eq!(fs::read_to_string(path).unwrap(), links);
}

#[test]
fn paper_note_sources_distinguish_unsaved_cached_and_missing_editions() {
    let profile = Profile::new();
    let paper = profile.paper(1);
    let cached = profile.paper(2);
    let mut workspace = profile.workspace();
    open(&mut workspace, paper.clone());
    toggle_notes(&mut workspace);

    let links = concat!(
        "[Cached](didakt://arxiv/astro-ph%2F0601001/v2?p=3) ",
        "[Missing](didakt://arxiv/astro-ph%2F0601001/v3?p=3)",
    );
    assert!(workspace.handle_paste(links.into()));
    prefix(&mut workspace, 'g');
    wait_for_text(&mut workspace, "1 broken");

    let wide = screen_at(&workspace, 164, 32);
    let compact = screen_at(&workspace, 58, 18);
    let cached_row = wide.find("❯ p. 3  Untitled paper").unwrap();
    let missing_row = wide.find("p. 3  Missing paper").unwrap();
    assert!(cached_row < missing_row, "{wide}");
    assert!(wide.contains("1 broken"), "{wide}");
    assert!(compact.contains("1 broken"), "{compact}");
    assert_eq!(wide.matches("Missing paper").count(), 1);

    press(&mut workspace, KeyCode::Enter);
    wait_for_document(&mut workspace, &cached.id);
    assert_eq!(workspace.active_document().unwrap().2.page, 3);
    press(&mut workspace, KeyCode::Esc);
    wait_for_document(&mut workspace, &paper.id);

    fs::remove_file(profile.pdf_path(2)).unwrap();
    prefix(&mut workspace, 'g');
    wait_for_text(&mut workspace, "2 broken");
}

#[test]
fn paper_note_citations_visit_another_edition_and_resume_the_same_caret() {
    let profile = Profile::new();
    let other = save_citation_paper(&profile, 2);
    let paper = profile.paper(1);
    let mut workspace = profile.workspace();
    open(&mut workspace, paper.clone());
    toggle_notes(&mut workspace);
    assert!(workspace.handle_paste("A suffix".into()));
    press(&mut workspace, KeyCode::Home);
    press(&mut workspace, KeyCode::Right);
    select_citation_paper(&mut workspace, &other);
    press(&mut workspace, KeyCode::Down);
    assert!(workspace.handle_paste("3".into()));
    press(&mut workspace, KeyCode::Enter);
    wait_for(&mut workspace, |app| !screen(app).contains("Whole paper"));
    prefix(&mut workspace, 'g');
    assert!(screen(&workspace).contains("p. 3  Study edition 2"));
    press(&mut workspace, KeyCode::Char('e'));
    assert!(screen(&workspace).contains("Bibliography format"));
    press(&mut workspace, KeyCode::Esc);
    press(&mut workspace, KeyCode::Enter);
    wait_for_document(&mut workspace, &other.id);
    assert_eq!(workspace.active_document().unwrap().2.page, 3);
    press(&mut workspace, KeyCode::Esc);
    wait_for_document(&mut workspace, &paper.id);
    assert!(workspace.handle_paste("!".into()));
    workspace.finish_notes().unwrap();
    assert_eq!(
        fs::read_to_string(profile.notes_path(1)).unwrap(),
        "A[Chen & Rao, 1970, p. 3](didakt://arxiv/astro-ph%2F0601001/v2?p=3)! suffix"
    );
}

#[test]
fn keyboard_citation_can_be_followed_from_the_active_line_and_undone() {
    let profile = Profile::new();
    let other = save_citation_paper(&profile, 2);
    let paper = profile.paper(1);
    fs::write(profile.notes_path(1), "tail").unwrap();
    let mut workspace = profile.workspace();
    open(&mut workspace, paper.clone());
    toggle_notes(&mut workspace);
    change_notes_mode(&mut workspace, KeyCode::Right);
    type_text(&mut workspace, "i");
    prefix(&mut workspace, 'i');
    assert!(screen(&workspace).contains("Insert source"));
    press(&mut workspace, KeyCode::Down);
    press(&mut workspace, KeyCode::Enter);
    assert!(screen(&workspace).contains("Whole paper"));
    press(&mut workspace, KeyCode::Enter);
    click_label(&mut workspace, "Chen & Rao");
    wait_for_document(&mut workspace, &other.id);
    press(&mut workspace, KeyCode::Esc);
    wait_for_document(&mut workspace, &paper.id);
    assert!(screen(&workspace).contains("VIM INSERT"));
    press(&mut workspace, KeyCode::Esc);
    type_text(&mut workspace, "u");
    workspace.finish_notes().unwrap();
    assert_eq!(fs::read_to_string(profile.notes_path(1)).unwrap(), "tail");
}

fn follow_citation(workspace: &mut Workspace, text: &str, paper: &Paper, page: usize) {
    assert!(workspace.handle_paste(text.into()));
    prefix(workspace, 'g');
    press(workspace, KeyCode::Enter);
    wait_for_document(workspace, &paper.id);
    assert_eq!(workspace.active_document().unwrap().2.page, page);
}

#[test]
fn closing_either_nested_citation_under_browse_keeps_the_notebook_available() {
    for close_parent in [false, true] {
        close_nested_citation(close_parent);
    }
}

fn close_nested_citation(close_parent: bool) {
    let profile = Profile::new();
    let first = save_citation_paper(&profile, 1);
    let second = save_citation_paper(&profile, 2);
    let (mut workspace, _path) = edit_original_notebook(&profile);
    let first_link = "[First](didakt://arxiv/astro-ph%2F0601001/v1?p=2)";
    let second_link = "[Second](didakt://arxiv/astro-ph%2F0601001/v2?p=3)";

    follow_citation(&mut workspace, first_link, &first, 2);
    toggle_notes(&mut workspace);
    follow_citation(&mut workspace, second_link, &second, 3);

    prefix(&mut workspace, 'n');
    let area = Rect::new(0, 0, 160, 32);
    let browse = screen_at(&workspace, area.width, area.height);
    let row = browse.lines().nth(1).unwrap();
    let target = if close_parent {
        "Study edition 1"
    } else {
        "Study edition 2"
    };
    let x = row.find(target).expect(row);
    let menu = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Right),
        column: row[..x].chars().count() as u16,
        row: 1,
        modifiers: KeyModifiers::NONE,
    };
    assert!(workspace.handle_mouse(menu, area));
    assert!(screen_at(&workspace, area.width, area.height).contains("Close all"));
    press(&mut workspace, KeyCode::Down);
    press(&mut workspace, KeyCode::Enter);
    assert!(screen(&workspace).contains("Subjects"));

    press(&mut workspace, KeyCode::Esc);
    if close_parent {
        wait_for_document(&mut workspace, &second.id);
        prefix(&mut workspace, 'p');
        press(&mut workspace, KeyCode::Esc);
        wait_for_text(&mut workspace, "First");
        prefix(&mut workspace, ']');
        wait_for_document(&mut workspace, &second.id);
        prefix(&mut workspace, 'p');
        press(&mut workspace, KeyCode::Esc);
        wait_for_text(&mut workspace, "First");
        return;
    }

    wait_for_document(&mut workspace, &first.id);
    assert!(workspace.handle_paste("?".into()));
    prefix(&mut workspace, 'p');
    press(&mut workspace, KeyCode::Esc);
    wait_for_text(&mut workspace, "p. 2  Study edition 1");
}

#[test]
fn revisiting_an_edition_restores_each_cited_page_and_the_notebook_editor() {
    let profile = Profile::new();
    let first = save_citation_paper(&profile, 1);
    let second = save_citation_paper(&profile, 2);
    let (mut workspace, path) = edit_original_notebook(&profile);
    let first_link = "[First](didakt://arxiv/astro-ph%2F0601001/v1?p=2)";
    let second_link = "[Second](didakt://arxiv/astro-ph%2F0601001/v2?p=3)";
    let revisit = "[Again](didakt://arxiv/astro-ph%2F0601001/v1?p=1)";

    follow_citation(&mut workspace, first_link, &first, 2);
    toggle_notes(&mut workspace);
    follow_citation(&mut workspace, second_link, &second, 3);
    press_control(&mut workspace, 'j');
    follow_citation(&mut workspace, revisit, &first, 1);

    press_control(&mut workspace, 'j');
    type_text(&mut workspace, "!");
    prefix(&mut workspace, 'p');
    press(&mut workspace, KeyCode::Esc);
    wait_for_document(&mut workspace, &second.id);
    assert_eq!(workspace.active_document().unwrap().2.page, 3);

    prefix(&mut workspace, 'p');
    press(&mut workspace, KeyCode::Esc);
    wait_for_document(&mut workspace, &first.id);
    assert_eq!(workspace.active_document().unwrap().2.page, 2);
    assert!(workspace.handle_paste("?".into()));

    prefix(&mut workspace, 'p');
    press(&mut workspace, KeyCode::Esc);
    wait_for_text(&mut workspace, "p. 2  Study edition 1");
    press(&mut workspace, KeyCode::Esc);
    assert!(workspace.handle_paste("tail ".into()));
    workspace.finish_notes().unwrap();
    assert_eq!(
        fs::read_to_string(profile.notes_path(1)).unwrap(),
        format!("{second_link}!?")
    );
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        format!("{first_link}tail Original")
    );
}

#[test]
fn nested_citation_edits_use_the_suspended_all_notes_draft() {
    check_nested_draft(return_from_citation, "abc");
}

#[test]
fn switching_or_closing_a_citation_tab_returns_the_all_notes_draft() {
    check_nested_draft(|workspace| prefix(workspace, '['), "abc");
    check_nested_draft(|workspace| prefix(workspace, 'w'), "abc");
}

#[test]
fn switching_back_to_a_citation_resumes_the_same_all_notes_draft() {
    check_nested_draft(
        |workspace| {
            prefix(workspace, '[');
            prefix(workspace, ']');
            assert!(workspace.handle_paste("d".into()));
            return_from_citation(workspace);
        },
        "abdc",
    );
}

fn return_from_citation(workspace: &mut Workspace) {
    prefix(workspace, 'p');
    press(workspace, KeyCode::Esc);
}

const NESTED_NOTE: &str = "tail\n[Second](didakt://arxiv/astro-ph%2F0601001/v2?p=3)";
const RETURN_LINK: &str = "[First](didakt://arxiv/astro-ph%2F0601001/v1?p=1)";

fn open_nested_draft(profile: &Profile) -> Workspace {
    let first = save_citation_paper(profile, 1);
    let second = save_citation_paper(profile, 2);
    let path = profile.notes_path(1);
    fs::write(path, NESTED_NOTE).unwrap();

    let mut workspace = profile.workspace();
    open_all_notes(&mut workspace);
    wait_for_text(&mut workspace, "tail");
    press(&mut workspace, KeyCode::Enter);
    type_text(&mut workspace, "a");
    prefix(&mut workspace, 'g');
    press(&mut workspace, KeyCode::Enter);
    wait_for_document(&mut workspace, &second.id);

    toggle_notes(&mut workspace);
    assert!(workspace.handle_paste(RETURN_LINK.into()));
    prefix(&mut workspace, 'g');
    press(&mut workspace, KeyCode::Enter);
    wait_for_document(&mut workspace, &first.id);
    press_control(&mut workspace, 'j');
    type_text(&mut workspace, "b");

    workspace
}

fn check_nested_draft(leave: impl FnOnce(&mut Workspace), expected: &str) {
    let profile = Profile::new();
    let mut workspace = open_nested_draft(&profile);
    let second = profile.paper(2);
    let path = profile.notes_path(1);

    leave(&mut workspace);
    wait_for_document(&mut workspace, &second.id);
    return_from_citation(&mut workspace);
    assert!(workspace.handle_paste("c".into()));

    workspace.finish_notes().unwrap();
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        format!("{expected}{NESTED_NOTE}")
    );
    assert_eq!(
        fs::read_to_string(profile.notes_path(2)).unwrap(),
        RETURN_LINK
    );
}

#[test]
fn closing_the_inactive_citing_tab_preserves_the_active_draft() {
    let profile = Profile::new();
    let mut workspace = open_nested_draft(&profile);
    prefix(&mut workspace, 'P');
    close_unpinned_tabs(&mut workspace);

    assert!(workspace.handle_paste("c".into()));
    open(&mut workspace, profile.paper(3));
    check_resumed_draft(&mut workspace, &profile);
}

#[test]
fn closing_the_inactive_citing_tab_preserves_the_parked_draft() {
    let profile = Profile::new();
    let mut workspace = open_nested_draft(&profile);
    prefix(&mut workspace, 'P');
    assert!(workspace.handle_paste("c".into()));

    open(&mut workspace, profile.paper(3));
    prefix(&mut workspace, 'P');
    close_unpinned_tabs(&mut workspace);
    check_resumed_draft(&mut workspace, &profile);
}

fn close_unpinned_tabs(workspace: &mut Workspace) {
    prefix(workspace, 'W');
    press(workspace, KeyCode::Up);
    press(workspace, KeyCode::Enter);
}

fn check_resumed_draft(workspace: &mut Workspace, profile: &Profile) {
    prefix(workspace, '[');
    wait_for_document(workspace, &profile.paper(1).id);
    assert!(
        screen(workspace).contains("abctail"),
        "{}",
        screen(workspace)
    );

    press_control(workspace, 'u');
    assert!(
        screen(workspace).contains("abtail"),
        "{}",
        screen(workspace)
    );
    press_control(workspace, 'r');
    assert!(workspace.handle_paste("d".into()));
    workspace.finish_notes().unwrap();
    assert_eq!(
        fs::read_to_string(profile.notes_path(1)).unwrap(),
        format!("abcd{NESTED_NOTE}")
    );
}

#[test]
fn nested_citation_back_to_the_same_pdf_preserves_the_caret() {
    let profile = Profile::new();
    let first = save_citation_paper(&profile, 1);
    let second = save_citation_paper(&profile, 2);
    let path = profile.notes_path(1);
    let text = concat!(
        "tail\n",
        "[Self](didakt://arxiv/astro-ph%2F0601001/v1)\n",
        "[Second](didakt://arxiv/astro-ph%2F0601001/v2?p=3)",
    );
    fs::write(&path, text).unwrap();

    let mut workspace = profile.workspace();
    open_all_notes(&mut workspace);
    wait_for_text(&mut workspace, "tail");
    press(&mut workspace, KeyCode::Enter);
    type_text(&mut workspace, "a");
    prefix(&mut workspace, 'g');
    press(&mut workspace, KeyCode::Enter);
    wait_for_document(&mut workspace, &first.id);

    press_control(&mut workspace, 'j');
    prefix(&mut workspace, 'g');
    press(&mut workspace, KeyCode::Down);
    press(&mut workspace, KeyCode::Enter);
    wait_for_document(&mut workspace, &second.id);

    press_control(&mut workspace, 'j');
    let revisit = "[First](didakt://arxiv/astro-ph%2F0601001/v1?p=1)";
    assert!(workspace.handle_paste(revisit.into()));
    prefix(&mut workspace, 'g');
    press(&mut workspace, KeyCode::Enter);
    wait_for_document(&mut workspace, &first.id);
    press_control(&mut workspace, 'j');
    type_text(&mut workspace, "b");
    assert!(
        screen(&workspace).contains("abtail"),
        "{}",
        screen(&workspace)
    );

    return_from_citation(&mut workspace);
    wait_for_document(&mut workspace, &second.id);
    return_from_citation(&mut workspace);
    wait_for_document(&mut workspace, &first.id);
    assert!(workspace.handle_paste("c".into()));
    return_from_citation(&mut workspace);
    assert!(workspace.handle_paste("d".into()));

    workspace.finish_notes().unwrap();
    assert_eq!(fs::read_to_string(path).unwrap(), format!("abcd{text}"));
}

#[test]
fn visiting_the_same_edition_returns_the_live_editor_to_all_notes() {
    let profile = Profile::new();
    let paper = save_citation_paper(&profile, 1);
    let text = "tail\n[Study](didakt://arxiv/astro-ph%2F0601001/v1)";
    let path = profile.notes_path(1);
    fs::write(&path, text).unwrap();
    let mut workspace = profile.workspace();
    open_all_notes(&mut workspace);
    wait_for_text(&mut workspace, "tail");
    press(&mut workspace, KeyCode::Enter);
    type_text(&mut workspace, "a");

    prefix(&mut workspace, 'g');
    press(&mut workspace, KeyCode::Enter);
    wait_for_document(&mut workspace, &paper.id);
    press_control(&mut workspace, 'j');
    type_text(&mut workspace, "b");
    prefix(&mut workspace, 'p');
    press(&mut workspace, KeyCode::Esc);
    assert!(workspace.handle_paste("c".into()));

    workspace.finish_notes().unwrap();
    assert_eq!(fs::read_to_string(path).unwrap(), format!("abc{text}"));
}

#[test]
fn detached_sources_remember_a_rejected_page_after_returning_to_all_notes() {
    let profile = Profile::new();
    let paper = save_citation_paper(&profile, 1);
    let text = concat!(
        "tail\n[Outside](didakt://arxiv/astro-ph%2F0601001/v1?p=88)\n",
        "[Inside](didakt://arxiv/astro-ph%2F0601001/v1?p=2)",
    );
    fs::write(profile.notes_path(1), text).unwrap();

    let mut workspace = profile.workspace();
    open_all_notes(&mut workspace);
    wait_for_text(&mut workspace, "tail");
    press(&mut workspace, KeyCode::Enter);
    prefix(&mut workspace, 'g');
    press(&mut workspace, KeyCode::Enter);
    wait_for_text(&mut workspace, "physical pages");
    press(&mut workspace, KeyCode::Esc);

    prefix(&mut workspace, 'g');
    let reopened = screen(&workspace);
    assert!(reopened.contains("Page 88 unavailable"), "{reopened}");
    assert!(reopened.contains("1 broken"), "{reopened}");
    press(&mut workspace, KeyCode::Char('e'));
    let export = screen(&workspace);
    assert!(export.contains("1 paper   1 unresolved"), "{export}");
    press(&mut workspace, KeyCode::Esc);

    press(&mut workspace, KeyCode::Down);
    press(&mut workspace, KeyCode::Enter);
    wait_for_document(&mut workspace, &paper.id);
    assert_eq!(workspace.active_document().unwrap().2.page, 2);
}

#[test]
fn paper_sources_warn_about_an_unavailable_page_and_keep_valid_targets_openable() {
    let profile = Profile::new();
    let mut workspace = profile.workspace();
    open(&mut workspace, profile.paper(1));
    toggle_notes(&mut workspace);
    let text = concat!(
        "[Outside](didakt://arxiv/astro-ph%2F0601001/v1?p=88)\n",
        "[Inside](didakt://arxiv/astro-ph%2F0601001/v1?p=2)",
    );
    assert!(workspace.handle_paste(text.into()));
    prefix(&mut workspace, 'g');
    let sources = screen_at(&workspace, 58, 18);
    assert!(sources.contains("Page 88 unavailable"), "{sources}");
    assert!(sources.contains("1 broken"), "{sources}");

    press(&mut workspace, KeyCode::Char('e'));
    let export = screen(&workspace);
    assert!(export.contains("1 paper   1 unresolved"), "{export}");
    press(&mut workspace, KeyCode::Esc);

    press(&mut workspace, KeyCode::Enter);
    assert!(screen(&workspace).contains("Page 88 unavailable"));
    press(&mut workspace, KeyCode::Down);
    press(&mut workspace, KeyCode::Enter);
    assert_eq!(workspace.active_document().unwrap().2.page, 2);
}

#[test]
fn detached_citations_keep_the_draft_through_cancel_and_whole_paper_return() {
    let profile = Profile::new();
    let other = save_citation_paper(&profile, 2);
    fs::write(profile.notes_path(1), "tail").unwrap();
    let mut workspace = profile.workspace();
    open_all_notes(&mut workspace);
    wait_for_text(&mut workspace, "tail");
    press(&mut workspace, KeyCode::Enter);
    select_citation_paper(&mut workspace, &other);
    assert!(!workspace.handle_paste("leaked".into()));
    press(&mut workspace, KeyCode::Esc);
    press(&mut workspace, KeyCode::Esc);
    assert!(workspace.handle_paste("start ".into()));
    select_citation_paper(&mut workspace, &other);
    press(&mut workspace, KeyCode::Enter);
    prefix(&mut workspace, 'g');
    press(&mut workspace, KeyCode::Enter);
    wait_for_document(&mut workspace, &other.id);
    press(&mut workspace, KeyCode::Esc);
    assert!(workspace.handle_paste(" end ".into()));
    workspace.finish_notes().unwrap();
    assert_eq!(
        fs::read_to_string(profile.notes_path(1)).unwrap(),
        "start [Chen & Rao, 1970](didakt://arxiv/astro-ph%2F0601001/v2) end tail"
    );
}

#[test]
fn notebook_record_links_leave_the_editor_intact_without_pdf_work() {
    let profile = Profile::new();
    profile.create_notebook_project();
    let mut workspace = profile.workspace();
    open_notebook(&mut workspace);
    wait_for_text(&mut workspace, "Write first note");
    press(&mut workspace, KeyCode::Enter);

    let markdown = "[Paper](didakt://record/W42) [Preprint](didakt://record/arxiv/2501.12345/v1)";
    assert!(workspace.handle_paste(markdown.into()));
    prefix(&mut workspace, 'g');
    assert!(screen(&workspace).contains("No notebook citations"));
    assert!(!workspace.pdf_graphics_pending());

    press(&mut workspace, KeyCode::Enter);
    press(&mut workspace, KeyCode::Esc);
    assert!(workspace.handle_paste(" continued".into()));
    assert!(screen(&workspace).contains("continued"));
}

#[test]
fn notebook_editor_autosaves_before_following_a_source() {
    let profile = Profile::new();
    let project = profile.create_notebook_project();
    let paper = profile.paper(1);
    let path = profile.notebook_path(project);
    let mut workspace = profile.workspace();
    open_notebook(&mut workspace);
    wait_for_text(&mut workspace, "Write first note");
    press(&mut workspace, KeyCode::Enter);

    let markdown = "[Finding](didakt://arxiv/astro-ph%2F0601001/v1?p=2)";
    assert!(workspace.handle_paste(markdown.into()));
    prefix(&mut workspace, 'v');
    let editor = screen(&workspace);
    assert!(!editor.contains("Ctrl+x b"), "{editor}");
    assert!(!editor.contains("Preview"), "{editor}");

    click_label_at(&mut workspace, "Sources", Rect::new(0, 0, 58, 18));
    press(&mut workspace, KeyCode::Enter);
    wait_for_document(&mut workspace, &paper.id);
    assert_eq!(fs::read_to_string(path).unwrap(), markdown);

    press(&mut workspace, KeyCode::Esc);
    wait_for_text(&mut workspace, "p. 2  Untitled paper");
    press(&mut workspace, KeyCode::Esc);
    assert!(workspace.handle_paste(" continued".into()));
    assert!(screen(&workspace).contains("continued"));
}

#[test]
fn notebook_sources_keep_the_draft_and_cursor_through_resize_and_reader_return() {
    let profile = Profile::new();
    let project = profile.create_notebook_project();
    let paper = save_citation_paper(&profile, 1);
    let path = profile.notebook_path(project);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let markdown = concat!(
        "Draft\n\n",
        "[First](didakt://arxiv/astro-ph%2F0601001/v1?p=1)\n\n",
        "[Missing](didakt://arxiv/astro-ph%2F0601001/v1?p=88)\n\n",
        "[Last](didakt://arxiv/astro-ph%2F0601001/v1?p=3)"
    );
    fs::write(&path, markdown).unwrap();

    let mut workspace = profile.workspace();
    open_notebook(&mut workspace);
    wait_for_text(&mut workspace, "Draft");
    press(&mut workspace, KeyCode::Char('e'));
    assert!(workspace.handle_paste("My ".into()));
    prefix(&mut workspace, 'g');

    let split = screen(&workspace);
    assert!(split.contains("My Draft"), "{split}");
    assert!(split.contains("p. 1  Study edition 1"), "{split}");
    assert!(!workspace.handle_paste("Unintended".into()));
    press(&mut workspace, KeyCode::Down);
    wait_for_text(&mut workspace, "Page 88 unavailable");
    assert!(workspace.active_document().is_none());

    let compact = screen_at(&workspace, 58, 18);
    assert!(compact.contains("Page 88 unavailable"), "{compact}");
    assert!(compact.contains("1 broken"), "{compact}");
    press(&mut workspace, KeyCode::Char('e'));
    let export = screen(&workspace);
    assert!(export.contains("1 paper   1 unresolved"), "{export}");
    press(&mut workspace, KeyCode::Esc);
    assert!(screen(&workspace).contains("My Draft"));
    press(&mut workspace, KeyCode::Down);
    press(&mut workspace, KeyCode::Enter);
    wait_for_document(&mut workspace, &paper.id);
    assert_eq!(workspace.active_document().unwrap().2.page, 3);

    press(&mut workspace, KeyCode::Esc);
    wait_for_text(&mut workspace, "My Draft");
    press(&mut workspace, KeyCode::Esc);
    assert!(workspace.handle_paste("revised ".into()));
    press(&mut workspace, KeyCode::Esc);
    wait_for(&mut workspace, |_| {
        fs::read_to_string(&path).unwrap() == format!("My revised {markdown}")
    });
}

#[test]
fn notebook_sources_preserve_the_scrolled_reading_view() {
    let profile = Profile::new();
    let project = profile.create_notebook_project();
    profile.paper(1);
    let path = profile.notebook_path(project);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut markdown = String::new();
    for index in 1..=48 {
        markdown.push_str(&format!("Finding {index}\n\n"));
    }
    markdown.push_str("[Last citation](didakt://arxiv/astro-ph%2F0601001/v1?p=2)");
    fs::write(path, markdown).unwrap();

    let mut workspace = profile.workspace();
    open_notebook(&mut workspace);
    wait_for_text(&mut workspace, "Finding 1");
    press(&mut workspace, KeyCode::End);
    let scrolled = screen(&workspace);
    assert!(scrolled.contains("Last citation"));

    press(&mut workspace, KeyCode::Char('g'));
    let split = screen(&workspace);
    assert!(split.contains("Last citation"), "{split}");
    assert!(split.contains("❯ p. 2  Untitled paper"), "{split}");

    press(&mut workspace, KeyCode::Esc);
    assert_eq!(screen(&workspace), scrolled);
}

#[test]
fn notebook_checks_unselected_editions_without_opening_them() {
    let profile = Profile::new();
    let project = profile.create_notebook_project();
    let path = profile.notebook_path(project);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    save_citation_paper(&profile, 1);
    profile.paper(2);
    fs::write(profile.pdf_path(3), b"invalid").unwrap();
    fs::write(
        &path,
        concat!(
            "[Saved](didakt://arxiv/astro-ph%2F0601001/v1) ",
            "[Cached](didakt://arxiv/astro-ph%2F0601001/v2?p=2) ",
            "[Corrupt](didakt://arxiv/astro-ph%2F0601001/v3) ",
            "[Missing](didakt://arxiv/astro-ph%2F0601001/v4)",
        ),
    )
    .unwrap();

    let mut workspace = profile.workspace();
    open_notebook(&mut workspace);
    wait_for_text(&mut workspace, "Saved Cached Corrupt Missing");
    press(&mut workspace, KeyCode::Char('g'));
    wait_for_text(&mut workspace, "2 broken");
    let wide = screen_at(&workspace, 164, 32);
    assert!(wide.contains("p. 2  Untitled paper"), "{wide}");
    assert!(screen_at(&workspace, 58, 18).contains("2 broken"));
    assert!(workspace.active_document().is_none());
}

#[test]
fn cached_notebook_source_opens_without_bibliography_metadata() {
    let profile = Profile::new();
    let project = profile.create_notebook_project();
    let path = profile.notebook_path(project);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let cached = profile.paper(1);
    save_citation_paper(&profile, 2);
    fs::write(
        &path,
        concat!(
            "[Cached](didakt://arxiv/astro-ph%2F0601001/v1?p=2) ",
            "[Saved](didakt://arxiv/astro-ph%2F0601001/v2)",
        ),
    )
    .unwrap();

    let mut workspace = profile.workspace();
    open_notebook(&mut workspace);
    wait_for_text(&mut workspace, "Cached");
    press(&mut workspace, KeyCode::Char('g'));
    wait_for(&mut workspace, |workspace| {
        let sources = screen(workspace);
        sources.contains("2 links / 2 papers") && !sources.contains("broken")
    });
    assert!(!screen(&workspace).contains("Missing paper"));

    press(&mut workspace, KeyCode::Enter);
    wait_for_document(&mut workspace, &cached.id);
    assert_eq!(workspace.active_document().unwrap().2.page, 2);
    press(&mut workspace, KeyCode::Esc);
    wait_for_text(&mut workspace, "2 links / 2 papers");
    let compact = screen_at(&workspace, 58, 18);
    assert!(!compact.contains("broken"), "{compact}");

    press(&mut workspace, KeyCode::Char('e'));
    let export = screen(&workspace);
    assert!(export.contains("1 paper   1 unresolved"), "{export}");
}

#[test]
fn compact_notebook_source_links_open_on_click_and_return_to_the_preview() {
    let profile = Profile::new();
    let project = profile.create_notebook_project();
    let path = profile.notebook_path(project);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let paper = profile.paper(1);
    let revised = profile.paper(2);
    fs::write(
        &path,
        concat!(
            "# Findings\n\n[Read one](didakt://arxiv/astro-ph%2F0601001/v1?p=2)\n",
            "\n[Page zero](didakt://arxiv/astro-ph%2F0601001/v1?p=0) ",
            "[External](https://arxiv.org/pdf/astro-ph/0601001v1)\n",
            "\n[Outside the PDF](didakt://arxiv/astro-ph%2F0601001/v1?p=88)\n",
            "\n[Read revision](didakt://arxiv/astro-ph%2F0601001/v2?p=2)\n",
        ),
    )
    .unwrap();
    let mut workspace = profile.workspace();
    open_notebook(&mut workspace);
    wait_for(&mut workspace, |workspace| {
        screen(workspace).contains("Read one")
    });

    let compact = Rect::new(0, 0, 55, 14);
    for invalid in ["Page zero", "External"] {
        click_label_at(&mut workspace, invalid, compact);
        let preview = screen_at(&workspace, compact.width, compact.height);
        assert!(preview.contains("Read one"), "{preview}");
        assert!(workspace.active_document().is_none());
    }
    click_label_at(&mut workspace, "Read one", compact);
    wait_for_document(&mut workspace, &paper.id);
    assert_eq!(workspace.active_document().unwrap().2.page, 2);
    press(&mut workspace, KeyCode::Esc);
    wait_for(&mut workspace, |workspace| {
        screen_at(workspace, compact.width, compact.height).contains("Read one")
    });
    press(&mut workspace, KeyCode::Char('g'));
    assert!(screen_at(&workspace, 36, 8).contains("p. 2  Untitled paper"));
    press(&mut workspace, KeyCode::Down);
    press(&mut workspace, KeyCode::Enter);
    // The first visit established the page limit. Enter stays in Sources.
    wait_for_text(&mut workspace, "Page 88 unavailable. PDF has 3 physical");
    assert!(workspace.active_document().is_none());
    let returned = screen_at(&workspace, 36, 8);
    assert!(returned.contains("❯ Page 88 unavailable"), "{returned}");
    press(&mut workspace, KeyCode::Down);
    press(&mut workspace, KeyCode::Enter);
    wait_for_document(&mut workspace, &revised.id);
    assert_eq!(workspace.active_document().unwrap().2.page, 2);
}

#[test]
fn hovering_over_notebook_keeps_keyboard_focus_in_the_tree() {
    let profile = Profile::new();
    profile.create_notebook_project();
    let mut workspace = profile.workspace();
    open_notebook(&mut workspace);
    wait_for(&mut workspace, |workspace| {
        screen(workspace).contains("Write first note")
    });
    prefix(&mut workspace, 'r');

    workspace.handle_mouse(
        MouseEvent {
            kind: MouseEventKind::Moved,
            column: 60,
            row: 14,
            modifiers: KeyModifiers::NONE,
        },
        Rect::new(0, 0, 120, 28),
    );
    press(&mut workspace, KeyCode::Char('e'));
    assert!(!workspace.handle_paste("Keyboard focus belongs to the tree.".into()));
}

#[test]
fn pending_note_does_not_restore_a_removed_reader_bookmark() {
    let profile = Profile::new();
    let paper = profile.paper(1);
    let library = Library::new(profile.library_dir());
    library
        .save(paper.clone(), ReadingPosition::default())
        .unwrap();

    let mut workspace = profile.workspace();
    open(&mut workspace, paper.clone());
    toggle_notes(&mut workspace);
    assert!(workspace.handle_paste("Keep this draft".into()));

    prefix(&mut workspace, 'p');
    press(&mut workspace, KeyCode::Char('s'));
    assert!(screen(&workspace).contains("Remove from Library?"));
    press(&mut workspace, KeyCode::Right);
    press(&mut workspace, KeyCode::Enter);

    wait_for(&mut workspace, |workspace| {
        let frame = screen(workspace);
        frame.contains("s  ") || frame.contains(" s  Save ")
    });
    assert!(workspace.flush_notes_before_quitting());
    drop(workspace);

    assert_eq!(
        fs::read_to_string(profile.notes_path(1)).unwrap(),
        "Keep this draft"
    );
    assert!(library.load().unwrap().position(&paper.id).is_none());
}

#[test]
fn reader_notes_retry_reloads_a_previously_unreadable_draft() {
    let profile = Profile::new();
    let path = profile.notes_path(1);
    fs::create_dir_all(&path).unwrap();

    let mut workspace = profile.workspace();
    open(&mut workspace, profile.paper(1));
    toggle_notes(&mut workspace);
    assert!(screen(&workspace).contains("Could not load notes"));

    fs::remove_dir(&path).unwrap();
    fs::write(&path, "Recovered text").unwrap();
    click_label(&mut workspace, "Ctrl+x b  Retry");

    let restored = screen(&workspace);
    assert!(restored.contains("Recovered text"));
    assert!(!restored.contains("Ctrl+x b"));
}

#[test]
fn reader_actions_follow_the_clicked_pane_and_preserve_editor_keys() {
    for area in [Rect::new(0, 0, 120, 28), Rect::new(0, 0, 58, 24)] {
        let profile = Profile::new();
        let mut workspace = profile.workspace();
        open(&mut workspace, profile.paper(1));
        wait_for_text(&mut workspace, "1/3");

        press(&mut workspace, KeyCode::Tab);
        press(&mut workspace, KeyCode::Tab);
        type_text(&mut workspace, "a draft");
        prefix(&mut workspace, 'a');
        assert!(screen(&workspace).contains("Add to queue"));
        press(&mut workspace, KeyCode::Esc);
        assert!(screen(&workspace).contains("a draft"));

        toggle_notes(&mut workspace);
        let editor = screen_at(&workspace, area.width, area.height);
        assert!(!editor.contains("Ctrl+x b"), "{editor}");

        type_text(&mut workspace, "a ");
        prefix(&mut workspace, 'b');
        type_text(&mut workspace, "note");
        wait_for(&mut workspace, |_| {
            fs::read_to_string(profile.notes_path(1)).is_ok_and(|note| note == "a note")
        });

        change_notes_mode(&mut workspace, KeyCode::Right);
        type_text(&mut workspace, "a");
        assert!(screen(&workspace).contains("VIM INSERT"));

        click_label_at(&mut workspace, "a  Actions", area);
        let pdf_menu = screen(&workspace);
        assert!(pdf_menu.contains("Add to queue"));
        assert!(!pdf_menu.contains("Insert link"));
        press(&mut workspace, KeyCode::Esc);

        click_label_at(&mut workspace, "Ctrl+x a  Actions", area);
        assert!(screen(&workspace).contains("Insert link to PDF page 1"));
        press(&mut workspace, KeyCode::Esc);
        click_label_at(&mut workspace, "Esc  Normal", area);
        let notes = screen(&workspace);
        assert!(notes.contains("VIM NORMAL"));
        assert!(notes.contains("a note"));
    }
}

#[test]
fn notes_open_for_the_loaded_paper_and_accept_a_multiline_draft() {
    let profile = Profile::new();
    let mut workspace = profile.workspace();
    toggle_notes(&mut workspace);
    assert!(!screen(&workspace).contains("AI Chat"));

    open(&mut workspace, profile.paper(1));
    toggle_notes(&mut workspace);
    let markdown = "# Methods\n\n- **Control** (λ)\n    indented\n";
    assert!(workspace.accepts_paste());
    assert!(workspace.handle_paste(markdown.into()));
    assert!(screen(&workspace).contains("Control (λ)"));

    wait_for(&mut workspace, |_| profile.notes_path(1).exists());
    assert_eq!(fs::read_to_string(profile.notes_path(1)).unwrap(), markdown);
    toggle_notes(&mut workspace);
    assert!(!screen(&workspace).contains("Control"));
}

#[test]
fn reader_actions_preserve_the_source_row_when_bookmarking_after_zoom() {
    let profile = Profile::new();
    let paper = profile.paper(1);
    let mut workspace = profile.workspace();
    open(&mut workspace, paper.clone());
    press(&mut workspace, KeyCode::Right);
    wait_for_reader_page(&mut workspace, 2);

    press(&mut workspace, KeyCode::Down);
    let anchor = workspace.active_document().unwrap().2;
    assert_eq!(anchor.page, 2);
    assert_eq!(anchor.pdf_scroll_row, 1);

    press(&mut workspace, KeyCode::Char('+'));
    // The toolbar reports the requested zoom before the new pixels are displayed.
    wait_for(&mut workspace, |workspace| {
        screen(workspace).contains("110%") && !workspace.pdf_graphics_pending()
    });

    press(&mut workspace, KeyCode::Char('a'));
    assert!(screen(&workspace).contains("❯ Bookmark"));
    press(&mut workspace, KeyCode::Enter);
    drop(workspace);

    let library = Library::new(profile.library_dir());
    assert_eq!(library.load().unwrap().position(&paper.id), Some(anchor));
}

#[test]
fn bookmarking_before_the_first_frame_does_not_save_a_pending_page_turn() {
    let profile = Profile::new();
    let paper = profile.paper(1);
    let mut workspace = profile.workspace();
    open(&mut workspace, paper.clone());

    // Request page two and open Actions before drawing any reader frame.
    press(&mut workspace, KeyCode::Right);
    press(&mut workspace, KeyCode::Char('a'));
    assert!(screen(&workspace).contains("❯ Bookmark"));
    press(&mut workspace, KeyCode::Enter);
    drop(workspace);

    let library = Library::new(profile.library_dir());
    let saved = library.load().unwrap();
    assert_eq!(saved.position(&paper.id), Some(ReadingPosition::default()));
}

#[test]
fn first_note_membership_retry_preserves_the_sidecar_and_a_competing_save() {
    let profile = Profile::new();
    let paper = profile.paper(1);
    let library = Library::new(profile.library_dir());
    let mut workspace = profile.workspace();
    open(&mut workspace, paper.clone());
    toggle_notes(&mut workspace);

    let lock = profile.library_dir().join(".lock");
    fs::create_dir_all(&lock).unwrap();
    let note = "# First observation";
    assert!(workspace.handle_paste(note.into()));
    prefix(&mut workspace, 'a');
    assert!(screen(&workspace).contains("❯ Bookmark"));
    assert!(workspace.accepts_paste());
    assert!(!workspace.handle_paste("Do not add this to the note".into()));
    press(&mut workspace, KeyCode::Char('x'));
    press(&mut workspace, KeyCode::Esc);
    assert!(workspace.flush_notes_before_leaving());
    assert_eq!(fs::read_to_string(profile.notes_path(1)).unwrap(), note);
    wait_for(&mut workspace, |workspace| {
        screen(workspace).contains("Note saved locally")
    });
    assert!(library.load().unwrap().entries().is_empty());

    fs::remove_dir(lock).unwrap();
    let updated_note = "# First observation\n\nAn edit in another session.";
    fs::write(profile.notes_path(1), updated_note).unwrap();
    let resume = ReadingPosition {
        page: 2,
        pdf_scroll_row: 4,
        pdf_scroll_page_rows: 24,
    };
    library.save(paper.clone(), resume).unwrap();
    prefix(&mut workspace, 'a');
    assert!(screen(&workspace).contains("Retry adding paper to library"));
    press(&mut workspace, KeyCode::Enter);
    wait_for(&mut workspace, |workspace| {
        let view = screen_at(workspace, 160, 28);
        view.lines().any(|line| {
            (line.contains('') || line.contains("Saved")) && line.contains(&paper.title)
        }) && !view.contains("Note saved locally")
    });

    assert_eq!(library.load().unwrap().position(&paper.id), Some(resume));
    assert_eq!(
        fs::read_to_string(profile.notes_path(1)).unwrap(),
        updated_note
    );
}

#[test]
fn retry_from_browse_saves_the_last_displayed_position_for_the_exact_edition() {
    let (profile, mut workspace, paper) = fail_note_membership_after_browse_back();
    press(&mut workspace, KeyCode::Char('a'));
    assert!(screen(&workspace).contains("Retry adding paper to library"));
    press(&mut workspace, KeyCode::Enter);

    wait_for(&mut workspace, |workspace| {
        let view = screen(workspace);
        view.contains("Saved") && !view.contains("Note saved locally") && !view.contains("Saving")
    });
    let library = Library::new(profile.library_dir());
    assert_eq!(library.load().unwrap().position(&paper.id).unwrap().page, 2);
    assert_eq!(
        fs::read_to_string(profile.notes_path(1)).unwrap(),
        "A note before returning to Browse"
    );
    assert!(
        library
            .load()
            .unwrap()
            .position(&profile.paper(2).id)
            .is_none()
    );

    press(&mut workspace, KeyCode::Enter);
    wait_for_document(&mut workspace, &paper.id);
    assert_eq!(workspace.active_document().unwrap().2.page, 2);
}

#[test]
fn saving_and_queueing_from_browse_resolves_failed_first_note_membership() {
    for competing_position in [
        None,
        Some(ReadingPosition {
            page: 3,
            ..ReadingPosition::default()
        }),
    ] {
        let (profile, mut workspace, paper) = fail_note_membership_after_browse_back();
        let library = Library::new(profile.library_dir());
        if let Some(position) = competing_position {
            library.save(paper.clone(), position).unwrap();
        }

        press(&mut workspace, KeyCode::Char('a'));
        assert!(screen(&workspace).contains("Bookmark & queue"));
        press(&mut workspace, KeyCode::Down);
        press(&mut workspace, KeyCode::Enter);
        wait_for(&mut workspace, |workspace| {
            let view = screen(workspace);
            view.contains("o  Open queue") && !view.contains("Note saved locally")
        });

        let saved = library.load().unwrap();
        assert_eq!(
            saved.position(&paper.id).unwrap().page,
            competing_position.map_or(2, |p| p.page)
        );
        assert_eq!(
            fs::read_to_string(profile.notes_path(1)).unwrap(),
            "A note before returning to Browse"
        );
    }
}

#[test]
fn compact_browse_shows_the_full_note_warning_and_a_clickable_retry() {
    let (profile, mut workspace, paper) = fail_note_membership_after_browse_back();
    let wrapped = screen_at(&workspace, 36, 7);
    assert!(wrapped.contains("Note saved locally."), "{wrapped}");
    assert!(wrapped.contains("paper to library"), "{wrapped}");

    let screen_size = Rect::new(0, 0, 55, 13);
    let view = screen_at(&workspace, screen_size.width, screen_size.height);
    assert_eq!(view.matches("Note saved locally.").count(), 1, "{view}");
    let retry = "Retry adding paper to library";
    let (row, column) = view
        .lines()
        .enumerate()
        .find_map(|(row, line)| line.find(retry).map(|column| (row, column)))
        .expect(&view);
    assert!(view.contains(&paper.title), "{view}");

    let click = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: column as u16,
        row: row as u16,
        modifiers: KeyModifiers::NONE,
    };
    assert!(workspace.handle_mouse(click, screen_size));
    wait_for(&mut workspace, |workspace| {
        let view = screen_at(workspace, screen_size.width, screen_size.height);
        view.contains("Saved") && !view.contains("Note saved locally") && !view.contains("Saving")
    });
    let saved = Library::new(profile.library_dir()).load().unwrap();
    assert!(saved.position(&paper.id).is_some());
}

fn fail_note_membership_after_browse_back() -> (Profile, Workspace, Paper) {
    let profile = Profile::new();
    let paper = profile.paper(1);
    let mut workspace = profile.workspace();
    wait_for(&mut workspace, |workspace| {
        screen(workspace).contains("Choose a subject or search papers")
    });

    press(&mut workspace, KeyCode::Char('/'));
    assert!(workspace.handle_paste("cached".into()));
    press(&mut workspace, KeyCode::Enter);
    let query = workspace.take_discovery_update().unwrap();
    assert!(workspace.finish_discovery(Completion {
        generation: query.generation,
        result: Ok(FeedResults::Papers(vec![paper.clone()])),
    }));
    press(&mut workspace, KeyCode::Enter);
    wait_for_document(&mut workspace, &paper.id);

    toggle_notes(&mut workspace);
    fs::create_dir_all(profile.library_dir()).unwrap();
    let lock = fs::File::create(profile.library_dir().join(".lock")).unwrap();
    lock.lock().unwrap();
    assert!(workspace.handle_paste("A note before returning to Browse".into()));
    assert!(workspace.flush_notes_before_leaving());
    prefix(&mut workspace, 'p');
    press(&mut workspace, KeyCode::Right);

    // The reader labels the displayed page while neighboring pages can still be rendering.
    wait_for_reader_page(&mut workspace, 2);
    workspace.record_pdf_presentation();

    let record = profile.library_dir().join("astro-ph_0601001v1.json");
    fs::write(&record, "{").unwrap();
    press(&mut workspace, KeyCode::Esc);
    drop(lock);
    wait_for(&mut workspace, |workspace| {
        screen(workspace).contains("Note saved locally")
    });
    assert_eq!(fs::read_to_string(&record).unwrap(), "{");
    fs::remove_file(record).unwrap();

    (profile, workspace, paper)
}

#[test]
fn an_open_save_action_preserves_resume_when_note_membership_fails_mid_picker() {
    let profile = Profile::new();
    let paper = profile.paper(1);
    let library = Library::new(profile.library_dir());
    let mut workspace = profile.workspace();
    open(&mut workspace, paper.clone());
    toggle_notes(&mut workspace);

    let lock = profile.library_dir().join(".lock");
    fs::create_dir_all(&lock).unwrap();
    assert!(workspace.handle_paste("First note while Actions is open".into()));
    prefix(&mut workspace, 'a');
    assert!(screen(&workspace).contains("❯ Bookmark"));
    wait_for(&mut workspace, |workspace| {
        screen(workspace).contains("Note saved locally")
    });

    fs::remove_dir(lock).unwrap();
    let resume = ReadingPosition {
        page: 2,
        pdf_scroll_row: 3,
        pdf_scroll_page_rows: 20,
    };
    library.save(paper.clone(), resume).unwrap();
    press(&mut workspace, KeyCode::Enter);
    drop(workspace);

    assert_eq!(library.load().unwrap().position(&paper.id), Some(resume));
}

#[test]
fn quitting_after_a_first_note_reports_failed_membership_before_exiting() {
    let profile = Profile::new();
    let mut workspace = profile.workspace();
    open(&mut workspace, profile.paper(1));
    toggle_notes(&mut workspace);

    let lock = profile.library_dir().join(".lock");
    fs::create_dir_all(&lock).unwrap();
    let note = "A first note entered immediately before quitting";
    assert!(workspace.handle_paste(note.into()));
    press_control(&mut workspace, 'q');

    wait_for(&mut workspace, |workspace| {
        screen(workspace).contains("Note saved locally")
    });
    assert!(!workspace.quit_confirmed());
    assert_eq!(fs::read_to_string(profile.notes_path(1)).unwrap(), note);
    let compact = screen_at(&workspace, 55, 13);
    assert!(
        compact.contains("Note saved locally. Retry adding paper to library"),
        "{compact}"
    );
    for height in [7, 9, 10] {
        let tiny = screen_at(&workspace, 36, height);
        assert!(tiny.contains("Note saved locally."), "{tiny}");
        assert!(tiny.contains("paper to library"), "{tiny}");
    }

    let quit = KeyEvent::new(KeyCode::Char('q'), KeyModifiers::CONTROL);
    assert_eq!(workspace.handle_key(quit), ControlFlow::Break(()));
}

#[test]
fn quitting_after_a_first_note_finishes_when_membership_is_saved() {
    let profile = Profile::new();
    let paper = profile.paper(1);
    let mut workspace = profile.workspace();
    open(&mut workspace, paper.clone());
    toggle_notes(&mut workspace);

    let note = "A first note saved before the terminal closes";
    assert!(workspace.handle_paste(note.into()));
    press_control(&mut workspace, 'q');
    wait_for(&mut workspace, Workspace::quit_confirmed);

    assert_eq!(fs::read_to_string(profile.notes_path(1)).unwrap(), note);
    let library = Library::new(profile.library_dir());
    assert!(library.load().unwrap().position(&paper.id).is_some());
}

#[test]
fn attaching_and_saving_a_blank_note_keeps_the_edition_unsaved() {
    let profile = Profile::new();
    let mut workspace = profile.workspace();
    open(&mut workspace, profile.paper(1));
    toggle_notes(&mut workspace);
    assert!(workspace.handle_paste("  \n".into()));
    assert!(workspace.flush_notes_before_leaving());
    drop(workspace);

    let library = Library::new(profile.library_dir());
    assert!(library.load().unwrap().entries().is_empty());
}

#[test]
fn hybrid_notes_edit_the_active_source_line_and_preserve_blank_lines() {
    let profile = Profile::with_wide_notes();
    let path = profile.notes_path(1);
    let source = "# Methods\n\n**signal** baseline\n\n- [Smith](https://example.org)\n";
    fs::write(&path, source).unwrap();

    let mut workspace = profile.workspace();
    open(&mut workspace, profile.paper(1));
    toggle_notes(&mut workspace);
    change_notes_mode(&mut workspace, KeyCode::Right);
    let view = screen(&workspace);
    assert!(view.contains("VIM NORMAL"));
    assert!(view.contains("# Methods"));
    assert!(view.contains("signal baseline"));
    assert!(view.contains("Smith (https://example.org)"));

    press(&mut workspace, KeyCode::Char('j'));
    let blank = screen(&workspace);
    assert!(!blank.contains("# Methods"));
    assert!(!blank.contains("**signal**"));
    press(&mut workspace, KeyCode::Char('j'));
    assert!(screen(&workspace).contains("**signal** baseline"));

    press(&mut workspace, KeyCode::Home);
    type_text(&mut workspace, "wwbi");
    assert!(screen(&workspace).contains("VIM INSERT"));
    type_text(&mut workspace, "strong ");
    press(&mut workspace, KeyCode::Esc);
    let navigation = screen(&workspace);
    assert!(navigation.contains("**strong signal** baseline"));
    assert!(navigation.contains("VIM NORMAL"));

    press(&mut workspace, KeyCode::Char('k'));
    assert!(screen(&workspace).contains("strong signal baseline"));
    let expected = source.replace("**signal**", "**strong signal**");
    wait_for(&mut workspace, |_| {
        fs::read_to_string(&path).as_deref().ok() == Some(&expected)
    });
    assert!(workspace.active_document().is_some());

    press(&mut workspace, KeyCode::Char('i'));
    change_notes_mode(&mut workspace, KeyCode::Left);
    assert!(!screen(&workspace).contains("VIM "));
    change_notes_mode(&mut workspace, KeyCode::Right);
    assert!(screen(&workspace).contains("VIM NORMAL"));
}

fn run_note_action(workspace: &mut Workspace, label: &str) {
    prefix(workspace, 'a');
    let menu = screen(workspace);
    let selected = menu.find("❯ ").expect("selected action");
    let target = menu
        .find(label)
        .unwrap_or_else(|| panic!("{label}\n{menu}"));

    for _ in 0..menu[selected..target].matches('\n').count() {
        press(workspace, KeyCode::Down);
    }

    assert!(screen(workspace).contains(&format!("❯ {label}")));
    press(workspace, KeyCode::Enter);
}

#[test]
fn page_link_follows_the_displayed_edition_without_moving_the_note_caret() {
    let profile = Profile::new();
    let mut workspace = profile.workspace();
    open(&mut workspace, profile.paper(2));
    wait_for_reader_page(&mut workspace, 1);

    toggle_notes(&mut workspace);
    let before = "Observation λ\n".repeat(40);
    assert!(workspace.handle_paste(format!("{before}β tail")));
    press(&mut workspace, KeyCode::Home);
    press(&mut workspace, KeyCode::Right);
    run_note_action(&mut workspace, "Insert link to PDF page 1");

    prefix(&mut workspace, 'p');
    press(&mut workspace, KeyCode::Right);
    wait_for_reader_page(&mut workspace, 2);
    press_control(&mut workspace, 'j');
    let visible_rows = screen(&workspace).matches("Observation λ").count();
    assert!(visible_rows > 0);
    run_note_action(&mut workspace, "Go to PDF page 1");
    wait_for_reader_page(&mut workspace, 1);

    workspace.record_pdf_presentation();
    prefix(&mut workspace, 'p');
    for (key, page) in [('b', 2), ('f', 1)] {
        press(&mut workspace, KeyCode::Char(key));
        wait_for_reader_page(&mut workspace, page);
        workspace.record_pdf_presentation();
    }
    press_control(&mut workspace, 'j');

    assert_eq!(
        screen(&workspace).matches("Observation λ").count(),
        visible_rows
    );
    type_text(&mut workspace, "!");
    assert!(workspace.flush_notes_before_leaving());
    let link = "[arXiv astro-ph/0601001v2, p. 1](didakt://arxiv/astro-ph%2F0601001/v2?p=1)";
    let path = profile.notes_path(2);
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        format!("{before}β{link}! tail")
    );

    press_control(&mut workspace, 'u');
    press_control(&mut workspace, 'u');
    assert!(workspace.flush_notes_before_leaving());
    assert_eq!(fs::read_to_string(path).unwrap(), format!("{before}β tail"));
}

#[test]
fn page_link_preserves_vim_mode_and_undo() {
    let profile = Profile::with_wide_notes();
    let path = profile.notes_path(1);
    fs::write(&path, "tail").unwrap();

    let mut workspace = profile.workspace();
    open(&mut workspace, profile.paper(1));
    press(&mut workspace, KeyCode::Right);
    wait_for_reader_page(&mut workspace, 2);
    toggle_notes(&mut workspace);
    change_notes_mode(&mut workspace, KeyCode::Right);

    run_note_action(&mut workspace, "Insert link to PDF page 2");
    let normal = screen(&workspace);
    assert!(normal.contains("VIM NORMAL"));
    assert!(normal.contains("Cached reading paper, p. 2"), "{normal}");
    assert!(!normal.contains("didakt://"));

    prefix(&mut workspace, 'p');
    press(&mut workspace, KeyCode::Left);
    wait_for_reader_page(&mut workspace, 1);
    press_control(&mut workspace, 'j');
    run_note_action(&mut workspace, "Go to PDF page 2");
    wait_for_reader_page(&mut workspace, 2);

    type_text(&mut workspace, "u");
    assert!(workspace.flush_notes_before_leaving());
    assert_eq!(fs::read_to_string(path).unwrap(), "tail");

    type_text(&mut workspace, "iImportant!");
    run_note_action(&mut workspace, "Insert link to PDF page 2");
    assert!(screen(&workspace).contains("VIM INSERT"));
    run_note_action(&mut workspace, "Go to PDF page 2");
    assert!(workspace.flush_notes_before_leaving());
    assert!(
        fs::read_to_string(profile.notes_path(1))
            .unwrap()
            .starts_with("Important! [arXiv")
    );
}

#[test]
fn click_page_links_on_the_editing_line_and_rendered_lines_without_moving_the_caret() {
    let profile = Profile::with_wide_notes();
    let mut workspace = profile.workspace();
    open(&mut workspace, profile.paper(1));
    toggle_notes(&mut workspace);

    let text = concat!(
        "**First** [one](didakt://arxiv/astro-ph%2F0601001/v1?p=1)\n",
        "Next [two](didakt://arxiv/astro-ph%2F0601001/v1?p=2) tail"
    );
    assert!(workspace.handle_paste(text.to_owned()));
    let notes = screen(&workspace);
    assert!(notes.contains("Cached reading paper, p. 1"), "{notes}");
    assert!(notes.contains("Cached reading paper, p. 2"), "{notes}");
    assert!(!notes.contains("didakt://"));

    click_label(&mut workspace, "p. 2");
    wait_for_reader_page(&mut workspace, 2);
    click_label(&mut workspace, "p. 1");
    wait_for_reader_page(&mut workspace, 1);

    type_text(&mut workspace, "!");
    assert!(workspace.flush_notes_before_leaving());
    assert_eq!(
        fs::read_to_string(profile.notes_path(1)).unwrap(),
        format!("{text}!")
    );
}

#[test]
fn compact_page_link_click_reveals_the_pdf_and_preserves_a_vim_insert() {
    let profile = Profile::new();
    let mut paper = profile.paper(1);
    paper.title = "Calibration of deep sky observations across three instruments".into();
    let mut workspace = profile.workspace();
    open(&mut workspace, paper);
    toggle_notes(&mut workspace);
    change_notes_mode(&mut workspace, KeyCode::Right);

    type_text(&mut workspace, "i");
    let text = "Compare with the first survey [two](didakt://arxiv/astro-ph%2F0601001/v1?p=2)";
    assert!(workspace.handle_paste(text.to_owned()));
    let compact = Rect::new(0, 0, 58, 18);
    let notes = screen_at(&workspace, compact.width, compact.height);
    assert!(notes.contains("…"), "{notes}");
    assert!(!notes.contains("didakt://"));

    click_label_at(&mut workspace, "p. 2", compact);
    wait_for(&mut workspace, |app| {
        screen_at(app, compact.width, compact.height).contains("2/3")
    });

    press_control(&mut workspace, 'j');
    assert!(screen_at(&workspace, compact.width, compact.height).contains("VIM INSERT"));
    type_text(&mut workspace, "!");
    assert!(workspace.flush_notes_before_leaving());
    assert_eq!(
        fs::read_to_string(profile.notes_path(1)).unwrap(),
        format!("{text}!")
    );
}

#[test]
fn page_link_actions_ignore_invalid_or_unavailable_targets() {
    let profile = Profile::new();
    let mut workspace = profile.workspace();
    open(&mut workspace, profile.paper(1));
    toggle_notes(&mut workspace);

    for text in [
        "[missing page](didakt://arxiv/astro-ph%2F0601001/v1)",
        "[wrong edition](didakt://arxiv/astro-ph%2F0601001/v2?p=2)",
        "[outside](didakt://arxiv/astro-ph%2F0601001/v1?p=99)",
        "[invalid](didakt://arxiv/astro-ph%2F0601001/v1?p=0)",
        "`[code](didakt://arxiv/astro-ph%2F0601001/v1?p=2)`",
    ] {
        assert!(workspace.handle_paste(format!("\n{text}")));
        press(&mut workspace, KeyCode::Left);
        prefix(&mut workspace, 'a');
        let menu = screen(&workspace);
        assert!(menu.contains("Insert link to PDF page 1"));
        assert!(!menu.contains("Go to PDF page"), "{text}");
        press(&mut workspace, KeyCode::Esc);
        press(&mut workspace, KeyCode::End);
    }
}

#[test]
fn hybrid_notes_refresh_after_scrolling_pasting_and_undoing_outside_the_first_window() {
    const EDIT_ROW: usize = 80;

    let profile = Profile::new();
    let path = profile.notes_path(1);
    let source = (0..100)
        .map(|index| format!("## *Row {index:03}*\n"))
        .collect::<String>();
    fs::write(&path, &source).unwrap();

    let mut workspace = profile.workspace();
    open(&mut workspace, profile.paper(1));
    toggle_notes(&mut workspace);
    assert!(screen(&workspace).contains("## *Row 000*"));

    for _ in 0..EDIT_ROW {
        press(&mut workspace, KeyCode::Down);
    }

    assert!(screen_at(&workspace, 100, 20).contains("## *Row 080*"));

    assert!(workspace.handle_paste("**Edited**\n".into()));
    let edited = screen_at(&workspace, 100, 20);
    assert!(edited.contains("Edited"));
    assert!(edited.contains("## *Row 080*"));

    press_control(&mut workspace, 'u');
    press(&mut workspace, KeyCode::Up);
    let restored = screen_at(&workspace, 100, 20);
    assert!(!restored.contains("Edited"));
    assert!(restored.contains("## *Row 079*"));
    assert!(restored.contains("## Row 080"));

    for _ in 0..EDIT_ROW - 1 {
        press(&mut workspace, KeyCode::Up);
    }

    assert!(screen(&workspace).contains("## *Row 000*"));

    assert!(workspace.flush_notes_before_leaving());
    assert_eq!(fs::read_to_string(path).unwrap(), source);
}

#[test]
fn vim_insert_cursor_tracks_wrapped_text_and_hides_outside_insert() {
    let profile = Profile::new();
    let source = format!("{}λ\n", "survey ".repeat(25));
    fs::write(profile.notes_path(1), source).unwrap();

    let mut workspace = profile.workspace();
    open(&mut workspace, profile.paper(1));
    toggle_notes(&mut workspace);
    change_notes_mode(&mut workspace, KeyCode::Right);

    let mut terminal = Terminal::new(TestBackend::new(60, 16)).unwrap();
    let mut render = |workspace: &Workspace| {
        terminal.draw(|frame| workspace.draw(frame)).unwrap();
        let backend = terminal.backend();
        assert_eq!(backend.cursor_visible(), workspace.vim_insert_cursor());
        backend.clone()
    };

    type_text(&mut workspace, "$");
    let normal = render(&workspace);
    assert!(!normal.cursor_visible());
    let block = normal
        .buffer()
        .content()
        .iter()
        .find(|cell| cell.symbol() == "λ")
        .unwrap();
    assert_eq!(block.bg, didakt::theme::FOCUS);

    type_text(&mut workspace, "i");
    let insert = render(&workspace);
    assert!(insert.cursor_visible());
    let caret = &insert.buffer()[insert.cursor_position()];
    assert_eq!(caret.symbol(), "λ");
    assert_eq!(caret.fg, didakt::theme::GREEN);
    assert!(caret.modifier.contains(Modifier::UNDERLINED));

    prefix(&mut workspace, 's');
    assert!(!render(&workspace).cursor_visible());
    press(&mut workspace, KeyCode::Esc);
    assert!(render(&workspace).cursor_visible());

    press(&mut workspace, KeyCode::Esc);
    type_text(&mut workspace, "v");
    assert!(!render(&workspace).cursor_visible());

    press(&mut workspace, KeyCode::Esc);
    type_text(&mut workspace, "ji");
    let blank = render(&workspace);
    assert!(blank.cursor_visible());
    assert_eq!(blank.buffer()[blank.cursor_position()].symbol(), " ");

    change_notes_mode(&mut workspace, KeyCode::Left);
    assert!(!render(&workspace).cursor_visible());
}

#[test]
fn vim_escape_in_reader_notes_keeps_focus_until_tab_or_a_pdf_click() {
    let profile = Profile::new();
    let path = profile.notes_path(1);
    fs::write(&path, "draft").unwrap();

    let mut workspace = profile.workspace();
    open(&mut workspace, profile.paper(1));
    toggle_notes(&mut workspace);
    change_notes_mode(&mut workspace, KeyCode::Right);

    type_text(&mut workspace, "A saved");
    press(&mut workspace, KeyCode::Esc);
    for (width, height) in [(144, 43), (58, 18)] {
        let normal = screen_at(&workspace, width, height);
        assert!(normal.contains("VIM NORMAL"), "{normal}");
        if width == 58 {
            assert!(!normal.contains("Back"), "{normal}");
            assert!(normal.contains("Ctrl+x p"), "{normal}");
        }

        press(&mut workspace, KeyCode::Esc);
        press(&mut workspace, KeyCode::Esc);
        assert!(workspace.active_document().is_some());

        type_text(&mut workspace, "v");
        assert!(screen_at(&workspace, width, height).contains("VIM VISUAL"));
        press(&mut workspace, KeyCode::Esc);
    }

    press(&mut workspace, KeyCode::Tab);
    assert!(workspace.active_document().is_some());
    assert!(!screen_at(&workspace, 58, 18).contains("VIM NORMAL"));
    prefix(&mut workspace, '2');
    type_text(&mut workspace, "A!");
    press(&mut workspace, KeyCode::Esc);

    click_label(&mut workspace, "1/3");
    press(&mut workspace, KeyCode::Right);
    wait_for_reader_page(&mut workspace, 2);
    press(&mut workspace, KeyCode::Esc);
    assert!(workspace.active_document().is_none());
    assert_eq!(fs::read_to_string(path).unwrap(), "draft saved!");
}

#[test]
fn vim_escape_in_all_notes_returns_to_the_edited_note_after_sorting() {
    let profile = Profile::new();
    let path = profile.notes_path(1);
    fs::write(&path, "First finding").unwrap();
    let older = fs::File::options().write(true).open(&path).unwrap();
    older.set_modified(std::time::UNIX_EPOCH).unwrap();
    fs::write(profile.notes_path(2), "Second finding").unwrap();

    let mut workspace = profile.workspace();
    open_all_notes(&mut workspace);
    press(&mut workspace, KeyCode::Down);
    press(&mut workspace, KeyCode::Enter);
    change_notes_mode(&mut workspace, KeyCode::Right);

    type_text(&mut workspace, "iUpdated ");
    press(&mut workspace, KeyCode::Esc);
    assert!(screen(&workspace).contains("VIM NORMAL"));

    for command in ["v", "d", "/finding"] {
        type_text(&mut workspace, command);
        press(&mut workspace, KeyCode::Esc);
        assert!(screen(&workspace).contains("VIM NORMAL"));
    }

    press(&mut workspace, KeyCode::Esc);
    wait_for_text(&mut workspace, "All types");
    assert_eq!(fs::read_to_string(path).unwrap(), "Updated First finding");

    press(&mut workspace, KeyCode::Enter);
    let reopened = screen(&workspace);
    assert!(reopened.contains("VIM NORMAL"), "{reopened}");
    assert!(reopened.contains("Updated First finding"), "{reopened}");
}

#[test]
fn vim_routes_search_changes_and_undo_through_the_paper_draft() {
    let profile = Profile::new();
    let path = profile.notes_path(1);
    let original = "survey one\nsurvey two\nend";
    fs::write(&path, original).unwrap();

    let mut workspace = profile.workspace();
    open(&mut workspace, profile.paper(1));
    toggle_notes(&mut workspace);
    change_notes_mode(&mut workspace, KeyCode::Right);

    type_text(&mut workspace, "/");
    assert!(workspace.handle_paste("two".into()));
    assert!(screen(&workspace).contains("/two"));
    press(&mut workspace, KeyCode::Enter);
    type_text(&mut workspace, "ciwβ");
    press(&mut workspace, KeyCode::Esc);
    type_text(&mut workspace, "k.");
    assert!(workspace.flush_notes_before_leaving());
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "survey β\nsurvey β\nend"
    );

    type_text(&mut workspace, "2u");
    assert!(workspace.flush_notes_before_leaving());
    assert_eq!(fs::read_to_string(&path).unwrap(), original);

    press_control(&mut workspace, 'r');
    press_control(&mut workspace, 'd');
    assert!(screen(&workspace).contains("VIM NORMAL"));
    assert!(workspace.flush_notes_before_leaving());
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "survey one\nsurvey β\nend"
    );

    type_text(&mut workspace, "ggd");
    press(&mut workspace, KeyCode::Esc);
    type_text(&mut workspace, "Vj");
    assert!(screen(&workspace).contains("VIM V-LINE"));
    change_notes_mode(&mut workspace, KeyCode::Left);
    type_text(&mut workspace, "dd");
    assert!(workspace.flush_notes_before_leaving());
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "survey one\nddsurvey β\nend"
    );
}

#[test]
fn standard_notes_type_directly_and_preserve_source_bytes_through_undo() {
    let profile = Profile::new();
    let path = profile.notes_path(1);
    let markdown = "# Methods\r\n\r\n**Control** [PDF p. 2]  \r\n";
    fs::write(&path, markdown).unwrap();
    let mut workspace = profile.workspace();
    open(&mut workspace, profile.paper(1));
    toggle_notes(&mut workspace);

    let notes = screen(&workspace);
    assert!(notes.contains("Control [PDF p. 2]"), "{notes}");
    assert!(!notes.contains("**Control**"), "{notes}");
    assert!(!notes.contains("VIM "));
    assert!(!notes.contains("Ctrl+L  Preview"));

    press(&mut workspace, KeyCode::Right);
    type_text(&mut workspace, "ij");
    assert!(screen(&workspace).contains("#ij Methods"));
    assert!(!screen(&workspace).contains("❯ Bookmark"));

    press_control(&mut workspace, 'u');
    press_control(&mut workspace, 'u');
    assert!(screen(&workspace).contains("# Methods"));
    assert!(workspace.flush_notes_before_leaving());
    assert_eq!(fs::read_to_string(&path).unwrap(), markdown);
}

#[test]
fn plain_vertical_navigation_ends_a_standard_selection_before_typing() {
    let profile = Profile::new();
    let path = profile.notes_path(1);
    fs::write(&path, "first\nsecond\nthird").unwrap();

    let mut workspace = profile.workspace();
    open(&mut workspace, profile.paper(1));
    toggle_notes(&mut workspace);
    screen_at(&workspace, 120, 28);

    let extend = KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT);
    assert_eq!(workspace.handle_key(extend), ControlFlow::Continue(()));
    press(&mut workspace, KeyCode::Down);
    press(&mut workspace, KeyCode::Char('!'));

    assert!(workspace.flush_notes_before_leaving());
    assert_eq!(fs::read_to_string(&path).unwrap(), "first\nsecond\n!third");
}

#[test]
fn notes_tab_preserves_selected_text_and_accepts_shift_tab_as_a_modifier() {
    let profile = Profile::new();
    let path = profile.notes_path(1);
    let markdown = "- Parent\n- 子λ";
    fs::write(&path, markdown).unwrap();

    let mut workspace = profile.workspace();
    open(&mut workspace, profile.paper(1));
    toggle_notes(&mut workspace);
    press(&mut workspace, KeyCode::Down);
    press(&mut workspace, KeyCode::End);

    let select_left = KeyEvent::new(KeyCode::Left, KeyModifiers::SHIFT);
    assert_eq!(workspace.handle_key(select_left), ControlFlow::Continue(()));
    press(&mut workspace, KeyCode::Tab);
    assert!(workspace.flush_notes_before_leaving());
    assert_eq!(fs::read_to_string(&path).unwrap(), "- Parent\n    - 子λ");

    let shift_tab = KeyEvent::new(KeyCode::Tab, KeyModifiers::SHIFT);
    assert_eq!(workspace.handle_key(shift_tab), ControlFlow::Continue(()));
    assert!(workspace.flush_notes_before_leaving());
    assert_eq!(fs::read_to_string(&path).unwrap(), markdown);
}

#[test]
fn conflict_keeps_the_draft_and_prevents_switching_papers() {
    let profile = Profile::new();
    let path = profile.notes_path(1);
    fs::write(&path, "# Original").unwrap();
    let mut workspace = profile.workspace();
    open(&mut workspace, profile.paper(1));
    toggle_notes(&mut workspace);

    fs::write(&path, "# External edit").unwrap();
    workspace.handle_paste("Draft ".into());
    let next_paper = profile.paper(2);
    workspace.open(next_paper.clone());
    wait_for_document(&mut workspace, &profile.paper(1).id);

    let view = screen_at(&workspace, 48, 12);
    assert!(view.contains("notes changed on"), "{view}");
    assert!(view.contains("disk"), "{view}");
    assert!(view.contains("Draft # Original"), "{view}");
    assert_eq!(fs::read_to_string(&path).unwrap(), "# External edit");
    assert!(!profile.notes_path(2).exists());

    prefix(&mut workspace, 'y');
    assert!(screen(&workspace).contains("Draft kept"));
    let recovery = fs::read_dir(profile.library_dir().join("notes"))
        .unwrap()
        .filter_map(Result::ok)
        .find(|file| {
            file.file_name()
                .to_string_lossy()
                .starts_with(".didakt-notes-")
        })
        .expect("notes recovery copy");
    assert_eq!(
        fs::read_to_string(recovery.path()).unwrap(),
        "Draft # Original"
    );

    open(&mut workspace, next_paper);
    assert_eq!(fs::read_to_string(&path).unwrap(), "# External edit");
}

#[test]
fn recovered_draft_from_another_window_previews_and_exports_without_replacing_either_edition() {
    let profile = Profile::new();
    let first = profile.notes_path(1);
    let second = profile.notes_path(2);
    fs::write(&first, "Original").unwrap();
    fs::write(&second, "Other edition").unwrap();

    let mut local = profile.workspace();
    let mut other = profile.workspace();
    for window in [&mut local, &mut other] {
        open(window, profile.paper(1));
        toggle_notes(window);
    }

    other.handle_paste("External ".into());
    other.finish_notes().unwrap();
    assert_eq!(fs::read_to_string(&first).unwrap(), "External Original");

    local.handle_paste("Local ".into());
    wait_for_text(&mut local, "Keep a copy");
    assert!(!screen(&local).contains("Retry"));
    prefix(&mut local, 'y');
    assert!(screen(&local).contains("Draft kept in All notes"));
    drop(local);
    drop(other);

    let mut reopened = profile.workspace();
    open_all_notes(&mut reopened);
    wait_for_text(&mut reopened, "Recovered draft");
    press(&mut reopened, KeyCode::Char('/'));
    type_text(&mut reopened, "Local");
    press(&mut reopened, KeyCode::Enter);
    press(&mut reopened, KeyCode::Enter);

    let preview = screen_at(&reopened, 58, 18);
    assert!(preview.contains("Local Original"), "{preview}");
    assert!(preview.contains("Export copy"), "{preview}");

    press(&mut reopened, KeyCode::Char('e'));
    let export = profile.0.path().join("local.md");
    enter_export_path(&mut reopened, &export);
    assert_eq!(fs::read_to_string(export).unwrap(), "Local Original");
    assert_eq!(fs::read_to_string(first).unwrap(), "External Original");
    assert_eq!(fs::read_to_string(second).unwrap(), "Other edition");
}

#[test]
fn all_notes_keeps_a_copy_when_the_notes_directory_is_blocked() {
    let profile = Profile::new();
    let path = profile.notes_path(1);
    fs::write(&path, "Original").unwrap();

    let mut workspace = profile.workspace();
    open_all_notes(&mut workspace);
    wait_for_text(&mut workspace, "Original");
    press(&mut workspace, KeyCode::Enter);

    let notes = profile.library_dir().join("notes");
    let backup = profile.library_dir().join("backup");
    fs::rename(&notes, &backup).unwrap();
    fs::write(&notes, "Unrelated file").unwrap();

    workspace.handle_paste("Local ".into());
    wait_for_text(&mut workspace, "Could not save notes");
    prefix(&mut workspace, 'a');
    assert!(screen(&workspace).contains("Keep a copy"));
    press(&mut workspace, KeyCode::Enter);
    wait_for_text(&mut workspace, "Draft kept in All notes");
    drop(workspace);

    let mut reopened = profile.workspace();
    open_all_notes(&mut reopened);
    wait_for_text(&mut reopened, "Recovered draft");
    assert!(screen(&reopened).contains("Local Original"));
    assert_eq!(fs::read_to_string(notes).unwrap(), "Unrelated file");

    let original = backup.join(path.file_name().unwrap());
    assert_eq!(fs::read_to_string(original).unwrap(), "Original");
}

#[test]
fn all_notes_ignores_lookalike_files_and_directories_during_recovery() {
    let profile = Profile::new();
    let notes = profile.library_dir().join("notes");
    let unrelated = notes.join(".didakt-notes-astro-ph_0601001v1.backup.md");
    let directory = notes.join(".didakt-notes-astro-ph_0601001v1.draft-folder.md");
    fs::write(&unrelated, "Private backup").unwrap();
    fs::create_dir(&directory).unwrap();
    fs::write(profile.notes_path(1), "Ordinary note").unwrap();

    let mut workspace = profile.workspace();
    open_all_notes(&mut workspace);
    wait_for_text(&mut workspace, "Ordinary note");
    let list = screen(&workspace);
    assert!(!list.contains("Recovered draft"), "{list}");
    assert!(!list.contains("Could not read draft"), "{list}");
    assert_eq!(fs::read_to_string(unrelated).unwrap(), "Private backup");
    assert!(directory.is_dir());
}

#[test]
fn all_notes_warns_about_a_damaged_draft_without_hiding_valid_copies() {
    let profile = Profile::new();
    let notes = profile.library_dir().join("notes");
    let damaged = notes.join(".didakt-notes-astro-ph_0601001v1.draft-bad.md");
    fs::write(&damaged, [0xff]).unwrap();
    fs::write(
        notes.join(".didakt-notes-astro-ph_0601001v1.draft-good.md"),
        "Recovered observation",
    )
    .unwrap();

    let mut workspace = profile.workspace();
    open_all_notes(&mut workspace);
    wait_for_text(&mut workspace, "Could not read draft");
    let list = screen(&workspace);
    assert!(list.contains("Recovered observation"), "{list}");
    assert_eq!(fs::read(damaged).unwrap(), [0xff]);
}

#[test]
fn retry_after_keeping_a_copy_preserves_a_new_external_edit() {
    let profile = Profile::with_wide_notes();
    let path = profile.notes_path(1);
    fs::write(&path, "Original").unwrap();
    let mut workspace = profile.workspace();
    open(&mut workspace, profile.paper(1));
    toggle_notes(&mut workspace);

    let lock = fs::File::create(path.with_file_name(".notes.lock")).unwrap();
    lock.try_lock().unwrap();
    workspace.handle_paste("Local ".into());
    wait_for_text(&mut workspace, "notes are locked");
    prefix(&mut workspace, 'a');
    assert!(screen(&workspace).contains("Keep a copy"));
    press(&mut workspace, KeyCode::Enter);
    wait_for_text(&mut workspace, "Draft kept in All notes");
    assert!(screen(&workspace).contains("Retry"));

    fs::write(&path, "External").unwrap();
    lock.unlock().unwrap();
    prefix(&mut workspace, 'b');
    let recovered = screen(&workspace);
    assert!(recovered.contains("Draft kept in All notes"), "{recovered}");
    assert!(!recovered.contains("Retry"), "{recovered}");
    assert_eq!(fs::read_to_string(path).unwrap(), "External");

    let mut reopened = profile.workspace();
    open_all_notes(&mut reopened);
    wait_for_text(&mut reopened, "Recovered draft");
    assert!(screen(&reopened).contains("Local Original"));
}

#[test]
fn note_pending_and_retry_acknowledge_only_the_successful_write() {
    let profile = Profile::with_wide_notes();
    let path = profile.notes_path(1);
    let mut workspace = profile.workspace();
    open(&mut workspace, profile.paper(1));
    toggle_notes(&mut workspace);

    let lock = fs::File::create(path.with_file_name(".notes.lock")).unwrap();
    lock.try_lock().unwrap();
    workspace.handle_paste("First observation".into());
    assert!(screen(&workspace).contains("Note pending"));
    assert!(!path.exists());

    wait_for_text(&mut workspace, "notes are locked");
    let failed = screen_at(&workspace, 58, 18);
    assert!(failed.contains("Retry"), "{failed}");
    assert!(failed.contains("First observation"), "{failed}");
    assert!(!failed.contains("Note saved"));
    assert!(!path.exists());

    // Concurrent PDF workers can inherit the descriptor before exec.
    lock.unlock().unwrap();
    prefix(&mut workspace, 'b');
    let saved = screen(&workspace);
    assert!(saved.contains("Note saved"), "{saved}");
    assert_eq!(fs::read_to_string(path).unwrap(), "First observation");
}

#[test]
fn very_short_notes_keep_the_active_draft_visible() {
    let profile = Profile::new();
    let mut workspace = profile.workspace();
    open(&mut workspace, profile.paper(1));
    toggle_notes(&mut workspace);

    assert!(workspace.handle_paste("# Visible draft".into()));
    let editor = screen_at(&workspace, 48, 5);
    assert!(editor.contains("# Visible draft"), "{editor}");
}

#[test]
fn forced_terminal_cleanup_keeps_a_recovery_copy_if_the_sidecar_changed() {
    let profile = Profile::new();
    let path = profile.notes_path(1);
    fs::write(&path, "Original").unwrap();
    let mut workspace = profile.workspace();
    open(&mut workspace, profile.paper(1));
    toggle_notes(&mut workspace);

    assert!(workspace.handle_paste("Local draft ".into()));
    fs::write(&path, "External edit").unwrap();
    let error = workspace.finish_notes().unwrap_err().to_string();

    let (_, recovery_path) = error.rsplit_once("Draft kept at ").expect(&error);
    assert_eq!(
        fs::read_to_string(recovery_path).unwrap(),
        "Local draft Original"
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), "External edit");
}

#[test]
fn toggling_notes_preserves_the_chat_draft_and_a_reply_that_finishes_while_hidden() {
    let profile = Profile::new();
    let (requests, replies) = mpsc::channel();
    let mut workspace = profile
        .workspace()
        .with_assistant_transport(HeldReply(requests));
    open(&mut workspace, profile.paper(1));
    press(&mut workspace, KeyCode::Tab);
    type_text(&mut workspace, "Existing question");

    toggle_notes(&mut workspace);
    toggle_notes(&mut workspace);
    assert!(screen(&workspace).contains("Existing question"));

    wait_for(&mut workspace, |workspace| {
        workspace
            .active_document()
            .is_some_and(|(_, document, _)| document.ready_pages().is_some())
    });
    press(&mut workspace, KeyCode::Enter);
    let (question, reply) = replies.recv_timeout(TIMEOUT).unwrap();
    assert_eq!(question, "Existing question");
    toggle_notes(&mut workspace);

    reply
        .send(Answer {
            passages: vec![Passage {
                text: "Reply while hidden".into(),
                pages: vec![1],
            }],
            evidence_limit: String::new(),
        })
        .unwrap();
    workspace.poll();
    assert!(screen(&workspace).contains("AI Chat | Notes"));
    assert!(!screen(&workspace).contains("Reply while hidden"));

    toggle_notes(&mut workspace);
    wait_for(&mut workspace, |workspace| {
        screen(workspace).contains("Reply while hidden")
    });
    assert!(replies.try_recv().is_err());
}

struct HeldReply(mpsc::Sender<(String, oneshot::Sender<Answer>)>);

impl AssistantTransport for HeldReply {
    fn answer<'a>(&'a self, prompt: &'a AssistantPrompt) -> AnswerFuture<'a> {
        Box::pin(async move {
            let input: serde_json::Value = serde_json::from_str(&prompt.input).unwrap();
            let question = input["question"].as_str().unwrap().to_owned();
            let (reply, response) = oneshot::channel();
            self.0.send((question, reply)).unwrap();

            Ok(response.await.unwrap())
        })
    }
}

#[test]
fn first_notes_access_transfers_all_editions_without_startup_writes() {
    let profile = Profile::new();
    let library = profile.library_dir();
    let cache = profile.cache_dir();
    let saved = profile.paper(1);
    let other = profile.paper(2);
    Library::new(library.clone())
        .save(saved.clone(), ReadingPosition::default())
        .unwrap();

    let first = profile.pdf_path(1).with_extension("notes.md");
    let second = profile.pdf_path(2).with_extension("notes.md");
    let original = "# Exact edition\r\n\r\n[PDF p. 2] λ  \r\n";
    fs::write(&first, original).unwrap();
    fs::write(&second, "Unbookmarked").unwrap();
    fs::remove_file(profile.pdf_path(2)).unwrap();
    fs::write(cache.join("2501.01234v3.notes.md"), " \n").unwrap();
    fs::write(cache.join(".didakt-notes-recovery.md"), "Separate draft").unwrap();

    let mut workspace = profile.workspace();
    open(&mut workspace, saved.clone());
    let store = PaperNotes::with_profile(&library, &cache);
    let expected = [saved.id.clone(), other.id.clone()].into_iter().collect();
    assert_eq!(store.ids().unwrap(), expected);
    assert_eq!(fs::read_dir(library.join("notes")).unwrap().count(), 0);

    toggle_notes(&mut workspace);
    assert!(screen(&workspace).contains("Exact edition"));
    assert_eq!(fs::read_to_string(&first).unwrap(), original);
    assert_eq!(fs::read_to_string(profile.notes_path(1)).unwrap(), original);
    let modified = fs::metadata(&first).unwrap().modified().unwrap();
    assert_eq!(
        fs::metadata(profile.notes_path(1))
            .unwrap()
            .modified()
            .unwrap(),
        modified
    );

    drop(workspace);
    fs::remove_dir_all(&cache).unwrap();
    let restarted = PaperNotes::with_profile(&library, &cache);
    let notes = restarted.list().unwrap();
    assert_eq!(notes.len(), 2);
    assert!(
        notes
            .iter()
            .any(|note| note.paper == saved && note.markdown == original)
    );
    let orphan = notes.iter().find(|note| note.paper.id == other.id).unwrap();
    assert_eq!(orphan.paper.title, other.id.to_string());
    assert_eq!(orphan.markdown, "Unbookmarked");
    assert_eq!(Library::new(library).load().unwrap().entries().len(), 1);
}

#[test]
fn transfer_retains_both_conflicting_versions_and_never_replays_the_cache() {
    let profile = Profile::new();
    let paper = profile.paper(1);
    let sidecar = profile.pdf_path(1).with_extension("notes.md");
    fs::write(&sidecar, "Original sidecar").unwrap();
    fs::write(profile.notes_path(1), "Independent edit").unwrap();

    let store = PaperNotes::with_profile(&profile.library_dir(), &profile.cache_dir());
    assert_eq!(store.read(&paper.id).unwrap().unwrap(), "Independent edit");
    let (_, warnings) = store.list_with_warnings().unwrap();
    assert!(
        warnings
            .iter()
            .any(|warning| warning.contains("notes/conflicts"))
    );
    assert_eq!(fs::read_to_string(&sidecar).unwrap(), "Original sidecar");

    let conflict = profile
        .library_dir()
        .join("notes/conflicts/astro-ph_0601001v1.notes.md");
    assert_eq!(fs::read_to_string(&conflict).unwrap(), "Original sidecar");
    let mut workspace = profile.workspace();
    open(&mut workspace, paper);
    toggle_notes(&mut workspace);
    assert!(screen(&workspace).contains("Conflicting copy"));
    assert!(screen(&workspace).contains("Independent edit"));
    drop(workspace);

    fs::write(&sidecar, "Later cache edit").unwrap();
    fs::write(profile.notes_path(1), "New writing").unwrap();
    let restarted = PaperNotes::with_profile(&profile.library_dir(), &profile.cache_dir());
    assert_eq!(restarted.list().unwrap()[0].markdown, "New writing");
    assert_eq!(fs::read_to_string(conflict).unwrap(), "Original sidecar");
}

#[test]
fn note_metadata_loads_large_abstracts_and_rejects_a_different_edition() {
    let profile = Profile::new();
    let store = PaperNotes::with_profile(&profile.library_dir(), &profile.cache_dir());
    let mut paper = profile.paper(1);
    let other_edition = profile.paper(2).id;
    paper.summary = "遠い銀河".repeat(1024);
    let metadata = serde_json::to_vec(&paper).unwrap();

    for version in [1, 2] {
        let path = profile.notes_path(version);
        fs::write(&path, format!("Notes for edition {version}")).unwrap();
        fs::write(path.with_extension("json"), &metadata).unwrap();
    }

    let (mut notes, warnings) = store.list_with_warnings().unwrap();
    notes.sort_by_key(|note| note.paper.id.version());

    assert_eq!(notes.len(), 2);
    assert_eq!(notes[0].paper, paper);
    assert_eq!(notes[1].paper.id, other_edition);
    assert_eq!(notes[1].markdown, "Notes for edition 2");
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].contains("0601001v2"));
}

#[test]
fn damaged_notes_and_metadata_do_not_hide_other_editions() {
    let profile = Profile::new();
    let store = PaperNotes::with_profile(&profile.library_dir(), &profile.cache_dir());
    let metadata = profile.notes_path(1).with_extension("json");
    fs::write(&metadata, "{broken").unwrap();
    fs::write(profile.notes_path(1), "Keep the Markdown").unwrap();
    let invalid = profile.pdf_path(2).with_extension("notes.md");
    let invalid_utf8 = b"broken\xff";
    fs::write(&invalid, invalid_utf8).unwrap();
    fs::write(profile.notes_path(3), "Still readable").unwrap();

    let (notes, warnings) = store.list_with_warnings().unwrap();
    assert_eq!(notes.len(), 2);
    assert_eq!(store.list().unwrap().len(), 2);
    assert_eq!(store.ids().unwrap().len(), 2);
    assert!(warnings.iter().any(|warning| warning.contains("0601001v1")));
    assert!(warnings.iter().any(|warning| warning.contains("0601001v2")));
    assert_eq!(fs::read(&invalid).unwrap(), invalid_utf8);
    assert_eq!(fs::read(profile.notes_path(2)).unwrap(), invalid_utf8);
    assert_eq!(fs::read_to_string(metadata).unwrap(), "{broken");
}

#[test]
fn writing_survives_project_unlink_archive_and_unbookmark() {
    let profile = Profile::new();
    let paper = profile.paper(1);
    let library = profile.library_dir();
    Library::new(library.clone())
        .save(paper.clone(), ReadingPosition::default())
        .unwrap();

    let research = ResearchStore::new(library.clone());
    let create = |name: &str| {
        research
            .apply_project(ProjectCommand::Create {
                name: name.into(),
                papers: vec![paper.id.clone()],
            })
            .unwrap()
            .id
    };
    let first = create("Survey");
    let second = create("Replication");

    let mut workspace = profile.workspace();
    open(&mut workspace, paper.clone());
    toggle_notes(&mut workspace);
    assert!(workspace.handle_paste("Evidence [PDF p. 2]".into()));
    wait_for(&mut workspace, |_| profile.notes_path(1).exists());
    drop(workspace);

    research
        .apply_project(ProjectCommand::Remove {
            id: first,
            paper: paper.id.clone(),
        })
        .unwrap();
    research
        .apply_project(ProjectCommand::Archive(second))
        .unwrap();
    research.unlink_saved(&paper.id).unwrap();
    fs::remove_dir_all(profile.cache_dir()).unwrap();

    let notes = PaperNotes::new(&library).list().unwrap();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].paper, paper);
    assert_eq!(notes[0].markdown, "Evidence [PDF p. 2]");
    assert!(Library::new(library).load().unwrap().entries().is_empty());
}

#[test]
fn nested_browse_keeps_both_readers_bound_to_the_same_notes_directory() {
    let profile = Profile::new();
    let mut workspace = profile.workspace();
    let first = profile.paper(1);
    let next = profile.paper(2);
    open(&mut workspace, first.clone());
    toggle_notes(&mut workspace);
    assert!(workspace.handle_paste("First edition".into()));

    prefix(&mut workspace, 'p');
    press_control(&mut workspace, 'd');
    press(&mut workspace, KeyCode::Char('/'));
    assert!(workspace.handle_paste("revision".into()));
    press(&mut workspace, KeyCode::Enter);
    let query = workspace.take_discovery_update().unwrap();
    assert!(workspace.finish_discovery(Completion {
        generation: query.generation,
        result: Ok(FeedResults::Papers(vec![next.clone()])),
    }));
    press(&mut workspace, KeyCode::Enter);
    wait_for_document(&mut workspace, &next.id);

    press_control(&mut workspace, 'j');
    assert!(workspace.handle_paste("Second edition".into()));
    press(&mut workspace, KeyCode::Esc);
    press(&mut workspace, KeyCode::Esc);
    wait_for_document(&mut workspace, &first.id);

    assert!(screen(&workspace).contains("First edition"));
    assert_eq!(
        fs::read_to_string(profile.notes_path(1)).unwrap(),
        "First edition"
    );
    assert_eq!(
        fs::read_to_string(profile.notes_path(2)).unwrap(),
        "Second edition"
    );
}

fn open_all_notes(workspace: &mut Workspace) {
    prefix(workspace, 'r');
    press(workspace, KeyCode::Home);
    press(workspace, KeyCode::Down);
    press(workspace, KeyCode::Down);
    press(workspace, KeyCode::Enter);
    wait_for(workspace, |app| screen(app).contains("All types"));
}

#[test]
fn compact_tree_hides_all_notes_shortcuts_and_their_mouse_targets() {
    let profile = Profile::new();
    fs::write(profile.notes_path(1), "Survey findings").unwrap();
    let mut workspace = profile.workspace();
    open_all_notes(&mut workspace);

    let area = Rect::new(0, 0, 58, 18);
    let notes = screen_at(&workspace, area.width, area.height);
    assert!(notes.contains("Edit"), "{notes}");

    press(&mut workspace, KeyCode::Esc);
    press(&mut workspace, KeyCode::Home);
    let tree = screen_at(&workspace, area.width, area.height);
    assert!(!tree.contains("Edit"), "{tree}");
    assert!(!tree.contains("p  Paper"), "{tree}");

    // Click the former Edit button on the row immediately above the status bar.
    let click = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 11,
        row: area.bottom() - 2,
        modifiers: KeyModifiers::NONE,
    };
    workspace.handle_mouse(click, area);
    press(&mut workspace, KeyCode::Char('p'));
    assert_eq!(screen_at(&workspace, area.width, area.height), tree);

    press(&mut workspace, KeyCode::Enter);
    let saved = screen_at(&workspace, area.width, area.height);
    assert!(saved.contains("Show tree"), "{saved}");
    assert!(saved.contains("Saved papers"), "{saved}");
}

#[test]
fn all_notes_enter_without_a_selection_keeps_the_empty_list() {
    let profile = Profile::new();
    let mut workspace = profile.workspace();
    open_all_notes(&mut workspace);

    press(&mut workspace, KeyCode::Enter);
    assert!(!workspace.handle_paste("ignored".into()));
    let empty = screen(&workspace);
    assert!(empty.contains("No notes yet"));
    assert!(empty.contains("Browse papers"));
    assert!(empty.contains("Enter  Edit"));

    for key in ['/', 't', 's', 'r', 'f', 'p', 'o'] {
        press(&mut workspace, KeyCode::Char(key));
        assert_eq!(screen(&workspace), empty, "empty notes key {key}");
    }

    press(&mut workspace, KeyCode::Char('b'));
    wait_for_text(&mut workspace, "Suggested searches");
    press(&mut workspace, KeyCode::Esc);
    wait_for_text(&mut workspace, "No notes yet");
    press(&mut workspace, KeyCode::Char('n'));
    wait_for_text(&mut workspace, "Project name");
}

#[test]
fn all_notes_enter_without_selection_leaves_writing_on_the_open_paper_explicit() {
    let profile = Profile::new();
    let mut workspace = profile.workspace();
    open(&mut workspace, profile.paper(1));
    open_all_notes(&mut workspace);

    press(&mut workspace, KeyCode::Enter);
    assert!(!workspace.handle_paste("ignored".into()));
    let empty = screen(&workspace);
    assert!(empty.contains("Write a note"), "{empty}");
    assert!(empty.contains("Cached reading paper"), "{empty}");
    assert!(!empty.contains("New project"), "{empty}");

    press(&mut workspace, KeyCode::Char('n'));
    assert!(workspace.handle_paste("A first observation".into()));
    press(&mut workspace, KeyCode::Esc);
    wait_for_text(&mut workspace, "A first observation");
    assert_eq!(
        fs::read_to_string(profile.notes_path(1)).unwrap(),
        "A first observation"
    );
}

#[test]
fn all_notes_enter_edits_the_selected_source_and_escape_restores_preview() {
    let profile = Profile::new();
    let path = profile.notes_path(1);
    let original = "First line that wraps across several rows in compact terminals\nLast line";
    fs::write(&path, original).unwrap();

    // Select the older note so autosave moves it to the top of the list.
    let older_note = fs::File::options().write(true).open(&path).unwrap();
    older_note.set_modified(std::time::UNIX_EPOCH).unwrap();
    fs::write(profile.notes_path(2), "Another note").unwrap();

    let mut workspace = profile.workspace();
    open_all_notes(&mut workspace);
    press(&mut workspace, KeyCode::Down);
    assert!(screen(&workspace).contains("Last line"));
    assert!(!workspace.handle_paste("ignored".into()));
    assert!(!screen(&workspace).contains("2 Last line"));

    press(&mut workspace, KeyCode::Enter);
    for width in [58, 124] {
        let editing = screen_at(&workspace, width, 18);
        assert!(editing.contains("1 First line"), "{editing}");
        assert!(editing.contains("2 Last line"), "{editing}");
    }
    assert_eq!(fs::read_to_string(&path).unwrap(), original);

    press(&mut workspace, KeyCode::Char('e'));
    let updated = format!("e{original}");
    wait_for(&mut workspace, |_| {
        fs::read_to_string(&path).unwrap() == updated
    });

    press(&mut workspace, KeyCode::Esc);
    wait_for(&mut workspace, |app| screen(app).contains("Last line"));
    assert!(!workspace.handle_paste("ignored".into()));
    assert!(!screen(&workspace).contains("2 Last line"));

    drop(workspace);
    let mut reopened = profile.workspace();
    open_all_notes(&mut reopened);
    press(&mut reopened, KeyCode::Enter);
    assert!(screen(&reopened).contains("1 eFirst line"));
}

#[test]
fn all_notes_edits_unbookmarked_writing_without_a_pdf_or_new_membership() {
    let profile = Profile::new();
    let paper = profile.paper(1);
    let library = Library::new(profile.library_dir());
    library
        .save(paper.clone(), ReadingPosition::default())
        .unwrap();
    let mut workspace = profile.workspace();
    open(&mut workspace, paper.clone());
    toggle_notes(&mut workspace);
    assert!(workspace.handle_paste("Orphaned evidence".into()));
    assert!(workspace.flush_notes_before_leaving());
    drop(workspace);

    ResearchStore::new(profile.library_dir())
        .unlink_saved(&paper.id)
        .unwrap();
    fs::remove_file(profile.pdf_path(1)).unwrap();
    let mut workspace = profile.workspace();
    wait_for(&mut workspace, |app| screen(app).contains("Browse"));
    open_all_notes(&mut workspace);
    assert!(screen(&workspace).contains(&paper.title));
    press(&mut workspace, KeyCode::Enter);
    assert!(screen(&workspace).contains("Orphaned evidence"));
    prefix(&mut workspace, 'a');
    let menu = screen(&workspace);
    assert!(!menu.contains("Insert link to PDF page"));
    assert!(menu.contains("Insert source"));
    assert!(menu.contains("Sources"));
    press(&mut workspace, KeyCode::Esc);

    type_text(&mut workspace, "query? ");
    press(&mut workspace, KeyCode::Esc);

    wait_for(&mut workspace, |app| {
        screen(app).contains("query? Orphaned evidence")
    });
    assert!(!profile.pdf_path(1).exists());
    assert!(library.load().unwrap().entries().is_empty());
}

#[test]
fn all_notes_sorts_by_creation_and_keeps_selection_when_dates_are_missing() {
    let profile = Profile::new();
    for version in 1..=3 {
        let note = profile.notes_path(version);
        fs::write(&note, format!("Observation {version}")).unwrap();
        let file = fs::File::options().write(true).open(note).unwrap();
        file.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(version.into()))
            .unwrap();
    }

    let event = |version, action, minute| {
        serde_json::json!({
            "id": uuid::Uuid::new_v4(),
            "target": {"Note": profile.paper(version).id},
            "action": action,
            "at": OffsetDateTime::UNIX_EPOCH + time::Duration::minutes(minute),
            "label": "Observation",
        })
    };
    let events = [
        event(3, "ClearedNote", 5),
        event(2, "EditedNote", 4),
        event(1, "CreatedNote", 3),
        event(2, "CreatedNote", 2),
        event(3, "CreatedNote", 1),
    ];
    let history = profile.library_dir().join("activity");
    fs::create_dir_all(&history).unwrap();
    fs::write(
        history.join("events.json"),
        serde_json::to_vec(&events).unwrap(),
    )
    .unwrap();

    let mut workspace = profile.workspace();
    open_all_notes(&mut workspace);
    let area = Rect::new(0, 0, 144, 28);
    let render = |app: &Workspace| screen_at(app, area.width, area.height);
    let edited = render(&workspace);
    assert!(edited.contains("3 notes  6 words"), "{edited}");
    assert!(edited.contains("Recently edited ↓"), "{edited}");

    press(&mut workspace, KeyCode::Char('r'));
    let order = render(&workspace);
    assert!(order.contains("Sort notes"), "{order}");
    press(&mut workspace, KeyCode::Down);
    press(&mut workspace, KeyCode::Enter);
    let added = render(&workspace);
    assert!(added.contains("Recently added ↓"), "{added}");
    let position = |text| added.find(text).unwrap();
    assert!(position("0601001v1") < position("0601001v2"));
    assert!(position("0601001v2") < position("DATE UNKNOWN"));
    assert!(
        added
            .lines()
            .any(|line| line.contains('▌') && line.contains("0601001v3"))
    );

    click_label_at(&mut workspace, "Recently added", area);
    click_label_at(&mut workspace, "Recently edited", area);
    assert_eq!(render(&workspace), edited);
}

#[test]
fn all_notes_compact_search_preserves_stats_and_preview_focus_when_sorting() {
    let profile = Profile::new();
    let project = profile.create_notebook_project();
    let path = profile.notebook_path(project);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let text = format!(
        "Measure radial velocity shifts [here](didakt://arxiv/2610.90001/v1?p=7) {}",
        "sample ".repeat(1200)
    );
    fs::write(path, text).unwrap();

    let mut workspace = profile.workspace();
    open_all_notes(&mut workspace);
    type_text(&mut workspace, "/radial velocity shifts");
    press(&mut workspace, KeyCode::Enter);
    press(&mut workspace, KeyCode::Right);

    let compact = Rect::new(0, 0, 58, 18);
    for (sort, next) in [("Edited", "Recently added"), ("Added", "Recently edited")] {
        let view = screen_at(&workspace, compact.width, compact.height);
        assert!(view.contains("1 note  1205w"), "{view}");
        assert!(view.contains("Notebook 1205w  "), "{view}");
        assert!(view.contains(sort), "{view}");
        click_label_at(&mut workspace, sort, compact);
        click_label_at(&mut workspace, next, compact);

        let wide = screen_at(&workspace, 144, 30);
        assert!(wide.contains("Back"), "{wide}");
    }
}

#[test]
fn all_notes_shows_paper_label_and_date_without_an_edition() {
    use didakt::theme;

    let profile = Profile::new();
    let project = profile.create_notebook_project();
    let path = profile.notebook_path(project);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, "Survey plan").unwrap();

    let note = profile.notes_path(1);
    fs::write(&note, "Compare estimates").unwrap();
    let file = fs::File::options().write(true).open(note).unwrap();
    file.set_modified(std::time::UNIX_EPOCH).unwrap();

    let mut workspace = profile.workspace();
    open_all_notes(&mut workspace);

    let mut terminal = Terminal::new(TestBackend::new(144, 28)).unwrap();
    for key in [KeyCode::Home, KeyCode::Down] {
        press(&mut workspace, key);
        terminal.draw(|frame| workspace.draw(frame)).unwrap();
        let buffer = terminal.backend().buffer();

        let locate = |label: &str| {
            let index = buffer
                .content()
                .windows(label.len())
                .position(|cells| {
                    cells.iter().map(|cell| cell.symbol()).collect::<String>() == label
                })
                .unwrap_or_else(|| panic!("Missing {label}"));
            buffer.pos_of(index)
        };

        let (x, title_y) = locate("astro-ph/0601001v1");
        let offset = time::UtcOffset::local_offset_at(OffsetDateTime::UNIX_EPOCH)
            .unwrap_or(time::UtcOffset::UTC);
        let date = if offset.is_negative() {
            "Dec 31, 1969"
        } else {
            "Jan 1, 1970"
        };
        let (date_x, date_y) = locate(date);
        assert_eq!(date_y, title_y);
        assert_eq!(locate("Paper  2 words"), (x, title_y + 2));
        assert!(!screen_at(&workspace, 144, 28).contains("linked paper"));
        let excerpt = (x..x + 17)
            .map(|column| buffer[(column, title_y + 1)].symbol())
            .collect::<String>();
        assert_eq!(excerpt, "Compare estimates");
        assert_eq!(buffer[(x, title_y)].fg, theme::TEXT);
        assert_eq!(buffer[(x, title_y + 2)].fg, theme::LAVENDER);
        assert_eq!(buffer[(date_x, date_y)].fg, theme::METADATA);
        assert_eq!(buffer[(x, title_y + 1)].fg, theme::MUTED);
        assert_eq!(buffer[locate("Project notebook")].fg, theme::TEAL);
    }
}

#[test]
fn all_notes_shows_matching_passages_in_the_existing_excerpt_row() {
    use didakt::theme;

    let profile = Profile::new();
    let mut paper = profile.paper(1);
    paper.title = "Mapping nearby galaxies".into();
    Library::new(profile.library_dir())
        .save(paper, ReadingPosition::default())
        .unwrap();

    let path = profile.notes_path(1);
    let text = concat!(
        "# Field observations\n\n",
        "The measurements in the outer region confirm a Redshift of 0.03 for this cluster.\n",
        "#redshift measurements\n",
        "[Chen & Rao, 2022, p. 2](didakt://arxiv/astro-ph%2F0601001/v2?p=2)"
    );
    fs::write(&path, text).unwrap();

    let highlighted = |workspace: &Workspace, width, height| {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| workspace.draw(frame)).unwrap();
        let buffer = terminal.backend().buffer();

        let title = "Mapping nearby";
        let start = buffer
            .content()
            .windows(title.len())
            .position(|cells| {
                let label = cells.iter().map(|cell| cell.symbol()).collect::<String>();
                label == title
            })
            .unwrap();
        let (x, y) = buffer.pos_of(start);
        (x..width)
            .map(|column| &buffer[(column, y + 1)])
            .take_while(|cell| cell.bg == theme::SELECTION)
            .filter(|cell| cell.fg == theme::ATTENTION)
            .filter(|cell| cell.modifier.contains(Modifier::BOLD))
            .map(|cell| cell.symbol())
            .collect::<String>()
    };

    for (query, expected) in [
        ("/redshift", "Redshift"),
        ("/#redshift", "#redshift"),
        ("/chen", "Chen"),
    ] {
        let mut workspace = profile.workspace();
        open_all_notes(&mut workspace);
        type_text(&mut workspace, query);
        press(&mut workspace, KeyCode::Enter);

        assert_eq!(highlighted(&workspace, 58, 18), expected);
        assert_eq!(highlighted(&workspace, 124, 28), expected);
    }

    assert_eq!(fs::read_to_string(path).unwrap(), text);
}

#[test]
fn all_notes_keeps_default_excerpts_and_shortens_links_before_showing_hits() {
    let profile = Profile::new();
    let project = profile.create_notebook_project();
    let path = profile.notebook_path(project);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let text = concat!(
        "# Survey plan\n",
        "[Chen & Rao, 2022, p. 3](didakt://arxiv/astro-ph%2F0601001/v1?p=3) Compare spectra"
    );
    fs::write(&path, text).unwrap();

    let mut workspace = profile.workspace();
    open_all_notes(&mut workspace);
    let excerpt = |workspace: &Workspace| {
        let screen = screen_at(workspace, 58, 18);
        let mut rows = screen
            .lines()
            .skip_while(|line| !line.contains(NOTEBOOK_PROJECT));
        rows.nth(1).unwrap().split('│').nth(1).unwrap().to_owned()
    };
    assert!(excerpt(&workspace).contains("Survey plan"));

    type_text(&mut workspace, "/agent");
    assert!(excerpt(&workspace).contains("Survey plan"));
    press(&mut workspace, KeyCode::Esc);

    type_text(&mut workspace, "/didakt");
    assert!(excerpt(&workspace).contains("Survey plan"));
    press(&mut workspace, KeyCode::Esc);

    type_text(&mut workspace, "/chen");
    let label = excerpt(&workspace);
    assert!(label.contains("Chen & Rao"), "{label}");
    assert!(!label.contains("didakt://"));
    press(&mut workspace, KeyCode::Esc);

    type_text(&mut workspace, "/spectra");
    let result = excerpt(&workspace);
    assert!(result.contains("Compare spectra"), "{result}");
    assert!(!result.contains("didakt://"));
    assert_eq!(fs::read_to_string(path).unwrap(), text);
}

fn select_project_notebooks(workspace: &mut Workspace) {
    press(workspace, KeyCode::Char('f'));
    click_label(workspace, &format!("○ {NOTEBOOK_PROJECT}"));
    press(workspace, KeyCode::Char('t'));
    click_label(workspace, "○ Notebooks");
}

#[test]
fn all_notes_searches_across_types_and_restores_nested_notebook_origins() {
    let profile = Profile::new();
    let paper = profile.paper(1);
    Library::new(profile.library_dir())
        .save(paper.clone(), ReadingPosition::default())
        .unwrap();
    let project = ResearchStore::new(profile.library_dir())
        .apply_project(ProjectCommand::Create {
            name: NOTEBOOK_PROJECT.into(),
            papers: vec![paper.id.clone()],
        })
        .unwrap()
        .id;
    let path = profile.notebook_path(project);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, "Shared notebook findings").unwrap();
    fs::write(profile.notes_path(1), "Shared paper findings").unwrap();
    fs::write(profile.notes_path(2), "Other edition").unwrap();

    let mut workspace = profile.workspace();
    wait_for(&mut workspace, |app| screen(app).contains("Notes"));
    open_all_notes(&mut workspace);
    assert!(screen(&workspace).contains("Other edition"));

    press(&mut workspace, KeyCode::Char('f'));
    click_label(&mut workspace, &format!("○ {NOTEBOOK_PROJECT}"));
    let filtered = screen(&workspace);
    assert!(filtered.contains("Shared paper findings"));
    assert!(filtered.contains("Shared notebook findings"));
    assert!(!filtered.contains("Other edition"));

    press(&mut workspace, KeyCode::Char('f'));
    click_label(&mut workspace, "All projects");
    assert!(screen(&workspace).contains("Other edition"));

    type_text(&mut workspace, "/SHARED");
    press(&mut workspace, KeyCode::Enter);
    let results = screen(&workspace);
    assert!(results.contains("Shared paper findings"));
    assert!(results.contains("Shared notebook findings"));
    assert!(!results.contains("Other edition"));

    select_project_notebooks(&mut workspace);
    assert!(!screen(&workspace).contains("Shared paper findings"));
    press(&mut workspace, KeyCode::Char('o'));
    wait_for(&mut workspace, |app| screen(app).contains("Sources"));
    press(&mut workspace, KeyCode::Char('p'));
    wait_for(&mut workspace, |app| {
        screen(app).contains("Shared paper findings")
    });
    assert!(!screen(&workspace).contains("Other edition"));
    let project_notes = screen_at(&workspace, 50, 15);
    assert_notes_heading_gap(&project_notes, "Paper notes  |  Agent audit");
    assert!(project_notes.contains("Esc  Back"));

    press(&mut workspace, KeyCode::Enter);
    assert!(!workspace.handle_paste("ignored".into()));
    assert!(screen(&workspace).contains("e  Edit"));
    press(&mut workspace, KeyCode::Esc);
    assert!(screen(&workspace).contains("Paper notes"));
    press(&mut workspace, KeyCode::Esc);
    wait_for(&mut workspace, |app| screen(app).contains("Sources"));
    press(&mut workspace, KeyCode::Esc);
    wait_for(&mut workspace, |app| {
        screen(app).contains("Shared notebook findings")
    });
    assert!(screen(&workspace).contains("SHARED"));
    assert!(!screen(&workspace).contains("Shared paper findings"));
}

#[test]
fn cancelling_all_notes_search_restores_the_note_preview_and_scroll_position() {
    let profile = Profile::new();
    for version in 1..=8 {
        let path = profile.notes_path(version);
        let lines = (1..=32)
            .map(|line| format!("Observation {version}, line {line}"))
            .collect::<Vec<_>>();
        fs::write(&path, lines.join("\n\n")).unwrap();
        let file = fs::File::options().write(true).open(path).unwrap();
        let timestamp = std::time::UNIX_EPOCH + Duration::from_secs(version.into());
        file.set_modified(timestamp).unwrap();
    }

    let mut workspace = profile.workspace();
    open_all_notes(&mut workspace);
    let render = |app: &Workspace| screen_at(app, 58, 18);
    type_text(&mut workspace, "/Observation");
    press(&mut workspace, KeyCode::Enter);
    press(&mut workspace, KeyCode::End);
    let list = render(&workspace);
    assert!(list.contains("Observation 1"), "{list}");

    press(&mut workspace, KeyCode::Char('/'));
    press(&mut workspace, KeyCode::Esc);
    assert_eq!(render(&workspace), list);

    press(&mut workspace, KeyCode::Right);
    press(&mut workspace, KeyCode::End);
    let preview = render(&workspace);
    assert!(preview.contains("line 32"), "{preview}");

    for suffix in [" 5", " nothing"] {
        press(&mut workspace, KeyCode::Char('/'));
        assert!(workspace.handle_paste(suffix.into()));
        let editing = render(&workspace);
        assert!(!editing.contains("t  All types"), "{editing}");
        assert!(!editing.contains("r  Edited"), "{editing}");
        assert!(editing.contains("Enter  Apply"), "{editing}");
        press(&mut workspace, KeyCode::Esc);
        assert_eq!(render(&workspace), preview);
    }

    press(&mut workspace, KeyCode::Esc);
    press(&mut workspace, KeyCode::Enter);
    let editor = render(&workspace);
    assert!(editor.contains("Observation 1,"), "{editor}");
    assert!(!editor.contains("Observation 8,"), "{editor}");
}

#[test]
fn all_notes_choice_fields_preview_without_filtering_and_cancel_in_place() {
    let profile = Profile::new();
    fs::write(profile.notes_path(1), "Field survey").unwrap();
    let project = profile.create_notebook_project();
    let notebook = profile.notebook_path(project);
    fs::create_dir_all(notebook.parent().unwrap()).unwrap();
    fs::write(&notebook, "Project overview").unwrap();

    let mut workspace = profile.workspace();
    open_all_notes(&mut workspace);
    let area = Rect::new(0, 0, 80, 24);
    let render = |app: &Workspace| screen_at(app, area.width, area.height);
    press(&mut workspace, KeyCode::Right);
    let before = render(&workspace);
    assert!(before.contains("2 notes"), "{before}");
    assert!(before.contains("Esc  Back"), "{before}");

    click_label_at(&mut workspace, "All types", area);
    let choices = render(&workspace);
    assert!(choices.contains("Note type"), "{choices}");
    assert!(choices.contains("Paper notes"), "{choices}");
    assert!(choices.contains("Notebooks"), "{choices}");

    press(&mut workspace, KeyCode::Down);
    assert!(!workspace.handle_paste("ftr".into()));
    assert!(render(&workspace).contains("2 notes"));
    press(&mut workspace, KeyCode::Esc);
    assert_eq!(render(&workspace), before);

    press(&mut workspace, KeyCode::Char('f'));
    let projects = render(&workspace);
    assert!(projects.contains("Filter by project"), "{projects}");
    assert!(projects.contains(NOTEBOOK_PROJECT), "{projects}");
    press(&mut workspace, KeyCode::End);
    press(&mut workspace, KeyCode::Esc);
    assert_eq!(render(&workspace), before);

    press(&mut workspace, KeyCode::Char('t'));
    press(&mut workspace, KeyCode::End);
    let moved = render(&workspace);
    assert!(moved.contains("❯ ○ Notebooks"), "{moved}");
    assert!(moved.contains("● All types"), "{moved}");
    press(&mut workspace, KeyCode::Enter);
    let filtered = render(&workspace);
    assert!(filtered.contains("1 note "), "{filtered}");
    assert!(filtered.contains("Project overview"), "{filtered}");
    assert!(!filtered.contains("Field survey"), "{filtered}");

    press(&mut workspace, KeyCode::Char('t'));
    let reopened = render(&workspace);
    assert!(reopened.contains("❯ ● Notebooks"), "{reopened}");
    click_label_at(&mut workspace, "All types", area);
    assert!(render(&workspace).contains("2 notes"));
}

#[test]
fn all_notes_project_picker_tracks_the_visible_choice_through_scroll_and_resize() {
    let profile = Profile::new();
    fs::write(profile.notes_path(1), "Unrelated field survey").unwrap();
    let projects = ResearchStore::new(profile.library_dir());
    for index in 1..=20 {
        let project = projects
            .apply_project(ProjectCommand::Create {
                name: format!("Observation {index}"),
                papers: Vec::new(),
            })
            .unwrap()
            .id;
        let path = profile.notebook_path(project);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, format!("Field journal {index}")).unwrap();
    }

    let mut workspace = profile.workspace();
    open_all_notes(&mut workspace);
    let area = Rect::new(0, 0, 58, 12);
    let render = |app: &Workspace| screen_at(app, area.width, area.height);

    press(&mut workspace, KeyCode::Char('f'));
    let first = render(&workspace);
    assert!(first.contains("All projects"), "{first}");
    assert!(
        first.lines().skip(1).any(|row| row.contains('▐')),
        "{first}"
    );

    press(&mut workspace, KeyCode::End);
    let last = render(&workspace);
    assert!(last.contains("❯ ○ Observation 20"), "{last}");
    screen_at(&workspace, 4, 3);
    press(&mut workspace, KeyCode::Enter);
    assert!(render(&workspace).contains("Filter by project"));

    press(&mut workspace, KeyCode::Enter);
    let filtered = render(&workspace);
    assert!(filtered.contains("Field journal 20"), "{filtered}");
    assert!(!filtered.contains("Unrelated field survey"), "{filtered}");

    press(&mut workspace, KeyCode::Char('f'));
    let reopened = render(&workspace);
    assert!(reopened.contains("❯ ● Observation 20"), "{reopened}");
    press(&mut workspace, KeyCode::Home);
    let top = render(&workspace);
    assert!(top.contains("❯ ○ All projects"), "{top}");
    click_label_at(&mut workspace, "Cancel", area);
    assert_eq!(render(&workspace), filtered);
}

#[test]
fn all_notes_distinguishes_archived_and_similarly_named_project_filters() {
    let profile = Profile::new();
    let store = ResearchStore::new(profile.library_dir());
    let archived = profile.create_notebook_project();
    store
        .apply_project(ProjectCommand::Archive(archived))
        .unwrap();
    let active = profile.create_notebook_project();
    let path = profile.notebook_path(active);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, "Active notebook").unwrap();

    for index in [12, 13] {
        store
            .apply_project(ProjectCommand::Create {
                name: format!("Survey review {index} across regional sites"),
                papers: Vec::new(),
            })
            .unwrap();
    }

    let mut workspace = profile.workspace();
    open_all_notes(&mut workspace);
    let area = Rect::new(0, 0, 80, 24);
    let render = |app: &Workspace| screen_at(app, area.width, area.height);
    press(&mut workspace, KeyCode::Char('f'));
    click_label_at(&mut workspace, "Agent audit (archived)", area);
    let archived = render(&workspace);
    assert!(archived.contains("Agent audit (archived)"), "{archived}");
    assert!(archived.contains("0 notes"), "{archived}");

    press(&mut workspace, KeyCode::Char('f'));
    click_label_at(&mut workspace, "○ Agent audit", area);
    assert!(render(&workspace).contains("Active notebook"));

    for index in [12, 13] {
        let name = format!("Survey review {index}");
        press(&mut workspace, KeyCode::Char('f'));
        click_label_at(&mut workspace, &name, area);
        let filtered = render(&workspace);
        assert!(filtered.contains(&name), "{filtered}");
    }
}

#[test]
fn all_notes_can_clear_an_unavailable_project_after_returning_from_a_paper() {
    let profile = Profile::new();
    let paper = profile.paper(1);
    Library::new(profile.library_dir())
        .save(paper.clone(), ReadingPosition::default())
        .unwrap();
    fs::write(profile.notes_path(1), "Recover this paper note").unwrap();
    ResearchStore::new(profile.library_dir())
        .apply_project(ProjectCommand::Create {
            name: NOTEBOOK_PROJECT.into(),
            papers: vec![paper.id.clone()],
        })
        .unwrap();

    let mut workspace = profile.workspace();
    open_all_notes(&mut workspace);
    press(&mut workspace, KeyCode::Char('f'));
    click_label(&mut workspace, &format!("○ {NOTEBOOK_PROJECT}"));
    assert!(screen(&workspace).contains("Recover this paper note"));

    press(&mut workspace, KeyCode::Char('p'));
    wait_for_document(&mut workspace, &paper.id);
    let state = profile.library_dir().join("workspace/research.json");
    fs::write(&state, "{incomplete").unwrap();
    press(&mut workspace, KeyCode::Esc);
    wait_for_text(&mut workspace, "Could not load projects");

    let unavailable = screen(&workspace);
    assert!(unavailable.contains("Unavailable project"), "{unavailable}");
    assert!(
        !unavailable.contains("Recover this paper note"),
        "{unavailable}"
    );
    press(&mut workspace, KeyCode::Char('f'));
    let picker = screen(&workspace);
    assert!(picker.contains("❯ ● Unavailable project"), "{picker}");
    press(&mut workspace, KeyCode::Home);
    press(&mut workspace, KeyCode::Esc);
    assert_eq!(screen(&workspace), unavailable);

    click_label(&mut workspace, "Unavailable project");
    click_label(&mut workspace, "○ All projects");
    let recovered = screen(&workspace);
    assert!(recovered.contains("Recover this paper note"), "{recovered}");
    assert!(recovered.contains("Could not load projects"), "{recovered}");
    assert_eq!(fs::read_to_string(state).unwrap(), "{incomplete");
}

#[test]
fn all_notes_disabled_project_filter_preserves_preview_and_blocks_click_through() {
    let profile = Profile::new();
    fs::write(profile.notes_path(1), "Keep preview selection").unwrap();
    let mut workspace = profile.workspace();
    open_all_notes(&mut workspace);
    press(&mut workspace, KeyCode::Right);
    let area = Rect::new(0, 0, 58, 18);
    let render = |app: &Workspace| screen_at(app, area.width, area.height);
    let preview = render(&workspace);

    press(&mut workspace, KeyCode::Char('f'));
    assert_eq!(render(&workspace), preview);
    click_label_at(&mut workspace, "Projects", area);
    assert_eq!(render(&workspace), preview);

    press(&mut workspace, KeyCode::Char('t'));
    assert!(render(&workspace).contains("Note type"));
    click_label_at(&mut workspace, "Subjects", area);
    assert_eq!(render(&workspace), preview);
}

#[test]
fn compact_all_notes_keeps_project_and_subject_filters_identifiable() {
    let profile = Profile::new();
    fs::write(profile.notes_path(1), "Field survey").unwrap();
    let mut workspace = profile.workspace();
    open_all_notes(&mut workspace);

    for width in [38, 48, 58] {
        let notes = screen_at(&workspace, width, 15);
        assert!(notes.contains("Projects"), "{notes}");
        assert!(notes.contains("Subjects"), "{notes}");
    }

    ResearchStore::new(profile.library_dir())
        .apply_project(ProjectCommand::Create {
            name: "Study".into(),
            papers: Vec::new(),
        })
        .unwrap();
    let mut workspace = profile.workspace();
    open_all_notes(&mut workspace);

    for width in [38, 48, 58] {
        let area = Rect::new(0, 0, width, 15);
        click_label_at(&mut workspace, "Projects", area);
        click_label_at(&mut workspace, "Study", area);
        let filtered = screen_at(&workspace, width, 15);
        assert!(filtered.contains("Study"), "{filtered}");
        assert!(!filtered.contains("Field survey"), "{filtered}");

        press(&mut workspace, KeyCode::Char('f'));
        click_label_at(&mut workspace, "All projects", area);
        assert!(screen_at(&workspace, width, 15).contains("Field survey"));
        click_label_at(&mut workspace, "Subjects", area);
        let picker = screen_at(&workspace, width, 15);
        assert!(picker.contains("Starred subjects"), "{picker}");
        press(&mut workspace, KeyCode::Esc);
    }
}

#[test]
fn all_notes_matches_the_footer_rule_below_the_filters() {
    let profile = Profile::new();
    fs::write(profile.notes_path(1), "Field survey").unwrap();

    let mut workspace = profile.workspace();
    open_all_notes(&mut workspace);

    for width in [58, 124] {
        let screen = screen_at(&workspace, width, 18);
        let mut rows = screen.lines().skip_while(|row| !row.contains("All types"));
        let rule = rows.nth(1).unwrap();
        assert!(rule.contains("│  ─"), "{screen}");
        let heading = rows.find(|row| row.contains("TODAY")).unwrap();
        assert!(!heading.contains("Field survey"), "{screen}");
        assert!(!rows.next().unwrap().contains("Field survey"), "{screen}");

        let first_note = rows.next().unwrap();
        assert!(
            first_note.contains("▌") && first_note.contains("Field survey"),
            "{screen}"
        );

        let footer = rows.find(|row| row.contains("──")).unwrap();
        assert_eq!(rule, footer, "{screen}");
    }
}

#[test]
fn all_notes_selection_and_mouse_targets_start_at_the_filter_rule() {
    use didakt::theme;

    const TEXT_OFFSET: u16 = 4;

    let profile = Profile::new();
    fs::write(profile.notes_path(1), "Survey one").unwrap();
    fs::write(profile.notes_path(2), "Survey two").unwrap();

    let mut workspace = profile.workspace();
    open_all_notes(&mut workspace);

    for width in [58, 136] {
        press(&mut workspace, KeyCode::Home);
        let area = Rect::new(0, 0, width, 22);
        let mut terminal = Terminal::new(TestBackend::new(width, area.height)).unwrap();
        terminal.draw(|frame| workspace.draw(frame)).unwrap();

        let buffer = terminal.backend().buffer();
        let marker = area
            .positions()
            .find(|&p| buffer[p].symbol() == "▌")
            .unwrap();
        let left = marker.x;
        assert_eq!(buffer[(left, marker.y - 1)].symbol(), " ");
        assert_eq!(buffer[(left, marker.y - 2)].symbol(), "T");
        assert_eq!(buffer[(left, marker.y - 3)].symbol(), " ");
        let rule = marker.y - 4;
        assert_eq!(buffer[(left, rule)].symbol(), "─");
        assert_eq!(buffer[(left - 1, rule)].symbol(), " ");
        assert_eq!(buffer[(left - 1, marker.y)].bg, theme::CANVAS);

        let text = left + TEXT_OFFSET;
        let second = (marker.y..area.bottom())
            .filter(|&y| buffer[(text, y)].symbol() == "S")
            .nth(1)
            .expect("both survey excerpts should share the same text column");
        assert_eq!(second, marker.y + 5);

        for column in [left - 1, left] {
            let inside_row = column == left;
            let mut mouse = MouseEvent {
                kind: MouseEventKind::Moved,
                row: second,
                column,
                modifiers: KeyModifiers::NONE,
            };
            workspace.handle_mouse(mouse, area);
            terminal.draw(|frame| workspace.draw(frame)).unwrap();

            let buffer = terminal.backend().buffer();
            assert_eq!(buffer[(left - 1, second)].bg, theme::CANVAS);
            assert_eq!(buffer[(left, second)].bg != theme::CANVAS, inside_row);

            mouse.kind = MouseEventKind::Down(MouseButton::Left);
            workspace.handle_mouse(mouse, area);
            terminal.draw(|frame| workspace.draw(frame)).unwrap();

            let buffer = terminal.backend().buffer();
            assert_eq!(buffer[(left, second)].symbol() == "▌", inside_row);
        }

        workspace.handle_mouse(
            MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                row: marker.y - 1,
                column: left,
                modifiers: KeyModifiers::NONE,
            },
            area,
        );
        terminal.draw(|frame| workspace.draw(frame)).unwrap();
        assert_eq!(terminal.backend().buffer()[(left, second)].symbol(), "▌");
    }
}

#[test]
fn all_notes_keeps_filters_and_scroll_targets_aligned_below_the_heading() {
    let profile = Profile::new();
    for version in 1..=10 {
        let note = profile.notes_path(version);
        fs::write(&note, format!("Survey {version:02}\n\nDetail {version:02}")).unwrap();

        let file = fs::File::options().write(true).open(note).unwrap();
        let modified = std::time::UNIX_EPOCH + Duration::from_secs(u64::from(version));
        file.set_times(fs::FileTimes::new().set_modified(modified))
            .unwrap();
    }

    let mut workspace = profile.workspace();
    open_all_notes(&mut workspace);

    let compact = Rect::new(0, 0, 67, 18);
    let render = |workspace: &Workspace| screen_at(workspace, compact.width, compact.height);
    let initial = render(&workspace);
    assert_notes_heading_gap(&initial, "t  All types");
    assert!(initial.contains("Survey 10"), "{initial}");
    assert!(!initial.contains("Survey 01"), "{initial}");

    click_label_at(&mut workspace, "All types", compact);
    click_label_at(&mut workspace, "Paper notes", compact);
    let filtered = render(&workspace);
    assert_notes_heading_gap(&filtered, "t  Paper notes");

    let (first_row, first_line) = filtered
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains("astro-ph/0601001v10"))
        .unwrap();
    assert!(first_line.contains(['▐', '▕']), "{filtered}");
    let older = filtered.lines().nth(first_row - 2).unwrap();
    let gap = filtered.lines().nth(first_row - 1).unwrap();
    let (before_heading, _) = older.split_once("OLDER").expect(&filtered);
    let heading_column = before_heading.chars().count();
    assert_eq!(gap.chars().nth(heading_column), Some(' '), "{filtered}");

    let mut wheel = MouseEvent {
        kind: MouseEventKind::ScrollDown,
        row: first_row as u16 - 3,
        column: 2,
        modifiers: KeyModifiers::NONE,
    };
    workspace.handle_mouse(wheel, compact);
    assert_eq!(render(&workspace), filtered);

    wheel.row += 3;
    for _ in 0..10 {
        workspace.handle_mouse(wheel, compact);
        render(&workspace);
    }

    let scrolled = render(&workspace);
    assert!(scrolled.contains("Survey 01"), "{scrolled}");
    click_label_at(&mut workspace, "Survey 01", compact);
    let selected = render(&workspace);
    assert!(selected.contains("Detail 01"));

    press(&mut workspace, KeyCode::Enter);
    press(&mut workspace, KeyCode::Esc);
    wait_for(&mut workspace, |app| render(app) == selected);

    press(&mut workspace, KeyCode::Home);
    let short = screen_at(&workspace, 50, 8);
    assert!(
        short
            .lines()
            .any(|row| row.contains('▌') && row.contains("│  Survey 10")),
        "{short}"
    );
}

fn assert_notes_heading_gap(screen: &str, filters: &str) {
    let mut rows = screen.lines().skip_while(|row| !row.contains("All notes"));
    assert!(rows.next().is_some(), "{screen}");

    let gap = rows.next().unwrap();
    assert!(
        gap.trim_matches('"').trim_matches('│').trim().is_empty(),
        "{screen}"
    );
    assert!(
        rows.next().is_some_and(|row| row.contains(filters)),
        "{screen}"
    );
}

#[test]
fn all_notes_keeps_the_paper_title_only_when_the_list_is_hidden() {
    let profile = Profile::new();
    let title = "astro-ph/0601001v1";
    fs::write(
        profile.notes_path(1),
        "# Findings\n\n[Sample](https://example.com)",
    )
    .unwrap();

    let mut workspace = profile.workspace();
    open_all_notes(&mut workspace);

    let check_split = |workspace: &Workspace, heading: &str, body: &str| {
        for width in [138, 67] {
            let split = screen_at(workspace, width, 18);
            assert!(split.contains(title), "{split}");
            assert!(split.contains(heading), "{split}");
            assert!(split.contains(body), "{split}");
        }
    };

    let check_standalone = |workspace: &Workspace, heading: &str| {
        let standalone = screen_at(workspace, 24, 18);
        assert!(standalone.contains(&format!("│  {title}")), "{standalone}");
        assert!(standalone.contains(heading), "{standalone}");
    };

    // Glow insets Markdown headings one cell beyond the pane padding.
    check_split(&workspace, "│   Findings", "│  Sample");
    press(&mut workspace, KeyCode::Right);
    check_standalone(&workspace, "│   Findings");

    press(&mut workspace, KeyCode::Esc);
    press(&mut workspace, KeyCode::Enter);
    check_split(&workspace, "│  1 # Findings", "│  3 Sample");
    check_standalone(&workspace, "│  1 # Findings");
}

#[test]
fn all_notes_previews_the_first_result_and_updates_the_split_on_selection() {
    let profile = Profile::new();
    let first = profile.notes_path(1);
    let second = profile.notes_path(2);
    fs::write(&first, "First summary\n\nFirst detail").unwrap();
    fs::write(&second, "Second summary\n\nSecond detail").unwrap();
    let older_note = fs::File::options().write(true).open(&second).unwrap();
    older_note
        .set_times(fs::FileTimes::new().set_modified(std::time::UNIX_EPOCH))
        .unwrap();

    let mut workspace = profile.workspace();
    open_all_notes(&mut workspace);

    let first_view = screen(&workspace);
    assert!(
        first_view
            .lines()
            .any(|line| line.contains("All notes") && line.contains("/  Search"))
    );
    assert!(first_view.contains("t  All types"));
    assert!(first_view.contains("First detail"));
    assert!(!first_view.contains("Second detail"));

    press(&mut workspace, KeyCode::Down);
    let second_view = screen_at(&workspace, 50, 15);
    assert!(second_view.contains("Second detail"), "{second_view}");
    assert!(second_view.contains("First summary"), "{second_view}");
    assert!(!second_view.contains("First detail"), "{second_view}");

    press(&mut workspace, KeyCode::Right);
    assert!(screen(&workspace).contains("Second detail"));

    type_text(&mut workspace, "/First");
    let filtered_view = screen(&workspace);
    assert!(filtered_view.contains("First detail"));
    assert!(!filtered_view.contains("Second summary"));
}

#[test]
fn all_notes_opens_the_exact_cached_source_and_returns_to_search() {
    let profile = Profile::new();
    let paper = profile.paper(1);
    Library::new(profile.library_dir())
        .save(paper.clone(), ReadingPosition::default())
        .unwrap();
    fs::write(profile.notes_path(1), "Exact source").unwrap();
    let mut workspace = profile.workspace();
    wait_for(&mut workspace, |app| screen(app).contains("Notes"));
    open_all_notes(&mut workspace);
    type_text(&mut workspace, "/exact");
    press(&mut workspace, KeyCode::Enter);
    let compact = |app: &Workspace| screen_at(app, 67, 18);
    assert!(compact(&workspace).contains("“exact”"));
    press(&mut workspace, KeyCode::Char('p'));
    wait_for_document(&mut workspace, &paper.id);

    let reader_notes = compact(&workspace);
    assert!(reader_notes.contains("Exact source"), "{reader_notes}");
    press(&mut workspace, KeyCode::Esc);
    wait_for(&mut workspace, |app| screen(app).contains("Exact source"));
    assert!(screen(&workspace).contains("“exact”"));
}

fn paper_lists_with_notes(profile: &Profile, queue: bool) -> Workspace {
    use didakt::workspace::research::QueueCommand;

    let library = Library::new(profile.library_dir());
    let research = ResearchStore::new(profile.library_dir());
    for version in [1, 2] {
        let mut paper = profile.paper(version);
        paper.title = format!("Edition {version}");

        library
            .save(paper.clone(), ReadingPosition::default())
            .unwrap();
        research
            .apply_queue(QueueCommand::Add {
                id: paper.id,
                queued_at: OffsetDateTime::UNIX_EPOCH,
                opened_at: None,
            })
            .unwrap();
    }

    fs::write(profile.notes_path(1), "  \n\t ").unwrap();
    fs::write(profile.notes_path(2), "Private observation").unwrap();

    let mut workspace = profile.workspace();
    press(&mut workspace, KeyCode::Tab);
    wait_for_text(&mut workspace, "Edition 1");

    if queue {
        click_label(&mut workspace, "Reading queue");
        wait_for_text(&mut workspace, "Up next");
    }

    click_label(&mut workspace, "Edition 1");
    workspace
}

#[test]
fn note_icon_and_label_open_the_unselected_edition_with_editor_focus() {
    for queue in [false, true] {
        for click_icon in [false, true] {
            let profile = Profile::new();
            let mut workspace = paper_lists_with_notes(&profile, queue);

            let expected = PaperId::new("astro-ph/0601001", 2.try_into().unwrap());

            // Exercise both a cold open and a return to an already loaded tab.
            if click_icon {
                click_label(&mut workspace, "Edition 2");
                press(&mut workspace, KeyCode::Enter);
                wait_for_document(&mut workspace, &expected);
                press(&mut workspace, KeyCode::Esc);
                wait_for(&mut workspace, |app| !screen(app).contains("Refreshing"));
                click_label(&mut workspace, "Edition 1");
            }

            let area = Rect::new(0, 0, 120, 28);
            wait_for(&mut workspace, |app| screen(app).contains(" Notes"));

            let mut terminal = Terminal::new(TestBackend::new(area.width, area.height)).unwrap();
            terminal.draw(|frame| workspace.draw(frame)).unwrap();
            let buffer = terminal.backend().buffer();

            let links: Vec<_> = area
                .rows()
                .filter_map(|row| {
                    let text: String = row
                        .positions()
                        .map(|point| buffer[point].symbol())
                        .collect();
                    let (prefix, _) = text.split_once(" Notes")?;
                    Some((prefix.chars().count() as u16 + 1, row.y))
                })
                .collect();
            let &[(column, row)] = links.as_slice() else {
                panic!("Expected one Notes link in {}", terminal.backend());
            };

            assert!(!screen(&workspace).contains("Private observation"));
            let icon_and_space = 2;
            let icon = column - icon_and_space;
            assert_ne!(buffer[(icon, row)].symbol(), " ");
            assert_eq!(buffer[(column, row)].symbol(), "N");
            let normal = buffer[(column, row)].fg;

            let mut mouse = MouseEvent {
                kind: MouseEventKind::Moved,
                row,
                column: if click_icon { icon } else { column },
                modifiers: KeyModifiers::NONE,
            };

            workspace.handle_mouse(mouse, area);
            terminal.draw(|frame| workspace.draw(frame)).unwrap();
            assert_ne!(terminal.backend().buffer()[(column, row)].fg, normal);

            mouse.kind = MouseEventKind::Down(MouseButton::Left);
            workspace.handle_mouse(mouse, area);
            wait_for_document(&mut workspace, &expected);

            type_text(&mut workspace, "My ");
            assert!(screen(&workspace).contains("My Private observation"));
        }
    }
}

#[test]
fn note_shortcut_creates_a_note_on_a_blank_saved_or_queued_edition() {
    for queue in [false, true] {
        let profile = Profile::new();
        let mut workspace = paper_lists_with_notes(&profile, queue);

        let paper_rows = |app: &Workspace| {
            screen(app)
                .lines()
                .enumerate()
                .filter_map(|(row, line)| {
                    // A thumbnail can replace spaces with multibyte glyphs between frames.
                    let (prefix, _) = line.split_once("Edition ")?;
                    let column = ratatui::text::Line::raw(prefix).width();
                    Some((row, column))
                })
                .collect::<Vec<_>>()
        };
        let before = paper_rows(&workspace);
        assert_eq!(before.len(), 2);

        press(&mut workspace, KeyCode::Char('n'));
        type_text(&mut workspace, "Observation");
        press(&mut workspace, KeyCode::Esc);

        wait_for_text(&mut workspace, "Notes  1 word");
        assert!(screen(&workspace).contains("Notes  2 words"));
        assert_eq!(paper_rows(&workspace), before);

        let saved = fs::read_to_string(profile.notes_path(1)).unwrap();
        assert_eq!(saved.trim(), "Observation");
    }
}

#[test]
fn saved_queue_and_all_notes_count_the_same_visible_words_after_citing_a_page() {
    let markdown = concat!(
        "**Sky** brightens. [Compare](didakt://arxiv/astro-ph%2F0601001/v2?p=2)\n\n",
        "[Field log][ref]\n\n",
        "[ref]: https://example.org/notes\n",
    );

    for queue in [false, true] {
        let profile = Profile::new();
        let mut workspace = paper_lists_with_notes(&profile, queue);

        press(&mut workspace, KeyCode::Char('n'));
        assert!(workspace.handle_paste(markdown.into()));
        press(&mut workspace, KeyCode::Esc);
        wait_for_text(&mut workspace, "Notes  5 words");
        assert!(screen(&workspace).contains("Notes  2 words"));

        open_all_notes(&mut workspace);
        wait_for_text(&mut workspace, "Paper  5 words");
        assert!(screen(&workspace).contains("2 notes  7 words"));
    }
}

#[test]
fn saved_note_shortcut_switches_drafts_safely_after_sidebar_filter_navigation() {
    let profile = Profile::new();
    let library = Library::new(profile.library_dir());
    for version in [1, 2] {
        let mut paper = profile.paper(version);
        paper.title = format!("Edition {version}");
        library.save(paper, ReadingPosition::default()).unwrap();
        fs::write(profile.notes_path(version), format!("Draft {version}")).unwrap();
    }

    let mut workspace = profile.workspace();
    press(&mut workspace, KeyCode::Tab);
    wait_for(&mut workspace, |app| screen(app).contains("n  Notes"));
    press(&mut workspace, KeyCode::Char('n'));
    let first = if screen(&workspace).contains("Draft 1") {
        1
    } else {
        2
    };
    type_text(&mut workspace, "First ");

    prefix(&mut workspace, 'r');
    press(&mut workspace, KeyCode::Home);
    press(&mut workspace, KeyCode::Char('f'));
    press(&mut workspace, KeyCode::Esc);
    wait_for(&mut workspace, |app| screen(app).contains("n  Notes"));
    press(&mut workspace, KeyCode::Down);
    press(&mut workspace, KeyCode::Char('n'));
    let second = if first == 1 { 2 } else { 1 };
    assert!(screen(&workspace).contains(&format!("Draft {second}")));
    type_text(&mut workspace, "Next ");
    press(&mut workspace, KeyCode::Esc);

    assert_eq!(
        fs::read_to_string(profile.notes_path(first)).unwrap(),
        format!("First Draft {first}")
    );
    assert_eq!(
        fs::read_to_string(profile.notes_path(second)).unwrap(),
        format!("Next Draft {second}")
    );
}

fn notebook_in_all_notes(profile: &Profile) -> (Workspace, PathBuf) {
    let project = profile.create_notebook_project();
    let path = profile.notebook_path(project);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, "Initial finding").unwrap();

    let mut workspace = profile.workspace();
    open_all_notes(&mut workspace);
    (workspace, path)
}

#[test]
fn notebook_back_returns_to_the_list_or_reader_that_started_the_edit() {
    let profile = Profile::new();
    let (mut workspace, _) = notebook_in_all_notes(&profile);
    select_project_notebooks(&mut workspace);
    type_text(&mut workspace, "/audit");
    press(&mut workspace, KeyCode::Enter);
    let list = screen_at(&workspace, 67, 18);
    assert!(list.contains("Initial finding"), "{list}");

    press(&mut workspace, KeyCode::Enter);
    assert!(screen(&workspace).contains("1 Initial finding"));
    press(&mut workspace, KeyCode::Esc);
    wait_for(&mut workspace, |app| screen_at(app, 67, 18) == list);

    press(&mut workspace, KeyCode::Char('o'));
    wait_for(&mut workspace, |app| screen(app).contains("e  Edit"));
    press(&mut workspace, KeyCode::Char('e'));
    assert!(workspace.handle_paste("Reader ".into()));
    press(&mut workspace, KeyCode::Esc);
    wait_for(&mut workspace, |app| screen(app).contains("e  Edit"));
    assert!(screen(&workspace).contains("Reader Initial finding"));

    press(&mut workspace, KeyCode::Esc);
    wait_for(&mut workspace, |app| screen(app).contains("“audit”"));
}

#[test]
fn notebook_back_waits_for_a_successful_retry_after_a_locked_save() {
    let profile = Profile::new();
    let (mut workspace, path) = notebook_in_all_notes(&profile);
    let lock = fs::File::create(path.with_file_name(".notebook.lock")).unwrap();
    lock.try_lock().unwrap();

    press(&mut workspace, KeyCode::Enter);
    assert!(workspace.handle_paste("Updated ".into()));
    press(&mut workspace, KeyCode::Esc);
    wait_for(&mut workspace, |app| {
        screen(app).contains("notebook is locked")
    });
    assert!(screen(&workspace).contains("Updated Initial finding"));
    assert_eq!(fs::read_to_string(&path).unwrap(), "Initial finding");

    lock.unlock().unwrap();
    click_label(&mut workspace, "Retry");
    wait_for_text(&mut workspace, "Esc  Back");
    assert!(screen(&workspace).contains("1 Updated Initial finding"));

    click_label(&mut workspace, "Back");
    wait_for(&mut workspace, |app| screen(app).contains("All types"));
    assert_eq!(fs::read_to_string(path).unwrap(), "Updated Initial finding");
}

#[test]
fn notebook_back_preserves_vim_layers_and_conflicting_drafts() {
    let profile = Profile::new();
    let (mut workspace, path) = notebook_in_all_notes(&profile);
    press(&mut workspace, KeyCode::Enter);
    change_notes_mode(&mut workspace, KeyCode::Right);
    type_text(&mut workspace, "v");
    assert!(screen(&workspace).contains("VIM VISUAL"));
    press(&mut workspace, KeyCode::Esc);
    assert!(screen(&workspace).contains("VIM NORMAL"));

    prefix(&mut workspace, 'g');
    assert!(!screen(&workspace).contains("VIM NORMAL"));
    press(&mut workspace, KeyCode::Esc);
    assert!(screen(&workspace).contains("VIM NORMAL"));

    type_text(&mut workspace, "iLocal ");
    press(&mut workspace, KeyCode::Esc);
    assert!(screen(&workspace).contains("VIM NORMAL"));

    fs::write(&path, "External").unwrap();
    press(&mut workspace, KeyCode::Esc);
    wait_for(&mut workspace, |app| {
        screen(app).contains("notebook changed on disk")
    });
    assert!(screen(&workspace).contains("Local Initial finding"));

    prefix(&mut workspace, 'y');
    wait_for(&mut workspace, |app| screen(app).contains("Draft kept"));
    let copy = notebook_recovery_copy(&path);
    assert_eq!(fs::read_to_string(copy).unwrap(), "Local Initial finding");

    press(&mut workspace, KeyCode::Esc);
    wait_for(&mut workspace, |app| screen(app).contains("External"));
    assert!(screen(&workspace).contains("All types"));
    assert_eq!(fs::read_to_string(path).unwrap(), "External");
}

#[test]
fn all_notes_opens_notebook_in_edit_mode_and_searches_its_updated_contents() {
    let profile = Profile::new();
    let (mut workspace, path) = notebook_in_all_notes(&profile);
    type_text(&mut workspace, "/audit");
    press(&mut workspace, KeyCode::Enter);
    let preview = screen_at(&workspace, 67, 18);
    assert_eq!(preview.matches(NOTEBOOK_PROJECT).count(), 1, "{preview}");
    assert!(preview.contains("│  Initial finding"), "{preview}");

    press(&mut workspace, KeyCode::Enter);
    assert_eq!(fs::read_to_string(&path).unwrap(), "Initial finding");

    for width in [58, 124] {
        let editor = screen_at(&workspace, width, 18);
        assert!(editor.contains("1 Initial finding"), "{editor}");
    }

    press(&mut workspace, KeyCode::Char('?'));
    assert!(workspace.handle_paste("New ".into()));
    press(&mut workspace, KeyCode::Esc);
    wait_for(&mut workspace, |app| {
        let list = screen(app);
        list.contains("?New Initial finding") && list.contains("“audit”")
    });

    let text = fs::read_to_string(path).unwrap();
    assert_eq!(text, "?New Initial finding");
}

#[test]
fn all_notes_retries_the_notebook_read_before_editing() {
    let profile = Profile::new();
    let project = profile.create_notebook_project();
    let path = profile.notebook_path(project);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, "Catalog snapshot").unwrap();

    let mut workspace = profile.workspace();
    open_all_notes(&mut workspace);
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();

    press(&mut workspace, KeyCode::Enter);
    assert!(screen(&workspace).contains("Could not load notebook"));
    assert!(!workspace.handle_paste("ignored".into()));

    fs::remove_dir(&path).unwrap();
    fs::write(&path, "Fresh source").unwrap();
    press(&mut workspace, KeyCode::Char('r'));
    wait_for(&mut workspace, |app| screen(app).contains("1 Fresh source"));
    assert!(workspace.handle_paste("Updated ".into()));
}

#[test]
fn all_notes_keeps_archived_notebooks_read_only() {
    let profile = Profile::new();
    let project = profile.create_notebook_project();
    let path = profile.notebook_path(project);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, "Archived finding").unwrap();
    ResearchStore::new(profile.library_dir())
        .apply_project(ProjectCommand::Archive(project))
        .unwrap();

    let mut workspace = profile.workspace();
    open_all_notes(&mut workspace);
    assert!(screen(&workspace).contains("Enter  Preview"));

    press(&mut workspace, KeyCode::Enter);
    let preview = screen_at(&workspace, 24, 18);
    assert!(preview.contains("Archived finding"), "{preview}");
    assert!(!workspace.handle_paste("ignored".into()));
}

#[test]
fn all_notes_keeps_vim_escape_and_recovers_conflicting_edits() {
    let profile = Profile::new();
    let path = profile.notes_path(1);
    fs::write(&path, "Original").unwrap();
    let mut workspace = profile.workspace();
    open_all_notes(&mut workspace);
    press(&mut workspace, KeyCode::Enter);
    change_notes_mode(&mut workspace, KeyCode::Right);
    type_text(&mut workspace, "iLocal ");
    assert!(workspace.vim_insert_cursor());
    press(&mut workspace, KeyCode::Esc);
    assert!(!workspace.vim_insert_cursor());
    assert!(screen(&workspace).contains("Local Original"));

    fs::write(&path, "External").unwrap();
    press(&mut workspace, KeyCode::Esc);
    let conflict = screen_at(&workspace, 160, 28);
    assert!(conflict.contains("notes changed on disk"), "{conflict}");
    prefix(&mut workspace, 'y');
    press(&mut workspace, KeyCode::Esc);
    wait_for(&mut workspace, |app| screen(app).contains("External"));
    assert_eq!(fs::read_to_string(path).unwrap(), "External");

    let saved_copy = fs::read_dir(profile.library_dir().join("notes"))
        .unwrap()
        .flatten()
        .any(|entry| fs::read_to_string(entry.path()).is_ok_and(|text| text == "Local Original"));
    assert!(saved_copy);
}

struct Profile(TempDir);

impl Profile {
    fn new() -> Self {
        let profile = Self(tempfile::tempdir().unwrap());
        fs::create_dir(profile.cache_dir()).unwrap();
        fs::create_dir_all(profile.library_dir().join("notes")).unwrap();

        profile
    }

    // Keep links and save errors on one line for text and pointer assertions.
    fn with_wide_notes() -> Self {
        let profile = Self::new();
        let workspace = profile.library_dir().join("workspace");
        fs::create_dir_all(&workspace).unwrap();
        fs::write(workspace.join("pane-sizes.json"), r#"{"chat":45}"#).unwrap();
        profile
    }

    fn paper(&self, version: u32) -> Paper {
        let id = PaperId::new("astro-ph/0601001", version.try_into().unwrap());
        fs::write(self.pdf_path(version), PDF).unwrap();

        Paper {
            id,
            title: "Cached reading paper".into(),
            authors: vec![],
            summary: String::new(),
            categories: vec!["astro-ph.GA".into()],
            pdf_url: "offline".into(),
            pdf_check_failed: false,
            published_at: Some(OffsetDateTime::UNIX_EPOCH),
            publication: None,
        }
    }

    fn workspace(&self) -> Workspace {
        Workspace::with_profile(self.library_dir(), self.cache_dir()).unwrap()
    }

    fn library_dir(&self) -> PathBuf {
        self.0.path().join("library")
    }

    fn cache_dir(&self) -> PathBuf {
        self.0.path().join("pdf")
    }

    fn pdf_path(&self, version: u32) -> PathBuf {
        self.cache_dir()
            .join(format!("astro-ph_0601001v{version}.pdf"))
    }

    fn notes_path(&self, version: u32) -> PathBuf {
        self.library_dir()
            .join("notes")
            .join(format!("astro-ph_0601001v{version}.notes.md"))
    }

    fn create_notebook_project(&self) -> ProjectId {
        ResearchStore::new(self.library_dir())
            .apply_project(ProjectCommand::Create {
                name: NOTEBOOK_PROJECT.into(),
                papers: Vec::new(),
            })
            .unwrap()
            .id
    }

    fn notebook_path(&self, project: ProjectId) -> PathBuf {
        self.library_dir()
            .join("workspace/projects")
            .join(project.to_string())
            .join("notebook.md")
    }
}

fn open_notebook(workspace: &mut Workspace) {
    let notebook_leaf = "└─ Notebook";
    if !screen_at(
        workspace,
        EXPANDED_TREE_AREA.width,
        EXPANDED_TREE_AREA.height,
    )
    .contains(notebook_leaf)
    {
        click_label_at(workspace, NOTEBOOK_PROJECT, EXPANDED_TREE_AREA);
        prefix(workspace, 'r');
        press(workspace, KeyCode::Right);
    }
    click_label_at(workspace, notebook_leaf, EXPANDED_TREE_AREA);
}

fn click_label(workspace: &mut Workspace, label: &str) {
    click_label_at(workspace, label, Rect::new(0, 0, 120, 28));
}

fn click_label_at(workspace: &mut Workspace, label: &str, area: Rect) {
    let render = |workspace: &Workspace| screen_at(workspace, area.width, area.height);
    wait_for(workspace, |workspace| render(workspace).contains(label));
    let screen = render(workspace);
    let (row, column) = screen
        .lines()
        .enumerate()
        .find_map(|(row, line)| {
            let byte = line.find(label)?;
            let column = ratatui::text::Line::raw(&line[..byte]).width();
            Some((row as u16, column as u16))
        })
        .unwrap();

    workspace.handle_mouse(
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            row,
            column,
            modifiers: KeyModifiers::NONE,
        },
        area,
    );
}

fn open(workspace: &mut Workspace, paper: Paper) {
    let id = paper.id.clone();
    workspace.open(paper);
    wait_for_document(workspace, &id);
}

fn wait_for_text(workspace: &mut Workspace, text: &str) {
    wait_for(workspace, |workspace| screen(workspace).contains(text));
}

fn shows_reader_page(screen: &str, page: usize) -> bool {
    screen.contains(&format!("{page}/3")) || screen.contains(&format!("{page} / 3"))
}

fn wait_for_reader_page(workspace: &mut Workspace, page: usize) {
    wait_for(workspace, |workspace| {
        shows_reader_page(&screen(workspace), page) && !workspace.pdf_graphics_pending()
    });
}

fn wait_for_document(workspace: &mut Workspace, id: &PaperId) {
    wait_for(workspace, |workspace| {
        workspace
            .active_document()
            .is_some_and(|(paper, _, _)| &paper.id == id)
    });
}

fn wait_for(workspace: &mut Workspace, is_ready: impl Fn(&Workspace) -> bool) {
    let deadline = Instant::now() + TIMEOUT;

    loop {
        workspace.poll();
        if is_ready(workspace) {
            return;
        }

        assert!(
            Instant::now() < deadline,
            "timed out\n{}",
            screen(workspace)
        );
        thread::sleep(Duration::from_millis(5));
    }
}

fn screen(workspace: &Workspace) -> String {
    screen_at(workspace, 120, 28)
}

fn screen_at(workspace: &Workspace, columns: u16, rows: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(columns, rows)).unwrap();
    terminal.draw(|frame| workspace.draw(frame)).unwrap();

    terminal.backend().to_string()
}

fn change_notes_mode(workspace: &mut Workspace, direction: KeyCode) {
    prefix(workspace, 's');
    assert!(screen(workspace).contains("Input mode"));
    press(workspace, KeyCode::Enter);
    press(workspace, direction);
    press(workspace, KeyCode::BackTab);
    press(workspace, KeyCode::BackTab);
    press(workspace, KeyCode::Enter);
}

fn toggle_notes(workspace: &mut Workspace) {
    prefix(workspace, 'm');
}

fn prefix(workspace: &mut Workspace, action: char) {
    press_control(workspace, 'x');
    press(workspace, KeyCode::Char(action));
    if action == 'g' {
        screen(workspace);
    }
}

fn control(character: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(character), KeyModifiers::CONTROL)
}

fn press_control(workspace: &mut Workspace, character: char) {
    assert_eq!(
        workspace.handle_key(control(character)),
        ControlFlow::Continue(())
    );
}

fn press(workspace: &mut Workspace, key: KeyCode) {
    assert_eq!(
        workspace.handle_key(KeyEvent::from(key)),
        ControlFlow::Continue(())
    );
}

fn type_text(workspace: &mut Workspace, text: &str) {
    for character in text.chars() {
        let key = if character == '\n' {
            KeyCode::Enter
        } else {
            KeyCode::Char(character)
        };
        press(workspace, key);
    }
}

#[test]
fn all_notes_renders_short_page_links_and_opens_the_clicked_page() {
    let profile = Profile::new();
    let paper = profile.paper(1);
    Library::new(profile.library_dir())
        .save(paper.clone(), ReadingPosition::default())
        .unwrap();

    let text = concat!(
        "## Findings\n\n",
        "[arXiv astro-ph/0601001v1, p. 3](didakt://arxiv/astro-ph%2F0601001/v1?p=3)tail\n",
        "[Other](didakt://arxiv/astro-ph%2F0601001/v1?p=2) next"
    );
    let path = profile.notes_path(1);
    fs::write(path, text).unwrap();

    let mut workspace = profile.workspace();
    open_all_notes(&mut workspace);
    for (area, page) in [(Rect::new(0, 0, 124, 28), 3), (Rect::new(0, 0, 58, 18), 2)] {
        let preview = screen_at(&workspace, area.width, area.height);
        if area.width == 124 {
            assert!(
                preview.contains("Cached reading paper, p. 3tail"),
                "{preview}"
            );
        } else {
            assert!(preview.contains("…, p. 2"), "{preview}");
        }
        assert!(!preview.contains("didakt://"), "{preview}");

        click_label_at(&mut workspace, &format!("p. {page}"), area);
        wait_for_document(&mut workspace, &paper.id);
        assert_eq!(workspace.active_document().unwrap().2.page, page);
        wait_for(&mut workspace, |app| {
            shows_reader_page(&screen_at(app, area.width, area.height), page)
        });

        press(&mut workspace, KeyCode::Esc);
        wait_for_text(&mut workspace, "Findings");
    }
    assert_eq!(fs::read_to_string(profile.notes_path(1)).unwrap(), text);
}

#[test]
fn clicking_a_page_from_all_notes_returns_to_the_editor_at_the_same_caret() {
    let profile = Profile::new();
    let paper = save_citation_paper(&profile, 1);
    let path = profile.notes_path(1);
    let original = "Cloud cover\n[Chart](didakt://arxiv/astro-ph%2F0601001/v1?p=2)";
    fs::write(&path, original).unwrap();

    let mut workspace = profile.workspace();
    open_all_notes(&mut workspace);
    wait_for_text(&mut workspace, "Cloud cover");
    press(&mut workspace, KeyCode::Char('e'));
    type_text(&mut workspace, "Compare ");

    click_label(&mut workspace, "p. 2");
    wait_for_document(&mut workspace, &paper.id);
    assert_eq!(workspace.active_document().unwrap().2.page, 2);
    press(&mut workspace, KeyCode::Esc);
    wait_for_text(&mut workspace, "Compare Cloud cover");

    assert!(workspace.handle_paste("tonight. ".into()));
    assert!(screen(&workspace).contains("Compare tonight. Cloud cover"));

    press_control(&mut workspace, 'u');
    assert!(screen(&workspace).contains("Compare Cloud cover"));
    press_control(&mut workspace, 'u');
    assert!(workspace.flush_notes_before_leaving());
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        format!("Compare{original}")
    );
}

#[test]
fn detached_note_links_carry_the_caret_and_undo_history_into_the_reader() {
    let profile = Profile::new();
    let paper = profile.paper(1);
    Library::new(profile.library_dir())
        .save(paper.clone(), ReadingPosition::default())
        .unwrap();

    let text = "tail\n[Reference](didakt://arxiv/astro-ph%2F0601001/v1?p=2)";
    let path = profile.notes_path(1);
    fs::write(&path, text).unwrap();
    let mut workspace = profile.workspace();
    open_all_notes(&mut workspace);
    press(&mut workspace, KeyCode::Enter);
    type_text(&mut workspace, "a");
    assert!(!screen(&workspace).contains("didakt://"));

    click_label(&mut workspace, "p. 2");
    wait_for_document(&mut workspace, &paper.id);
    assert_eq!(workspace.active_document().unwrap().2.page, 2);

    press_control(&mut workspace, 'j');
    type_text(&mut workspace, "b");
    assert!(workspace.flush_notes_before_leaving());
    assert_eq!(fs::read_to_string(&path).unwrap(), format!("ab{text}"));

    press_control(&mut workspace, 'u');
    press_control(&mut workspace, 'u');
    assert!(workspace.flush_notes_before_leaving());
    assert_eq!(fs::read_to_string(path).unwrap(), text);
}

#[test]
fn all_notes_notebook_preview_keeps_the_citation_label_and_target() {
    let profile = Profile::new();
    let paper = profile.paper(1);
    let path = profile.notebook_path(profile.create_notebook_project());
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(
        path,
        "Evidence\n\n[Read two](didakt://arxiv/astro-ph%2F0601001/v1?p=2)",
    )
    .unwrap();

    let mut workspace = profile.workspace();
    open_all_notes(&mut workspace);
    assert!(!screen(&workspace).contains("didakt://"));

    click_label(&mut workspace, "Read two");
    wait_for_document(&mut workspace, &paper.id);
    assert_eq!(workspace.active_document().unwrap().2.page, 2);
}

#[test]
fn note_page_actions_open_the_selected_page_without_bookmarking_detached_edits() {
    let profile = Profile::new();
    let paper = profile.paper(1);
    let text = concat!(
        "Intro\n[One](didakt://arxiv/astro-ph%2F0601001/v1?p=1)\n",
        "[Two](didakt://arxiv/astro-ph%2F0601001/v1?p=2)"
    );
    fs::write(profile.notes_path(1), text).unwrap();

    let mut workspace = profile.workspace();
    open_all_notes(&mut workspace);
    press(&mut workspace, KeyCode::Char('a'));
    press(&mut workspace, KeyCode::Down);
    assert!(screen(&workspace).contains("❯ Go to PDF page 2"));
    press(&mut workspace, KeyCode::Enter);
    wait_for_document(&mut workspace, &paper.id);
    assert_eq!(workspace.active_document().unwrap().2.page, 2);

    press(&mut workspace, KeyCode::Esc);
    wait_for_text(&mut workspace, "Intro");
    press(&mut workspace, KeyCode::Enter);
    type_text(&mut workspace, "New ");
    press(&mut workspace, KeyCode::Down);
    run_note_action(&mut workspace, "Go to PDF page 1");
    wait_for_document(&mut workspace, &paper.id);
    assert_eq!(workspace.active_document().unwrap().2.page, 1);
    press(&mut workspace, KeyCode::Esc);
    wait_for_text(&mut workspace, "New Intro");
    drop(workspace);

    let library = Library::new(profile.library_dir());
    assert!(library.load().unwrap().entries().is_empty());
}

#[test]
fn saved_note_link_returns_to_saved_and_keeps_the_excerpt_short() {
    let profile = Profile::new();
    let paper = profile.paper(1);
    Library::new(profile.library_dir())
        .save(paper.clone(), ReadingPosition::default())
        .unwrap();
    let text = "[arXiv astro-ph/0601001v1, p. 2](didakt://arxiv/astro-ph%2F0601001/v1?p=2)";
    fs::write(profile.notes_path(1), format!("Saved excerpt {text}")).unwrap();
    let settings = profile.library_dir().join("workspace");
    fs::create_dir_all(&settings).unwrap();
    fs::write(
        settings.join("editor-settings.json"),
        r#"{"sidebar_tab":"Citations"}"#,
    )
    .unwrap();

    let mut workspace = profile.workspace();
    press(&mut workspace, KeyCode::Tab);
    wait_for_text(&mut workspace, "n  Notes");
    assert!(!screen(&workspace).contains("didakt://"));

    press(&mut workspace, KeyCode::Char('n'));
    click_label(&mut workspace, "p. 2");
    wait_for_document(&mut workspace, &paper.id);
    assert_eq!(workspace.active_document().unwrap().2.page, 2);
    assert!(screen(&workspace).contains("Saved excerpt"));
    press(&mut workspace, KeyCode::Esc);
    wait_for_text(&mut workspace, "n  Notes");
}

#[test]
fn all_notes_without_follows_keeps_unclassified_notes_visible() {
    let profile = Profile::new();
    fs::write(profile.notes_path(1), "Unclassified").unwrap();

    let mut workspace = profile.workspace();
    open_all_notes(&mut workspace);
    type_text(&mut workspace, "s");
    assert!(screen(&workspace).contains("All subjects"));

    press(&mut workspace, KeyCode::Char(' '));
    press(&mut workspace, KeyCode::Enter);
    assert!(screen(&workspace).contains("Unclassified"));
}

#[test]
fn all_notes_filters_cross_listed_papers_and_project_notebooks_by_followed_subject() {
    let profile = Profile::new();
    let library = Library::new(profile.library_dir());
    let mut paper = profile.paper(1);
    paper.categories.push("cs.AI".into());
    let mut other = profile.paper(2);
    other.categories = vec!["cs.LG".into()];

    for member in [&paper, &other] {
        library
            .save(member.clone(), ReadingPosition::default())
            .unwrap();
    }

    let project = ResearchStore::new(profile.library_dir())
        .apply_project(ProjectCommand::Create {
            name: NOTEBOOK_PROJECT.into(),
            papers: vec![paper.id, other.id],
        })
        .unwrap()
        .id;
    let path = profile.notebook_path(project);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, "Shared notebook").unwrap();
    fs::write(profile.notes_path(1), "Shared paper").unwrap();
    fs::write(profile.notes_path(3), "Unclassified").unwrap();

    let favorites = profile
        .library_dir()
        .join("workspace/discover-favorites.json");
    let follows = r#"{"stars":{},"following":{"cs.AI":null,"field:17":null}}"#;
    fs::write(&favorites, follows).unwrap();

    let mut workspace = profile.workspace();
    open_all_notes(&mut workspace);
    assert!(screen(&workspace).contains("3 notes"));

    type_text(&mut workspace, "s");
    assert!(screen(&workspace).contains("Starred subjects"));
    assert!(workspace.handle_paste("Computer Science".into()));
    press(&mut workspace, KeyCode::Char(' '));
    press(&mut workspace, KeyCode::Enter);

    let filtered = screen(&workspace);
    assert!(filtered.contains("Computer Science"), "{filtered}");
    assert!(filtered.contains("2 notes"));
    assert!(!filtered.contains("Unclassified"));

    type_text(&mut workspace, "s");
    press(&mut workspace, KeyCode::Home);
    press(&mut workspace, KeyCode::Char(' '));
    press(&mut workspace, KeyCode::Esc);
    assert!(screen(&workspace).contains("2 notes"));

    type_text(&mut workspace, "s");
    press(&mut workspace, KeyCode::Home);
    press(&mut workspace, KeyCode::Down);
    press(&mut workspace, KeyCode::Char(' '));
    press(&mut workspace, KeyCode::Enter);
    assert!(screen(&workspace).contains("2 subjects"));
    assert!(screen(&workspace).contains("2 notes"));

    type_text(&mut workspace, "/shared");
    press(&mut workspace, KeyCode::Enter);
    select_project_notebooks(&mut workspace);
    assert!(screen(&workspace).contains("Shared notebook"));
    assert!(screen(&workspace).contains("1 note"));
    assert_eq!(fs::read_to_string(favorites).unwrap(), follows);
}

#[test]
fn paper_tabs_return_the_same_editor_to_all_notes() {
    let profile = Profile::new();
    let path = profile.notes_path(1);
    fs::write(&path, "observation").unwrap();

    let mut workspace = profile.workspace();
    open(&mut workspace, profile.paper(1));
    open_all_notes(&mut workspace);
    press(&mut workspace, KeyCode::Enter);
    assert!(workspace.handle_paste("First ".into()));

    prefix(&mut workspace, ']');
    wait_for_document(&mut workspace, &profile.paper(1).id);
    prefix(&mut workspace, '2');
    assert!(workspace.handle_paste("new ".into()));
    prefix(&mut workspace, 'p');
    press(&mut workspace, KeyCode::Esc);

    assert!(workspace.active_document().is_none());
    assert!(workspace.handle_paste("field ".into()));
    press(&mut workspace, KeyCode::Esc);
    wait_for_text(&mut workspace, "All types");
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        "First new field observation"
    );
}

#[test]
fn closing_a_reader_from_browse_returns_to_the_all_notes_caret() {
    let profile = Profile::new();
    let path = profile.notes_path(1);
    fs::write(&path, "observation").unwrap();
    let mut workspace = profile.workspace();
    open(&mut workspace, profile.paper(1));
    open_all_notes(&mut workspace);
    press(&mut workspace, KeyCode::Enter);
    assert!(workspace.handle_paste("First ".into()));

    prefix(&mut workspace, ']');
    prefix(&mut workspace, 'n');
    let area = Rect::new(0, 0, 120, 28);
    let browse = screen_at(&workspace, area.width, area.height);
    let title = browse.lines().next().unwrap();
    let x = title.find('▐').unwrap();
    let menu = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Right),
        column: title[..x].chars().count() as u16 + 2,
        row: 0,
        modifiers: KeyModifiers::NONE,
    };
    assert!(workspace.handle_mouse(menu, area));
    assert!(screen_at(&workspace, area.width, area.height).contains("Close all"));
    press(&mut workspace, KeyCode::Down);
    press(&mut workspace, KeyCode::Enter);
    assert!(screen(&workspace).contains("Browse papers"));

    press(&mut workspace, KeyCode::Esc);
    assert!(workspace.handle_paste("field ".into()));
    press(&mut workspace, KeyCode::Esc);
    assert_eq!(fs::read_to_string(path).unwrap(), "First field observation");
}

#[test]
fn paper_tabs_block_switch_and_close_on_conflict_and_keep_chat_drafts() {
    let profile = Profile::new();
    let path = profile.notes_path(2);
    fs::write(&path, "Original").unwrap();
    let mut workspace = profile.workspace();
    open(&mut workspace, profile.paper(1));
    press(&mut workspace, KeyCode::Tab);
    type_text(&mut workspace, "private");
    prefix(&mut workspace, 'n');
    assert!(screen(&workspace).contains("Subjects"));
    press(&mut workspace, KeyCode::Esc);
    type_text(&mut workspace, " draft");

    prefix(&mut workspace, 'P');
    prefix(&mut workspace, 'w');
    prefix(&mut workspace, 'P');
    let draft = screen(&workspace);
    assert!(draft.contains("private draft"), "{draft}");

    open(&mut workspace, profile.paper(2));
    assert!(!screen(&workspace).contains("private draft"));
    prefix(&mut workspace, '{');
    prefix(&mut workspace, ']');
    assert!(screen(&workspace).contains("private draft"));
    prefix(&mut workspace, '[');
    prefix(&mut workspace, '}');
    toggle_notes(&mut workspace);

    fs::write(&path, "External").unwrap();
    workspace.handle_paste("Local ".into());
    for action in ['n', '{', '}', '[', 'w'] {
        prefix(&mut workspace, action);
        assert_eq!(
            workspace.active_document().unwrap().0.id,
            profile.paper(2).id
        );
        assert!(screen(&workspace).contains("Local Original"));
        assert_eq!(fs::read_to_string(&path).unwrap(), "External");
    }
}

#[test]
fn paper_tabs_bulk_close_stops_before_removing_any_tab_on_note_conflict() {
    let profile = Profile::new();
    let path = profile.notes_path(3);
    fs::write(&path, "Original").unwrap();
    let mut workspace = profile.workspace();
    open(&mut workspace, profile.paper(1));
    prefix(&mut workspace, 'P');
    open(&mut workspace, profile.paper(2));
    open(&mut workspace, profile.paper(3));
    toggle_notes(&mut workspace);
    fs::write(&path, "External").unwrap();
    workspace.handle_paste("Local ".into());

    assert!(screen(&workspace).contains("Local Original"));
    for steps in [1, 2] {
        prefix(&mut workspace, 'W');
        assert!(screen(&workspace).contains("Close all but pinned"));
        for _ in 0..steps {
            press(&mut workspace, KeyCode::Up);
        }
        press(&mut workspace, KeyCode::Enter);

        let view = screen(&workspace);
        assert!(view.contains("Local Original"), "{view}");
        assert!(view.contains("notes changed on"), "{view}");
        assert_eq!(fs::read_to_string(&path).unwrap(), "External");
    }

    prefix(&mut workspace, 'y');
    assert!(screen(&workspace).contains("Draft kept"));
    prefix(&mut workspace, '[');
    assert_eq!(
        workspace.active_document().unwrap().0.id,
        profile.paper(2).id
    );

    prefix(&mut workspace, 'W');
    press(&mut workspace, KeyCode::Up);
    press(&mut workspace, KeyCode::Enter);
    assert_eq!(
        workspace.active_document().unwrap().0.id,
        profile.paper(1).id
    );
    assert_eq!(fs::read_to_string(path).unwrap(), "External");
}

#[test]
fn paper_tabs_clear_parked_vim_selections_when_switching_to_standard() {
    let profile = Profile::new();
    let path = profile.notes_path(1);
    fs::write(&path, "First\nSecond").unwrap();
    let mut workspace = profile.workspace();
    open(&mut workspace, profile.paper(2));
    open(&mut workspace, profile.paper(1));
    toggle_notes(&mut workspace);
    change_notes_mode(&mut workspace, KeyCode::Right);
    type_text(&mut workspace, "G0v");
    assert!(screen(&workspace).contains("VIM VISUAL"));

    prefix(&mut workspace, '[');
    change_notes_mode(&mut workspace, KeyCode::Left);
    prefix(&mut workspace, ']');
    press(&mut workspace, KeyCode::Backspace);
    assert!(screen(&workspace).contains("FirstSecond"));

    prefix(&mut workspace, '[');
    assert_eq!(fs::read_to_string(path).unwrap(), "FirstSecond");
}

#[test]
fn paper_tabs_save_counted_vim_inserts_completed_on_resume() {
    let profile = Profile::new();
    let path = profile.notes_path(1);
    let mut workspace = profile.workspace();
    open(&mut workspace, profile.paper(2));
    open(&mut workspace, profile.paper(1));
    toggle_notes(&mut workspace);
    change_notes_mode(&mut workspace, KeyCode::Right);
    type_text(&mut workspace, "3ix");

    prefix(&mut workspace, '[');
    change_notes_mode(&mut workspace, KeyCode::Left);
    prefix(&mut workspace, ']');
    assert!(screen(&workspace).contains("xxx"));

    prefix(&mut workspace, '[');
    assert_eq!(fs::read_to_string(path).unwrap(), "xxx");
}

fn export_to_suggested_name(workspace: &mut Workspace, parent: &Path, expected: &str) {
    let folder = parent.join("Reports");
    fs::create_dir(&folder).unwrap();
    assert!(workspace.handle_paste(format!("{}/Rep", parent.display())));
    press(workspace, KeyCode::Tab);
    press(workspace, KeyCode::Enter);
    assert!(screen(workspace).contains("Markdown saved"));

    let files = fs::read_dir(folder)
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(files.len(), 1);
    let path = files[0].path();
    assert_eq!(path.extension().unwrap(), "md");
    assert_eq!(fs::read_to_string(path).unwrap(), expected);
    press(workspace, KeyCode::Esc);
}

fn enter_export_path(workspace: &mut Workspace, path: &Path) {
    assert!(screen(workspace).contains("Markdown"));
    press_control(workspace, 'a');
    assert!(workspace.handle_paste(path.display().to_string()));
    press(workspace, KeyCode::Enter);
}

#[test]
fn export_paper_note_keeps_live_markdown_and_caret_through_replace_and_retry() {
    let profile = Profile::new();
    let mut workspace = profile.workspace();
    open(&mut workspace, profile.paper(1));
    toggle_notes(&mut workspace);

    prefix(&mut workspace, 'e');
    assert!(screen(&workspace).contains("No text to export"));
    press(&mut workspace, KeyCode::Enter);
    assert!(!screen(&workspace).contains("No text to export"));

    prefix(&mut workspace, 'e');
    assert!(screen(&workspace).contains("No text to export"));
    press(&mut workspace, KeyCode::Esc);

    let text = "# 星雲\n\n**Δ** [p. 2](didakt://arxiv/astro-ph%2F0601001/v2?p=2)  \n\n";
    assert!(workspace.handle_paste(text.into()));
    press(&mut workspace, KeyCode::Left);
    prefix(&mut workspace, 'e');

    for (width, height) in [(132, 32), (42, 12)] {
        let dialog = screen_at(&workspace, width, height);
        for label in ["Export note as Markdown", ".md", "Save", "Esc"] {
            assert!(dialog.contains(label), "{dialog}");
        }
    }

    export_to_suggested_name(&mut workspace, profile.0.path(), text);
    prefix(&mut workspace, 'e');
    enter_export_path(&mut workspace, &profile.notes_path(1));
    assert!(screen(&workspace).contains("Choose a different file"));
    assert!(!profile.notes_path(1).exists());

    let file = profile.0.path().join("星雲.md");
    fs::write(&file, "original").unwrap();
    enter_export_path(&mut workspace, &file);
    assert!(screen(&workspace).contains("Replace existing file?"));
    press(&mut workspace, KeyCode::Enter);
    press(&mut workspace, KeyCode::Esc);
    assert_eq!(fs::read_to_string(&file).unwrap(), "original");

    prefix(&mut workspace, 'e');
    enter_export_path(&mut workspace, &file);
    assert!(screen(&workspace).contains("Replace existing file?"));
    fs::write(&file, "changed elsewhere").unwrap();
    press(&mut workspace, KeyCode::Char('y'));
    assert!(screen(&workspace).contains("File changed during export"));
    assert_eq!(fs::read_to_string(&file).unwrap(), "changed elsewhere");

    press(&mut workspace, KeyCode::Enter);
    assert!(screen(&workspace).contains("Replace existing file?"));
    press(&mut workspace, KeyCode::Char('y'));
    assert!(screen(&workspace).contains("Markdown saved"));
    assert_eq!(fs::read_to_string(&file).unwrap(), text);

    press(&mut workspace, KeyCode::Enter);
    type_text(&mut workspace, "more");
    workspace.finish_notes().unwrap();
    let updated = fs::read_to_string(profile.notes_path(1)).unwrap();
    assert_eq!(
        updated,
        format!("{}more\n", text.strip_suffix('\n').unwrap())
    );
}

#[test]
fn export_notebook_reads_preview_then_unsaved_edits_without_flushing_on_failure() {
    let profile = Profile::new();
    let project = profile.create_notebook_project();
    let path = profile.notebook_path(project);
    let original = "Evidence [文](didakt://arxiv/astro-ph%2F0601001/v1?p=3)  ";
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, original).unwrap();

    let mut workspace = profile.workspace();
    open_notebook(&mut workspace);
    wait_for_text(&mut workspace, "Evidence");
    prefix(&mut workspace, 'e');
    assert!(screen(&workspace).contains("agent-audit.md"));
    export_to_suggested_name(&mut workspace, profile.0.path(), original);
    prefix(&mut workspace, 'e');
    let file = profile.0.path().join("review.md");
    enter_export_path(&mut workspace, &file);
    assert_eq!(fs::read_to_string(&file).unwrap(), original);
    press(&mut workspace, KeyCode::Esc);

    press(&mut workspace, KeyCode::Char('e'));
    let compact = screen_at(&workspace, 36, 10);
    for action in ["Back", "Sources", "Cite", "Export"] {
        assert!(compact.contains(action), "{compact}");
    }

    type_text(&mut workspace, "e **draft** ");
    prefix(&mut workspace, 'e');
    let invalid = profile.0.path().join("review.txt");
    enter_export_path(&mut workspace, &invalid);
    assert!(screen(&workspace).contains("Choose a .md file"));
    assert!(!invalid.exists());

    enter_export_path(&mut workspace, &profile.0.path().join("missing/file.md"));
    assert!(screen(&workspace).contains("Could not save"));
    assert_eq!(fs::read_to_string(&path).unwrap(), original);

    let copy = profile.0.path().join("edited.md");
    enter_export_path(&mut workspace, &copy);
    assert_eq!(
        fs::read_to_string(copy).unwrap(),
        format!("e **draft** {original}")
    );
    assert_eq!(fs::read_to_string(path).unwrap(), original);
}

#[test]
fn export_all_notes_uses_selected_entry_then_its_live_editor() {
    let profile = Profile::new();
    fs::write(profile.notes_path(2), "Second edition").unwrap();
    let mut workspace = profile.workspace();
    open_all_notes(&mut workspace);
    wait_for_text(&mut workspace, "Second edition");

    prefix(&mut workspace, 'e');
    assert!(screen(&workspace).contains("Export note as Markdown"));
    export_to_suggested_name(&mut workspace, profile.0.path(), "Second edition");
    prefix(&mut workspace, 'e');
    let preview = profile.0.path().join("preview.md");
    enter_export_path(&mut workspace, &preview);
    assert_eq!(fs::read_to_string(preview).unwrap(), "Second edition");
    press(&mut workspace, KeyCode::Esc);

    press(&mut workspace, KeyCode::Enter);
    type_text(&mut workspace, "Ψ ");
    prefix(&mut workspace, 'e');
    let draft = profile.0.path().join("draft.md");
    enter_export_path(&mut workspace, &draft);
    assert_eq!(fs::read_to_string(draft).unwrap(), "Ψ Second edition");
}

#[test]
fn a_citation_before_a_capture_exports_without_the_private_transfer_marker() {
    let profile = Profile::new();
    let project = profile.create_notebook_project();
    let path = profile.notebook_path(project);
    let marker = "<!-- didakt-transfer:12345678-1234-1234-1234-123456789abc -->";
    let excerpt = "## Paper note\n\n> Earlier observation.\n";
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, format!("{marker}\n\n{excerpt}")).unwrap();

    let mut workspace = profile.workspace();
    open_notebook(&mut workspace);
    wait_for_text(&mut workspace, "Earlier observation");
    press(&mut workspace, KeyCode::Char('e'));
    let citation = "[Sample, p. 9](didakt://arxiv/2612.90001/v1?p=9)";
    assert!(workspace.handle_paste(citation.into()));
    press(&mut workspace, KeyCode::Esc);
    wait_for_text(&mut workspace, "e  Edit");

    let preview = screen(&workspace);
    assert!(preview.contains("Sample, p. 9"));
    assert!(!preview.contains("didakt-transfer"));

    prefix(&mut workspace, 'e');
    let copy = profile.0.path().join("review.md");
    enter_export_path(&mut workspace, &copy);
    assert_eq!(
        fs::read_to_string(copy).unwrap(),
        format!("{citation}\n\n{excerpt}")
    );
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        format!("{citation}{marker}\n\n{excerpt}")
    );

    drop(workspace);
    let mut reopened = profile.workspace();
    open_all_notes(&mut reopened);
    wait_for_text(&mut reopened, "Sample, p. 9");
    assert!(!screen(&reopened).contains("didakt-transfer"));
}

#[test]
fn export_rejects_the_source_notebook_from_both_views_and_keeps_it_editable() {
    let profile = Profile::new();
    let project = profile.create_notebook_project();
    let path = profile.notebook_path(project);
    let original = "Evidence\n\n<!-- didakt-transfer:12345678-1234-1234-1234-123456789abc -->\n";
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, original).unwrap();

    for open_view in [open_all_notes, open_notebook] {
        let mut workspace = profile.workspace();
        open_view(&mut workspace);
        wait_for_text(&mut workspace, "Evidence");
        prefix(&mut workspace, 'e');
        enter_export_path(&mut workspace, &path);
        assert!(screen(&workspace).contains("Choose a different file"));
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
    }

    let mut workspace = profile.workspace();
    open_notebook(&mut workspace);
    wait_for_text(&mut workspace, "Evidence");
    press(&mut workspace, KeyCode::Char('e'));
    type_text(&mut workspace, "New ");
    prefix(&mut workspace, 'e');
    enter_export_path(&mut workspace, &path);
    assert!(screen(&workspace).contains("Choose a different file"));

    let sibling = path.with_file_name("copy.md");
    enter_export_path(&mut workspace, &sibling);
    assert!(screen(&workspace).contains("outside Didakt storage"));
    assert!(!sibling.exists());

    let other = profile.notes_path(2);
    fs::create_dir_all(other.parent().unwrap()).unwrap();
    fs::write(&other, "Other paper").unwrap();
    enter_export_path(&mut workspace, &other);
    assert!(screen(&workspace).contains("outside Didakt storage"));
    assert_eq!(fs::read_to_string(other).unwrap(), "Other paper");

    let copy = profile.0.path().join("copy.md");
    enter_export_path(&mut workspace, &copy);
    assert_eq!(fs::read_to_string(copy).unwrap(), "New Evidence\n\n");
    press(&mut workspace, KeyCode::Esc);
    type_text(&mut workspace, "data ");
    workspace.finish_notes().unwrap();
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        format!("New data {original}")
    );
}

#[cfg(unix)]
#[test]
fn all_notes_visual_yank_copies_without_saving_and_keeps_the_register_on_failure() {
    use std::{env, os::unix::fs::PermissionsExt, process::Command};

    // Only the isolated child sees the fake clipboard helpers.
    let Some(bin) = env::var_os("DIDAKT_NOTES_COPY_BIN") else {
        let bin = tempfile::tempdir().unwrap();
        let result = Command::new(env::current_exe().unwrap())
            .arg("all_notes_visual_yank_copies_without_saving_and_keeps_the_register_on_failure")
            .env("DIDAKT_NOTES_COPY_BIN", bin.path())
            .env("PATH", bin.path())
            .env("WAYLAND_DISPLAY", "test")
            .status()
            .unwrap();
        assert!(result.success());
        return;
    };

    let bin = Path::new(&bin);
    assert_eq!(env::var_os("PATH").unwrap(), bin);
    let profile = Profile::new();
    let path = profile.notes_path(1);
    let original = "alpha beta";
    fs::write(&path, original).unwrap();
    let before = fs::metadata(&path).unwrap().modified().unwrap();

    let mut workspace = profile.workspace();
    open_all_notes(&mut workspace);
    press(&mut workspace, KeyCode::Enter);
    change_notes_mode(&mut workspace, KeyCode::Right);
    type_text(&mut workspace, "ve");
    wait_for_text(&mut workspace, "VIM VISUAL");
    type_text(&mut workspace, "y");
    wait_for_text(&mut workspace, "Copy failed");
    assert!(screen(&workspace).contains("VIM NORMAL"));

    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), before);

    type_text(&mut workspace, "P");
    assert!(screen(&workspace).contains("alphaalpha beta"));
    type_text(&mut workspace, "u");

    let helper = if cfg!(target_os = "macos") {
        "pbcopy"
    } else {
        "wl-copy"
    };
    let program = bin.join(helper);
    fs::write(
        &program,
        "#!/bin/sh\n/bin/cat > \"$DIDAKT_NOTES_COPY_BIN/copied\"\n",
    )
    .unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o700)).unwrap();
    type_text(&mut workspace, "0wvey");
    wait_for_text(&mut workspace, "Copied");
    assert_eq!(fs::read_to_string(bin.join("copied")).unwrap(), "beta");

    let mut terminal = Terminal::new(TestBackend::new(120, 28)).unwrap();
    terminal.draw(|frame| workspace.draw(frame)).unwrap();
    let buffer = terminal.backend().buffer();
    let index = buffer
        .content()
        .windows(original.len())
        .position(|cells| cells.iter().map(|cell| cell.symbol()).collect::<String>() == original)
        .unwrap();
    let (start, row) = buffer.pos_of(index);

    let left = MouseButton::Left;
    for (kind, column) in [
        (MouseEventKind::Down(left), start),
        (MouseEventKind::Drag(left), start + 4),
        (MouseEventKind::Up(left), start + 4),
    ] {
        workspace.handle_mouse(
            MouseEvent {
                kind,
                row,
                column,
                modifiers: KeyModifiers::NONE,
            },
            Rect::new(0, 0, 120, 28),
        );
    }

    let copied = bin.join("copied");
    wait_for(&mut workspace, |_| {
        fs::read_to_string(&copied).is_ok_and(|text| text == "alpha")
    });
    assert!(screen(&workspace).contains("VIM VISUAL"));
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
}

#[test]
fn space_prefix_preserves_note_text_and_keyboard_recovery() {
    let profile = Profile::new();
    let settings = profile.library_dir().join("workspace/editor-settings.json");
    fs::create_dir_all(settings.parent().unwrap()).unwrap();
    fs::write(settings, r#"{"prefix_key":"Space"}"#).unwrap();
    let path = profile.notes_path(1);
    fs::write(&path, "Original").unwrap();

    let mut local = profile.workspace();
    let mut other = profile.workspace();
    for window in [&mut local, &mut other] {
        open(window, profile.paper(1));
        press(window, KeyCode::Char(' '));
        press(window, KeyCode::Char('m'));
    }
    other.handle_paste("External ".into());
    other.finish_notes().unwrap();

    type_text(&mut local, "Are you ");
    wait_for_text(&mut local, "Keep a copy");
    let frame = screen(&local);
    assert!(frame.contains("Ctrl+x y"), "{frame}");
    assert!(frame.contains("Are you Original"), "{frame}");
    prefix(&mut local, 'y');
    assert!(screen(&local).contains("Draft kept in All notes"));
    assert_eq!(fs::read_to_string(path).unwrap(), "External Original");
}

#[test]
fn space_prefix_leaves_vim_search_and_insert_input_intact() {
    let profile = Profile::new();
    let settings = profile.library_dir().join("workspace/editor-settings.json");
    fs::create_dir_all(settings.parent().unwrap()).unwrap();
    fs::write(settings, r#"{"prefix_key":"Space","input_mode":"vim"}"#).unwrap();
    let path = profile.notes_path(1);
    fs::write(&path, "two words").unwrap();

    let mut workspace = profile.workspace();
    open(&mut workspace, profile.paper(1));
    type_text(&mut workspace, " m");
    wait_for_text(&mut workspace, "VIM NORMAL");
    assert!(screen(&workspace).contains("Space s"));

    type_text(&mut workspace, "/two words");
    let search = screen(&workspace);
    assert!(search.contains("/two words"), "{search}");
    assert!(search.contains("Ctrl+x s"), "{search}");

    press(&mut workspace, KeyCode::Esc);
    type_text(&mut workspace, "ia word ");
    press(&mut workspace, KeyCode::Esc);
    assert!(screen(&workspace).contains("Space s"));
    assert!(workspace.flush_notes_before_leaving());
    assert_eq!(fs::read_to_string(path).unwrap(), "a word two words");
}
