use std::fs;
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use didakt::library::{Library, ReadingPosition};
use didakt::paper::{Paper, PaperId};
use didakt::theme;
use didakt::workspace::{
    Workspace,
    research::{QueueCommand, ResearchStore},
};
use ratatui::{Terminal, backend::TestBackend};
use tempfile::TempDir;
use time::OffsetDateTime;

const WIDTH: u16 = 100;
const HEIGHT: u16 = 24;
const DEADLINE: Duration = Duration::from_secs(8);
const PDF: &[u8] = include_bytes!("../fixtures/raster-retention.pdf");

#[test]
fn empty_queue_can_find_a_first_paper_and_return_without_saving() {
    let profile = Profile::new();
    let mut workspace = profile.workspace();
    let start = wait(&mut workspace, "Choose a subject or search papers");
    click(&mut workspace, &start, "Reading queue", WIDTH, HEIGHT);

    let message = "No papers in the queue";
    let action = "Enter  Browse papers";
    for (width, height) in [(144, 43), (58, 18)] {
        let queue = wait_at(&mut workspace, message, width, height);
        let mut rows = queue.lines().skip_while(|row| !row.contains(message));
        assert!(rows.nth(2).unwrap().contains(action), "{queue}");
        assert_eq!(queue.matches(action).count(), 1);

        for (binding, label) in [('/', "Search"), ('f', "Finish"), ('x', "Remove")] {
            click(&mut workspace, &queue, label, width, height);
            key(&mut workspace, KeyCode::Char(binding));
            assert!(!workspace.handle_paste("ignored".into()));
            assert_eq!(wait_at(&mut workspace, message, width, height), queue);
        }

        click(&mut workspace, &queue, action, width, height);
        wait_at(
            &mut workspace,
            "Choose a subject or search papers",
            width,
            height,
        );
        key(&mut workspace, KeyCode::Esc);
    }

    // With no room for the illustration, the action still belongs below the message.
    let short = wait_at(&mut workspace, message, WIDTH, 13);
    let mut rows = short.lines().skip_while(|row| !row.contains(message));
    assert!(rows.nth(2).unwrap().contains(action), "{short}");
    click(&mut workspace, &short, action, WIDTH, 13);
    wait(&mut workspace, "Choose a subject or search papers");
    key(&mut workspace, KeyCode::Esc);

    wait(&mut workspace, message);
    key(&mut workspace, KeyCode::Enter);
    wait(&mut workspace, "Choose a subject or search papers");
    assert!(workspace.take_discovery_update().is_none());
    key(&mut workspace, KeyCode::Esc);
    wait(&mut workspace, "No papers in the queue");
}

#[test]
fn queue_filter_keeps_actions_on_visible_editions_and_clear_restores_order() {
    let profile = Profile::new();
    let first = profile.save_and_queue("2611.23001", "Hidden first", 1, false);
    let second = profile.save_and_queue("2611.23002", "Quantum optics", 1, false);
    let third = profile.save_and_queue("2611.23003", "Hidden middle", 1, false);
    let last = profile.save_and_queue("2611.23004", "Quantum fields", 1, false);
    let store = ResearchStore::new(profile.library());

    let mut workspace = profile.workspace();
    enter_queue(&mut workspace);
    let start = wait(&mut workspace, "Up next  4");
    click(&mut workspace, &start, "/  Search", WIDTH, HEIGHT);
    assert!(
        workspace
            .handle_key(KeyCode::Char('q').into())
            .is_continue()
    );
    assert!(workspace.handle_paste("UANTUM\nauTHor".into()));

    let preview = wait_at(&mut workspace, "Up next  2", 58, 18);
    assert!(!preview.contains("Hidden"), "{preview}");
    assert!(!preview.contains("Finish"), "{preview}");
    assert_numbered_row(&preview, "1", "Quantum optics");
    assert_numbered_row(&preview, "2", "Quantum fields");

    key(&mut workspace, KeyCode::Down);
    key(&mut workspace, KeyCode::Enter);
    key(&mut workspace, KeyCode::Char('a'));
    let actions = wait(&mut workspace, "Move earlier");
    click(&mut workspace, &actions, "Move earlier", WIDTH, HEIGHT);
    let unchanged = wait(&mut workspace, "Move earlier");
    assert!(unchanged.contains("Move later"), "{unchanged}");
    key(&mut workspace, KeyCode::Esc);

    key(&mut workspace, KeyCode::Char('x'));
    let removed = wait(&mut workspace, "Undo");
    assert!(removed.contains("Quantum optics"), "{removed}");
    assert!(!removed.contains("Quantum fields"), "{removed}");
    let queue = store.load_queue().unwrap();
    assert_eq!(queue.up_next().len(), 3);
    assert_eq!(queue.up_next()[2].id, third.id);

    key(&mut workspace, KeyCode::Char('u'));
    let restored = wait(&mut workspace, "Up next  2");
    click(&mut workspace, &restored, "Ctrl+C  Clear", WIDTH, HEIGHT);
    let cleared = wait(&mut workspace, "Up next  4");
    assert!(
        cleared
            .lines()
            .any(|row| row.contains('▌') && row.contains("Quantum fields")),
        "{cleared}"
    );

    let queue = store.load_queue().unwrap();
    let ids: Vec<_> = queue.up_next().iter().map(|entry| &entry.id).collect();
    assert_eq!(ids, [&first.id, &second.id, &third.id, &last.id]);
}

#[test]
fn queue_filter_opens_the_matching_author_and_keeps_the_query_on_return() {
    let profile = Profile::new();
    profile.save_and_queue("2611.23001", "Hidden paper", 1, true);
    let mut target = profile.save_and_queue("2611.23002", "Selected paper", 4, true);
    target.authors = vec!["Ada Lovelace".into()];
    let position = ReadingPosition {
        page: 4,
        ..ReadingPosition::default()
    };
    Library::new(profile.library())
        .save(target, position)
        .unwrap();

    let mut workspace = profile.workspace();
    enter_queue(&mut workspace);
    wait(&mut workspace, "Up next  2");
    key(&mut workspace, KeyCode::Char('/'));
    assert!(workspace.handle_paste("paper LoVeLaCe Ada".into()));
    key(&mut workspace, KeyCode::Enter);
    let filtered = wait(&mut workspace, "Up next  1");
    assert!(!filtered.contains("Hidden paper"), "{filtered}");

    key(&mut workspace, KeyCode::Enter);
    wait_at(&mut workspace, "4/9", 53, 18);
    key(&mut workspace, KeyCode::Esc);
    let returned = wait(&mut workspace, "Continue reading");
    assert!(returned.contains("LoVeLaCe"), "{returned}");
    assert!(returned.contains("Selected paper"), "{returned}");
    assert!(!returned.contains("Hidden paper"), "{returned}");
}

#[test]
fn queue_filter_ctrl_c_clears_while_typing_and_after_apply() {
    let profile = Profile::new();
    profile.save_and_queue("2611.23001", "Optics", 1, true);
    profile.save_and_queue("2611.23002", "Gravity", 1, true);
    let mut workspace = profile.workspace();
    enter_queue(&mut workspace);
    wait(&mut workspace, "Up next  2");

    let clear = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
    for apply in [false, true] {
        key(&mut workspace, KeyCode::Char('/'));
        key(&mut workspace, KeyCode::Char('i'));
        key(&mut workspace, KeyCode::Char('c'));
        let filtered = wait(&mut workspace, "Up next  1");
        assert!(filtered.contains("Optics"), "{filtered}");
        assert!(!filtered.contains("Gravity"), "{filtered}");

        if apply {
            key(&mut workspace, KeyCode::Enter);
            wait(&mut workspace, "Ctrl+C  Clear");
        }

        assert!(workspace.handle_key(clear).is_continue());
        let restored = wait(&mut workspace, "Up next  2");
        assert!(!restored.contains("Apply"), "{restored}");
        assert!(!restored.contains("Ctrl+C  Clear"), "{restored}");
    }
}

