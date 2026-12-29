use std::{
    fs,
    net::TcpListener,
    num::NonZeroU32,
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use didakt::{
    discovery::{Completion, FeedResults},
    library::{Library, ReadingPosition},
    paper::{Paper, PaperId},
    projects::{ProjectCommand, ProjectId},
    workspace::{Workspace, research::ResearchStore},
};
use ratatui::{Terminal, backend::TestBackend, layout::Rect, text::Line};
use tempfile::TempDir;

const CASE_TIMEOUT: Duration = Duration::from_secs(5);
const PROFILE_PDF: &[u8] = include_bytes!("../fixtures/physical-pages.pdf");
const PROJECT: &str = "Agent evaluations";
const SIDEBAR_WIDTH: usize = 32;
const WIDE: Rect = Rect::new(0, 0, 160, 44);

#[test]
fn notebook_links_open_the_cached_page_after_unlinking_a_saved_paper() {
    let fixture = Fixture::new();
    fixture.store.unlink_saved(&fixture.b.id).unwrap();
    fixture.write_notebook("[Replication notes](didakt://arxiv/2610.90002/v1?p=3)");

    let mut workspace = fixture.workspace();
    open_notebook(&mut workspace);
    click(&mut workspace, "Replication notes");
    wait_for_page(&mut workspace, 3);
    assert_eq!(workspace.active_document().unwrap().0.id, fixture.b.id);
    key(&mut workspace, KeyCode::Esc);
    wait_for_text(&mut workspace, "Replication notes");
    key(&mut workspace, KeyCode::Esc);
    wait_for_text(&mut workspace, "Agent evaluations / Papers");
}

#[test]
fn browse_after_restoring_a_cited_tab_returns_to_the_latest_reader() {
    let fixture = Fixture::new();
    fixture.write_notebook("[Replication notes](didakt://arxiv/2610.90002/v1?p=1)");
    let mut workspace = fixture.workspace();
    workspace.open(fixture.a.clone());
    wait_for_page(&mut workspace, 2);
    open_browse_result(&mut workspace, &fixture.b);
    wait_for_page(&mut workspace, 3);

    // The citation keeps B's original return path to A while A opens from the citation.
    open_notebook(&mut workspace);
    click(&mut workspace, "Replication notes");
    wait_for_page(&mut workspace, 1);
    open_browse_result(&mut workspace, &fixture.a);
    wait_for_page(&mut workspace, 2);

    let third = fixture.cached_paper("2610.90003", "Inference controls");
    open_browse_result(&mut workspace, &third);
    wait_for_page(&mut workspace, 1);
    prefix(&mut workspace, '[');
    assert_eq!(workspace.active_document().unwrap().0.id, fixture.b.id);
    key(&mut workspace, KeyCode::Esc);
    wait_for_text(&mut workspace, "Agent evaluations / Notebook");
    key(&mut workspace, KeyCode::Esc);
    wait_for_text(&mut workspace, "Agent evaluations / Papers");
    prefix(&mut workspace, '[');
    assert_eq!(workspace.active_document().unwrap().0.id, third.id);

    let fourth = fixture.cached_paper("2610.90004", "Inference comparison");
    open_browse_result(&mut workspace, &fourth);
    wait_for_page(&mut workspace, 1);
    assert_eq!(workspace.active_document().unwrap().0.id, fourth.id);
    key(&mut workspace, KeyCode::Esc);
    wait_for_text(&mut workspace, &fourth.title);
    key(&mut workspace, KeyCode::Esc);
    assert_eq!(workspace.active_document().unwrap().0.id, third.id);
}

fn close_source_under_browse(workspace: &mut Workspace, action: &str) {
    prefix(workspace, 'n');
    let browse = wait_for_text(workspace, "Subjects");
    let first = browse.lines().next().unwrap();
    let start = first.find("Measuring").unwrap();
    let menu = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Right),
        column: Line::raw(&first[..start]).width() as u16,
        row: 0,
        modifiers: KeyModifiers::NONE,
    };
    assert!(workspace.handle_mouse(menu, WIDE));
    wait_for_text(workspace, "Close all but pinned");
    key(workspace, KeyCode::Down);
    if action == "Close all but pinned" {
        key(workspace, KeyCode::Down);
        key(workspace, KeyCode::Down);
    }
    key(workspace, KeyCode::Enter);
    assert!(draw(workspace, WIDE).contains("Subjects"));
}

