use std::fs;
use std::thread;
use std::time::{Duration, Instant};

use ratatui::{Terminal, backend::TestBackend};

use super::*;
use crate::library::Library;
use crate::workspace::zotero::tests::{ARTICLE, BOOK, PDF, rdf};

const SCREEN: Rect = Rect::new(0, 0, 144, 43);

struct Session {
    workspace: Workspace,
    root: tempfile::TempDir,
}

impl Session {
    fn open(body: &str) -> Self {
        let root = tempfile::tempdir().unwrap();
        let library = root.path().join("library");
        let cache = root.path().join("pdf");

        let mut workspace = Workspace::with_profile(library, cache).unwrap();
        fs::write(root.path().join("研究.rdf"), rdf(body)).unwrap();

        let _ = workspace.handle_key(KeyCode::Char('i').into());

        let session = Self { workspace, root };
        assert!(session.screen().contains("Zotero RDF file"));
        session
    }

    fn paste_export(&mut self) {
        let path = self.root.path().join("研究.rdf");
        assert!(self.workspace.handle_paste(path.display().to_string()));
    }

    fn saved(&self) -> usize {
        let library = Library::new(self.root.path().join("library"));
        library.load().unwrap().entries().len()
    }

    fn dialog(&self) -> &Dialog {
        self.workspace.zotero.as_deref().unwrap()
    }

    fn draw(&self, width: u16, height: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| self.workspace.draw(frame)).unwrap();
        terminal.backend().to_string()
    }

    fn screen(&self) -> String {
        self.draw(SCREEN.width, SCREEN.height)
    }

    fn key(&mut self, code: KeyCode) {
        let _ = self.workspace.handle_key(code.into());
    }

    fn mouse(&mut self, target: Rect, kind: MouseEventKind) {
        assert!(!target.is_empty());
        let event = MouseEvent {
            kind,
            column: target.x,
            row: target.y,
            modifiers: KeyModifiers::NONE,
        };
        self.workspace.handle_mouse(event, SCREEN);
    }

    fn click(&mut self, target: Rect) {
        self.mouse(target, MouseEventKind::Down(MouseButton::Left));
    }

    fn finish_job(&mut self) -> String {
        let start = Instant::now();
        while matches!(self.dialog().step, Step::Running { .. }) {
            self.workspace.poll_zotero();
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "{}",
                self.screen()
            );
            thread::sleep(Duration::from_millis(5));
        }
        self.screen()
    }
}

#[test]
fn review_requires_confirmation_and_repeating_the_import_keeps_one_copy() {
    let mut app = Session::open(&format!("{ARTICLE}{BOOK}"));
    let files = app.root.path().join("files/42");
    fs::create_dir_all(&files).unwrap();
    fs::write(files.join("one copy.pdf"), PDF).unwrap();
    app.paste_export();
    app.key(KeyCode::Enter);
    assert!(app.screen().contains("Reviewing Zotero export"));
    let review = app.finish_job();
    for label in [
        "2 Zotero items",
        "1 with PDF",
        "1 metadata only",
        "1 with notes/tags",
    ] {
        assert!(review.contains(label), "{review}");
    }

    app.key(KeyCode::Enter);
    assert!(!app.workspace.handle_paste("ignored".into()));
    assert!(matches!(app.dialog().step, Step::Review(_)));
    assert_eq!(app.saved(), 0);

    app.key(KeyCode::Char('y'));
    assert!(app.screen().contains("Importing from Zotero"));
    assert!(app.finish_job().contains("Import complete"));

    let Step::Finished(report) = &app.dialog().step else {
        panic!("missing receipt");
    };
    assert_eq!((report.saved, report.projects, report.notes), (2, 2, 1));

    app.key(KeyCode::Enter);
    assert!(app.workspace.zotero.is_none());
    assert_eq!(app.saved(), 2);

    app.key(KeyCode::Char('i'));
    app.screen();
    app.paste_export();
    app.click(app.dialog().targets.get().submit);
    app.finish_job();

    let submit = app.dialog().targets.get().submit;
    app.mouse(submit, MouseEventKind::Moved);
    app.click(submit);
    app.finish_job();

    let Step::Finished(report) = &app.dialog().step else {
        panic!("missing repeat receipt");
    };
    assert_eq!((report.saved, report.existing, report.notes), (0, 2, 0));

    app.click(app.dialog().targets.get().submit);
    assert!(app.workspace.zotero.is_none());
    assert_eq!(app.saved(), 2);
}