#[test]
fn queue_filter_cancel_and_empty_results_keep_hidden_papers_safe() {
    let profile = Profile::new();
    let started = profile.save_and_queue("2611.23001", "Started paper", 1, true);
    profile.save_and_queue("2611.23002", "Next paper", 1, true);
    let store = ResearchStore::new(profile.library());
    store
        .apply_queue(QueueCommand::Opened {
            id: started.id.clone(),
            at: OffsetDateTime::UNIX_EPOCH,
        })
        .unwrap();

    let mut workspace = profile.workspace();
    enter_queue(&mut workspace);
    wait(&mut workspace, "Continue reading");
    key(&mut workspace, KeyCode::Down);
    key(&mut workspace, KeyCode::Char('/'));
    assert!(workspace.handle_paste("started".into()));
    let preview = wait(&mut workspace, "Apply");
    assert!(!preview.contains("Next paper"), "{preview}");
    assert!(!preview.contains("y  Cite"), "{preview}");
    key(&mut workspace, KeyCode::Esc);
    let cancelled = wait(&mut workspace, "Next paper");
    assert!(cancelled.contains("y  Cite"), "{cancelled}");
    assert!(
        cancelled
            .lines()
            .any(|row| row.contains('▌') && row.contains("Next paper")),
        "{cancelled}"
    );

    key(&mut workspace, KeyCode::Char('/'));
    for ch in "fxarunq".chars() {
        assert!(workspace.handle_key(KeyCode::Char(ch).into()).is_continue());
    }
    key(&mut workspace, KeyCode::Enter);
    for code in [
        KeyCode::Char('x'),
        KeyCode::Char('f'),
        KeyCode::Char('a'),
        KeyCode::Enter,
    ] {
        key(&mut workspace, code);
    }
    let empty = wait_at(&mut workspace, "No matching queued papers", 55, 13);
    assert!(!empty.contains("Browse saved papers"), "{empty}");
    assert!(empty.contains("fxarunq"), "{empty}");
    key(&mut workspace, KeyCode::Char('c'));
    wait(&mut workspace, "No matching queued papers");

    let clear = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
    assert!(workspace.handle_key(clear).is_continue());
    let restored = wait(&mut workspace, "Next paper");
    assert!(restored.contains("Started paper"), "{restored}");
    assert!(
        restored
            .lines()
            .any(|row| row.contains('▌') && row.contains("Next paper")),
        "{restored}"
    );
    assert_eq!(store.load_queue().unwrap().reading()[0].id, started.id);
}

#[test]
fn paper_identity_is_visible_only_for_matching_continue_reading_titles() {
    let profile = Profile::new();
    let first = profile.save("2611.10001", "Shared title", 2, true);

    let mut second = first.clone();
    second.id = PaperId::new("2611.10001", NonZeroU32::new(2).unwrap());
    Library::new(profile.library())
        .save(second.clone(), ReadingPosition::default())
        .unwrap();

    fs::write(profile.pdf().join(format!("{}.pdf", second.id)), PDF).unwrap();

    let unique = profile.save("2611.10002", "Distinct title", 1, true);

    let note = profile.notes().join(format!("{}.notes.md", first.id));
    fs::write(note, "Check this edition").unwrap();

    let store = ResearchStore::new(profile.library());
    for paper in [&first, &second, &unique] {
        store
            .apply_queue(QueueCommand::Add {
                id: paper.id.clone(),
                queued_at: OffsetDateTime::UNIX_EPOCH,
                opened_at: Some(OffsetDateTime::UNIX_EPOCH),
            })
            .unwrap();
    }

    let mut workspace = profile.workspace();
    enter_queue(&mut workspace);
    for (width, height) in [(141, 35), (58, 19)] {
        let screen = wait_at(&mut workspace, "Notes  3 words", width, height);
        assert!(screen.contains("Distinct title"), "{screen}");
        assert!(screen.contains("2611.10001v1"), "{screen}");
        assert!(screen.contains("2611.10001v2"), "{screen}");
        assert!(!screen.contains("2611.10002"), "{screen}");
    }
}

#[test]
fn up_next_stays_visible_until_the_two_sections_meet() {
    let profile = Profile::new();
    let store = ResearchStore::new(profile.library());
    for number in 1..=8 {
        let paper = profile.save_and_queue(
            &format!("2611.1000{number}"),
            &format!("Started {number} with a long title that wraps in narrow panes"),
            number,
            false,
        );
        store
            .apply_queue(QueueCommand::Opened {
                id: paper.id,
                at: OffsetDateTime::UNIX_EPOCH,
            })
            .unwrap();
    }

    profile.save_and_queue("2611.20001", "First upcoming", 1, false);
    let second = profile.save_and_queue("2611.20002", "Second upcoming", 1, false);
    let note = profile.notes().join(format!("{}.notes.md", second.id));
    fs::write(note, "Read the appendix").unwrap();
    profile.save_and_queue("2611.20003", "Last upcoming", 1, false);

    let mut workspace = profile.workspace();
    enter_queue(&mut workspace);
    let start = wait_at(&mut workspace, "Notes  3 words", 120, 36);
    assert!(start.contains("Started 1"), "{start}");
    assert!(!start.contains("Read the appendix"), "{start}");
    assert!(!start.contains("Last upcoming"), "{start}");

    let compact = wait_at(&mut workspace, "Started 1", 58, 18);
    assert!(compact.contains("Up next  3"), "{compact}");
    assert_numbered_row(&compact, "1", "First upcoming");
    assert_numbered_row(&compact, "2", "Second upcoming");

    click(&mut workspace, &compact, "First upcoming", 58, 18);
    let selected = wait_at(&mut workspace, "First upcoming", 58, 18);
    assert!(selected.contains("Started 1"), "{selected}");
    assert!(
        selected
            .lines()
            .any(|line| line.contains('▌') && line.contains("First upcoming"))
    );

    key(&mut workspace, KeyCode::Up);
    let previous = wait_at(&mut workspace, "Started 8", 58, 18);
    assert!(previous.contains("Resume p. 8"), "{previous}");

    key(&mut workspace, KeyCode::End);
    let end = wait_at(&mut workspace, "Last upcoming", 120, 36);
    for label in [
        "Up next",
        "First upcoming",
        "Second upcoming",
        "Last upcoming",
    ] {
        assert_eq!(end.matches(label).count(), 1, "{end}");
    }

    key(&mut workspace, KeyCode::Home);
    for height in 7..=18 {
        let screen = wait_at(&mut workspace, "Started 1", 58, height);
        assert!(!screen.contains("Last upcoming"), "{screen}");
    }
}

#[test]
fn both_started_papers_have_matching_cards_and_note_links() {
    let profile = Profile::new();
    let first = profile.save_and_queue("2611.34934", "First started paper", 9, false);
    let second = profile.save_and_queue("2611.34935", "Second started paper", 5, false);
    profile.save_and_queue("2611.34936", "Upcoming paper", 1, false);

    fs::create_dir_all(profile.pdf()).unwrap();
    fs::write(
        profile.pdf().join(format!("{}.notes.md", first.id)),
        "> > Compare the estimates\n>\n",
    )
    .unwrap();
    fs::write(
        profile.notes().join(format!("{}.notes.md", second.id)),
        "> Check the data",
    )
    .unwrap();

    let store = ResearchStore::new(profile.library());
    for paper in [first, second] {
        store
            .apply_queue(QueueCommand::Opened {
                id: paper.id,
                at: OffsetDateTime::UNIX_EPOCH,
            })
            .unwrap();
    }

    let mut workspace = profile.workspace();
    enter_queue(&mut workspace);

    let queue = wait_for_screen(
        &mut workspace,
        120,
        34,
        "unavailable covers and notes",
        |screen| screen.matches(" Notes").count() == 2 && screen.matches("No preview").count() == 2,
    );
    assert!(queue.contains("Continue reading  2"), "{queue}");
    assert!(queue.contains("Up next  1"), "{queue}");
    assert!(!queue.contains("Compare the estimates"), "{queue}");
    assert!(!queue.contains("Check the data"), "{queue}");

    let mut rows = queue.lines();
    for _ in 0..2 {
        rows.find(|row| row.contains("Notes  3 words")).unwrap();
        assert!(rows.next().unwrap().contains("0%"), "{queue}");
    }

    let shorter = wait_at(&mut workspace, "Upcoming paper", 120, 28);
    assert!(!shorter.contains("No preview"), "{shorter}");

    let compact = wait_at(&mut workspace, "First started paper", 55, 14);
    assert!(compact.contains("Continue reading  2"), "{compact}");
    assert!(!compact.contains("No preview"), "{compact}");

    let mut rows = compact.lines();
    rows.find(|row| row.contains("Notes  3 words")).unwrap();
    assert!(rows.next().unwrap().contains("0%"), "{compact}");

    key(&mut workspace, KeyCode::Down);
    let compact = wait_at(&mut workspace, "Second started paper", 55, 14);
    assert!(compact.contains("Resume p. 5"), "{compact}");
    assert!(!compact.contains("No preview"), "{compact}");
}