#[test]
fn opening_another_notebook_from_browse_discards_the_closed_sources_return() {
    let fixture = Fixture::new();
    let original = "[Replication notes](didakt://arxiv/2610.90002/v1?p=1)";
    fixture.write_notebook(original);
    let other = fixture
        .store
        .apply_project(ProjectCommand::Create {
            name: "Replication group".into(),
            papers: Vec::new(),
        })
        .unwrap()
        .id;
    let path = fixture
        .library
        .join("workspace/projects")
        .join(other.to_string())
        .join("notebook.md");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, "Other project").unwrap();

    let mut workspace = fixture.workspace();
    open_notebook(&mut workspace);
    click(&mut workspace, "Replication notes");
    wait_for_page(&mut workspace, 1);
    close_source_under_browse(&mut workspace, "Close");

    // Expand the last project and select its notebook directly from Browse.
    prefix(&mut workspace, 'r');
    for code in [
        KeyCode::End,
        KeyCode::Up,
        KeyCode::Right,
        KeyCode::End,
        KeyCode::Up,
        KeyCode::Enter,
    ] {
        key(&mut workspace, code);
    }
    wait_for_text(&mut workspace, "Replication group / Notebook");
    wait_for_text(&mut workspace, "Other project");
    key(&mut workspace, KeyCode::Char('e'));
    assert!(workspace.handle_paste("Updated ".into()));
    key(&mut workspace, KeyCode::Esc);
    workspace.finish_notes().unwrap();
    assert_eq!(fs::read_to_string(path).unwrap(), "Updated Other project");
    assert_eq!(
        fs::read_to_string(fixture.notebook_path()).unwrap(),
        original
    );
}

#[test]
fn closing_a_covered_notebook_source_keeps_the_notebook_available() {
    for action in ["Close", "Close all but pinned"] {
        let fixture = Fixture::new();
        fixture.write_notebook("[Replication notes](didakt://arxiv/2610.90002/v1?p=1)");
        let mut workspace = fixture.workspace();
        workspace.open(fixture.a.clone());
        wait_for_page(&mut workspace, 2);
        prefix(&mut workspace, 'P');

        open_notebook(&mut workspace);
        click(&mut workspace, "Replication notes");
        wait_for_page(&mut workspace, 1);
        close_source_under_browse(&mut workspace, action);

        key(&mut workspace, KeyCode::Esc);
        wait_for_text(&mut workspace, "Replication notes");
        prefix(&mut workspace, ']');
        wait_for_page(&mut workspace, 2);
        key(&mut workspace, KeyCode::Esc);
        wait_for_text(&mut workspace, "Replication notes");
    }
}

#[test]
fn paper_tabs_return_to_the_project_notebook_after_switching_readers() {
    let fixture = Fixture::new();
    fixture.write_notebook("Independent replication");
    let mut workspace = fixture.workspace();
    workspace.open(fixture.a.clone());
    wait_for_page(&mut workspace, 2);
    workspace.open(fixture.b.clone());
    wait_for_page(&mut workspace, 3);

    open_notebook(&mut workspace);
    wait_for_text(&mut workspace, "Independent replication");
    prefix(&mut workspace, ']');
    wait_for_page(&mut workspace, 2);
    prefix(&mut workspace, ']');
    wait_for_page(&mut workspace, 3);

    key(&mut workspace, KeyCode::Esc);
    wait_for_text(&mut workspace, "Independent replication");
    assert!(workspace.active_document().is_none());
    key(&mut workspace, KeyCode::Esc);
    wait_for_text(&mut workspace, "Agent evaluations / Papers");
}