#[test]
fn invalid_paths_can_be_replaced_and_back_never_writes() {
    let mut app = Session::open(BOOK);
    app.key(KeyCode::Enter);
    assert!(app.screen().contains("Enter a Zotero RDF file path"));
    app.workspace.handle_paste("one\ntwo".into());
    assert!(app.screen().contains("single path"));

    app.click(app.dialog().targets.get().path);
    app.key(KeyCode::Char('/'));
    app.key(KeyCode::Enter);
    assert!(app.finish_job().contains("Select a Zotero RDF file"));

    let select = KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL);
    let _ = app.workspace.handle_key(select);
    app.paste_export();
    app.key(KeyCode::Enter);
    assert!(app.finish_job().contains("1 Zotero item"));

    app.click(app.dialog().targets.get().back);
    assert!(app.screen().contains("研究.rdf"));
    app.key(KeyCode::Esc);
    assert!(app.workspace.zotero.is_none());
    assert_eq!(app.saved(), 0);
}

#[test]
fn long_reviews_scroll_to_the_last_warning_without_exposing_hidden_actions() {
    let orphans = "<bib:Memo/>".repeat(503);
    let mut app = Session::open(&format!("{BOOK}{orphans}"));
    app.paste_export();
    app.key(KeyCode::Enter);
    app.finish_job();
    assert!(app.draw(38, 16).contains("Saved papers"));
    app.key(KeyCode::End);
    assert!(app.draw(38, 16).contains("3 more notices"));

    app.key(KeyCode::Home);
    app.key(KeyCode::PageDown);
    assert_eq!(app.dialog().scroll.get(), app.dialog().page.get());
    app.key(KeyCode::PageUp);
    app.key(KeyCode::Down);
    assert_eq!(app.dialog().scroll.get(), 1);
    app.key(KeyCode::Up);

    app.screen();
    app.mouse(SCREEN, MouseEventKind::ScrollDown);
    assert_eq!(app.dialog().scroll.get(), 3);
    app.mouse(SCREEN, MouseEventKind::ScrollUp);
    assert_eq!(app.dialog().scroll.get(), 0);

    app.draw(24, 10);

    app.key(KeyCode::Char('y'));
    assert!(matches!(app.dialog().step, Step::Review(_)));
    assert_eq!(app.saved(), 0);
}

#[test]
fn cancelling_waits_for_the_worker_and_disconnect_allows_retry() {
    let mut app = Session::open(BOOK);
    let (sender, result) = mpsc::channel();
    let progress = Arc::new(Progress::default());
    app.workspace.zotero.as_mut().unwrap().step = Step::Running {
        importing: true,
        progress: progress.clone(),
        result,
        completed: 0,
    };

    progress.completed.store(3, Ordering::Relaxed);
    assert!(app.workspace.poll_zotero());
    assert!(!app.workspace.poll_zotero());
    assert!(app.screen().contains("Processed 3"));

    app.key(KeyCode::Esc);
    assert!(progress.stopped.load(Ordering::Relaxed));
    assert!(app.screen().contains("Stopping"));

    drop(sender);
    assert!(app.finish_job().contains("Library unavailable"));
    app.paste_export();
    app.key(KeyCode::Enter);
    assert!(app.finish_job().contains("Review Zotero import"));
    assert_eq!(app.saved(), 0);
}

#[test]
fn lost_pdf_after_review_reports_partial_success_and_keeps_the_book() {
    let mut app = Session::open(&format!("{ARTICLE}{BOOK}"));
    let files = app.root.path().join("files/42");
    fs::create_dir_all(&files).unwrap();
    let pdf = files.join("one copy.pdf");
    fs::write(&pdf, PDF).unwrap();
    app.paste_export();
    app.key(KeyCode::Enter);
    app.finish_job();

    fs::remove_file(pdf).unwrap();

    app.key(KeyCode::Char('y'));
    let receipt = app.finish_job();
    assert!(receipt.contains("Partial import"), "{receipt}");
    assert!(receipt.contains("Saved changes kept"));
    assert_eq!(app.saved(), 1);
}

#[test]
fn stopped_receipt_distinguishes_saved_changes_from_pending_work() {
    let mut app = Session::open(BOOK);
    let report = Report {
        stopped: true,
        saved: 1,
        ..Report::default()
    };

    app.workspace.zotero.as_mut().unwrap().step = Step::Finished(report);
    let receipt = app.screen();
    assert!(receipt.contains("Import stopped"));
    assert!(receipt.contains("Saved changes kept. Import again to retry."));
    assert!(app.draw(38, 16).contains("Added  1"));
    app.key(KeyCode::Esc);
    assert!(app.workspace.zotero.is_none());
}