#[test]
fn only_continue_reading_shows_coverage_while_resume_uses_the_saved_position() {
    let profile = Profile::new();
    let current = profile.save_and_queue("2611.34934", "Reading paper", 9, true);
    let upcoming = profile.save_and_queue("2611.34935", "Next paper", 1, false);

    for paper in [&current, &upcoming] {
        let path = profile.library().join(format!("{}.json", paper.id));
        let mut record: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        record["progress"] = serde_json::json!({
            "page_count": 9,
            "viewed": [2, 7, 8],
        });
        fs::write(path, serde_json::to_vec(&record).unwrap()).unwrap();
    }

    ResearchStore::new(profile.library())
        .apply_queue(QueueCommand::Opened {
            id: current.id,
            at: OffsetDateTime::UNIX_EPOCH,
        })
        .unwrap();

    let mut workspace = profile.workspace();
    enter_queue(&mut workspace);
    for (width, height) in [(120, 28), (43, 28), (55, 13)] {
        let queue = wait_at(&mut workspace, "Continue reading", width, height);
        assert_eq!(queue.matches("33%").count(), 1, "{queue}");
        assert!(queue.contains("━"), "{queue}");
        assert!(queue.contains("Resume p. 9"), "{queue}");
    }
}

#[test]
fn queue_reserves_pdf_status_space_only_for_downloads_and_errors() {
    let profile = Profile::new();
    let current = profile.save_and_queue("2611.34934", "Current paper", 9, true);
    let ready = profile.save_and_queue("2611.34935", "Ready paper", 2, true);
    profile.save_and_queue("2611.34936", "Missing paper", 3, false);
    let broken = profile.save_and_queue("2611.34937", "Broken paper", 4, false);

    let note = profile.notes().join(format!("{}.notes.md", ready.id));
    fs::write(note, "Check estimates").unwrap();

    let invalid_pdf = profile.pdf().join(format!("{}.pdf", broken.id));
    fs::write(invalid_pdf, b"invalid PDF").unwrap();

    ResearchStore::new(profile.library())
        .apply_queue(QueueCommand::Opened {
            id: current.id,
            at: OffsetDateTime::UNIX_EPOCH,
        })
        .unwrap();

    let mut workspace = profile.workspace();
    enter_queue(&mut workspace);

    for (width, height) in [(120, 33), (55, 32)] {
        // The visible PDFs are checked independently of the notes index.
        let queue = wait_for_screen(
            &mut workspace,
            width,
            height,
            "notes and PDF statuses",
            |screen| {
                screen.contains("Notes  2 words")
                    && screen.contains("PDF downloads on open")
                    && screen.contains("Cached PDF unavailable")
            },
        );
        assert!(!queue.contains("PDF on disk"), "{queue}");
        assert!(queue.contains("━   0%"), "{queue}");
        assert!(!queue.contains("0%  |"), "{queue}");

        assert!(
            queue.contains("Page 2   Notes  2 words")
                || queue.contains("Page 2  ▤ Notes  2 words"),
            "{queue}"
        );
        assert!(
            queue.contains("Page 3  |  PDF downloads on open"),
            "{queue}"
        );
        assert!(
            queue.contains("Page 4  |  Cached PDF unavailable"),
            "{queue}"
        );
    }
}

#[test]
fn queue_rechecks_files_when_scrolling_back_and_refreshing() {
    let profile = Profile::new();
    let first = profile.save_and_queue("2611.34930", "First paper", 1, false);
    for page in 2..=9 {
        let id = format!("2611.3493{page}");
        profile.save_and_queue(&id, "Later paper", page, true);
    }

    let mut workspace = profile.workspace();
    enter_queue(&mut workspace);
    wait_at(&mut workspace, "Page 1  |  PDF downloads on open", 80, 18);

    key(&mut workspace, KeyCode::End);
    let last = wait_at(&mut workspace, "Page 9", 80, 18);
    assert!(!last.contains("First paper"), "{last}");

    let path = profile.pdf().join(format!("{}.pdf", first.id));
    fs::write(&path, b"broken").unwrap();
    key(&mut workspace, KeyCode::Home);
    wait_at(&mut workspace, "Page 1  |  Cached PDF unavailable", 80, 18);

    fs::remove_file(&path).unwrap();
    key(&mut workspace, KeyCode::Char('r'));
    wait_at(&mut workspace, "Page 1  |  PDF downloads on open", 55, 18);

    let toggle_tree = KeyEvent::new(KeyCode::Char('t'), KeyModifiers::CONTROL);
    assert!(workspace.handle_key(toggle_tree).is_continue());
    let sidebar = wait_at(&mut workspace, "Saved papers", 55, 18);
    assert!(!sidebar.contains("First paper"), "{sidebar}");

    fs::write(&path, b"damaged while hidden").unwrap();
    assert!(workspace.handle_key(toggle_tree).is_continue());
    wait_at(&mut workspace, "Page 1  |  Cached PDF unavailable", 55, 18);
}

#[test]
fn queue_highlights_the_current_paper_and_keeps_actions_in_one_footer() {
    let profile = Profile::new();
    let current = profile.save_and_queue(
        "2611.34934",
        "Measuring Long-Range Correlations Across Independent Observations of Distant Galaxies",
        9,
        true,
    );
    let note = profile.notes().join(format!("{}.notes.md", current.id));
    fs::write(note, "Compare the estimates").unwrap();
    ResearchStore::new(profile.library())
        .apply_queue(QueueCommand::Opened {
            id: current.id,
            at: OffsetDateTime::UNIX_EPOCH,
        })
        .unwrap();
    profile.save_and_queue("2611.34935", "First follow-up", 1, false);
    profile.save_and_queue("2611.34936", "Second follow-up", 1, false);

    let mut workspace = profile.workspace();
    enter_queue(&mut workspace);

    let queue = wait(&mut workspace, "Continue reading");
    assert!(queue.contains("▌"), "{queue}");
    assert!(queue.contains("Distant Galaxies"), "{queue}");
    assert!(!queue.contains("Page 9"), "{queue}");
    assert_eq!(queue.matches("━   0%").count(), 1, "{queue}");
    assert!(!queue.contains("Compare the estimates"), "{queue}");
    assert_numbered_row(&queue, "1", "First follow-up");
    assert_numbered_row(&queue, "2", "Second follow-up");

    let footer = queue
        .lines()
        .find(|line| line.contains("Resume p. 9"))
        .unwrap();
    for action in ["Enter", "Finish", "Remove", "Actions"] {
        assert!(footer.contains(action), "{queue}");
    }
    assert!(
        !queue.lines().last().unwrap().contains("Actions"),
        "{queue}"
    );

    prefix(&mut workspace, 'h');
    click(&mut workspace, &queue, "Actions", WIDTH, HEIGHT);
    wait(&mut workspace, "Remove from queue");
    key(&mut workspace, KeyCode::Esc);
    key(&mut workspace, KeyCode::Down);

    let upcoming = wait(&mut workspace, "Enter  Open");
    assert!(!upcoming.contains("Resume p. 9"), "{upcoming}");

    key(&mut workspace, KeyCode::Up);
    let short = wait_at(&mut workspace, "Measuring Long-Range", 55, 11);
    assert!(short.contains("Enter  Resume p. 9"), "{short}");
    assert!(!short.contains("PDF on disk"), "{short}");
    assert!(short.contains("━   0%"), "{short}");

    key(&mut workspace, KeyCode::Down);
    let queue = wait(&mut workspace, "x  Remove");
    click(&mut workspace, &queue, "x  Remove", WIDTH, HEIGHT);
    wait(&mut workspace, "Undo");
    key(&mut workspace, KeyCode::Up);
    let recovering = wait_at(&mut workspace, "Enter  Resume p. 9", 36, 7);
    let footer = recovering
        .lines()
        .find(|line| line.contains("Resume p. 9"))
        .unwrap();
    assert!(footer.contains(" u "), "{recovering}");
    assert!(footer.contains("Actions"), "{recovering}");
}