#[test]
fn paper_tabs_reload_notes_edited_during_a_notebook_visit() {
    let fixture = Fixture::new();
    fixture.write_notebook("[Replication notes](didakt://arxiv/2610.90002/v1?p=1)");
    let mut workspace = fixture.workspace();
    workspace.open(fixture.b.clone());
    wait_for_page(&mut workspace, 3);
    prefix(&mut workspace, 'm');
    assert!(workspace.handle_paste("First observation".into()));

    workspace.open(fixture.a.clone());
    wait_for_page(&mut workspace, 2);
    open_notebook(&mut workspace);
    click(&mut workspace, "Replication notes");
    wait_for_page(&mut workspace, 1);
    wait_for_text(&mut workspace, "First observation");
    prefix(&mut workspace, 'l');
    assert!(workspace.handle_paste("Revised finding".into()));
    key(&mut workspace, KeyCode::Esc);
    wait_for_text(&mut workspace, "Agent evaluations / Notebook");

    key(&mut workspace, KeyCode::Esc);
    prefix(&mut workspace, ']');
    wait_for_page(&mut workspace, 3);
    wait_for_text(&mut workspace, "Revised finding");
}

#[test]
fn reader_actions_capture_the_displayed_page_and_restore_the_reader_after_opening_notebook() {
    let fixture = Fixture::new();
    let mut workspace = fixture.workspace();
    workspace.open(fixture.a.clone());
    wait_for_page(&mut workspace, 2);
    open_reader_action(&mut workspace, "Send this page to notebook");

    wait_for_text(&mut workspace, "Excerpt from p. 2");
    assert!(workspace.handle_paste("Both trials used the same budget.".into()));
    key(&mut workspace, KeyCode::Tab);
    key(&mut workspace, KeyCode::Enter);
    key(&mut workspace, KeyCode::Enter);
    wait_for_text(&mut workspace, "To Agent evaluations");
    click(&mut workspace, "Append");
    wait_for_text(&mut workspace, "Open notebook");

    assert!(workspace.accepts_paste());
    assert!(!workspace.handle_paste("o".into()));
    assert_eq!(workspace.active_document().unwrap().2.page, 2);

    key(&mut workspace, KeyCode::Char('o'));
    wait_for_text(&mut workspace, "Both trials used the same budget.");
    let path = fixture
        .library
        .join("workspace/projects")
        .join(fixture.project.to_string())
        .join("notebook.md");
    assert!(
        fs::read_to_string(path)
            .unwrap()
            .contains("didakt://arxiv/2610.90001/v1?p=2")
    );
    key(&mut workspace, KeyCode::Esc);
    wait_for_page(&mut workspace, 2);
    assert_eq!(workspace.active_document().unwrap().0.id, fixture.a.id);
}

#[test]
fn paper_only_notebook_link_uses_the_saved_position_and_keeps_preview_offset() {
    let fixture = Fixture::new();
    let path = fixture
        .library
        .join("workspace/projects")
        .join(fixture.project.to_string())
        .join("notebook.md");
    fs::create_dir_all(path.parent().unwrap()).unwrap();

    let mut markdown = String::from("# Beginning of notebook\n\n");
    for index in 1..=48 {
        markdown.push_str(&format!("Finding {index}\n\n"));
    }
    markdown.push_str("[Continue reading B](didakt://arxiv/2610.90002/v1)\n");
    fs::write(path, markdown).unwrap();

    let mut workspace = fixture.workspace();
    open_notebook(&mut workspace);
    wait_for_text(&mut workspace, "Beginning of notebook");
    key(&mut workspace, KeyCode::End);
    let scrolled = wait_for_text(&mut workspace, "Continue reading B");
    assert!(!scrolled.contains("Beginning of notebook"));

    click(&mut workspace, "Continue reading B");
    wait_for_page(&mut workspace, 3);
    assert_eq!(workspace.active_document().unwrap().0.id, fixture.b.id);
    key(&mut workspace, KeyCode::Esc);

    let restored = wait_for_text(&mut workspace, "Continue reading B");
    assert!(!restored.contains("Beginning of notebook"));
}