#[test]
fn compact_pdf_keeps_actions_and_returns_to_the_reading_queue() {
    let profile = Profile::new();
    let paper = profile.save_and_queue("2611.34934", "Queued reader fixture", 1, true);
    let mut workspace = profile.workspace();
    enter_queue(&mut workspace);
    wait(&mut workspace, &paper.title);
    key(&mut workspace, KeyCode::Enter);

    for (width, height, pager) in [(53, 18, "1/9"), (43, 13, "1/9")] {
        let reader = wait_at(&mut workspace, pager, width, height);
        assert!(reader.contains('') || reader.contains("Saved"), "{reader}");
        assert!(reader.contains("Esc  Back"), "{reader}");
        assert!(reader.contains("a  Actions"), "{reader}");
        assert!(!reader.contains("In reading queue"), "{reader}");
        assert!(!reader.contains("Open queue"), "{reader}");

        click(&mut workspace, &reader, "a  Actions", width, height);
        wait_at(&mut workspace, "Open queue", width, height);
        key(&mut workspace, KeyCode::Esc);
    }

    key(&mut workspace, KeyCode::Char('a'));
    wait_at(&mut workspace, "Open queue", 53, 18);
    key(&mut workspace, KeyCode::Esc);

    let reader = wait_at(&mut workspace, "Esc  Back", 53, 18);
    click(&mut workspace, &reader, "Esc  Back", 53, 18);
    let queue = wait_at(&mut workspace, "Continue reading", 53, 18);
    assert!(queue.contains(&paper.title), "{queue}");
    assert!(queue.contains('▌'), "{queue}");
}

#[test]
fn compact_pdf_opened_from_saved_keeps_actions_for_a_queued_paper() {
    let profile = Profile::new();
    let paper = profile.save_and_queue("2611.34934", "Saved reader fixture", 1, true);
    let mut workspace = profile.workspace();
    wait(&mut workspace, &paper.title);
    prefix(&mut workspace, 'p');
    key(&mut workspace, KeyCode::Enter);

    let reader = wait_at(&mut workspace, "1/9", 43, 13);
    assert!(reader.contains("a  Actions  o "), "{reader}");

    key(&mut workspace, KeyCode::Char('p'));
    let reader = wait_at(&mut workspace, "o  Open queue", 43, 13);
    assert!(
        reader
            .lines()
            .any(|row| row.contains("a  Actions") && row.contains("o  Open queue")),
        "{reader}"
    );
    assert!(!reader.contains("In reading queue"), "{reader}");

    key(&mut workspace, KeyCode::Char('a'));
    wait_at(&mut workspace, "Open queue", 43, 13);
    key(&mut workspace, KeyCode::Esc);
    key(&mut workspace, KeyCode::Esc);

    let saved = wait_at(&mut workspace, "All subjects", 53, 18);
    assert!(saved.contains(&paper.title), "{saved}");
}

#[test]
fn compact_queue_names_finish_and_remove_and_keeps_undo_clickable() {
    let profile = Profile::new();
    profile.save_and_queue("2611.34934", "First paper", 1, false);
    profile.save_and_queue("2611.34935", "Second paper", 1, false);
    let mut workspace = profile.workspace();
    enter_queue(&mut workspace);

    for (width, height, action) in [
        (38, 15, "Finish"),
        (38, 18, "Remove"),
        (48, 18, "Finish"),
        (48, 15, "Remove"),
    ] {
        let queue = wait_at(&mut workspace, "Up next  2", width, height);
        let controls = queue.split_whitespace().collect::<Vec<_>>().join(" ");
        let enter = if width == 38 { "↵" } else { "Enter" };
        assert!(
            controls.contains(&format!("{enter} Open f Finish x Remove a Actions")),
            "{queue}"
        );

        click(&mut workspace, &queue, action, width, height);
        let changed = wait_at(&mut workspace, "Up next  1", width, height);
        let controls = changed.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(controls.contains("u Undo"), "{changed}");
        assert!(
            controls.contains("f Finish x Remove a Actions"),
            "{changed}"
        );
        click(&mut workspace, &changed, "Undo", width, height);
    }

    let restored = wait_at(&mut workspace, "Up next  2", 48, 18);
    assert!(restored.contains("First paper"), "{restored}");
    assert!(restored.contains("Second paper"), "{restored}");
}

#[test]
fn queue_without_a_current_paper_keeps_numbered_rows_and_open_at_compact_sizes() {
    let profile = Profile::new();
    profile.save_and_queue("2611.34934", "First paper to read", 1, false);
    profile.save_and_queue("2611.34935", "Second paper to read", 1, false);
    let mut workspace = profile.workspace();
    enter_queue(&mut workspace);

    let compact = wait_at(&mut workspace, "First paper", 55, 14);
    assert!(compact.contains("Up next  2"), "{compact}");
    assert_numbered_row(&compact, "1", "First paper");
    assert_numbered_row(&compact, "2", "Second paper");
    assert!(!compact.contains("Continue reading"), "{compact}");
    let mut lines = compact.lines();
    lines
        .find(|line| line.contains("First paper to read"))
        .unwrap();
    let byline = lines.next().unwrap();
    assert!(
        byline.contains("Fixture Author") && byline.contains("1970-01-01"),
        "{compact}"
    );
    assert!(lines.next().unwrap().contains("Page 1"), "{compact}");

    let mut terminal = Terminal::new(TestBackend::new(55, 14)).unwrap();
    terminal.draw(|frame| workspace.draw(frame)).unwrap();
    let buffer = terminal.backend().buffer();
    let author = "Fixture Author";
    let byline_cells = buffer
        .content
        .windows(author.len())
        .find(|cells| cells.iter().map(|cell| cell.symbol()).collect::<String>() == author)
        .unwrap();
    assert!(byline_cells.iter().all(|cell| cell.fg == theme::LAVENDER));

    let tiny = wait_at(&mut workspace, "First paper", 36, 8);
    assert_numbered_row(&tiny, "1", "First paper");
    assert!(tiny.contains("Enter  Open"), "{tiny}");
    assert!(tiny.contains("Actions"), "{tiny}");
}

fn assert_numbered_row(screen: &str, number: &str, title: &str) {
    let expected = format!(" {number}  {title}");
    assert!(screen.contains(&expected), "{screen}");
}

#[test]
fn queued_saved_paper_keeps_remove_and_actions_paired_with_their_keys() {
    let profile = Profile::new();
    let paper = profile.save_and_queue("2611.34934", "Field survey", 1, true);
    let note = profile.notes().join(format!("{}.notes.md", paper.id));
    fs::write(note, "Survey notes").unwrap();

    let mut workspace = profile.workspace();
    prefix(&mut workspace, 'p');

    let saved = wait_at(&mut workspace, "n  Notes", 37, 13);
    assert!(saved.contains("o  Open queue"), "{saved}");
    assert!(saved.contains("x  Remove"), "{saved}");
    assert!(saved.contains("a  Actions"), "{saved}");

    click(&mut workspace, &saved, "x  Remove", 37, 13);
    wait_at(&mut workspace, "Remove from Library?", 37, 13);
    key(&mut workspace, KeyCode::Esc);

    key(&mut workspace, KeyCode::Char('a'));
    wait_at(&mut workspace, "┌ Actions", 37, 13);
}

#[test]
fn open_queue_follows_the_selected_edition_and_leaves_search_text_alone() {
    let profile = Profile::new();
    let paper = profile.save_and_queue("2611.34934", "Orion", 1, true);
    let mut workspace = profile.workspace();
    wait(&mut workspace, &paper.title);
    prefix(&mut workspace, 'p');
    wait(&mut workspace, "o  Open queue");

    key(&mut workspace, KeyCode::Char('/'));
    for ch in "orio".chars() {
        key(&mut workspace, KeyCode::Char(ch));
    }
    let search = wait(&mut workspace, "orio");
    assert!(!search.contains("Open queue"), "{search}");
    key(&mut workspace, KeyCode::Esc);

    key(&mut workspace, KeyCode::Enter);
    wait(&mut workspace, "1/9");
    key(&mut workspace, KeyCode::Char('o'));
    let queue = wait(&mut workspace, "Continue reading");
    assert!(queue.contains(&paper.title), "{queue}");
    assert!(!queue.contains("Open queue"), "{queue}");
}

#[test]
fn concurrent_queue_add_shows_only_the_shortcut() {
    let profile = Profile::new();
    let paper = profile.save("2611.34934", "Concurrent addition", 1, false);
    let mut workspace = profile.workspace();
    wait(&mut workspace, &paper.title);
    prefix(&mut workspace, 'p');
    key(&mut workspace, KeyCode::Char('a'));
    wait(&mut workspace, "Add to queue");

    ResearchStore::new(profile.library())
        .apply_queue(QueueCommand::Add {
            id: paper.id,
            queued_at: OffsetDateTime::UNIX_EPOCH,
            opened_at: None,
        })
        .unwrap();
    key(&mut workspace, KeyCode::Enter);

    let saved = wait(&mut workspace, "o  Open queue");
    assert!(!saved.contains("Added to reading queue"), "{saved}");
    assert!(!saved.contains("In reading queue"), "{saved}");
    assert_eq!(saved.matches("Open queue").count(), 1);
    key(&mut workspace, KeyCode::Char('o'));
    wait(&mut workspace, "Up next  1");
}

#[test]
fn compact_saved_queue_result_preserves_actions_and_the_queue_link() {
    let profile = Profile::new();
    profile.save("2611.34934", "Compact reading", 9, true);
    let mut workspace = profile.workspace();
    prefix(&mut workspace, 'p');

    wait_at(&mut workspace, "Compact reading", 55, 13);
    key(&mut workspace, KeyCode::Char('a'));
    let menu = wait_at(&mut workspace, "Add to queue", 55, 13);
    click(&mut workspace, &menu, "Add to queue", 55, 13);

    let saved = wait_at(&mut workspace, "o  Open queue", 55, 13);
    assert!(saved.contains("Enter  Resume p. 9"), "{saved}");
    assert!(saved.contains("Open queue"), "{saved}");
    let status = saved.lines().last().unwrap();
    assert!(status.contains("Settings"), "{saved}");
    assert!(
        !status.contains("Open queue") && !status.contains("Resume"),
        "{saved}"
    );
    click(&mut workspace, &saved, "Actions", 55, 13);
    let menu = wait_at(&mut workspace, "┌ Actions", 55, 13);
    assert!(menu.contains("Open queue"), "{menu}");
    key(&mut workspace, KeyCode::Esc);

    let tiny = wait_at(&mut workspace, "o  Open queue", 36, 7);
    assert!(tiny.contains("▌   2611.34934v1"), "{tiny}");
    assert!(tiny.contains("Actions"), "{tiny}");
    assert!(tiny.contains("Ctrl-x s"), "{tiny}");
    assert!(tiny.contains("Open queue"), "{tiny}");

    let saved = wait_at(&mut workspace, "Open queue", 55, 13);
    click(&mut workspace, &saved, "Open queue", 55, 13);
    let queue = wait_at(&mut workspace, "Up next", 55, 13);
    assert!(queue.contains("Page 9"), "{queue}");

    key(&mut workspace, KeyCode::Enter);
    let reader = wait_at(&mut workspace, "9/9", 55, 13);
    assert!(reader.contains("a  Actions"), "{reader}");
    assert!(!reader.contains("o  Open queue"), "{reader}");
}

#[test]
fn compact_saved_shows_the_full_queue_failure_and_a_clickable_retry_menu() {
    let profile = Profile::new();
    profile.save("2611.34934", "Compact failed addition", 1, false);
    let mut workspace = profile.workspace();
    prefix(&mut workspace, 'p');
    wait_at(&mut workspace, "Compact failed addition", 55, 13);

    let store = profile.library().join("workspace");
    fs::create_dir_all(&store).unwrap();
    fs::write(store.join("research.json"), b"{broken").unwrap();
    key(&mut workspace, KeyCode::Char('a'));
    wait_at(&mut workspace, "Add to queue", 55, 13);
    key(&mut workspace, KeyCode::Enter);

    let saved = wait_at(
        &mut workspace,
        "Bookmarked. Couldn’t add to queue. Retry.",
        55,
        13,
    );
    assert!(!saved.contains("Open queue"), "{saved}");
    click(&mut workspace, &saved, "Actions", 55, 13);
    wait_at(&mut workspace, "Retry adding to queue", 55, 13);
}

#[test]
fn narrow_up_next_counts_the_full_note_without_clipping_digits() {
    let profile = Profile::new();
    let paper = profile.save_and_queue("2611.34934", "Survey", 1, true);
    let path = profile.notes().join(format!("{}.notes.md", paper.id));
    fs::write(path, "estimate ".repeat(1234)).unwrap();

    let mut workspace = profile.workspace();
    enter_queue(&mut workspace);
    wait(&mut workspace, "Notes  1234 words");

    let narrow = wait_at(&mut workspace, "Page 1", 32, 13);
    assert!(narrow.contains("Notes 1234"), "{narrow}");
}

#[test]
fn saved_actions_finish_with_or_without_a_queue_entry_and_preserve_real_progress() {
    for queued in [false, true] {
        let profile = Profile::new();
        let paper = if queued {
            profile.save_and_queue("2611.34934", "Reading paper", 7, false)
        } else {
            profile.save("2611.34934", "Reading paper", 7, false)
        };
        let path = profile.library().join(format!("{}.json", paper.id));
        let mut record: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        record["progress"] = serde_json::json!({"page_count": 9, "viewed": [2, 7]});
        let before = serde_json::to_vec(&record).unwrap();
        fs::write(&path, &before).unwrap();

        let mut workspace = profile.workspace();
        prefix(&mut workspace, 'p');
        wait(&mut workspace, "22%");
        if queued {
            wait(&mut workspace, "o  Open queue");
        }
        key(&mut workspace, KeyCode::Char('a'));
        let menu = wait(&mut workspace, "┌ Actions");
        assert!(menu.contains("Finish"), "{menu}");
        click(&mut workspace, &menu, "Finish", WIDTH, HEIGHT);
        let saved = wait(&mut workspace, "100% ✓");
        assert!(saved.contains("Resume p. 7"), "{saved}");

        let queue = ResearchStore::new(profile.library()).load_queue().unwrap();
        assert!(queue.is_finished(&paper.id));
        assert!(queue.up_next().is_empty() && queue.reading().is_empty());
        assert_eq!(fs::read(path).unwrap(), before);
        key(&mut workspace, KeyCode::Char('a'));
        let menu = wait(&mut workspace, "Add to queue");
        assert!(!menu.contains("Finish"), "{menu}");
        key(&mut workspace, KeyCode::Enter);
        wait(&mut workspace, "o  Open queue");
        wait(&mut workspace, "22%");
    }
}