#[test]
fn same_edition_browse_detour_keeps_the_notebook_source_picker() {
    let fixture = Fixture::new();
    fixture.write_notebook("[Budget result](didakt://arxiv/2610.90001/v1?p=2)");
    let mut workspace = fixture.workspace();
    open_notebook(&mut workspace);
    wait_for_text(&mut workspace, "Budget result");
    key(&mut workspace, KeyCode::Char('g'));
    wait_for_text(&mut workspace, "p. 2  Inference budget");
    key(&mut workspace, KeyCode::Enter);
    wait_for_page(&mut workspace, 2);

    open_browse_result(&mut workspace, &fixture.a);
    wait_for_page(&mut workspace, 2);
    key(&mut workspace, KeyCode::Esc);
    wait_for_text(&mut workspace, "Subjects");
    key(&mut workspace, KeyCode::Esc);
    wait_for_page(&mut workspace, 2);

    key(&mut workspace, KeyCode::Esc);
    wait_for_text(&mut workspace, "p. 2  Inference budget");
    key(&mut workspace, KeyCode::Esc);
    wait_for_text(&mut workspace, "Budget result");
}

#[test]
fn following_a_source_from_the_editor_cannot_restore_stale_editable_text() {
    let fixture = Fixture::new();
    fixture.write_notebook("[Budget result](didakt://arxiv/2610.90001/v1?p=2)");
    let mut workspace = fixture.workspace();
    open_notebook(&mut workspace);
    wait_for_text(&mut workspace, "Budget result");
    key(&mut workspace, KeyCode::Char('e'));
    prefix(&mut workspace, 'g');
    key(&mut workspace, KeyCode::Enter);
    wait_for_page(&mut workspace, 2);

    let external = "A newer finding was added while the source was open.";
    fixture.write_notebook(external);
    key(&mut workspace, KeyCode::Esc);
    wait_for_text(&mut workspace, external);
    key(&mut workspace, KeyCode::Esc);
    wait_for_text(&mut workspace, "e  Edit");
    key(&mut workspace, KeyCode::Esc);
    wait_for_text(&mut workspace, "Agent evaluations / Papers");
    assert_eq!(
        fs::read_to_string(fixture.notebook_path()).unwrap(),
        external
    );
}

#[test]
fn another_project_notebook_does_not_replace_the_sources_return_document() {
    let fixture = Fixture::new();
    fixture.write_notebook("[Budget result](didakt://arxiv/2610.90001/v1?p=2)");
    let other_project = "Replication group";
    fixture
        .store
        .apply_project(ProjectCommand::Create {
            name: other_project.into(),
            papers: Vec::new(),
        })
        .unwrap();
    let mut workspace = fixture.workspace();
    open_notebook(&mut workspace);
    click(&mut workspace, "Budget result");
    wait_for_page(&mut workspace, 2);

    start_notebook_excerpt(&mut workspace);
    click(&mut workspace, other_project);
    key(&mut workspace, KeyCode::Enter);
    wait_for_text(&mut workspace, "To Replication group");
    click(&mut workspace, "Append");
    wait_for_text(&mut workspace, "Open notebook");
    key(&mut workspace, KeyCode::Char('o'));
    wait_for_text(&mut workspace, "Replication group / Notebook");
    wait_for_text(&mut workspace, "Notes on a replication.");

    key(&mut workspace, KeyCode::Esc);
    wait_for_page(&mut workspace, 2);
    key(&mut workspace, KeyCode::Esc);
    let notebook = wait_for_text(&mut workspace, "Budget result");
    assert!(
        notebook.contains("Agent evaluations / Notebook"),
        "{notebook}"
    );
    assert!(!notebook.contains("Notes on a replication."), "{notebook}");
}

#[test]
fn opening_the_same_notebook_after_appending_returns_to_its_existing_view() {
    let fixture = Fixture::new();
    let mut workspace = append_from_notebook_source(&fixture);
    key(&mut workspace, KeyCode::Char('o'));
    wait_for_text(&mut workspace, "p. 2  Inference budget");

    key(&mut workspace, KeyCode::Esc);
    wait_for_text(&mut workspace, "Notes on a replication.");
    key(&mut workspace, KeyCode::Esc);
    wait_for_text(&mut workspace, "Agent evaluations / Papers");
    assert!(workspace.active_document().is_none());
}

#[test]
fn opening_the_appended_source_notebook_closes_the_shortcut_browse_visit() {
    let fixture = Fixture::new();
    let mut workspace = append_from_notebook_source(&fixture);
    prefix(&mut workspace, 'n');
    wait_for_text(&mut workspace, "Subjects");

    prefix(&mut workspace, 'o');
    wait_for_text(&mut workspace, "p. 2  Inference budget");
    key(&mut workspace, KeyCode::Esc);
    wait_for_text(&mut workspace, "Notes on a replication.");
}

fn append_from_notebook_source(fixture: &Fixture) -> Workspace {
    fixture.write_notebook("[Budget result](didakt://arxiv/2610.90001/v1?p=2)");
    let mut workspace = fixture.workspace();
    open_notebook(&mut workspace);
    wait_for_text(&mut workspace, "Budget result");
    key(&mut workspace, KeyCode::Char('g'));
    wait_for_text(&mut workspace, "p. 2  Inference budget");
    key(&mut workspace, KeyCode::Enter);
    wait_for_page(&mut workspace, 2);

    start_notebook_excerpt(&mut workspace);
    key(&mut workspace, KeyCode::Enter);
    wait_for_text(&mut workspace, "To Agent evaluations");
    click(&mut workspace, "Append");
    wait_for_text(&mut workspace, "Open notebook");
    workspace
}

#[test]
fn notebook_excerpt_quit_waits_for_append_to_finish() {
    let fixture = Fixture::new();
    let mut workspace = fixture.workspace();
    workspace.open(fixture.a.clone());
    wait_for_page(&mut workspace, 2);
    start_notebook_excerpt(&mut workspace);
    key(&mut workspace, KeyCode::Enter);
    wait_for_text(&mut workspace, "To Agent evaluations");
    click(&mut workspace, "Append");

    assert!(!quit(&mut workspace));
    assert!(!draw(&workspace, WIDE).contains("Quit Didakt?"));

    let saved = wait_for_text(&mut workspace, "Open notebook");
    assert!(!saved.contains("Quit Didakt?"));
    assert!(quit(&mut workspace));
}

#[test]
fn terminal_shutdown_protects_a_failed_append_until_retry_succeeds() {
    let fixture = Fixture::new();
    let path = fixture.notebook_path();
    let baseline = "Existing notebook.\n";
    fixture.write_notebook(baseline);
    let lock = fs::File::create(path.with_file_name(".notebook.lock")).unwrap();
    lock.try_lock().unwrap();

    let mut workspace = fixture.workspace();
    workspace.open(fixture.a.clone());
    wait_for_page(&mut workspace, 2);
    start_notebook_excerpt(&mut workspace);
    key(&mut workspace, KeyCode::Enter);
    wait_for_text(&mut workspace, "To Agent evaluations");
    click(&mut workspace, "Append");

    assert!(!workspace.flush_notes_before_quitting());
    assert!(!draw(&workspace, WIDE).contains("Quit Didakt?"));
    wait_for_text(&mut workspace, "notebook is locked by another process");
    assert_eq!(fs::read_to_string(&path).unwrap(), baseline);

    // The event loop can consume a shutdown request on either side of the worker reply.
    assert!(!workspace.flush_notes_before_quitting());
    wait_for_text(&mut workspace, "notebook excerpt");
    assert!(!workspace.flush_notes_before_quitting());
    assert!(!workspace.quit_confirmed());
    key(&mut workspace, KeyCode::Esc);
    wait_for_text(&mut workspace, "Notes on a replication.");

    lock.unlock().unwrap();
    click(&mut workspace, "Retry append");
    wait_for_text(&mut workspace, "Open notebook");
    assert!(workspace.flush_notes_before_quitting());
    let saved = fs::read_to_string(path).unwrap();
    assert!(saved.starts_with(baseline));
    assert_eq!(saved.matches("Notes on a replication.").count(), 1);
}