#[test]
fn saved_finish_respects_an_entry_queued_elsewhere_while_actions_are_open() {
    let profile = Profile::new();
    let paper = profile.save("2611.34934", "Reading paper", 7, false);
    let mut workspace = profile.workspace();
    prefix(&mut workspace, 'p');
    wait(&mut workspace, "Reading paper");
    key(&mut workspace, KeyCode::Char('a'));
    let menu = wait(&mut workspace, "Add to queue");
    assert!(menu.contains("Finish"), "{menu}");
    let store = ResearchStore::new(profile.library());
    store
        .apply_queue(QueueCommand::Add {
            id: paper.id.clone(),
            queued_at: OffsetDateTime::UNIX_EPOCH,
            opened_at: None,
        })
        .unwrap();
    click(&mut workspace, &menu, "Finish", WIDTH, HEIGHT);
    wait(&mut workspace, "o  Open queue");
    let queue = store.load_queue().unwrap();
    assert_eq!(queue.up_next()[0].id, paper.id);
    assert!(!queue.is_finished(&paper.id));
}

#[test]
fn full_page_coverage_stays_active_after_undoing_finish() {
    let profile = Profile::new();
    let paper = profile.save_and_queue("2611.34934", "One page", 1, false);
    let path = profile.library().join(format!("{}.json", paper.id));
    let mut record: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    record["progress"] = serde_json::json!({
        "page_count": 1,
        "viewed": [1],
    });
    fs::write(path, serde_json::to_vec(&record).unwrap()).unwrap();

    ResearchStore::new(profile.library())
        .apply_queue(QueueCommand::Opened {
            id: paper.id,
            at: OffsetDateTime::UNIX_EPOCH,
        })
        .unwrap();

    let mut workspace = profile.workspace();
    enter_queue(&mut workspace);
    let active = wait(&mut workspace, "100%");
    assert!(active.contains("Continue reading"), "{active}");
    assert!(!active.contains("Finished"), "{active}");
    assert!(!active.contains("100% ✓"), "{active}");

    key(&mut workspace, KeyCode::Char('f'));
    wait(&mut workspace, "Browse saved papers");
    key(&mut workspace, KeyCode::Char('u'));

    let restored = wait_at(&mut workspace, "100%", 58, 18);
    assert!(restored.contains("Continue reading"), "{restored}");
    assert!(!restored.contains("Finished"), "{restored}");
    assert!(!restored.contains("100% ✓"), "{restored}");
}

#[test]
fn explicitly_reopening_a_loaded_tab_updates_continue_reading_order() {
    let profile = Profile::new();
    let first = "First sequence";
    let second = "Second sequence";
    profile.save_and_queue("2611.10001", first, 2, true);
    profile.save_and_queue("2611.10002", second, 3, true);

    let mut workspace = profile.workspace();
    enter_queue(&mut workspace);
    for (title, page) in [(first, "2/9"), (second, "3/9"), (first, "2/9")] {
        let screen = wait(&mut workspace, title);
        click(&mut workspace, &screen, title, WIDTH, HEIGHT);
        key(&mut workspace, KeyCode::Enter);
        wait(&mut workspace, page);
        key(&mut workspace, KeyCode::Esc);
        wait(&mut workspace, "Continue reading");

        if title == second {
            wait_for_order(&mut workspace, second, first);
        }
    }

    wait_for_order(&mut workspace, first, second);
}

#[test]
fn queue_reopens_at_saved_position_and_restores_finish_through_undo() {
    let profile = Profile::new();
    let edition = profile.save_and_queue("2611.34934", "Reading sequence", 9, true);
    let note = profile.notes().join(format!("{}.notes.md", edition.id));
    fs::write(note, "First thought\n\nCompare the estimates\n").unwrap();

    let mut workspace = profile.workspace();
    enter_queue(&mut workspace);

    let view = wait(&mut workspace, "Notes  5 words");
    assert!(view.contains("Page 9"));
    assert!(view.contains("Reading sequence"));
    assert!(view.contains("Up next"));
    assert!(!view.contains("Compare the estimates"));
    assert!(view.contains("1 to read"), "{view}");
    key(&mut workspace, KeyCode::Enter);

    wait(&mut workspace, "9/9");
    let (_, _, position) = workspace.active_document().unwrap();
    assert_eq!(position.page, 9);

    key(&mut workspace, KeyCode::Esc);
    let queue = wait(&mut workspace, "Continue reading");
    assert!(queue.contains("Reading sequence"));
    assert!(queue.contains("0 to read"), "{queue}");

    key(&mut workspace, KeyCode::Char('f'));
    wait(&mut workspace, "Browse saved papers");
    key(&mut workspace, KeyCode::Char('u'));
    let restored = wait(&mut workspace, "Continue reading");
    assert!(restored.contains("Reading sequence"));
    assert!(restored.contains("Resume p. 9"));

    key(&mut workspace, KeyCode::Char('f'));
    wait(&mut workspace, "Browse saved papers");
    key(&mut workspace, KeyCode::Enter);
    wait(&mut workspace, "100% ✓");

    let saved = Library::new(profile.library()).load().unwrap();
    assert_eq!(saved.position(&edition.id).unwrap().page, 9);
}

#[test]
fn failed_open_stays_up_next_and_page_one_retry_starts_reading() {
    let profile = Profile::new();
    let edition = profile.save_and_queue("2611.34934", "Offline reading", 1, false);
    let mut workspace = profile.workspace();
    enter_queue(&mut workspace);

    wait(&mut workspace, "Offline reading");
    key(&mut workspace, KeyCode::Enter);
    wait(&mut workspace, "Retry");
    key(&mut workspace, KeyCode::Esc);

    let queue = wait(&mut workspace, "Up next");
    assert!(queue.contains("Offline reading"));
    assert!(!queue.contains("Continue reading"));

    fs::create_dir_all(profile.pdf()).unwrap();
    fs::write(profile.pdf().join(format!("{}.pdf", edition.id)), PDF).unwrap();
    key(&mut workspace, KeyCode::Enter);
    wait(&mut workspace, "1/9");
    key(&mut workspace, KeyCode::Esc);

    let queue = wait(&mut workspace, "Continue reading");
    assert!(queue.contains("Offline reading"));
}

#[test]
fn a_failed_ready_update_can_retry_from_the_queue_without_another_open() {
    let profile = Profile::new();
    let edition = profile.save_and_queue("2611.34934", "Ready update recovery", 1, true);
    let mut workspace = profile.workspace();
    enter_queue(&mut workspace);
    wait(&mut workspace, "Up next");

    let path = profile.library().join("workspace/research.json");
    let previous_state = fs::read(&path).unwrap();
    fs::write(&path, b"{broken").unwrap();
    key(&mut workspace, KeyCode::Enter);

    let reader = wait_at(&mut workspace, "Could not record successful open", 53, 18);
    assert!(reader.contains("Esc  Back"), "{reader}");
    key(&mut workspace, KeyCode::Char('a'));
    wait_at(&mut workspace, "Retry recording open", 53, 18);
    key(&mut workspace, KeyCode::Esc);

    key(&mut workspace, KeyCode::Esc);
    let queue = wait(&mut workspace, "Could not record successful open");
    assert!(queue.contains("Up next"));
    assert!(queue.contains("Retry"));

    fs::write(path, previous_state).unwrap();
    key(&mut workspace, KeyCode::Char('r'));
    wait(&mut workspace, "Continue reading");

    let snapshot = ResearchStore::new(profile.library()).load_queue().unwrap();
    assert_eq!(snapshot.reading()[0].id, edition.id);
}

#[test]
fn both_failed_ready_updates_remain_retryable_for_their_own_editions() {
    let profile = Profile::new();
    let first = profile.save_and_queue("2611.34934", "First failed update", 1, true);
    let second = profile.save_and_queue("2611.34935", "Second failed update", 1, true);
    let mut workspace = profile.workspace();
    enter_queue(&mut workspace);
    wait(&mut workspace, "Up next");

    let path = profile.library().join("workspace/research.json");
    let previous_state = fs::read(&path).unwrap();
    fs::write(&path, b"{broken").unwrap();

    key(&mut workspace, KeyCode::Enter);
    wait(&mut workspace, "1/9");
    key(&mut workspace, KeyCode::Esc);
    wait(&mut workspace, "Could not record successful open");

    key(&mut workspace, KeyCode::Down);
    key(&mut workspace, KeyCode::Enter);
    wait(&mut workspace, "1/9");
    key(&mut workspace, KeyCode::Esc);
    wait(&mut workspace, "Up next");

    fs::write(path, previous_state).unwrap();
    key(&mut workspace, KeyCode::Char('r'));
    wait(&mut workspace, "Continue reading");
    key(&mut workspace, KeyCode::Down);
    key(&mut workspace, KeyCode::Char('r'));

    wait_for_screen(
        &mut workspace,
        WIDTH,
        HEIGHT,
        "both editions started",
        |screen| {
            screen.contains("First failed update")
                && screen.contains("Second failed update")
                && !screen.contains("Up next")
        },
    );
    let queue = ResearchStore::new(profile.library()).load_queue().unwrap();
    assert_eq!(queue.reading()[0].id, second.id);
    assert_eq!(queue.reading()[1].id, first.id);
}