#[test]
fn notebook_capture_rechecks_a_project_archived_while_preview_is_open() {
    let fixture = Fixture::new();
    let mut workspace = fixture.workspace();
    workspace.open(fixture.a.clone());
    wait_for_page(&mut workspace, 2);
    start_notebook_excerpt(&mut workspace);
    key(&mut workspace, KeyCode::Enter);
    wait_for_text(&mut workspace, "To Agent evaluations");

    fixture
        .store
        .apply_project(ProjectCommand::Archive(fixture.project))
        .unwrap();
    click(&mut workspace, "Append");
    assert!(!quit(&mut workspace));
    assert!(!draw(&workspace, WIDE).contains("Quit Didakt?"));

    let failed = wait_for_text(&mut workspace, "This project is no longer available");
    assert!(failed.contains("Notes on a replication."));
    assert!(!fixture.notebook_path().exists());

    assert!(!quit(&mut workspace));
    wait_for_text(&mut workspace, "notebook excerpt");
    key(&mut workspace, KeyCode::Esc);
    wait_for_text(&mut workspace, "Notes on a replication.");
    key(&mut workspace, KeyCode::Esc);
    wait_for_page(&mut workspace, 2);
}

fn start_notebook_excerpt(workspace: &mut Workspace) {
    open_reader_action(workspace, "Send this page to notebook");
    wait_for_text(workspace, "Excerpt from p. 2");
    assert!(workspace.handle_paste("Notes on a replication.".into()));
    key(workspace, KeyCode::Tab);
    key(workspace, KeyCode::Enter);
}

fn open_excerpt(workspace: &mut Workspace, fixture: &Fixture) {
    workspace.open(fixture.a.clone());
    wait_for_page(workspace, 2);
    open_reader_action(workspace, "Send this page to notebook");
    wait_for_text(workspace, "Excerpt from p. 2");
}

fn quit(workspace: &mut Workspace) -> bool {
    workspace
        .handle_key(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::CONTROL))
        .is_break()
}

#[test]
fn notebook_excerpt_quit_distinguishes_pristine_reverted_and_edited_text() {
    for revert in [false, true] {
        let fixture = Fixture::new();
        let mut workspace = fixture.workspace();
        open_excerpt(&mut workspace, &fixture);

        if revert {
            key(&mut workspace, KeyCode::Char('x'));
            key(&mut workspace, KeyCode::Backspace);
        }

        assert!(quit(&mut workspace));
        assert!(workspace.quit_confirmed());
        assert!(!fixture.notebook_path().exists());
    }

    let fixture = Fixture::new();
    let mut workspace = fixture.workspace();
    open_excerpt(&mut workspace, &fixture);
    assert!(workspace.handle_paste("Original edit".into()));
    assert!(!quit(&mut workspace));
    wait_for_text(&mut workspace, "notebook excerpt");

    key(&mut workspace, KeyCode::Enter);
    wait_for_text(&mut workspace, "Original edit");
    assert!(!workspace.quit_confirmed());

    key(&mut workspace, KeyCode::Tab);
    key(&mut workspace, KeyCode::Enter);
    key(&mut workspace, KeyCode::Enter);
    wait_for_text(&mut workspace, "To Agent evaluations");

    assert!(!quit(&mut workspace));
    key(&mut workspace, KeyCode::Right);
    key(&mut workspace, KeyCode::Enter);
    assert!(workspace.quit_confirmed());
    assert!(!fixture.notebook_path().exists());
}