#[test]
fn stale_finish_cannot_discard_a_new_queue_entry_for_the_same_edition() {
    let profile = Profile::new();
    let paper = profile.save_and_queue("2611.34934", "Original queue item", 1, false);
    let mut workspace = profile.workspace();
    enter_queue(&mut workspace);
    wait(&mut workspace, "Original queue item");

    let peer = ResearchStore::new(profile.library());
    peer.apply_queue(QueueCommand::Remove(paper.id.clone()))
        .unwrap();
    peer.apply_queue(QueueCommand::Add {
        id: paper.id.clone(),
        queued_at: OffsetDateTime::UNIX_EPOCH + time::Duration::hours(1),
        opened_at: None,
    })
    .unwrap();

    key(&mut workspace, KeyCode::Char('f'));
    wait(&mut workspace, "Queue changed. Review queue.");

    let queue = ResearchStore::new(profile.library()).load_queue().unwrap();
    assert!(!queue.is_finished(&paper.id));
    assert_eq!(queue.up_next().len(), 1);
    assert_eq!(queue.up_next()[0].id, paper.id);

    // A fresh action on the same entry still works after an unrelated addition.
    let other = profile.save_and_queue("2611.34935", "Independent study", 2, false);
    key(&mut workspace, KeyCode::Char('f'));
    wait(&mut workspace, "Undo");
    let queue = peer.load_queue().unwrap();
    assert!(queue.is_finished(&paper.id));
    assert_eq!(queue.up_next().len(), 1);
    assert_eq!(queue.up_next()[0].id, other.id);
}

#[test]
fn undo_conflict_refreshes_a_new_exact_edition_saved_by_another_client() {
    let profile = Profile::new();
    profile.save_and_queue("2611.34934", "Original queue item", 1, false);
    let mut workspace = profile.workspace();
    enter_queue(&mut workspace);
    wait(&mut workspace, "Original queue item");

    key(&mut workspace, KeyCode::Char('f'));
    wait(&mut workspace, "Undo");
    profile.save_and_queue("2611.34935", "Another session's edition", 1, false);
    key(&mut workspace, KeyCode::Char('u'));

    wait(&mut workspace, "Queue changed. Review queue.");
    let queue = wait(&mut workspace, "Another session's edition");
    assert!(!queue.contains("Original queue item"));
}

#[test]
fn moving_up_next_keeps_the_selected_edition_and_undo_is_clickable_after_resize() {
    let profile = Profile::new();
    let first = profile.save_and_queue("2611.34934", "First reading", 1, false);
    profile.save_and_queue("2611.34935", "Second reading", 1, false);
    let mut workspace = profile.workspace();
    enter_queue(&mut workspace);

    wait(&mut workspace, "First reading");
    key(&mut workspace, KeyCode::Char('a'));
    let menu = wait(&mut workspace, "Move later");
    click(&mut workspace, &menu, "Move later", WIDTH, HEIGHT);
    wait_for_order(&mut workspace, "Second reading", "First reading");

    key(&mut workspace, KeyCode::Delete);
    assert!(workspace.accepts_paste());
    assert!(!workspace.handle_paste("x".into()));
    let queue = wait(&mut workspace, "First reading");
    assert!(!queue.contains("Undo"), "{queue}");

    key(&mut workspace, KeyCode::Char('x'));
    let queue = wait_at(&mut workspace, "Undo", 55, 13);
    assert!(queue.contains("Second reading"));
    assert!(!queue.contains("First reading"));
    click(&mut workspace, &queue, "Undo", 55, 13);
    wait_for_order(&mut workspace, "Second reading", "First reading");

    let compact = wait_at(&mut workspace, "First reading", 36, 7);
    assert_numbered_row(&compact, "2", "First reading");
    assert!(compact.contains('▌'));
    assert!(compact.contains("Enter  Open"));
    let queue = ResearchStore::new(profile.library()).load_queue().unwrap();
    assert_eq!(queue.up_next()[1].id, first.id);
}

fn click(workspace: &mut Workspace, screen: &str, label: &str, width: u16, height: u16) {
    let (row, line, column) = screen
        .lines()
        .enumerate()
        .skip(1)
        .find_map(|(row, line)| line.find(label).map(|column| (row, line, column)))
        .unwrap();
    let mouse = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: line[..column].chars().count() as u16,
        row: row as u16,
        modifiers: KeyModifiers::NONE,
    };
    workspace.handle_mouse(mouse, ratatui::layout::Rect::new(0, 0, width, height));
}

fn wait_for_order(workspace: &mut Workspace, first: &str, second: &str) {
    wait_for_screen(workspace, WIDTH, HEIGHT, "queue order", |screen| {
        let mut rows = screen.lines().skip(1);
        rows.any(|line| line.contains(first)) && rows.any(|line| line.contains(second))
    });
}

struct Profile(TempDir);

impl Profile {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    fn notes(&self) -> PathBuf {
        let notes = self.library().join("notes");
        fs::create_dir_all(&notes).unwrap();
        notes
    }

    fn library(&self) -> PathBuf {
        self.0.path().join("library")
    }

    fn pdf(&self) -> PathBuf {
        self.0.path().join("pdf")
    }

    fn workspace(&self) -> Workspace {
        Workspace::with_profile(self.library(), self.pdf()).unwrap()
    }

    fn save_and_queue(&self, id: &str, title: &str, page: usize, cached: bool) -> Paper {
        let paper = self.save(id, title, page, cached);
        ResearchStore::new(self.library())
            .apply_queue(QueueCommand::Add {
                id: paper.id.clone(),
                queued_at: OffsetDateTime::UNIX_EPOCH,
                opened_at: None,
            })
            .unwrap();
        paper
    }

    fn save(&self, id: &str, title: &str, page: usize, cached: bool) -> Paper {
        let paper = Paper {
            id: PaperId::new(id, NonZeroU32::MIN),
            title: title.into(),
            authors: vec!["Fixture Author".into()],
            summary: String::new(),
            categories: Vec::new(),
            pdf_url: "http://127.0.0.1:1/offline.pdf".into(),
            pdf_check_failed: false,
            published_at: Some(OffsetDateTime::UNIX_EPOCH),
            publication: None,
        };
        if cached {
            fs::create_dir_all(self.pdf()).unwrap();
            fs::write(self.pdf().join(format!("{}.pdf", paper.id)), PDF).unwrap();
        }

        let position = ReadingPosition {
            page,
            ..ReadingPosition::default()
        };
        Library::new(self.library())
            .save(paper.clone(), position)
            .unwrap();
        paper
    }
}

fn enter_queue(workspace: &mut Workspace) {
    wait(workspace, "Saved papers");
    prefix(workspace, 'h');
    key(workspace, KeyCode::Down);
    key(workspace, KeyCode::Enter);
}

fn prefix(workspace: &mut Workspace, binding: char) {
    let _ = workspace.handle_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL));
    key(workspace, KeyCode::Char(binding));
}

fn key(workspace: &mut Workspace, code: KeyCode) {
    let _ = workspace.handle_key(KeyEvent::from(code));
}

fn wait(workspace: &mut Workspace, expected: &str) -> String {
    wait_at(workspace, expected, WIDTH, HEIGHT)
}

fn wait_at(workspace: &mut Workspace, expected: &str, width: u16, height: u16) -> String {
    wait_for_screen(workspace, width, height, expected, |screen| {
        screen.contains(expected)
    })
}