#[test]
fn notebook_excerpt_quit_blocks_hidden_paste_before_append() {
    for paste in [false, true] {
        let fixture = Fixture::new();
        let mut workspace = fixture.workspace();
        workspace.open(fixture.b.clone());
        wait_for_page(&mut workspace, 3);
        let _ = workspace.handle_key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::CONTROL));
        assert!(workspace.handle_paste("Other draft".into()));
        wait_for_text(&mut workspace, "Other draft");

        open_excerpt(&mut workspace, &fixture);
        assert!(workspace.handle_paste("Visible".into()));
        assert!(!quit(&mut workspace));
        let dialog = wait_for_text(&mut workspace, "Quit Didakt?");
        assert!(dialog.contains("notebook excerpt"));
        assert!(dialog.contains("unsaved paper chats"));

        let compact = draw(&workspace, Rect::new(0, 0, 48, 16));
        assert!(compact.contains("Quit & discard"), "{compact}");
        assert!(workspace.accepts_paste());
        if paste {
            assert!(!workspace.handle_paste("Hidden".into()));
        }

        key(&mut workspace, KeyCode::Esc);
        wait_for_text(&mut workspace, "Visible");
        assert!(workspace.handle_paste(" edit".into()));
        key(&mut workspace, KeyCode::Tab);
        key(&mut workspace, KeyCode::Enter);
        key(&mut workspace, KeyCode::Enter);
        wait_for_text(&mut workspace, "To Agent evaluations");
        click(&mut workspace, "Append");
        wait_for_text(&mut workspace, "Open notebook");

        let saved = fs::read_to_string(fixture.notebook_path()).unwrap();
        assert!(!saved.contains("Hidden"), "{saved}");
        assert!(saved.contains("Visible edit"));
        assert!(!saved.contains("Other draft"));
    }
}

struct Fixture {
    _profile: TempDir,
    library: PathBuf,
    cache: PathBuf,
    store: ResearchStore,
    project: ProjectId,
    a: Paper,
    b: Paper,
}

impl Fixture {
    fn new() -> Self {
        let profile = tempfile::tempdir().unwrap();
        let library = profile.path().join("library");
        let cache = profile.path().join("pdf");
        let unavailable = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        fs::create_dir(&cache).unwrap();

        let saved = Library::new(library.clone());
        let a = fixture_paper("2610.90001", "Inference budget across agents", unavailable);
        let b = fixture_paper(
            "2610.90002",
            "Measuring inference under constraints",
            unavailable,
        );
        for (paper, page) in [(&a, 2), (&b, 3)] {
            fs::write(cache.join(format!("{}.pdf", paper.id)), PROFILE_PDF).unwrap();
            saved
                .save(
                    paper.clone(),
                    ReadingPosition {
                        page,
                        ..ReadingPosition::default()
                    },
                )
                .unwrap();
        }
        let store = ResearchStore::new(library.clone());
        let project = store
            .apply_project(ProjectCommand::Create {
                name: PROJECT.into(),
                papers: vec![a.id.clone(), b.id.clone()],
            })
            .unwrap()
            .id;
        fs::write(
            library.join("workspace/pane-sizes.json"),
            format!(r#"{{"sidebar":{SIDEBAR_WIDTH}}}"#),
        )
        .unwrap();

        Self {
            _profile: profile,
            library,
            cache,
            store,
            project,
            a,
            b,
        }
    }

    fn cached_paper(&self, id: &str, title: &str) -> Paper {
        let mut paper = self.a.clone();
        paper.id = PaperId::new(id, NonZeroU32::MIN);
        paper.title = title.into();
        fs::write(self.cache.join(format!("{}.pdf", paper.id)), PROFILE_PDF).unwrap();
        paper
    }

    fn workspace(&self) -> Workspace {
        Workspace::with_profile(self.library.clone(), self.cache.clone()).unwrap()
    }

    fn notebook_path(&self) -> PathBuf {
        self.library
            .join("workspace/projects")
            .join(self.project.to_string())
            .join("notebook.md")
    }

    fn write_notebook(&self, markdown: &str) {
        let path = self.notebook_path();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, markdown).unwrap();
    }
}

fn fixture_paper(id: &str, title: &str, unavailable: std::net::SocketAddr) -> Paper {
    Paper {
        id: PaperId::new(id, NonZeroU32::MIN),
        title: title.into(),
        authors: Vec::new(),
        summary: String::new(),
        categories: Vec::new(),
        pdf_url: format!("http://{unavailable}/pdf/{id}v1"),
        pdf_check_failed: false,
        published_at: None,
        publication: None,
    }
}

fn wait_for_page(workspace: &mut Workspace, page: usize) {
    let deadline = Instant::now() + CASE_TIMEOUT;
    loop {
        workspace.poll();
        if workspace
            .active_document()
            .is_some_and(|(_, _, position)| position.page == page)
        {
            wait_for_text(workspace, "Actions");
            return;
        }
        assert!(
            Instant::now() < deadline,
            "Reader never reached physical page {page}"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

fn open_browse_result(workspace: &mut Workspace, paper: &Paper) {
    prefix(workspace, 'n');
    wait_for_text(workspace, "Subjects");
    key(workspace, KeyCode::Char('/'));
    assert!(workspace.handle_paste("inference".into()));
    key(workspace, KeyCode::Enter);
    let request = workspace.take_discovery_update().unwrap();
    workspace.finish_discovery(Completion {
        generation: request.generation,
        result: Ok(FeedResults::Papers(vec![paper.clone()])),
    });
    wait_for_text(workspace, &paper.title);
    key(workspace, KeyCode::Enter);
}

fn open_reader_action(workspace: &mut Workspace, action: &str) {
    key(workspace, KeyCode::Char('a'));
    click(workspace, action);
}

fn expand_project(workspace: &mut Workspace) {
    wait_for_text(workspace, PROJECT);
    click(workspace, PROJECT);
    prefix(workspace, 'r');
    key(workspace, KeyCode::Right);
}

fn open_notebook(workspace: &mut Workspace) {
    expand_project(workspace);
    click(workspace, "Notebook");
    wait_for_text(workspace, "Agent evaluations / Notebook");
}

fn prefix(workspace: &mut Workspace, command: char) {
    let _ = workspace.handle_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL));
    key(workspace, KeyCode::Char(command));
}

fn key(workspace: &mut Workspace, code: KeyCode) {
    let _ = workspace.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
}

fn click(workspace: &mut Workspace, label: &str) {
    let frame = wait_for_text(workspace, label);
    let (row, column) = frame
        .lines()
        .enumerate()
        .filter_map(|(row, line)| {
            line.find(label)
                .map(|byte| (row, Line::raw(&line[..byte]).width()))
        })
        .min_by_key(|(row, column)| {
            row.abs_diff(usize::from(WIDE.height / 2))
                + column.abs_diff(usize::from(WIDE.width / 2))
        })
        .unwrap();
    let mouse = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: column as u16,
        row: row as u16,
        modifiers: KeyModifiers::NONE,
    };

    assert!(
        workspace.handle_mouse(mouse, WIDE),
        "No mouse target for {label:?}"
    );
}

fn wait_for_text(workspace: &mut Workspace, needle: &str) -> String {
    let deadline = Instant::now() + CASE_TIMEOUT;
    loop {
        workspace.poll();
        let frame = draw(workspace, WIDE);
        if frame.contains(needle) {
            return frame;
        }

        assert!(Instant::now() < deadline, "{needle:?} was absent:\n{frame}");
        thread::sleep(Duration::from_millis(5));
    }
}

fn draw(workspace: &Workspace, area: Rect) -> String {
    let mut terminal = Terminal::new(TestBackend::new(area.width, area.height)).unwrap();
    terminal.draw(|frame| workspace.draw(frame)).unwrap();
    let buffer = terminal.backend().buffer();

    (0..area.height)
        .map(|row| {
            (0..area.width)
                .map(|column| buffer[(column, row)].symbol())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}