fn wait_for_screen(
    workspace: &mut Workspace,
    width: u16,
    height: u16,
    expected: &str,
    ready: impl Fn(&str) -> bool,
) -> String {
    let deadline = Instant::now() + DEADLINE;
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();

    loop {
        workspace.poll();
        terminal.draw(|frame| workspace.draw(frame)).unwrap();
        let screen = terminal.backend().to_string();

        if ready(&screen) {
            return screen;
        }
        assert!(Instant::now() < deadline, "Missing {expected:?}:\n{screen}");
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn queue_actions_reveal_a_scrolled_away_title_before_acting_on_it() {
    let profile = Profile::new();
    for index in 1..=9 {
        let id = format!("2611.1000{index}");
        let title = format!("Coast survey {index}");
        profile.save_and_queue(&id, &title, 1, false);
    }
    let mut workspace = profile.workspace();
    enter_queue(&mut workspace);
    let area = ratatui::layout::Rect::new(0, 0, 48, 18);
    let wheel = MouseEvent {
        kind: MouseEventKind::ScrollDown,
        column: 12,
        row: 9,
        modifiers: KeyModifiers::NONE,
    };

    let actions = [
        (6, Some(KeyCode::Char('f'))),
        (3, None),
        (6, Some(KeyCode::Enter)),
    ];
    for (steps, shortcut) in actions {
        let initial = wait_at(&mut workspace, "Coast survey 1", 48, 18);
        assert!(initial.contains("Up next  9"), "{initial}");
        for _ in 0..steps {
            assert!(workspace.handle_mouse(wheel, area));
            wait_at(&mut workspace, "Finish", 48, 18);
        }

        let scrolled = wait_at(&mut workspace, "Finish", 48, 18);
        assert!(!scrolled.contains("Coast survey 1"), "{scrolled}");
        assert!(scrolled.contains("Coast survey 3"), "{scrolled}");
        if let Some(code) = shortcut {
            key(&mut workspace, code);
        } else {
            click(&mut workspace, &scrolled, "Remove", 48, 18);
        }

        let revealed = wait_at(&mut workspace, "Coast survey 1", 48, 18);
        assert!(revealed.contains("Up next  9"), "{revealed}");
        assert!(!revealed.contains("Undo"), "{revealed}");
    }

    key(&mut workspace, KeyCode::Char('f'));
    let changed = wait_at(&mut workspace, "Undo", 48, 18);
    assert!(changed.contains("Up next  8"), "{changed}");
    assert!(!changed.contains("Coast survey 1"), "{changed}");
    key(&mut workspace, KeyCode::Char('u'));
    wait_at(&mut workspace, "Up next  9", 48, 18);
}

#[test]
fn scrolling_actions_moves_focus_without_finishing_the_paper() {
    let profile = Profile::new();
    let paper = profile.save("2611.10001", "Disposable queue fixture", 1, true);
    let store = ResearchStore::new(profile.library());
    store
        .apply_queue(QueueCommand::Add {
            id: paper.id.clone(),
            queued_at: OffsetDateTime::UNIX_EPOCH,
            opened_at: Some(OffsetDateTime::UNIX_EPOCH),
        })
        .unwrap();

    let mut workspace = profile.workspace();

    // The actions menu snapshots project availability when it opens.
    let sidebar = wait(&mut workspace, "Manage projects");
    click(&mut workspace, &sidebar, "Manage projects", WIDTH, HEIGHT);
    let projects = wait(&mut workspace, "No active projects");

    click(&mut workspace, &projects, "Reading queue", WIDTH, HEIGHT);
    wait(&mut workspace, &paper.title);

    let area = ratatui::layout::Rect::new(0, 0, 66, 4);
    let wheel = MouseEvent {
        kind: MouseEventKind::ScrollDown,
        column: 6,
        row: 2,
        modifiers: KeyModifiers::NONE,
    };

    for activation in [Some(KeyCode::Esc), Some(KeyCode::Enter), None] {
        key(&mut workspace, KeyCode::Char('a'));
        wait_at(&mut workspace, "❯ Finish", 66, 4);
        assert!(workspace.handle_mouse(wheel, area));
        assert!(workspace.handle_mouse(wheel, area));
        let menu = wait_at(&mut workspace, "Add to project…", 66, 4);
        assert!(menu.contains("❯ Add to project…"), "{menu}");
        assert!(!menu.contains("Finish"));

        if let Some(code) = activation {
            key(&mut workspace, code);
        } else {
            click(&mut workspace, &menu, "Add to project…", 66, 4);
        }
        if activation != Some(KeyCode::Esc) {
            wait(&mut workspace, "New project");
            key(&mut workspace, KeyCode::Esc);
        }
        wait(&mut workspace, "Continue reading");

        let queue = store.load_queue().unwrap();
        assert_eq!(queue.reading()[0].id, paper.id);
        assert!(!queue.is_finished(&paper.id));
    }

    key(&mut workspace, KeyCode::Char('a'));
    wait_at(&mut workspace, "❯ Finish", 66, 4);
    key(&mut workspace, KeyCode::Enter);
    wait(&mut workspace, "Browse saved papers");
    assert!(store.load_queue().unwrap().is_finished(&paper.id));
}

#[test]
fn actions_footer_clicks_cancel_or_run_only_the_visible_selection() {
    let profile = Profile::new();
    let paper = profile.save_and_queue("2611.23014", "Active queue paper", 1, true);
    let mut workspace = profile.workspace();
    enter_queue(&mut workspace);
    wait(&mut workspace, &paper.title);

    for (width, height) in [(144, 43), (80, 24), (38, 13)] {
        key(&mut workspace, KeyCode::Char('a'));
        let menu = wait_at(&mut workspace, "Cancel", width, height);
        click(&mut workspace, &menu, "Cancel", width, height);
        let restored = wait_at(&mut workspace, "Up next", width, height);
        assert!(!restored.contains("Enter  Select"), "{restored}");

        key(&mut workspace, KeyCode::Char('a'));
        let menu = wait_at(&mut workspace, "Select", width, height);
        assert!(menu.contains("❯ Finish"), "{menu}");
        // The old button is stale as soon as the terminal changes size.
        click(&mut workspace, &menu, "Select", width - 1, height);
        let menu = wait_at(&mut workspace, "❯ Finish", width, height);
        click(&mut workspace, &menu, "Select", width, height);
        let finished = wait_at(&mut workspace, "Undo", width, height);
        click(&mut workspace, &finished, "Undo", width, height);
        wait_at(&mut workspace, &paper.title, width, height);
    }

    let queue = ResearchStore::new(profile.library()).load_queue().unwrap();
    assert_eq!(queue.up_next()[0].id, paper.id);
    assert!(!queue.is_finished(&paper.id));
}

#[test]
fn disabled_queue_actions_cannot_run_a_hidden_command() {
    let profile = Profile::new();
    let paper = profile.save_and_queue("2611.10001", "Only paper", 1, true);
    let mut workspace = profile.workspace();
    enter_queue(&mut workspace);
    wait(&mut workspace, &paper.title);
    key(&mut workspace, KeyCode::Char('a'));
    wait_at(&mut workspace, "❯ Finish", 66, 4);

    let wheel = MouseEvent {
        kind: MouseEventKind::ScrollUp,
        column: 6,
        row: 2,
        modifiers: KeyModifiers::NONE,
    };
    assert!(workspace.handle_mouse(wheel, ratatui::layout::Rect::new(0, 0, 66, 4)));
    let menu = wait_at(&mut workspace, "Move later", 66, 4);
    assert!(!menu.contains("Finish"));
    click(&mut workspace, &menu, "Move later", 66, 4);
    key(&mut workspace, KeyCode::Enter);
    wait_at(&mut workspace, "Move later", 66, 4);

    key(&mut workspace, KeyCode::Down);
    wait_at(&mut workspace, "❯ Finish", 66, 4);
    key(&mut workspace, KeyCode::Esc);
    wait(&mut workspace, &paper.title);
    let queue = ResearchStore::new(profile.library()).load_queue().unwrap();
    assert_eq!(queue.up_next()[0].id, paper.id);
}
