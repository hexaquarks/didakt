use std::fs;
use std::num::NonZeroU32;
use std::ops::ControlFlow;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use didakt::{
    library::Library,
    paper::{Paper, PaperId},
    theme,
    workspace::{EditorInputMode, Workspace},
};
use ratatui::{Terminal, backend::TestBackend, buffer::Buffer, layout::Rect, style::Modifier};
use time::OffsetDateTime;

const COLUMNS: u16 = 120;
const ROWS: u16 = 28;
const COMPACT_COLUMNS: u16 = 58;
const PAPER_PROVIDERS: [&str; 10] = [
    "OpenAlex",
    "arXiv",
    "Europe PMC",
    "DOAJ",
    "HAL",
    "PsyArXiv",
    "OSTI",
    "World Bank",
    "eLife",
    "USGS",
];
const SIDEBAR_WIDTH: u16 = 24;
// At 120 columns the default reaches the minimum width for the three tabs.
const CHAT_LEFT: u16 = COLUMNS - 35;
const WAIT_FOR_WORKER: Duration = Duration::from_secs(5);
const WORKER_POLL_INTERVAL: Duration = Duration::from_millis(5);

#[test]
fn sidebar_about_preserves_the_active_pane_and_handles_a_hidden_tree() {
    let mut workspace = Workspace::default();
    prefix(&mut workspace, 'p');
    let before = draw(&workspace, COLUMNS, ROWS);
    click_label(&mut workspace, &before, "DIDAKT");

    let about = text(&draw(&workspace, COLUMNS, ROWS));
    assert!(about.contains(concat!("Didakt v", env!("CARGO_PKG_VERSION"))));
    for link in ["GitHub", "Releases", "Website", "Docs"] {
        assert!(about.contains(link));
    }
    assert!(about.contains("› Close"));
    assert!(!workspace.handle_paste("unrelated text".into()));

    press(&mut workspace, KeyCode::Tab);
    let focused = text(&draw(&workspace, COMPACT_COLUMNS, 18));
    assert!(focused.contains("› GitHub"));
    press(&mut workspace, KeyCode::Esc);
    assert_eq!(draw(&workspace, COLUMNS, ROWS), before);

    prefix(&mut workspace, 't');
    let hidden = draw(&workspace, COLUMNS, ROWS);
    assert!(!text(&hidden).contains("DIDAKT"));
    prefix(&mut workspace, 'A');
    let dialog = draw(&workspace, COLUMNS, ROWS);
    click_label(&mut workspace, &dialog, "Close");
    assert_eq!(draw(&workspace, COLUMNS, ROWS), hidden);
}

#[test]
fn hovering_about_links_and_clicking_outside_preserves_the_saved_view() {
    let mut workspace = Workspace::default();
    let before = draw(&workspace, 144, 43);
    click_label(&mut workspace, &before, "DIDAKT");
    let dialog = draw(&workspace, 144, 43);
    let (column, row) = label_location(&dialog, "Releases");
    let hover = MouseEvent {
        kind: MouseEventKind::Moved,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    };
    assert!(workspace.handle_mouse(hover, dialog.area));

    let hovered = draw(&workspace, 144, 43);
    let link = &hovered[(column, row)];
    assert_ne!(link.bg, dialog[(column, row)].bg);
    assert!(!link.modifier.contains(Modifier::UNDERLINED));
    assert!(text(&hovered).contains("› Close"));

    click_label(&mut workspace, &hovered, "DIDAKT");
    assert_eq!(draw(&workspace, 144, 43), before);
}

#[test]
fn compact_about_is_keyboard_accessible_without_the_brand_row() {
    let mut workspace = Workspace::default();
    let before = draw(&workspace, COMPACT_COLUMNS, 18);
    prefix(&mut workspace, 'A');
    let dialog = draw(&workspace, COMPACT_COLUMNS, 18);
    assert!(text(&dialog).contains("GitHub"));
    press(&mut workspace, KeyCode::Enter);
    assert_eq!(draw(&workspace, COMPACT_COLUMNS, 18), before);
}

#[test]
fn saved_heading_reuses_the_sidebar_glyph_at_wide_and_compact_widths() {
    let mut workspace = Workspace::default();
    for width in [COLUMNS, COMPACT_COLUMNS] {
        prefix(&mut workspace, 'r');
        let sidebar = draw(&workspace, width, ROWS);
        let screen = text(&sidebar);
        let glyph = ["", "⚑"]
            .into_iter()
            .find(|glyph| screen.contains(&format!("{glyph}  Saved papers")))
            .expect("Saved papers has a sidebar glyph");

        let (column, row) = label_location(&sidebar, &format!("{glyph}  Saved papers"));
        let click = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column,
            row,
            modifiers: KeyModifiers::NONE,
        };
        assert!(workspace.handle_mouse(click, sidebar.area));

        let saved = draw(&workspace, width, ROWS);
        let (icon, title_row) = label_location(&saved, &format!("{glyph} Saved papers"));

        assert_eq!(sidebar[(column, row)].fg, theme::ACCENT);
        assert_eq!(saved[(icon, title_row)].fg, theme::ACCENT);
        assert_eq!(saved[(icon + 2, title_row)].fg, theme::ACCENT);
    }
}

#[test]
fn sidebar_glyphs_keep_labels_aligned_in_normal_and_narrow_layouts() {
    let mut workspace = Workspace::default();
    for (width, height) in [(COLUMNS, ROWS), (COMPACT_COLUMNS, 18)] {
        prefix(&mut workspace, 'r');
        let sidebar = draw(&workspace, width, height);
        let screen = text(&sidebar);
        assert!(
            screen.contains("⚑  Saved papers") || screen.contains("  Saved papers"),
            "{screen}"
        );
        assert!(
            screen.contains("⚒  Manage projects") || screen.contains("  Manage projects"),
            "{screen}"
        );

        let saved_icon = sidebar
            .area
            .positions()
            .find(|&point| point.x < SIDEBAR_WIDTH && matches!(sidebar[point].symbol(), "⚑" | ""))
            .unwrap();
        let queue_icon = sidebar
            .area
            .positions()
            .find(|&point| matches!(sidebar[point].symbol(), "≡" | ""))
            .unwrap();
        let discover_icon = sidebar
            .area
            .positions()
            .find(|&point| {
                point.y > queue_icon.y
                    && point.x < SIDEBAR_WIDTH
                    && matches!(sidebar[point].symbol(), "+" | "")
            })
            .unwrap();
        assert_eq!(saved_icon.x, discover_icon.x);
        assert_eq!(queue_icon.x, saved_icon.x);
        assert!(saved_icon.y < queue_icon.y && queue_icon.y < discover_icon.y);

        for (position, initial) in [(saved_icon, "S"), (queue_icon, "R"), (discover_icon, "B")] {
            assert_eq!(sidebar[(position.x + 3, position.y)].symbol(), initial);
        }

        assert!(sidebar[queue_icon].modifier.contains(Modifier::BOLD));
        assert!(
            !sidebar[(queue_icon.x + 3, queue_icon.y)]
                .modifier
                .contains(Modifier::BOLD)
        );

        let click = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: discover_icon.x + 1,
            row: discover_icon.y,
            modifiers: KeyModifiers::NONE,
        };

        assert!(workspace.handle_mouse(click, sidebar.area));
        assert!(text(&draw(&workspace, width, height)).contains("Subjects"));
    }

    prefix(&mut workspace, 'r');
    let narrow = text(&draw(&workspace, 12, 15));
    assert!(
        (narrow.contains("⚑  Saved…") || narrow.contains("  Saved…")) && narrow.contains("0 pap…"),
        "{narrow}"
    );
    assert!(!narrow.contains("Follo…"), "{narrow}");
}

#[test]
fn library_and_dashboard_reclaim_the_side_pane_and_reject_its_shortcuts() {
    for (width, height) in [(COLUMNS, ROWS), (COMPACT_COLUMNS, ROWS), (42, 12)] {
        let mut workspace = Workspace::default();
        for pane in ['r', 'p'] {
            prefix(&mut workspace, pane);
            let original = draw(&workspace, width, height);
            assert!(!text(&original).contains("AI Chat"));
            if pane == 'p' || width == COLUMNS {
                assert_eq!(original[(width - 1, height - 2)].symbol(), "┘");
            }

            let _ = workspace.handle_key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::CONTROL));
            prefix(&mut workspace, 'm');
            assert_eq!(draw(&workspace, width, height), original);
        }
    }
}

#[test]
fn reopening_the_paper_preserves_its_notes_chat_draft_and_split() {
    for (width, height) in [(COLUMNS, ROWS), (COMPACT_COLUMNS, ROWS), (36, 15)] {
        let profile = tempfile::tempdir().unwrap();
        let mut workspace = offline_workspace(profile.path());
        let (paper, _, _) = workspace.active_document().unwrap();
        let paper = paper.clone();
        let note = didakt::paper_notes::PaperNotes::new(&profile.path().join("library"))
            .path(&paper.id)
            .unwrap();
        draw(&workspace, width, height);
        prefix(&mut workspace, if width == COLUMNS { 'H' } else { 'K' });
        let focus_chat = KeyEvent::new(KeyCode::Char('j'), KeyModifiers::CONTROL);
        let _ = workspace.handle_key(focus_chat);

        assert!(workspace.handle_paste("A draft question".into()));
        let chat = draw(&workspace, width, height);
        assert_mode_header(&chat, "AI Chat");

        prefix(&mut workspace, 'm');
        let notes = draw(&workspace, width, height);
        assert_mode_header(&notes, "Notes");
        assert!(workspace.handle_paste("# Observation\n".into()));

        let (chat_title_column, chat_title_row) = label_location(&chat, "AI Chat  |  Notes");
        let (notes_title_column, notes_title_row) = label_location(&notes, "AI Chat  |  Notes");
        assert_eq!(
            (chat_title_column, chat_title_row),
            (notes_title_column, notes_title_row)
        );
        assert!(!text(&chat).contains("Ctrl+x m"));
        assert!(!text(&notes).contains("Ctrl+x m"));

        let edited = draw(&workspace, width, height);
        let (_, document_row) = label_location(&edited, "Observation");
        assert_eq!(document_row, notes_title_row + 2);
        assert!(!text(&edited).contains("Ctrl+L"));

        press(&mut workspace, KeyCode::Esc);
        let dashboard = draw(&workspace, width, height);
        assert!(text(&dashboard).contains("No saved papers"));
        assert!(!text(&dashboard).contains("Observation"));

        workspace.open(paper);
        wait_for_worker(&mut workspace, |workspace| {
            workspace.active_document().is_some()
        });
        let _ = workspace.handle_key(focus_chat);
        let reopened = draw(&workspace, width, height);
        assert_mode_header(&reopened, "Notes");

        assert!(text(&reopened).contains("# Observation"));
        press(&mut workspace, KeyCode::Down);
        let rendered = text(&draw(&workspace, width, height));
        assert!(rendered.contains("Observation"));
        assert!(!rendered.contains("# Observation"));
        assert_eq!(fs::read_to_string(&note).unwrap(), "# Observation\n");

        prefix(&mut workspace, 'm');
        let restored = draw(&workspace, width, height);
        assert!(text(&restored).contains("A draft question"));
        assert_mode_header(&restored, "AI Chat");

        if width == COLUMNS {
            let divider = (SIDEBAR_WIDTH + 1..width)
                .rfind(|&column| chat[(column, 1)].symbol() == "┌")
                .expect("chat beside the paper");
            assert_ne!(divider, CHAT_LEFT);
            assert_eq!(restored[(divider, 1)].symbol(), "┌");
        } else if width == COMPACT_COLUMNS {
            assert_eq!(upper_pane_height(&restored), upper_pane_height(&chat));
        }
    }
}

#[test]
fn the_segments_stay_clickable_at_the_minimum_pane_width() {
    let profile = tempfile::tempdir().unwrap();
    let mut workspace = offline_workspace(profile.path());
    draw(&workspace, COLUMNS, ROWS);

    for _ in 0..4 {
        prefix(&mut workspace, 'L');
    }

    let narrow = draw(&workspace, COLUMNS, ROWS);
    assert!(!text(&narrow).contains("Ctrl+x m"));
    click_label(&mut workspace, &narrow, "Notes");
    let notes = draw(&workspace, COLUMNS, ROWS);
    assert_mode_header(&notes, "Notes");
    assert!(!text(&notes).contains("Ctrl+x m"));

    let (start, row) = label_location(&notes, " | ");
    for column in start..start + 3 {
        let click = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column,
            row,
            modifiers: KeyModifiers::NONE,
        };
        assert!(workspace.handle_mouse(click, notes.area));
        assert_mode_header(&draw(&workspace, COLUMNS, ROWS), "Notes");
    }

    click_label(&mut workspace, &notes, "AI Chat");
    assert_mode_header(&draw(&workspace, COLUMNS, ROWS), "AI Chat");
}

#[test]
fn paper_modes_share_the_header_and_preserve_drafts_and_notes_scroll() {
    for (width, height) in [(132, 34), (58, 24), (36, 12), (24, 7)] {
        let profile = tempfile::tempdir().unwrap();
        let mut workspace = offline_workspace(profile.path());
        draw(&workspace, width, height);
        press(&mut workspace, KeyCode::Right);
        let focus_chat = KeyEvent::new(KeyCode::Char('j'), KeyModifiers::CONTROL);
        let _ = workspace.handle_key(focus_chat);

        assert!(workspace.handle_paste("Draft question".into()));
        press(&mut workspace, KeyCode::Left);
        let chat = draw(&workspace, width, height);
        let header = assert_mode_header(&chat, "AI Chat");
        click_label(&mut workspace, &chat, "AI Chat");
        press(&mut workspace, KeyCode::Char('!'));
        assert!(text(&draw(&workspace, width, height)).contains("Draft questio!n"));

        click_label(&mut workspace, &chat, "Notes");
        let notes = draw(&workspace, width, height);
        assert_eq!(assert_mode_header(&notes, "Notes"), header);
        assert!(!text(&notes).contains("Draft questio!n"));

        let mut markdown = String::from("# Observations\n\n");

        // Give Notes enough rows to scroll in the widest layout.
        for _ in 0..30 {
            markdown.push_str("One more line.\n\n");
        }
        markdown.push_str("Last observation");

        assert!(workspace.handle_paste(markdown));
        press(&mut workspace, KeyCode::Home);
        let edit = draw(&workspace, width, height);
        click_label(&mut workspace, &edit, "Notes");
        press(&mut workspace, KeyCode::Char('!'));
        assert!(
            text(&draw(&workspace, width, height)).contains("!Last observation"),
            "{}",
            text(&draw(&workspace, width, height))
        );

        let notes = draw(&workspace, width, height);
        click_label(&mut workspace, &notes, "Notes");
        assert_same_notes_viewport(&draw(&workspace, width, height), &notes, header);

        click_label(&mut workspace, &notes, "AI Chat");
        let restored_chat = draw(&workspace, width, height);
        assert_eq!(assert_mode_header(&restored_chat, "AI Chat"), header);
        assert!(text(&restored_chat).contains("Draft questio!n"));

        prefix(&mut workspace, 'm');
        let restored = draw(&workspace, width, height);
        assert_eq!(assert_mode_header(&restored, "Notes"), header);
        assert_same_notes_viewport(&restored, &notes, header);
        assert_eq!(workspace.active_document().unwrap().2.page, 2);
    }
}

fn assert_same_notes_viewport(actual: &Buffer, expected: &Buffer, header: (u16, u16)) {
    // The PDF loading animation is independent of the Notes viewport.
    let (column, row) = header;
    let viewport = Rect::new(
        column,
        row,
        actual.area.width - column,
        actual.area.height - row - 1,
    );
    for point in viewport.positions() {
        assert_eq!(actual[point], expected[point], "{point:?}");
    }
}

fn assert_mode_header(screen: &Buffer, active: &str) -> (u16, u16) {
    use didakt::theme::{BACKGROUND, MUTED, TEXT};

    let screenshot = text(screen);
    let title = [
        "AI Chat  |  Notes  |  Citations",
        "AI Chat | Notes | Citations",
        "AI Chat|Notes|Citations",
    ]
    .into_iter()
    .find(|title| screenshot.contains(title))
    .unwrap_or_else(|| panic!("{screenshot}"));
    assert_eq!(screenshot.matches(title).count(), 1, "{screenshot}");
    let (column, row) = label_location(screen, title);

    let heading = screenshot.lines().nth(usize::from(row)).unwrap();
    let (_, suffix) = heading.split_once(title).unwrap();
    assert!(!suffix.trim_start().starts_with("PDF "), "{heading}");

    for label in ["AI Chat", "Notes", "Citations"] {
        let start = column + title.find(label).unwrap() as u16;
        let end = start + label.len() as u16;
        let is_active = label == active;
        let foreground = if is_active { TEXT } else { MUTED };

        for x in start..end {
            let cell = &screen[(x, row)];
            assert_eq!(cell.fg, foreground, "{label} at {x}");
            assert_eq!(cell.bg != BACKGROUND, is_active, "{label} at {x}");
            assert_eq!(
                cell.modifier.contains(Modifier::BOLD),
                is_active,
                "{label} at {x}"
            );
            assert!(
                !cell.modifier.contains(Modifier::UNDERLINED),
                "{label} at {x}"
            );
        }
    }

    (column, row)
}

fn click_label(workspace: &mut Workspace, screen: &Buffer, label: &str) {
    click_label_from(workspace, screen, label, 0);
}

fn click_label_from(workspace: &mut Workspace, screen: &Buffer, label: &str, first_row: usize) {
    let (column, row) = label_location_from(screen, label, first_row);
    let click = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column,
        row,
        modifiers: KeyModifiers::NONE,
    };
    assert!(workspace.handle_mouse(click, screen.area));
}

#[test]
fn dashboard_zoom_does_not_hide_chat_when_opening_a_saved_paper() {
    let profile = tempfile::tempdir().unwrap();
    let mut workspace = offline_workspace(profile.path());
    let paper = workspace.active_document().unwrap().0.clone();
    Library::new(profile.path().join("library"))
        .save(paper, Default::default())
        .unwrap();

    drop(workspace);
    workspace = Workspace::with_profile(profile.path().join("library"), profile.path().join("pdf"))
        .unwrap();
    wait_for_worker(&mut workspace, |workspace| {
        text(&draw(workspace, COLUMNS, ROWS)).contains("Parity fixture")
    });

    prefix(&mut workspace, 'p');
    prefix(&mut workspace, 'z');
    press(&mut workspace, KeyCode::Enter);
    wait_for_worker(&mut workspace, |workspace| {
        workspace.active_document().is_some()
    });

    assert_mode_header(&draw(&workspace, COLUMNS, ROWS), "AI Chat");
}

#[test]
fn dashboard_sidebar_resize_shows_its_saved_width_at_the_limit() {
    let mut workspace = Workspace::default();
    draw(&workspace, COLUMNS, ROWS);

    for _ in 0..9 {
        prefix(&mut workspace, 'L');
    }

    let dashboard = draw(&workspace, COLUMNS, ROWS);
    assert_eq!(dashboard[(COLUMNS - 8, 1)].symbol(), "┌");
    let widened = draw(&workspace, COLUMNS + 10, ROWS);
    assert_eq!(widened[(COLUMNS - 8, 1)].symbol(), "┌");
}

fn label_location(screen: &Buffer, label: &str) -> (u16, u16) {
    label_location_from(screen, label, 0)
}

fn label_location_from(screen: &Buffer, label: &str, first_row: usize) -> (u16, u16) {
    let screenshot = text(screen);
    screenshot
        .lines()
        .enumerate()
        .skip(first_row)
        .find_map(|(row, line)| {
            let byte = line.find(label)?;
            Some((line[..byte].chars().count() as u16, row as u16))
        })
        .unwrap_or_else(|| panic!("Missing {label:?}\n{screenshot}"))
}

#[test]
fn prefix_selects_adjacent_panes_and_zooms_only_the_work_area() {
    let profile = tempfile::tempdir().unwrap();
    let mut workspace = offline_workspace(profile.path());
    prefix(&mut workspace, 'r');
    let initial = draw(&workspace, COLUMNS, ROWS);
    assert_eq!(initial[(SIDEBAR_WIDTH, 1)].symbol(), "┌");
    assert_eq!(initial[(CHAT_LEFT, 1)].symbol(), "┌");
    assert!(text(&initial).contains("Hide tree"));

    prefix(&mut workspace, 'l');
    assert_eq!(
        draw(&workspace, COLUMNS, ROWS)[(SIDEBAR_WIDTH, 1)].fg,
        didakt::theme::ACCENT
    );
    prefix(&mut workspace, 'l');
    assert_eq!(
        draw(&workspace, COLUMNS, ROWS)[(CHAT_LEFT, 1)].fg,
        didakt::theme::ACCENT
    );

    prefix(&mut workspace, 'z');
    let zoomed = draw(&workspace, COLUMNS, ROWS);
    assert!(text(&zoomed).contains("Browse"));
    assert_eq!(zoomed[(SIDEBAR_WIDTH, 1)].symbol(), "┌");
    assert_eq!(zoomed[(CHAT_LEFT, 1)].symbol(), "─");

    prefix(&mut workspace, 'z');
    assert_eq!(
        draw(&workspace, COLUMNS, ROWS)[(CHAT_LEFT, 1)].symbol(),
        "┌"
    );
    prefix(&mut workspace, 't');
    let hidden = text(&draw(&workspace, COLUMNS, ROWS));
    assert!(!hidden.contains("Browse"));
    assert!(hidden.contains("Show tree"));

    prefix(&mut workspace, 'r');
    assert!(text(&draw(&workspace, COLUMNS, ROWS)).contains("Hide tree"));
}

#[test]
fn compact_tree_escape_preserves_the_hidden_browse_query() {
    let mut workspace = Workspace::default();
    prefix(&mut workspace, 'n');
    draw(&workspace, COMPACT_COLUMNS, ROWS);
    press(&mut workspace, KeyCode::Char('/'));
    assert!(workspace.handle_paste("orbital motion".into()));

    prefix(&mut workspace, 't');
    let tree = text(&draw(&workspace, COMPACT_COLUMNS, ROWS));
    assert!(tree.contains("Hide tree"), "{tree}");
    press(&mut workspace, KeyCode::Esc);

    prefix(&mut workspace, 't');
    let browse = text(&draw(&workspace, COMPACT_COLUMNS, ROWS));
    assert!(browse.contains("orbital motion"), "{browse}");
}

#[test]
fn compact_tree_toggle_returns_to_the_open_page_and_preserves_the_wide_sidebar() {
    for wide_tree_visible in [true, false] {
        let profile = tempfile::tempdir().unwrap();
        let mut workspace = offline_workspace(profile.path());
        draw(&workspace, COLUMNS, ROWS);
        if !wide_tree_visible {
            prefix(&mut workspace, 't');
        }

        for (width, height) in [(72, 24), (72, 20)] {
            let paper = text(&draw(&workspace, width, height));
            assert!(paper.contains("Parity fixture"));
            assert!(paper.contains("Show tree"), "{paper}");
            assert!(!paper.contains("Browse"));

            press(&mut workspace, KeyCode::PageDown);
            let (paper, _, position) = workspace.active_document().unwrap();
            let paper_id = paper.id.clone();
            assert_eq!(position.page, 2);

            prefix(&mut workspace, 't');
            let tree = text(&draw(&workspace, width, height));
            assert!(tree.contains("Browse"), "{tree}");

            press(&mut workspace, KeyCode::Esc);
            click_tree_action(&mut workspace, width, height, "Hide tree");

            let restored = text(&draw(&workspace, width, height));
            assert!(restored.contains("Parity fixture") && restored.contains("Show tree"));

            let (paper, _, restored_position) = workspace.active_document().unwrap();
            assert_eq!(paper.id, paper_id);
            assert_eq!(restored_position, position);

            click_tree_action(&mut workspace, width, height, "Show tree");
            let tree = text(&draw(&workspace, width, height));
            assert!(tree.contains("Browse") && tree.contains("Hide tree"));
            prefix(&mut workspace, 't');

            let wide = text(&draw(&workspace, COLUMNS, ROWS));
            assert_eq!(wide.contains("Browse"), wide_tree_visible);
            press(&mut workspace, KeyCode::PageUp);
        }
    }
}

#[test]
fn compact_notes_keeps_the_library_save_status_beside_navigation() {
    let profile = tempfile::tempdir().unwrap();
    let mut workspace = offline_workspace(profile.path());
    let reader = draw(&workspace, COLUMNS, ROWS);
    let action = if text(&reader).contains('') {
        "s  "
    } else {
        "s  Save"
    };
    click_label(&mut workspace, &reader, action);
    prefix(&mut workspace, '2');

    for status in ["Saving…", "Saved"] {
        for width in [44, 50, 59] {
            let screen = text(&draw(&workspace, width, 15));
            let controls = screen.split_whitespace().collect::<Vec<_>>().join(" ");
            assert!(
                controls.contains(&format!("Ctrl+x p PDF {status}")),
                "{screen}"
            );
        }
        if status == "Saving…" {
            wait_for_worker(&mut workspace, |workspace| {
                text(&draw(workspace, 50, 15)).contains("Saved")
            });
        }
    }
}

#[test]
fn compact_footer_keeps_the_pdf_shortcut_and_editor_draft() {
    for mode in ['1', '2'] {
        let profile = tempfile::tempdir().unwrap();
        let mut workspace = offline_workspace(profile.path());
        draw(&workspace, 48, 18);
        prefix(&mut workspace, mode);
        for ch in "paper draft".chars() {
            press(&mut workspace, KeyCode::Char(ch));
        }

        for (width, height) in [(48, 15), (48, 18), (58, 18), (38, 15)] {
            let editor = draw(&workspace, width, height);
            let screen = text(&editor);
            let controls = screen.split_whitespace().collect::<Vec<_>>().join(" ");
            for action in ["Actions", "Esc Back", "Ctrl+x p PDF"] {
                assert!(controls.contains(action), "{screen}");
            }
            if width >= 48 {
                assert!(controls.contains("Ctrl+x a Actions"), "{screen}");
            }

            if mode == '2' {
                assert!(
                    controls.contains("Note pending") || controls.contains("Note saved"),
                    "{screen}"
                );
            }

            click_label(&mut workspace, &editor, "Ctrl+x p");
            let reader = text(&draw(&workspace, width, height));
            assert!(!reader.contains("paper draft"), "{reader}");
            assert!(workspace.active_document().is_some(), "{reader}");

            prefix(&mut workspace, mode);
            let restored = text(&draw(&workspace, width, height));
            assert!(restored.contains("paper draft"), "{restored}");
        }
    }
}

#[test]
fn tiny_chat_keeps_escape_clickable_for_slash_suggestions() {
    let profile = tempfile::tempdir().unwrap();
    let mut workspace = offline_workspace(profile.path());
    prefix(&mut workspace, 'c');
    press(&mut workspace, KeyCode::Char('/'));

    let menu = draw(&workspace, 31, 8);
    assert!(text(&menu).contains("/login"));
    click_label(&mut workspace, &menu, "Esc");

    let dismissed = text(&draw(&workspace, 31, 8));
    assert!(!dismissed.contains("/login"), "{dismissed}");
}

#[test]
fn compact_tree_returns_to_chat_even_when_the_footer_does_not_fit() {
    let profile = tempfile::tempdir().unwrap();
    let mut workspace = offline_workspace(profile.path());
    prefix(&mut workspace, 'r');
    draw(&workspace, COLUMNS, ROWS);
    prefix(&mut workspace, 't');
    prefix(&mut workspace, 'c');

    for (width, height) in [(72, 24), (44, 12), (1, 1)] {
        let chat = draw(&workspace, width, height);
        let toggle = KeyEvent::new(KeyCode::Char('t'), KeyModifiers::CONTROL);
        let _ = workspace.handle_key(toggle);
        let tree = draw(&workspace, width, height);
        assert_ne!(tree, chat);

        prefix(&mut workspace, 't');
        assert_eq!(draw(&workspace, width, height), chat);
    }

    // Widen while Library still has compact focus and check that the restored chat still owns plain keys.
    prefix(&mut workspace, 't');
    let wide = text(&draw(&workspace, COLUMNS, ROWS));
    assert!(!wide.contains("Browse"));
    assert_eq!(
        workspace.handle_key(KeyEvent::from(KeyCode::Char('q'))),
        ControlFlow::Continue(())
    );
}

#[test]
fn resize_moves_the_adjacent_divider_in_normal_and_compact_workspaces() {
    let profile = tempfile::tempdir().unwrap();
    let mut workspace = offline_workspace(profile.path());
    prefix(&mut workspace, 'r');
    draw(&workspace, COLUMNS, ROWS);
    prefix(&mut workspace, 'L');
    let resized = draw(&workspace, COLUMNS, ROWS);
    assert_eq!(resized[(SIDEBAR_WIDTH + 10, 1)].symbol(), "┌");
    assert_eq!(resized[(CHAT_LEFT, 1)].symbol(), "┌");

    prefix(&mut workspace, 'p');
    let compact = draw(&workspace, COMPACT_COLUMNS, ROWS);
    assert_eq!(compact[(0, 15)].symbol(), "┌");
    prefix(&mut workspace, 'K');
    let resized = draw(&workspace, COMPACT_COLUMNS, ROWS);
    assert!(upper_pane_height(&resized) < upper_pane_height(&compact));
    prefix(&mut workspace, 'c');
    prefix(&mut workspace, 'p');
    let focused = draw(&workspace, COMPACT_COLUMNS, ROWS);
    assert_eq!(focused[(0, 1)].fg, didakt::theme::ACCENT);
    assert!(text(&focused).contains("Parity fixture"));
}

#[test]
fn profile_restores_wide_and_compact_dividers_and_resets_both() {
    let profile = tempfile::tempdir().unwrap();
    let open = || {
        let mut workspace = offline_workspace(profile.path());
        prefix(&mut workspace, 'r');
        workspace
    };
    let compact = Rect::new(0, 0, COMPACT_COLUMNS, ROWS);
    let mut workspace = open();

    draw(&workspace, COLUMNS, ROWS);
    prefix(&mut workspace, 'L');
    prefix(&mut workspace, 'p');
    prefix(&mut workspace, 'H');
    let upper = upper_pane_height(&draw(&workspace, compact.width, compact.height));
    drag_divider(&mut workspace, compact, upper, upper - 3);

    let preference_file = profile.path().join("library/workspace/pane-sizes.json");
    wait_for_worker(&mut workspace, |_| preference_file.is_file());

    let mut restored = open();
    let wide = draw(&restored, COLUMNS, ROWS);
    assert_eq!(wide[(SIDEBAR_WIDTH + 10, 1)].symbol(), "┌");
    assert_eq!(wide[(CHAT_LEFT - 10, 1)].symbol(), "┌");
    prefix(&mut restored, 'p');
    assert_eq!(
        upper_pane_height(&draw(&restored, compact.width, compact.height)),
        upper - 3
    );

    prefix(&mut restored, '=');
    drop(restored);

    let mut reset = open();
    prefix(&mut reset, 'p');
    let wide = draw(&reset, COLUMNS, ROWS);
    assert_eq!(wide[(SIDEBAR_WIDTH, 1)].symbol(), "┌");
    assert_eq!(wide[(CHAT_LEFT, 1)].symbol(), "┌");
    assert_eq!(
        upper_pane_height(&draw(&reset, compact.width, compact.height)),
        upper
    );
}

#[test]
fn shutdown_retries_the_latest_divider_after_a_temporary_save_failure() {
    let profile = tempfile::tempdir().unwrap();
    let library = profile.path().join("library");
    let cache = profile.path().join("pdf");
    std::fs::create_dir(&library).unwrap();

    // A file where the preferences directory belongs makes the first save fail.
    let blocker = library.join("workspace");
    std::fs::write(&blocker, "").unwrap();
    let mut workspace = offline_workspace(profile.path());

    draw(&workspace, COLUMNS, ROWS);
    prefix(&mut workspace, 'r');
    prefix(&mut workspace, 'L');
    wait_for_worker(&mut workspace, |workspace| {
        text(&draw(workspace, COLUMNS, ROWS)).contains("Could not save pane sizes")
    });

    std::fs::remove_file(blocker).unwrap();
    drop(workspace);

    let restored = Workspace::with_profile(library, cache).unwrap();
    let wide = draw(&restored, COLUMNS, ROWS);
    assert_eq!(wide[(SIDEBAR_WIDTH + 10, 1)].symbol(), "┌");
}

#[test]
fn compact_paper_resize_keeps_the_page_indicator_and_three_raster_rows() {
    let profile = tempfile::tempdir().unwrap();
    let title = "A coastal survey of tide stations along the shores of the Atlantic";
    let mut workspace = offline_workspace_with_title(profile.path(), title);
    let compact = Rect::new(0, 0, 72, 24);

    wait_for_worker(&mut workspace, |workspace| {
        text(&draw(workspace, compact.width, compact.height)).contains("1/2")
            && !workspace.pdf_graphics_pending()
    });
    prefix(&mut workspace, 'p');
    prefix(&mut workspace, 'K');
    let minimum = draw(&workspace, compact.width, compact.height);
    assert_readable_paper(&minimum);
    assert!(text(&minimum).contains("Atlantic"));

    prefix(&mut workspace, 'J');
    let expanded = draw(&workspace, compact.width, compact.height);
    assert!(upper_pane_height(&expanded) > upper_pane_height(&minimum));

    drag_divider(&mut workspace, compact, upper_pane_height(&expanded), 0);
    assert_eq!(draw(&workspace, compact.width, compact.height), minimum);

    drag_divider(
        &mut workspace,
        compact,
        upper_pane_height(&minimum),
        compact.height - 1,
    );
    assert_eq!(draw(&workspace, compact.width, compact.height), expanded);

    // The shortest stacked workspace still has room for chat and a three-row PDF.
    let tight = draw(&workspace, compact.width, 21);
    assert_readable_paper(&tight);
    assert_eq!(upper_pane_height(&tight), 11);
}

#[test]
fn compact_library_uses_the_full_height_and_restores_the_paper_split() {
    let profile = tempfile::tempdir().unwrap();
    let mut workspace = offline_workspace(profile.path());
    let (width, height) = (72, 24);
    draw(&workspace, width, height);
    prefix(&mut workspace, 'K');
    let upper = upper_pane_height(&draw(&workspace, width, height));

    prefix(&mut workspace, 't');
    let library = draw(&workspace, width, height);
    assert!(text(&library).contains("Browse"));
    assert!(!text(&library).contains("AI Chat"));
    assert!(!text(&library).contains("┌"));

    prefix(&mut workspace, 'K');
    prefix(&mut workspace, 't');
    assert_eq!(upper_pane_height(&draw(&workspace, width, height)), upper);
}

fn upper_pane_height(screen: &Buffer) -> u16 {
    (2..screen.area.height)
        .find(|&row| screen[(0, row)].symbol() == "┌")
        .expect("chat below the upper pane")
}

fn assert_readable_paper(screen: &Buffer) {
    assert!(text(screen).contains("1/2"), "{}", text(screen));

    // The fixture's white page margin extends through every rendered PDF row.
    let white = ratatui::style::Color::Rgb(255, 255, 255);
    let raster_column = label_location(screen, "«").0 + 1;
    let raster_rows = (1..upper_pane_height(screen))
        .filter(|&row| screen[(raster_column, row)].bg == white)
        .count();
    assert!(
        raster_rows >= 3,
        "only {raster_rows} rendered PDF rows\n{}",
        text(screen)
    );
}

fn drag_divider(workspace: &mut Workspace, screen: Rect, start: u16, end: u16) {
    for (kind, row) in [
        (MouseEventKind::Down(MouseButton::Left), start),
        (MouseEventKind::Drag(MouseButton::Left), end),
        (MouseEventKind::Up(MouseButton::Left), end),
    ] {
        let event = MouseEvent {
            kind,
            column: screen.width / 2,
            row,
            modifiers: KeyModifiers::NONE,
        };
        assert!(workspace.handle_mouse(event, screen));
    }
}

#[test]
fn armed_prefix_adds_a_highlight_at_the_left_of_the_existing_status() {
    for width in [COLUMNS, 28] {
        let mut workspace = Workspace::default();
        let idle = draw(&workspace, width, ROWS);
        let idle_text = text(&idle);
        assert!(!idle_text.lines().last().unwrap().contains("PREFIX"));

        let arm = KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL);
        let _ = workspace.handle_key(arm);
        let armed = draw(&workspace, width, ROWS);
        let armed_text = text(&armed);
        let status = armed_text.lines().last().unwrap();

        assert!(status.starts_with(" PREFIX "), "{status}");
        assert!(status.contains("Ctrl+x s  Settings"), "{status}");
        if width == COLUMNS {
            assert!(status.contains("Ctrl+x t  Hide tree"), "{status}");
        }
        assert_eq!(armed[(1, ROWS - 1)].bg, didakt::theme::ACCENT);

        press(&mut workspace, KeyCode::Esc);
        assert_eq!(draw(&workspace, width, ROWS), idle);
    }
}

#[test]
fn the_tree_control_remains_clickable_with_prefix_visible() {
    let mut workspace = Workspace::default();
    draw(&workspace, COLUMNS, ROWS);

    let arm = KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL);
    let _ = workspace.handle_key(arm);
    click_tree_action(&mut workspace, COLUMNS, ROWS, "Hide tree");

    let after = text(&draw(&workspace, COLUMNS, ROWS));
    let status = after.lines().last().unwrap();
    assert!(status.contains("Ctrl+x t  Show tree"), "{status}");
    assert!(!status.contains("PREFIX"), "{status}");
}

#[test]
fn short_keybindings_opens_with_the_first_binding_visible() {
    let mut workspace = Workspace::default();
    prefix(&mut workspace, '?');

    let help = draw(&workspace, 76, 9);
    let (_, group_row) = label_location(&help, "General");
    let (_, binding_row) = label_location(&help, "Ctrl+x ?");
    assert_eq!(binding_row, group_row + 1);
}

#[test]
fn prefix_feedback_and_searchable_help_keep_the_workspace_underneath() {
    let mut workspace = Workspace::default();
    let initial = draw(&workspace, COLUMNS, ROWS);
    assert!(text(&initial).contains("Prefix"));

    let _ = workspace.handle_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL));
    let armed = draw(&workspace, COLUMNS, ROWS);
    assert_ne!(initial, armed);

    press(&mut workspace, KeyCode::Char('?'));
    let help = text(&draw(&workspace, COLUMNS, ROWS));
    assert!(help.contains("Keybindings"));
    assert!(help.contains("DIDAKT"));

    press(&mut workspace, KeyCode::Char('/'));
    for letter in "resize".chars() {
        press(&mut workspace, KeyCode::Char(letter));
    }
    let filtered = text(&draw(&workspace, COLUMNS, ROWS));
    assert!(filtered.contains("Resize pane"));
    assert!(!filtered.contains("Cycle pane"));

    press(&mut workspace, KeyCode::Esc);
    press(&mut workspace, KeyCode::Esc);
    assert_eq!(draw(&workspace, COLUMNS, ROWS), initial);

    press(&mut workspace, KeyCode::Char('j'));
    press(&mut workspace, KeyCode::Char('j'));
    press(&mut workspace, KeyCode::Char('j'));
    press(&mut workspace, KeyCode::Enter);
    let browse = text(&draw(&workspace, COLUMNS, ROWS));
    assert!(browse.contains("Subjects"), "{browse}");
    assert!(!browse.contains("No saved papers"), "{browse}");
}

fn open_theme_picker(workspace: &mut Workspace) {
    prefix(workspace, 's');
    press(workspace, KeyCode::Tab);
    for _ in 0..6 {
        press(workspace, KeyCode::Down);
    }
    press(workspace, KeyCode::Enter);
}

#[test]
fn monochrome_theme_preview_preserves_focus_and_dims_the_workspace() {
    let mut workspace = Workspace::default();
    open_theme_picker(&mut workspace);
    press(&mut workspace, KeyCode::End);

    let mut terminal = Terminal::new(TestBackend::new(144, 43)).unwrap();
    terminal
        .draw(|frame| workspace.draw_monochrome(frame))
        .unwrap();
    let screen = terminal.backend().buffer();
    let highlighted = screen[label_location(screen, "Vesper")].modifier;
    let backdrop = screen[label_location(screen, "Saved papers")].modifier;

    assert!(highlighted.contains(Modifier::REVERSED));
    assert!(!highlighted.contains(Modifier::DIM));
    assert!(backdrop.contains(Modifier::DIM));
}

#[test]
fn theme_picker_shows_the_current_preview_even_with_one_content_row() {
    for (width, height) in [(80, 4), (80, 5), (28, 6)] {
        let mut workspace = Workspace::default();
        open_theme_picker(&mut workspace);
        press(&mut workspace, KeyCode::End);
        let preview = text(&draw(&workspace, width, height));
        assert!(preview.contains("Vesper"), "{preview}");

        press(&mut workspace, KeyCode::Esc);
        let restored = text(&draw(&workspace, width, height));
        assert!(restored.contains("Didakt ▾"), "{restored}");
    }
}

#[test]
fn theme_picker_previews_all_choices_and_rolls_back_in_two_steps() {
    let mut workspace = Workspace::default();
    let before = draw(&workspace, COLUMNS, ROWS);
    open_theme_picker(&mut workspace);
    press(&mut workspace, KeyCode::Up);

    for (index, name) in theme::ThemeName::ALL.into_iter().enumerate() {
        if index > 0 {
            press(&mut workspace, KeyCode::Char('j'));
        }

        let screen = draw(&workspace, COLUMNS, ROWS);
        let marker = if name == theme::ThemeName::default() {
            "› "
        } else {
            "   "
        };
        label_location(&screen, &format!("{marker}{}", name.label()));

        let title = label_location(&screen, "Settings");
        assert_eq!(screen[title].bg, name.palette().elevated);
    }

    press(&mut workspace, KeyCode::Down);
    press(&mut workspace, KeyCode::Char(' '));
    let staged = draw(&workspace, COMPACT_COLUMNS, 16);
    assert!(text(&staged).contains("Vesper ▾"));
    assert!(text(&staged).contains("Theme preview"));

    for close in [KeyCode::Esc, KeyCode::Tab, KeyCode::BackTab] {
        press(&mut workspace, KeyCode::Enter);
        press(&mut workspace, KeyCode::Home);
        let menu = draw(&workspace, 28, 6);
        let first_choice = label_location(&menu, "   Didakt");
        assert_eq!(
            menu[first_choice].bg,
            theme::ThemeName::Texo.palette().primary
        );
        press(&mut workspace, close);
        assert_eq!(draw(&workspace, COMPACT_COLUMNS, 16), staged);
    }

    press(&mut workspace, KeyCode::Esc);
    assert_eq!(draw(&workspace, COLUMNS, ROWS), before);
}

#[test]
fn theme_picker_mouse_hover_and_outside_click_stay_inside_the_modal() {
    let mut workspace = Workspace::default();
    prefix(&mut workspace, 's');
    let settings = draw(&workspace, COLUMNS, ROWS);
    click_label(&mut workspace, &settings, "Didakt ▾");
    let menu = draw(&workspace, COLUMNS, ROWS);
    let (column, row) = label_location(&menu, "Catppuccin Latte");
    let pointer = MouseEvent {
        kind: MouseEventKind::Moved,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    };
    assert!(workspace.handle_mouse(pointer, menu.area));

    let hovered = draw(&workspace, COLUMNS, ROWS);
    let selected = label_location(&menu, "› Didakt");
    assert_eq!(hovered[selected], menu[selected]);
    assert_ne!(hovered[(column, row)].bg, menu[(column, row)].bg);
    assert_ne!(hovered[(column, row)].bg, hovered[selected].bg);
    click_label(&mut workspace, &hovered, "Apply");
    let closed = draw(&workspace, COLUMNS, ROWS);
    assert!(text(&closed).contains("Didakt ▾"));
    assert!(!text(&closed).contains("Catppuccin"));

    click_label(&mut workspace, &closed, "Didakt ▾");
    let menu = draw(&workspace, COLUMNS, ROWS);
    assert!(workspace.handle_mouse(
        MouseEvent {
            kind: MouseEventKind::ScrollDown,
            ..pointer
        },
        menu.area
    ));
    let scrolled = draw(&workspace, COLUMNS, ROWS);
    assert!(!text(&scrolled).contains("› Didakt"));
    click_label(&mut workspace, &scrolled, "Catppuccin Latte");
    let staged = draw(&workspace, COLUMNS, ROWS);
    assert!(text(&staged).contains("Catppuccin Latte ▾"));
    click_label(&mut workspace, &staged, "Cancel");
    prefix(&mut workspace, 's');
    assert!(text(&draw(&workspace, COLUMNS, ROWS)).contains("Didakt ▾"));
}

#[test]
fn theme_apply_retries_without_replacing_unrelated_profile_fields() {
    let profile = tempfile::tempdir().unwrap();
    let library = profile.path().join("library");
    let path = library.join("workspace/editor-settings.json");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let initial = serde_json::json!({"input_mode":"vim","theme":"not-a-theme","extension":[1,2]});
    fs::write(&path, initial.to_string()).unwrap();
    let open = || Workspace::with_profile(library.clone(), profile.path().join("pdf")).unwrap();

    let mut workspace = open();
    assert_eq!(workspace.editor_input_mode(), EditorInputMode::Vim);
    open_theme_picker(&mut workspace);
    assert!(text(&draw(&workspace, COLUMNS, ROWS)).contains("› Didakt"));
    press(&mut workspace, KeyCode::End);
    press(&mut workspace, KeyCode::Char('k'));
    press(&mut workspace, KeyCode::Enter);
    press(&mut workspace, KeyCode::Tab);
    press(&mut workspace, KeyCode::Right);

    for invalid in [
        "{",
        "[]",
        r#"{"input_mode":"vim","auto_copy":"off","extension":[1,2]}"#,
    ] {
        fs::write(&path, invalid).unwrap();
        press(&mut workspace, KeyCode::Enter);
        let screen = text(&draw(&workspace, COLUMNS, ROWS));
        assert!(screen.contains("Could not save settings"));
        assert!(screen.contains("Rosé Pine Dawn ▾"));
        assert_eq!(fs::read_to_string(&path).unwrap(), invalid);
    }

    let mut expected = initial;
    expected["auto_copy"] = false.into();
    fs::write(&path, expected.to_string()).unwrap();
    press(&mut workspace, KeyCode::Enter);
    let applied = draw(&workspace, COLUMNS, ROWS);
    drop(workspace);

    expected["theme"] = "rose-pine-dawn".into();
    let saved: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved, expected);

    let mut reopened = open();
    assert_eq!(reopened.editor_input_mode(), EditorInputMode::Vim);
    assert_eq!(
        draw(&reopened, COLUMNS, ROWS)[(0, 0)].bg,
        applied[(0, 0)].bg
    );
    prefix(&mut reopened, 's');
    let settings = text(&draw(&reopened, COLUMNS, ROWS));
    assert!(settings.contains("Rosé Pine Dawn ▾"));
    assert!(settings.contains("● Off"));
}

#[test]
fn general_settings_scroll_resize_cancel_and_reopen_per_library() {
    let profile = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let open =
        |root: &Path| Workspace::with_profile(root.join("library"), root.join("pdf")).unwrap();

    let mut workspace = open(profile.path());
    prefix(&mut workspace, 's');
    let initial = text(&draw(&workspace, 80, 24));
    for value in ["● On", "● Fit width", "‹ Intermediate ›"] {
        assert!(initial.contains(value), "{initial}");
    }

    press(&mut workspace, KeyCode::Enter);
    press(&mut workspace, KeyCode::Char('j'));
    press(&mut workspace, KeyCode::Char(' '));
    assert!(!workspace.handle_paste("discard this".into()));
    assert!(text(&draw(&workspace, 60, 18)).contains("● Off"));
    press(&mut workspace, KeyCode::Esc);

    prefix(&mut workspace, 's');
    assert_eq!(text(&draw(&workspace, 80, 24)), initial);
    press(&mut workspace, KeyCode::Enter);
    for value in ["‹ Off ›", "‹ Fit page ›", "‹ Advanced ›"] {
        press(&mut workspace, KeyCode::Down);
        press(&mut workspace, KeyCode::Right);
        let compact = text(&draw(&workspace, 28, 6));
        assert!(
            compact.contains(value) && compact.contains("Apply"),
            "{compact}"
        );
    }

    let tiny = text(&draw(&workspace, 28, 5));
    assert!(tiny.contains("Resize terminal"), "{tiny}");
    press(&mut workspace, KeyCode::Right);
    assert!(text(&draw(&workspace, 60, 18)).contains("‹ Advanced ›"));
    press(&mut workspace, KeyCode::Down);
    press(&mut workspace, KeyCode::Up);
    press(&mut workspace, KeyCode::Down);
    assert!(text(&draw(&workspace, 60, 18)).contains("❯ Reader sidebar"));
    press(&mut workspace, KeyCode::Down);
    assert!(text(&draw(&workspace, 60, 18)).contains("❯ Default tab"));
    press(&mut workspace, KeyCode::Down);
    assert!(text(&draw(&workspace, 60, 18)).contains("❯ Theme"));
    press(&mut workspace, KeyCode::Tab);
    press(&mut workspace, KeyCode::Right);
    press(&mut workspace, KeyCode::Enter);
    drop(workspace);

    let mut restored = open(profile.path());
    prefix(&mut restored, 's');
    let saved = text(&draw(&restored, 60, 18));
    for value in ["● Off", "● Fit page", "‹ Advanced ›"] {
        assert!(saved.contains(value), "{saved}");
    }

    let mut separate = open(other.path());
    prefix(&mut separate, 's');
    assert_eq!(text(&draw(&separate, 80, 24)), initial);
}

#[test]
fn general_shortcuts_change_only_the_visible_row_after_scrolling() {
    let mut workspace = Workspace::default();
    let screen = Rect::new(0, 0, 28, 6);
    prefix(&mut workspace, 's');

    press(&mut workspace, KeyCode::Enter);
    for (key, auto_copy, previous, value) in [
        (KeyCode::Right, "‹ Off ›", "‹ Standard ›", "‹ Vim ›"),
        (KeyCode::Left, "‹ On ›", "‹ Vim ›", "‹ Standard ›"),
    ] {
        let settings = draw(&workspace, screen.width, screen.height);
        let (column, row) = label_location(&settings, "Mode");
        let wheel = MouseEvent {
            kind: MouseEventKind::ScrollDown,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        };

        assert!(workspace.handle_mouse(wheel, screen));
        assert!(!text(&draw(&workspace, screen.width, screen.height)).contains("Mode"));

        press(&mut workspace, key);
        let visible = text(&draw(&workspace, screen.width, screen.height));
        assert!(
            visible.contains("Auto-copy") && visible.contains(auto_copy),
            "{visible}"
        );

        press(&mut workspace, KeyCode::Up);
        let mode = text(&draw(&workspace, screen.width, screen.height));
        assert!(mode.contains(previous), "{mode}");

        press(&mut workspace, key);
        let staged = text(&draw(&workspace, screen.width, screen.height));
        assert!(staged.contains(value), "{staged}");
    }

    press(&mut workspace, KeyCode::Right);
    press(&mut workspace, KeyCode::Esc);
    prefix(&mut workspace, 's');
    assert!(text(&draw(&workspace, screen.width, screen.height)).contains("‹ Standard ›"));
}

#[test]
fn editor_settings_apply_to_one_profile_and_survive_reopening() {
    let profile = tempfile::tempdir().unwrap();
    let other_profile = tempfile::tempdir().unwrap();
    let open_profile =
        |root: &Path| Workspace::with_profile(root.join("library"), root.join("pdf")).unwrap();

    let mut workspace = open_profile(profile.path());
    let before = draw(&workspace, COLUMNS, ROWS);
    assert_eq!(workspace.editor_input_mode(), EditorInputMode::Standard);

    prefix(&mut workspace, 's');
    let settings = draw(&workspace, COLUMNS, ROWS);
    let status = label_location(&before, "Settings");
    assert_ne!(settings[status].fg, before[status].fg);
    assert!(text(&settings).contains("● Standard"));

    press(&mut workspace, KeyCode::Enter);
    let focused = draw(&workspace, COLUMNS, ROWS);
    assert!(text(&focused).contains("● Standard"));
    assert!(text(&focused).contains("❯ Input mode"));
    press(&mut workspace, KeyCode::Right);
    assert!(text(&draw(&workspace, COLUMNS, ROWS)).contains("● Vim"));
    assert_eq!(workspace.editor_input_mode(), EditorInputMode::Standard);
    press(&mut workspace, KeyCode::Esc);
    assert_eq!(draw(&workspace, COLUMNS, ROWS), before);

    prefix(&mut workspace, 's');
    press(&mut workspace, KeyCode::Tab);
    press(&mut workspace, KeyCode::Right);
    press(&mut workspace, KeyCode::BackTab);
    press(&mut workspace, KeyCode::BackTab);
    press(&mut workspace, KeyCode::Enter);
    assert_eq!(workspace.editor_input_mode(), EditorInputMode::Vim);
    drop(workspace);

    let mut workspace = open_profile(profile.path());
    let other = open_profile(other_profile.path());
    assert_eq!(workspace.editor_input_mode(), EditorInputMode::Vim);
    assert_eq!(other.editor_input_mode(), EditorInputMode::Standard);

    prefix(&mut workspace, 's');
    press(&mut workspace, KeyCode::Tab);
    press(&mut workspace, KeyCode::Left);
    press(&mut workspace, KeyCode::BackTab);
    press(&mut workspace, KeyCode::BackTab);
    press(&mut workspace, KeyCode::Enter);
    assert_eq!(
        open_profile(profile.path()).editor_input_mode(),
        EditorInputMode::Standard
    );
}

#[test]
fn settings_group_titles_do_not_take_focus_and_arrows_step_both_ways() {
    let mut workspace = Workspace::default();
    prefix(&mut workspace, 's');
    let settings = draw(&workspace, 80, 24);
    assert!(!text(&settings).contains("SECTIONS"));
    for title in ["Editing", "Reading and chat"] {
        click_label(&mut workspace, &settings, title);
        assert_eq!(draw(&workspace, 80, 24), settings);
    }

    click_label(&mut workspace, &settings, "‹ Intermediate");
    let changed = draw(&workspace, 80, 24);
    assert!(text(&changed).contains("‹ Novice ›"));
    let label = label_location(&changed, "Chat level");
    let value = label_location(&changed, "Novice");
    assert_eq!(changed[label].bg, changed[value].bg);
    assert_ne!(changed[label].bg, settings[label].bg);

    click_label(&mut workspace, &changed, "›");
    assert!(text(&draw(&workspace, 80, 24)).contains("‹ Intermediate ›"));
}

fn assert_settings_focus(frame: &Buffer, label: &str) {
    let screen = text(frame);
    if matches!(label, "Prefix key" | "Reset" | "Apply" | "Cancel") {
        assert!(!screen.contains('❯'), "{screen}");
        let cell = &frame[label_location(frame, label)];
        assert_ne!(cell.bg, theme::KEYCAP, "{screen}");
        assert_ne!(cell.bg, theme::PRIMARY_ACTION, "{screen}");
        assert!(cell.modifier.contains(Modifier::BOLD), "{screen}");
        assert!(!cell.modifier.contains(Modifier::UNDERLINED), "{screen}");
        return;
    }

    assert_eq!(screen.matches('❯').count(), 1, "{screen}");
    let (_, focused) = screen.split_once('❯').unwrap();
    assert!(focused.trim_start().starts_with(label), "{screen}");
}

#[test]
fn settings_button_focus_stays_visible_without_color_or_carets() {
    for (width, height) in [(144, 43), (58, 18)] {
        let mut workspace = Workspace::default();
        prefix(&mut workspace, 's');
        press(&mut workspace, KeyCode::Down);
        press(&mut workspace, KeyCode::Down);

        let initial = draw(&workspace, width, height);
        let buttons = ["Prefix key", "Reset", "Cancel", "Apply"];
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();

        for (key, focused) in [
            (KeyCode::Tab, "Prefix key"),
            (KeyCode::Enter, "Prefix key"),
            (KeyCode::Esc, "Prefix key"),
            (KeyCode::Right, "Reset"),
            (KeyCode::Tab, "/"),
            (KeyCode::Tab, "Cancel"),
            (KeyCode::Right, "Apply"),
        ] {
            press(&mut workspace, key);
            terminal
                .draw(|frame| workspace.draw_monochrome(frame))
                .unwrap();
            let frame = terminal.backend().buffer();
            if focused == "/" {
                assert_settings_focus(frame, focused);
                continue;
            }

            assert!(!text(frame).contains('❯'));
            for label in buttons {
                let location = label_location(&initial, label);
                let (x, y) = location;
                for (offset, ch) in label.chars().enumerate() {
                    assert_eq!(frame[(x + offset as u16, y)].symbol(), ch.to_string());
                }

                let style = frame[location].modifier;
                assert_eq!(
                    style.contains(Modifier::REVERSED),
                    label == focused,
                    "{label}"
                );
                assert!(!style.contains(Modifier::UNDERLINED));
            }
        }
    }
}

#[test]
fn settings_sidebar_stops_at_each_end_and_tab_cycles_regions() {
    for (width, height) in [(144, 43), (58, 18)] {
        let mut workspace = Workspace::default();
        prefix(&mut workspace, 's');

        let check = |workspace: &Workspace, label: &str| {
            let frame = draw(workspace, width, height);
            assert_settings_focus(&frame, label);
            assert!(!text(&frame).contains("Keybindings…"));
        };

        for key in [KeyCode::Up, KeyCode::Char('k')] {
            press(&mut workspace, key);
            check(&workspace, "General");
        }

        for (section, content) in [
            ("General", "Input mode"),
            ("Paper provider", "☑ OpenAlex"),
            ("Keybindings", "Prefix key"),
        ] {
            check(&workspace, section);
            press(&mut workspace, KeyCode::Tab);
            check(&workspace, content);
            if section == "Keybindings" {
                press(&mut workspace, KeyCode::Tab);
                check(&workspace, "/");
            }
            press(&mut workspace, KeyCode::Tab);
            check(&workspace, "Cancel");
            press(&mut workspace, KeyCode::Char('l'));
            check(&workspace, "Apply");
            press(&mut workspace, KeyCode::Char('h'));
            check(&workspace, "Cancel");
            press(&mut workspace, KeyCode::Tab);
            check(&workspace, section);

            press(&mut workspace, KeyCode::BackTab);
            check(&workspace, "Apply");
            press(&mut workspace, KeyCode::BackTab);
            if section == "Keybindings" {
                check(&workspace, "/");
                press(&mut workspace, KeyCode::BackTab);
            }
            check(&workspace, content);
            press(&mut workspace, KeyCode::BackTab);
            check(&workspace, section);
            press(&mut workspace, KeyCode::Char('j'));
        }

        check(&workspace, "Keybindings");
        press(&mut workspace, KeyCode::Down);
        check(&workspace, "Keybindings");
        press(&mut workspace, KeyCode::Char('k'));
        check(&workspace, "Paper provider");
    }
}

#[test]
fn settings_directional_keys_stay_in_their_region_and_stop_at_the_edges() {
    for (width, height) in [(144, 43), (58, 18)] {
        let mut workspace = Workspace::default();
        prefix(&mut workspace, 's');

        for (key, label) in [
            (KeyCode::Left, "General"),
            (KeyCode::Right, "Paper provider"),
            (KeyCode::Char('l'), "Keybindings"),
            (KeyCode::Right, "Keybindings"),
            (KeyCode::Tab, "Prefix key"),
            (KeyCode::Char('h'), "Prefix key"),
            (KeyCode::Right, "Reset"),
            (KeyCode::Char('j'), "Reset"),
            (KeyCode::Up, "Prefix key"),
            (KeyCode::Char('k'), "Prefix key"),
            (KeyCode::Tab, "/ Search"),
            (KeyCode::BackTab, "Prefix key"),
            (KeyCode::BackTab, "Keybindings"),
            (KeyCode::Char('h'), "Paper provider"),
            (KeyCode::Tab, "☑ OpenAlex"),
            (KeyCode::Left, "☑ OpenAlex"),
            (KeyCode::BackTab, "Paper provider"),
            (KeyCode::Left, "General"),
        ] {
            press(&mut workspace, key);
            assert_settings_focus(&draw(&workspace, width, height), label);
        }

        press(&mut workspace, KeyCode::Tab);
        press(&mut workspace, KeyCode::Right);
        press(&mut workspace, KeyCode::Char('l'));
        assert!(text(&draw(&workspace, width, height)).contains("● Vim"));

        press(&mut workspace, KeyCode::Tab);
        for (key, button) in [
            (KeyCode::Up, "Cancel"),
            (KeyCode::Down, "Apply"),
            (KeyCode::Char('j'), "Apply"),
            (KeyCode::Char('k'), "Cancel"),
            (KeyCode::Char('j'), "Apply"),
            (KeyCode::Up, "Cancel"),
        ] {
            press(&mut workspace, key);
            let frame = draw(&workspace, width, height);
            assert_settings_focus(&frame, button);
            assert!(text(&frame).contains("● Vim"));
            assert_eq!(workspace.editor_input_mode(), EditorInputMode::Standard);
        }
    }
}

#[test]
fn settings_content_stops_at_the_first_and_last_controls() {
    for (width, height) in [(144, 43), (58, 18)] {
        let mut workspace = Workspace::default();
        prefix(&mut workspace, 's');
        draw(&workspace, width, height);

        for (key, label) in [
            (KeyCode::Tab, "Input mode"),
            (KeyCode::Char('k'), "Input mode"),
            (KeyCode::Char('j'), "Auto-copy text"),
            (KeyCode::Char('j'), "Open PDFs at"),
            (KeyCode::Char('j'), "Chat level"),
            (KeyCode::Left, "Chat level"),
            (KeyCode::Char('j'), "Reader sidebar"),
            (KeyCode::Char('j'), "Default tab"),
            (KeyCode::Char('j'), "Theme"),
            (KeyCode::Right, "Theme"),
            (KeyCode::Char('j'), "Theme"),
            (KeyCode::BackTab, "General"),
            (KeyCode::Down, "Paper provider"),
            (KeyCode::Tab, "☑ OpenAlex"),
            (KeyCode::Up, "☑ OpenAlex"),
            (KeyCode::End, "☑ USGS"),
            (KeyCode::Down, "☑ Show only papers"),
            (KeyCode::Char('j'), "☑ Show only papers"),
            (KeyCode::Up, "☑ USGS"),
            (KeyCode::Home, "☑ OpenAlex"),
        ] {
            press(&mut workspace, key);
            let screen = text(&draw(&workspace, width, height));
            assert_eq!(screen.matches('❯').count(), 1, "{screen}");
            let (_, focused) = screen.split_once('❯').unwrap();
            assert!(focused.trim_start().starts_with(label), "{key:?}\n{screen}");
        }
    }
}

#[test]
fn settings_keybindings_scroll_and_keep_search_local_across_tab() {
    let mut workspace = Workspace::default();
    prefix(&mut workspace, 's');
    press(&mut workspace, KeyCode::Down);
    press(&mut workspace, KeyCode::Down);
    let initial = draw(&workspace, 144, 43);
    assert!(text(&initial).contains("Open Settings"));

    press(&mut workspace, KeyCode::Tab);
    press(&mut workspace, KeyCode::Tab);
    press(&mut workspace, KeyCode::PageDown);
    let scrolled = text(&draw(&workspace, 144, 43));
    assert!(!scrolled.contains("Open Settings"));
    assert!(scrolled.contains("Paper provider"));

    press(&mut workspace, KeyCode::Enter);
    assert!(workspace.handle_paste("chat".into()));
    assert!(text(&draw(&workspace, 144, 43)).contains("/ chat"));
    press(&mut workspace, KeyCode::Esc);

    press(&mut workspace, KeyCode::Char('/'));
    for character in "hjkl".chars() {
        press(&mut workspace, KeyCode::Char(character));
    }

    let filtered = text(&draw(&workspace, 144, 43));
    assert!(filtered.contains("/ hjkl"), "{filtered}");
    assert!(filtered.contains("No matching shortcuts"));

    press(&mut workspace, KeyCode::Tab);
    assert!(!workspace.handle_paste("ignored".into()));
    press(&mut workspace, KeyCode::BackTab);
    assert!(workspace.handle_paste("x".into()));
    assert!(text(&draw(&workspace, 144, 43)).contains("/ hjklx"));

    press(&mut workspace, KeyCode::Esc);
    press(&mut workspace, KeyCode::Esc);
    assert!(text(&draw(&workspace, 144, 43)).contains("❯ Keybindings"));
}

#[test]
fn settings_keybindings_mouse_search_keeps_the_draft_until_cancel() {
    let mut workspace = Workspace::default();
    prefix(&mut workspace, 's');
    let general = draw(&workspace, 144, 43);
    click_label(&mut workspace, &general, "Vim");
    click_label(&mut workspace, &general, "Keybindings");

    let bindings = draw(&workspace, 144, 43);
    let (column, row) = label_location(&bindings, "Search commands");
    let hover = MouseEvent {
        kind: MouseEventKind::Moved,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    };
    assert!(workspace.handle_mouse(hover, bindings.area));
    let hovered = draw(&workspace, 144, 43);
    assert!(text(&hovered).contains("❯ Keybindings"));
    assert!(
        !hovered[(column, row)]
            .modifier
            .contains(Modifier::UNDERLINED)
    );

    click_label(&mut workspace, &hovered, "Search commands");
    assert!(workspace.handle_paste("settings".into()));
    let filtered = draw(&workspace, 144, 43);
    assert!(text(&filtered).contains("Open Settings"));
    click_label(&mut workspace, &filtered, "General");

    let staged = draw(&workspace, 144, 43);
    assert!(text(&staged).contains("● Vim"));
    click_label(&mut workspace, &staged, "Keybindings");
    press(&mut workspace, KeyCode::Char('/'));
    let resumed = draw(&workspace, 144, 43);
    assert!(text(&resumed).contains("/ settings "));
    click_label(&mut workspace, &resumed, "Cancel");

    assert_eq!(workspace.editor_input_mode(), EditorInputMode::Standard);
    assert!(!text(&draw(&workspace, 144, 43)).contains("Paper provider"));
}

#[test]
fn settings_marks_only_the_focused_general_row() {
    let desktop = [
        "Input mode",
        "Auto-copy text",
        "Open PDFs at",
        "Chat level",
        "Reader sidebar",
        "Default tab",
        "Theme",
    ];
    let compact = [
        "Mode",
        "Auto-copy",
        "PDF",
        "Level",
        "Sidebar",
        "Tab",
        "Theme",
    ];

    for (width, height, labels) in [(144, 43, desktop), (28, 6, compact)] {
        let mut workspace = Workspace::default();
        prefix(&mut workspace, 's');

        press(&mut workspace, KeyCode::Tab);
        for label in labels {
            let screen = text(&draw(&workspace, width, height));

            assert!(screen.contains(&format!("❯ {label}")), "{screen}");
            assert_eq!(screen.matches('❯').count(), 1, "{screen}");
            press(&mut workspace, KeyCode::Down);
        }
    }
}

#[test]
fn settings_match_dialog_actions_and_space_the_focused_row() {
    for (width, height) in [(80, 24), (28, 6)] {
        let mut workspace = Workspace::default();
        prefix(&mut workspace, 's');
        let menu = draw(&workspace, width, height);
        assert_eq!(
            menu[label_location(&menu, "Apply")].bg,
            theme::PRIMARY_ACTION
        );
        assert_eq!(menu[label_location(&menu, "Cancel")].bg, theme::KEYCAP);
        assert!(!text(&menu).contains("[Apply]"));
        assert!(!text(&menu).contains("[Cancel]"));

        press(&mut workspace, KeyCode::BackTab);
        assert_settings_focus(&draw(&workspace, width, height), "Apply");
        press(&mut workspace, KeyCode::Left);
        assert_settings_focus(&draw(&workspace, width, height), "Cancel");

        press(&mut workspace, KeyCode::Tab);
        press(&mut workspace, KeyCode::Enter);
        press(&mut workspace, KeyCode::Down);
        let editing = draw(&workspace, width, height);
        assert!(text(&editing).contains("❯ Auto-copy"));
        let general = label_location(&editing, "General");
        assert!(!editing[general].modifier.contains(Modifier::UNDERLINED));
    }
}

#[test]
fn settings_keep_the_same_frame_across_all_sections() {
    let corners = |screen: &Buffer| (label_location(screen, "┌"), label_location(screen, "┘"));

    for (width, height) in [(COLUMNS, ROWS), (80, 24), (58, 18), (54, 11), (36, 7)] {
        let mut workspace = Workspace::default();
        // Resolve the idle inbox badge before comparing frames across Settings sections.
        workspace.poll();

        prefix(&mut workspace, 's');
        let editor = draw(&workspace, width, height);

        press(&mut workspace, KeyCode::Down);
        let providers = draw(&workspace, width, height);
        assert!(text(&providers).contains("OpenAlex"));
        assert_eq!(corners(&providers), corners(&editor));

        for label in ["General", "Keybindings", "Cancel", "Apply"] {
            assert_eq!(
                label_location(&providers, label),
                label_location(&editor, label)
            );
        }

        press(&mut workspace, KeyCode::Down);
        press(&mut workspace, KeyCode::Enter);
        let bindings = draw(&workspace, width, height);
        assert_eq!(corners(&bindings), corners(&editor));
        assert!(text(&bindings).contains("Paper provider"));
        assert!(text(&bindings).contains("Apply"));

        press(&mut workspace, KeyCode::Esc);
        press(&mut workspace, KeyCode::Up);
        press(&mut workspace, KeyCode::Up);
        assert_eq!(draw(&workspace, width, height), editor);
    }
}

#[test]
fn narrow_settings_keep_section_labels_and_borders_intact() {
    for (width, height) in [(28, 6), (31, 16), (36, 6), (37, 16), (38, 16), (42, 16)] {
        let mut workspace = Workspace::default();
        prefix(&mut workspace, 's');

        let sections = ["General", "Paper provider", "Keybindings"];
        for focused in sections {
            let screen = draw(&workspace, width, height);
            for label in sections {
                let (_, row) = label_location(&screen, label);
                assert_eq!(screen[(0, row)].symbol(), "│");
                assert_eq!(screen[(width - 1, row)].symbol(), "│");
            }

            if width == 36 && focused == "General" {
                assert!(!text(&screen).contains(['❮', '❯']));
                let cell = &screen[label_location(&screen, focused)];
                assert!(cell.modifier.contains(Modifier::BOLD));
            } else {
                let marker = format!("❯{focused}");
                let spaced = format!("❯ {focused}");
                assert!(
                    text(&screen).contains(&marker) || text(&screen).contains(&spaced),
                    "{}",
                    text(&screen)
                );
            }
            press(&mut workspace, KeyCode::Down);
        }
    }
}

#[test]
fn settings_provider_scroll_keeps_the_visible_provider_actionable() {
    let mut workspace = Workspace::default();
    prefix(&mut workspace, 's');
    press(&mut workspace, KeyCode::Down);
    press(&mut workspace, KeyCode::Tab);

    let initial = draw(&workspace, 32, 9);
    let (column, row) = label_location(&initial, "OpenAlex");
    let wheel = MouseEvent {
        kind: MouseEventKind::ScrollDown,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    };
    assert!(workspace.handle_mouse(wheel, initial.area));

    let scrolled = text(&draw(&workspace, 32, 9));
    assert!(!scrolled.contains("OpenAlex"), "{scrolled}");
    assert!(scrolled.contains("❯☑ arXiv"), "{scrolled}");

    press(&mut workspace, KeyCode::Enter);
    let toggled = text(&draw(&workspace, 32, 9));
    assert!(toggled.contains("❯☐ arXiv"), "{toggled}");
}

#[test]
fn compact_settings_reveal_the_whole_name_of_each_focused_provider() {
    let mut workspace = Workspace::default();
    prefix(&mut workspace, 's');
    press(&mut workspace, KeyCode::Down);
    press(&mut workspace, KeyCode::Enter);

    for label in PAPER_PROVIDERS {
        let providers = text(&draw(&workspace, 32, 9));
        assert!(providers.contains(&format!("☑ {label}")), "{providers}");
        press(&mut workspace, KeyCode::Down);
    }
    press(&mut workspace, KeyCode::Up);
    press(&mut workspace, KeyCode::Home);
    assert!(text(&draw(&workspace, 32, 9)).contains("☑ OpenAlex"));
}

#[test]
fn short_settings_keep_editor_choices_separate_and_source_details_reachable() {
    for (width, height) in [(36, 6), (36, 7), (54, 11), (58, 12)] {
        let mut workspace = Workspace::default();
        workspace.update_inbox_quota(didakt::discovery::OpenAlexQuota {
            remaining: 824,
            ..Default::default()
        });

        prefix(&mut workspace, 's');
        let editor = draw(&workspace, width, height);
        assert!(label_location(&editor, "Vim").1 < label_location(&editor, "Apply").1);

        click_label(&mut workspace, &editor, "Vim");
        let staged = draw(&workspace, width, height);
        assert!(text(&staged).contains("● Vim"));
        click_label(&mut workspace, &staged, "Paper provider");
        press(&mut workspace, KeyCode::Enter);

        let mut screen = text(&draw(&workspace, width, height));
        for _ in 0..8 {
            if screen.contains("824 / 1,000") {
                break;
            }
            press(&mut workspace, KeyCode::PageDown);
            screen = text(&draw(&workspace, width, height));
        }
        assert!(screen.contains("824 / 1,000"), "{width}x{height}\n{screen}");
    }
}

#[test]
fn compact_settings_support_mouse_apply_and_searchable_keybindings() {
    let mut workspace = Workspace::default();

    // Settle the idle What's new badge before comparing full frames.
    workspace.poll();

    let before = draw(&workspace, COMPACT_COLUMNS, 12);

    click_label(&mut workspace, &before, "Settings");
    let settings = draw(&workspace, COMPACT_COLUMNS, 12);
    assert!(text(&settings).contains("Input mode"));
    let (_, baseline) = label_location(&settings, "Apply");
    assert_eq!(label_location(&settings, "Cancel").1, baseline);
    assert!(label_location(&settings, "Keybindings").1 < baseline);

    click_label(&mut workspace, &settings, "Vim");

    let staged = draw(&workspace, COMPACT_COLUMNS, 12);
    assert!(text(&staged).contains("● Vim"));
    click_label(&mut workspace, &staged, "Keybindings");

    press(&mut workspace, KeyCode::Char('/'));
    assert!(workspace.handle_paste("setting".into()));
    press(&mut workspace, KeyCode::Char('s'));

    let results = text(&draw(&workspace, COMPACT_COLUMNS, 12));
    assert!(results.contains("/ settings"), "{results}");
    assert!(results.contains("Open Settings"), "{results}");

    press(&mut workspace, KeyCode::Esc);
    press(&mut workspace, KeyCode::Esc);
    let bindings = draw(&workspace, COMPACT_COLUMNS, 12);
    assert!(text(&bindings).contains("❯ Keybindings"));
    click_label(&mut workspace, &bindings, "General");

    let settings = draw(&workspace, COMPACT_COLUMNS, 12);
    assert!(text(&settings).contains("● Vim"));
    assert_eq!(workspace.editor_input_mode(), EditorInputMode::Standard);
    click_label(&mut workspace, &settings, "Apply");

    assert_eq!(workspace.editor_input_mode(), EditorInputMode::Vim);
    assert_eq!(draw(&workspace, COMPACT_COLUMNS, 12), before);
}

#[test]
fn failed_editor_settings_save_leaves_the_active_mode_and_allows_retry() {
    let profile = tempfile::tempdir().unwrap();
    let library = profile.path().join("library");
    let cache = profile.path().join("pdf");
    let mut workspace = Workspace::with_profile(library.clone(), cache).unwrap();

    let settings_path = library.join("workspace").join("editor-settings.json");
    fs::create_dir_all(&settings_path).unwrap();

    prefix(&mut workspace, 's');
    press(&mut workspace, KeyCode::Tab);
    press(&mut workspace, KeyCode::Right);
    press(&mut workspace, KeyCode::BackTab);
    press(&mut workspace, KeyCode::BackTab);
    press(&mut workspace, KeyCode::Enter);

    let failed = text(&draw(&workspace, 36, 7));
    for label in [
        "Could not save settings",
        "Input mode",
        "● Vim",
        "Cancel",
        "Apply",
        "Keybindings",
    ] {
        assert!(failed.contains(label), "{failed}");
    }
    assert_eq!(workspace.editor_input_mode(), EditorInputMode::Standard);

    fs::remove_dir(settings_path).unwrap();
    press(&mut workspace, KeyCode::Enter);
    assert_eq!(workspace.editor_input_mode(), EditorInputMode::Vim);
    assert!(!text(&draw(&workspace, COLUMNS, ROWS)).contains("Could not save settings"));
}

#[test]
fn status_bar_opens_keybindings_directly_in_wide_and_compact_terminals() {
    for (width, label) in [
        (COLUMNS, "Keybindings"),
        (COMPACT_COLUMNS, "Help"),
        (55, "Ctrl+x ?"),
        (34, "Ctrl+x ?"),
    ] {
        let mut workspace = Workspace::default();
        let before = draw(&workspace, width, ROWS);
        let initial = text(&before);
        let status = initial.lines().last().unwrap();
        assert!(status.contains("Ctrl+x s"), "{status}");
        assert!(status.contains(label), "{status}");
        if width == 55 {
            assert!(status.contains("Hide tree"), "{status}");
        }
        click_label(&mut workspace, &before, label);

        press(&mut workspace, KeyCode::Char('/'));
        for letter in "resize".chars() {
            press(&mut workspace, KeyCode::Char(letter));
        }
        let help = text(&draw(&workspace, width, ROWS));
        assert!(help.contains("Keybindings"), "{help}");
        assert!(
            help.contains("Ctrl+x H/J/K/L") && help.contains("Resize pan"),
            "{help}"
        );
        assert!(!help.contains("Input mode"), "{help}");

        press(&mut workspace, KeyCode::Esc);
        press(&mut workspace, KeyCode::Esc);
        assert_eq!(draw(&workspace, width, ROWS), before);
    }
}

#[test]
fn keybindings_search_erases_one_grapheme_and_restores_matches() {
    let mut workspace = Workspace::default();
    prefix(&mut workspace, '?');
    press(&mut workspace, KeyCode::Char('/'));
    assert!(workspace.handle_paste("resize pan👩‍🔬".into()));
    assert!(!text(&draw(&workspace, COLUMNS, ROWS)).contains("Ctrl+x H/J/K/L"));

    press(&mut workspace, KeyCode::Backspace);
    let help = text(&draw(&workspace, COLUMNS, ROWS));
    assert!(help.contains("Ctrl+x H/J/K/L"), "{help}");
}

#[test]
fn keybindings_mouse_controls_search_apply_clear_and_close() {
    for (width, height, name) in [(144, 43, "Keybindings"), (58, 18, "Help")] {
        // Keep the animated inbox badge outside the frame being compared.
        let mut workspace = Workspace::default();
        draw(&workspace, width, height);
        prefix(&mut workspace, 't');
        let initial = draw(&workspace, width, height);
        click_label(&mut workspace, &initial, name);
        let help = draw(&workspace, width, height);
        click_label(&mut workspace, &help, "Search commands");
        assert!(workspace.handle_paste("resize".into()));

        let editing = draw(&workspace, width, height);
        click_label(&mut workspace, &editing, "Apply");
        let filtered = draw(&workspace, width, height);
        assert!(text(&filtered).contains("Resize pane"));
        assert!(!workspace.handle_paste("ignored".into()));

        // The Saved toolbar behind the dialog also has a Search control.
        click_label_from(&mut workspace, &filtered, "Search", usize::from(height / 2));
        let editing = draw(&workspace, width, height);
        click_label(&mut workspace, &editing, "Clear");
        let cleared = draw(&workspace, width, height);
        assert_eq!(text(&cleared), text(&help));
        click_label(&mut workspace, &cleared, "Esc  Close");
        assert_eq!(draw(&workspace, width, height), initial);
    }
}

#[test]
fn keybindings_search_recognizes_the_compact_help_label() {
    let mut workspace = Workspace::default();
    let compact = draw(&workspace, 58, 18);
    click_label(&mut workspace, &compact, "Help");
    press(&mut workspace, KeyCode::Char('/'));
    assert!(workspace.handle_paste("help".into()));

    let results = text(&draw(&workspace, 58, 18));
    assert!(results.contains("Ctrl+x ?"), "{results}");
    assert!(!results.contains("No matching shortcuts"), "{results}");
}

#[test]
fn keybindings_paste_edits_only_the_active_search() {
    let mut workspace = Workspace::default();
    let screen = draw(&workspace, COLUMNS, ROWS);
    click_label(&mut workspace, &screen, "Keybindings");

    assert!(workspace.accepts_paste());
    assert!(!workspace.handle_paste("ignored".into()));

    press(&mut workspace, KeyCode::Char('/'));
    press(&mut workspace, KeyCode::Char('r'));
    assert!(workspace.handle_paste("esize\n  pa\0n".into()));

    let help = text(&draw(&workspace, COLUMNS, ROWS));
    assert!(help.contains("/ resize pan"), "{help}");
    assert!(help.contains("Ctrl+x H/J/K/L"), "{help}");
    assert!(!help.contains("Input mode"), "{help}");
}

#[test]
fn keybindings_wrap_quit_scope_and_scroll_to_the_last_description() {
    let mut workspace = Workspace::default();
    prefix(&mut workspace, '?');

    let compact = text(&draw(&workspace, 57, 16));
    let mut rows = compact.lines();
    let quit = rows.find(|row| row.contains("Ctrl+x q / Ctrl+Q")).unwrap();
    let continuation = rows.next().unwrap();

    assert!(quit.contains("Quit (q or Ctrl+C in"), "{compact}");
    assert_eq!(
        continuation.find("tree/PDF)"),
        quit.find("Quit"),
        "{compact}"
    );
    assert!(rows.next().unwrap().contains("Open Browse"), "{compact}");

    press(&mut workspace, KeyCode::End);
    let end = text(&draw(&workspace, 57, 16));
    assert!(end.contains("Open reader / go back"), "{end}");

    press(&mut workspace, KeyCode::Home);
    assert_eq!(text(&draw(&workspace, 57, 16)), compact);

    let wide = text(&draw(&workspace, 138, 30));
    assert!(wide.contains("Quit (q or Ctrl+C in tree/PDF)"), "{wide}");
}

#[test]
fn narrow_status_bar_keeps_both_settings_and_keybindings_clickable() {
    let mut workspace = Workspace::default();
    let before = draw(&workspace, 28, ROWS);

    click_label(&mut workspace, &before, "Ctrl+x ?");
    let help = text(&draw(&workspace, 28, ROWS));
    assert!(help.contains("Keybindings"), "{help}");
    press(&mut workspace, KeyCode::Esc);

    click_label(&mut workspace, &before, "Ctrl+x s");
    let settings = text(&draw(&workspace, 28, ROWS));
    assert!(
        settings.contains("Mode") && settings.contains("‹ Standard ›"),
        "{settings}"
    );
}

#[test]
fn keybindings_show_chat_level_and_transcript_controls() {
    let mut workspace = Workspace::default();
    draw(&workspace, COLUMNS, ROWS);
    prefix(&mut workspace, '?');
    press(&mut workspace, KeyCode::Char('/'));

    for letter in "chat".chars() {
        press(&mut workspace, KeyCode::Char(letter));
    }
    let help = text(&draw(&workspace, COLUMNS, ROWS));

    for (keys, action) in [
        ("Ctrl+J", "Focus chat or notes"),
        ("Ctrl+x m", "Switch between AI Chat and Notes"),
        ("/level", "Choose explanation level"),
        ("←/→", "Change level with empty draft"),
        ("Ctrl+x d / Ctrl+x i", "Change level while typing"),
        ("↑/↓", "Scroll transcript"),
        ("Enter", "Send question"),
        ("Ctrl+x a", "Actions for the reading pane"),
        ("Ctrl+x e", "Explain current PDF page"),
        ("Ctrl+x f", "Focus citations"),
        ("Ctrl+x v", "Select text with Shift+arrows"),
    ] {
        assert!(
            help.lines()
                .any(|line| line.contains(keys) && line.contains(action)),
            "{keys} {action}: {help}"
        );
    }
}

#[test]
fn paper_heading_centers_wrapped_lines_above_sections_and_history() {
    let profile = tempfile::tempdir().unwrap();
    let title = "Ocean tides at a station along the northern coast";
    let mut workspace = offline_workspace_with_title(profile.path(), title);
    wait_for_worker(&mut workspace, |workspace| {
        text(&draw(workspace, COLUMNS, ROWS)).contains("1/2")
    });

    let screen = draw(&workspace, COLUMNS, ROWS);
    let paper_row = |row: u16| {
        let row = row + 1;
        (SIDEBAR_WIDTH + 1..CHAT_LEFT - 1)
            .map(|column| screen[(column, row)].symbol())
            .collect::<String>()
    };

    let first = paper_row(1)
        .replace(" s   ", "      ")
        .replace(" s  Save ", "         ");
    let second = paper_row(2);
    assert_eq!(format!("{} {}", first.trim(), second.trim()), title);
    for line in [first, second] {
        let left_padding = line.len() - line.trim_start().len();
        let right_padding = line.len() - line.trim_end().len();
        assert!(left_padding >= 2 && right_padding >= 2, "{line:?}");
        assert!(left_padding.abs_diff(right_padding) <= 1, "{line:?}");
    }

    assert!(paper_row(3).trim().is_empty());

    let controls = paper_row(4);
    assert!(
        controls.trim_start().starts_with("≡ Sections"),
        "{controls}"
    );
    assert!(
        controls.contains("󱞳  󱞷") || controls.contains("<  >"),
        "{controls}"
    );
    for expected in ["1/2", "%", "→"] {
        assert!(controls.contains(expected), "{controls}");
    }
}

#[test]
fn wrapped_reader_titles_leave_space_before_the_bookmark_shortcut() {
    let profile = tempfile::tempdir().unwrap();
    let title = "Accelerating Video World Models at the Edge via Defect-Adaptive Reanchoring";
    let mut workspace = offline_workspace_with_title(profile.path(), title);

    let (save, saved) = if text(&draw(&workspace, COLUMNS, ROWS)).contains('') {
        ("s  ", "s  ")
    } else {
        ("s  Save", "s  Saved")
    };

    for action in [save, saved] {
        if action == saved {
            press(&mut workspace, KeyCode::Char('s'));
            wait_for_worker(&mut workspace, |workspace| {
                text(&draw(workspace, COLUMNS, ROWS)).contains(saved)
            });
        }

        let wide = text(&draw(&workspace, 141, 35));
        assert!(wide.contains("Reanchoring"), "{wide}");

        let compact = text(&draw(&workspace, COMPACT_COLUMNS, ROWS));
        assert!(compact.contains("Defect-Adaptive Reanchoring"), "{compact}");

        for columns in [100, 120, 141, 160, 180] {
            let screen = draw(&workspace, columns, ROWS);
            let (key, row) = label_location(&screen, action);
            let keycap_start = key - 1;
            for column in keycap_start - theme::PANEL_PADDING..keycap_start {
                assert_eq!(screen[(column, row)].symbol(), " ", "width {columns}");
            }
        }
    }
}

#[test]
fn narrow_reader_preserves_zoom_and_the_bookmark_target_before_padding() {
    let profile = tempfile::tempdir().unwrap();
    let mut workspace = offline_workspace(profile.path());
    let columns = 20;
    let screen = draw(&workspace, columns, ROWS);
    let initial = text(&screen);
    assert!(
        initial.contains("1/2") && initial.contains("100%"),
        "{initial}"
    );
    let label = if initial.contains('') {
        ""
    } else {
        "Save"
    };
    let (column, row) = label_location(&screen, label);
    let click = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column,
        row,
        modifiers: KeyModifiers::NONE,
    };
    assert!(workspace.handle_mouse(click, Rect::new(0, 0, columns, ROWS)));

    wait_for_worker(&mut workspace, |workspace| {
        let saved = text(&draw(workspace, columns, ROWS));
        saved.contains("1/2")
            && saved.contains("100%")
            && (saved.contains('') || saved.contains("Saved"))
    });
}

#[test]
fn reader_title_and_toolbar_stay_put_through_bookmark_writes() {
    let long_title = "WorldShop: Training-Free Scene Editing for Interactive World Models";

    for (title, widths) in [
        (long_title, [120, 144]),
        ("WorldShop: Scene Editing for World Models", [144, 160]),
        ("WorldShop: Scene Editing", [120, COMPACT_COLUMNS]),
    ] {
        let profile = tempfile::tempdir().unwrap();
        let mut workspace = offline_workspace_with_title(profile.path(), title);
        let frame = draw(&workspace, COLUMNS, ROWS);
        let (save, saved) = if text(&frame).contains('') {
            ("s  ", "s  ")
        } else {
            ("s  Save ", "s  Saved")
        };

        let geometry = |frame: &Buffer, status: &str| {
            let heading = label_location(frame, status).1;
            let page = if text(frame).contains("1 / 2") {
                label_location(frame, "1 / 2")
            } else {
                label_location(frame, "1/2")
            };
            let screen = text(frame);
            let title_rows = || screen.lines().enumerate().skip(usize::from(heading));

            title
                .split_whitespace()
                .map(|word| {
                    title_rows()
                        .take_while(|(row, _)| *row < usize::from(page.1))
                        .find_map(|(row, line)| {
                            let byte = line.find(word)?;
                            Some((line[..byte].chars().count() as u16, row as u16))
                        })
                        .unwrap_or_else(|| panic!("Missing title word {word:?}\n{screen}"))
                })
                .chain([page, label_location(frame, "100%")])
                .collect::<Vec<_>>()
        };

        for width in widths {
            let before = draw(&workspace, width, ROWS);
            press(&mut workspace, KeyCode::Char('s'));
            let saving = draw(&workspace, width, ROWS);
            wait_for_worker(&mut workspace, |workspace| {
                text(&draw(workspace, width, ROWS)).contains(saved)
            });
            let saved_frame = draw(&workspace, width, ROWS);

            let (column, row) = label_location(&saved_frame, saved);
            let click = MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column,
                row,
                modifiers: KeyModifiers::NONE,
            };
            assert!(workspace.handle_mouse(click, saved_frame.area));
            let confirm = text(&draw(&workspace, width, ROWS));
            assert!(confirm.contains("Remove from Library?"), "{confirm}");
            press(&mut workspace, KeyCode::Right);
            press(&mut workspace, KeyCode::Enter);

            let removing = draw(&workspace, width, ROWS);
            wait_for_worker(&mut workspace, |workspace| {
                text(&draw(workspace, width, ROWS)).contains(save)
            });
            let removed = draw(&workspace, width, ROWS);

            let original = geometry(&before, save);
            for (frame, status) in [
                (saving, "s  Saving…"),
                (saved_frame, saved),
                (removing, "s  Removing…"),
                (removed, save),
            ] {
                assert_eq!(
                    geometry(&frame, status),
                    original,
                    "{width} columns, {status}"
                );
            }
        }
    }
}

#[test]
fn reader_footers_stay_aligned_as_focus_moves() {
    let profile = tempfile::tempdir().unwrap();
    let mut workspace = offline_workspace(profile.path());
    prefix(&mut workspace, 'p');

    let pdf = draw(&workspace, COLUMNS, ROWS);
    let pdf_key = label_location(&pdf, "a  Actions");
    let side_key = label_location(&pdf, "Ctrl+x a  Actions");
    assert_eq!(pdf_key.1, side_key.1);
    assert!(pdf_key.0 < CHAT_LEFT && side_key.0 > CHAT_LEFT);

    for (command, pdf_active, side_active) in [
        ('p', true, false),
        ('c', false, true),
        ('m', false, true),
        ('r', false, false),
        ('p', true, false),
    ] {
        prefix(&mut workspace, command);
        let screen = draw(&workspace, COLUMNS, ROWS);

        for (key, focused) in [(pdf_key, pdf_active), (side_key, side_active)] {
            assert_eq!(screen[(key.0, key.1 - 1)].symbol(), "─");
            assert_eq!(screen[key].bg, theme::KEYCAP);
            assert_eq!(screen[key].modifier.contains(Modifier::DIM), !focused);
        }

        assert_eq!(label_location(&screen, "a  Actions"), pdf_key);
        assert_eq!(label_location(&screen, "Ctrl+x a  Actions"), side_key);
    }
}

#[test]
fn local_shortcuts_align_with_one_inset_rule_in_the_reader_and_help() {
    let profile = tempfile::tempdir().unwrap();
    let mut workspace = offline_workspace(profile.path());

    for (width, height) in [(COLUMNS, ROWS), (COMPACT_COLUMNS, 18)] {
        let reader = draw(&workspace, width, height);
        assert_shortcut_rule(&reader, "Esc  Back", theme::PANEL_PADDING);

        prefix(&mut workspace, '?');
        let help = draw(&workspace, width, height);
        assert_shortcut_rule(&help, "/  Search", theme::PANEL_PADDING);

        press(&mut workspace, KeyCode::Esc);
    }
}

fn assert_shortcut_rule(screen: &Buffer, label: &str, inset: u16) {
    // Back also appears above the PDF. Check the footer nearest the bottom.
    let screenshot = text(screen);
    let (key, row) = screenshot
        .lines()
        .enumerate()
        .filter_map(|(row, line)| {
            let byte = line.find(label)?;
            Some((line[..byte].chars().count() as u16, row as u16))
        })
        .last()
        .expect("footer shortcut");
    let left = key - 1;
    let border = left - inset - 1;
    assert_eq!(screen[(border, row)].symbol(), "│");

    let right = (key..screen.area.right())
        .find(|&column| screen[(column, row)].symbol() == "│")
        .expect("right border of shortcut row");
    let end = right - inset;

    if inset > 0 {
        assert_eq!(screen[(left - 1, row - 1)].symbol(), " ");
        assert_eq!(screen[(end, row - 1)].symbol(), " ");
    }
    for column in left..end {
        let cell = &screen[(column, row - 1)];
        assert_eq!(cell.symbol(), "─");
        assert_eq!(cell.fg, theme::DIVIDER);
    }

    assert_ne!(screen[(left, row - 2)].symbol(), "─");
}

#[test]
fn roomy_reader_separates_the_title_controls_and_raster() {
    let profile = tempfile::tempdir().unwrap();
    let title = "Coastal survey";
    let mut workspace = offline_workspace_with_title(profile.path(), title);
    let white = ratatui::style::Color::Rgb(255, 255, 255);

    for (width, height) in [(COLUMNS, ROWS), (COMPACT_COLUMNS, 32)] {
        let reader = draw(&workspace, width, height);
        let raster_column = label_location(&reader, "«").0 + 1;
        let thumbnail_column = label_location(&reader, "Pages").0 + 2;
        let left_inset = if width == COLUMNS {
            SIDEBAR_WIDTH + 1
        } else {
            1
        };

        // Compare the rendered page to its inset, including the selected backdrop.
        let has_pixels = |screen: &Buffer, row| {
            screen[(thumbnail_column, row)].bg != screen[(left_inset, row)].bg
        };
        let first_label = (1..height)
            .find(|&row| reader[(thumbnail_column, row)].symbol() == "1")
            .expect("first thumbnail label");

        wait_for_worker(&mut workspace, |workspace| {
            let screen = draw(workspace, width, height);
            (1..height).any(|row| screen[(raster_column, row)].bg == white)
                && (1..first_label).any(|row| has_pixels(&screen, row))
                // Footer keycaps also differ from the inset. Wait inside the thumbnail.
                && has_pixels(&screen, first_label + 2)
        });

        let screen = draw(&workspace, width, height);
        let title_row = text(&screen)
            .lines()
            .skip(1)
            .position(|line| line.contains(title))
            .unwrap() as u16
            + 1;
        let (_, controls_row) = label_location(&screen, "1/2");
        let first_pdf_row = (1..height)
            .find(|&row| screen[(raster_column, row)].bg == white)
            .expect("fixture PDF has a white page margin");

        assert_eq!(controls_row, title_row + 2);
        assert_eq!(first_pdf_row, controls_row + 2);

        let first_thumbnail_row = (1..height)
            .find(|&row| has_pixels(&screen, row))
            .expect("first thumbnail has rendered");
        let (_, pages_row) = label_location(&screen, "Pages");
        assert_eq!(pages_row, first_pdf_row);
        assert_eq!(first_thumbnail_row, pages_row + 3);

        // The landscape page starts directly after its one-row top inset.
        assert!(has_pixels(&screen, first_label + 2));
    }
}

#[test]
fn mouse_activates_the_pdf_toolbar_in_the_same_interior_as_rendering() {
    let profile = tempfile::tempdir().unwrap();
    let mut workspace = offline_workspace(profile.path());
    let screen = Rect::new(0, 0, COLUMNS, ROWS);
    let initial = draw(&workspace, COLUMNS, ROWS);
    let (action, saved_label) = if text(&initial).contains('') {
        ("s  ", "")
    } else {
        ("s  Save", "Saved")
    };
    let (column, row) = label_location(&initial, action);
    let saved_on_title_row = |workspace: &Workspace| {
        let frame = draw(workspace, COLUMNS, ROWS);
        let heading = (column..CHAT_LEFT)
            .map(|x| frame[(x, row)].symbol())
            .collect::<String>();
        heading.contains(saved_label)
    };

    let click = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column,
        row,
        modifiers: KeyModifiers::NONE,
    };
    assert!(workspace.handle_mouse(click, screen));

    let saving = text(&draw(&workspace, COLUMNS, ROWS));
    assert!(saving.contains("s  Saving…"), "{saving}");
    wait_for_worker(&mut workspace, saved_on_title_row);

    let saved = draw(&workspace, COLUMNS, ROWS);
    assert!(!text(&saved).contains(&format!("{action} ")));
    assert!(text(&saved).contains(&format!("s  {saved_label}")));
    let (marker, _) = label_location(&saved, saved_label);

    assert_eq!(saved[(marker, row)].fg, theme::PRIMARY_ACTION);

    let library = Library::new(profile.path().join("library"));
    let first_save = library.load().unwrap();
    assert_eq!(first_save.entries().len(), 1);

    let click_saved = MouseEvent {
        column: marker,
        ..click
    };
    assert!(workspace.handle_mouse(click_saved, screen));
    let dialog = text(&draw(&workspace, COLUMNS, ROWS));
    assert!(dialog.contains("Remove from Library?"), "{dialog}");

    press(&mut workspace, KeyCode::Esc);
    assert!(saved_on_title_row(&workspace));
    assert_eq!(library.load().unwrap().entries(), first_save.entries());
}

#[test]
fn selecting_a_full_draft_row_keeps_it_still_until_click_release() {
    let profile = tempfile::tempdir().unwrap();
    let mut workspace = offline_workspace(profile.path());
    draw(&workspace, COLUMNS, ROWS);
    prefix(&mut workspace, 'c');

    // The first wrap adds an empty row for the caret at the end.
    press(&mut workspace, KeyCode::Char('λ'));
    let mut screen = draw(&workspace, COLUMNS, ROWS);
    let initial_row = label_location(&screen, "λ").1;
    for _ in 0..COLUMNS {
        press(&mut workspace, KeyCode::Char('x'));
        screen = draw(&workspace, COLUMNS, ROWS);
        if label_location(&screen, "λ").1 < initial_row {
            break;
        }
    }

    let (column, row) = label_location(&screen, "λ");
    assert!(row < initial_row);
    let mouse = |kind, column| MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    };

    let down = mouse(MouseEventKind::Down(MouseButton::Left), column);
    assert!(workspace.handle_mouse(down, screen.area));
    let pressed = draw(&workspace, COLUMNS, ROWS);
    assert_eq!(label_location(&pressed, "λ"), (column, row));

    let drag = mouse(MouseEventKind::Drag(MouseButton::Left), column + 2);
    assert!(workspace.handle_mouse(drag, screen.area));
    let selected = draw(&workspace, COLUMNS, ROWS);
    let fill = selected[(column, row)].bg;
    assert_ne!(fill, pressed[(column, row)].bg);
    assert_eq!(selected[(column + 2, row)].bg, fill);
    assert_eq!(selected[(column + 3, row)], pressed[(column + 3, row)]);
    assert_eq!(selected[(column, row)].fg, pressed[(column, row)].fg);

    let up = mouse(MouseEventKind::Up(MouseButton::Left), column);
    workspace.handle_mouse(up, screen.area);
    draw(&workspace, COLUMNS, ROWS);
    assert!(workspace.handle_mouse(down, screen.area));
    draw(&workspace, COLUMNS, ROWS);
    assert!(workspace.handle_mouse(up, screen.area));

    let mut terminal = Terminal::new(TestBackend::new(COLUMNS, ROWS)).unwrap();
    terminal.draw(|frame| workspace.draw(frame)).unwrap();
    let caret = terminal.get_cursor_position().unwrap();
    assert_eq!((caret.x, caret.y), (column, initial_row));

    press(&mut workspace, KeyCode::Char('z'));
    assert!(text(&draw(&workspace, COLUMNS, ROWS)).contains("zλ"));
}

#[test]
fn interrupted_chat_selection_never_submits_or_clears_a_pasted_draft() {
    let copy = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
    for confirm in [copy, KeyEvent::from(KeyCode::Enter)] {
        let profile = tempfile::tempdir().unwrap();
        let mut workspace = offline_workspace(profile.path());
        draw(&workspace, COLUMNS, ROWS);
        prefix(&mut workspace, 'c');
        assert!(workspace.handle_paste("λ".repeat(1001)));
        draw(&workspace, COLUMNS, ROWS);

        prefix(&mut workspace, 'v');
        let _ = workspace.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT));
        let selected = draw(&workspace, COLUMNS, ROWS);
        let start = label_location(&selected, "[Pasted");
        assert_ne!(selected[start].bg, theme::ELEVATED);
        assert_eq!(selected[start].fg, theme::LAVENDER);

        let resized = draw_with_ready_pdf(&mut workspace, COMPACT_COLUMNS, ROWS);
        let compact_start = label_location(&resized, "[Pasted");
        assert_eq!(resized[compact_start].bg, theme::ELEVATED);
        assert_eq!(resized[compact_start].fg, selected[start].fg);

        press(&mut workspace, KeyCode::Right);
        let _ = workspace.handle_key(KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT));
        let _ = workspace.handle_key(confirm);
        let after = draw(&workspace, COMPACT_COLUMNS, ROWS);
        assert_eq!(text(&after), text(&resized));
        assert!(text(&after).contains("[Pasted Content 1001 chars]"));
        assert!(!workspace.assistant_reply_pending());
    }
}

#[test]
fn quit_warns_before_discarding_a_chat_draft() {
    let profile = tempfile::tempdir().unwrap();
    let mut workspace = offline_workspace(profile.path());

    draw(&workspace, COLUMNS, ROWS);
    prefix(&mut workspace, 'c');
    for letter in "draft".chars() {
        press(&mut workspace, KeyCode::Char(letter));
    }
    let quit = KeyEvent::new(KeyCode::Char('q'), KeyModifiers::CONTROL);
    assert_eq!(workspace.handle_key(quit), ControlFlow::Continue(()));
    assert!(text(&draw(&workspace, COLUMNS, ROWS)).contains("Quit Didakt?"));
    press(&mut workspace, KeyCode::Enter);
    assert!(text(&draw(&workspace, COLUMNS, ROWS)).contains("draft"));

    assert_eq!(workspace.handle_key(quit), ControlFlow::Continue(()));
    press(&mut workspace, KeyCode::Right);
    assert_eq!(
        workspace.handle_key(KeyEvent::from(KeyCode::Enter)),
        ControlFlow::Break(())
    );
}

#[test]
fn nested_confirmation_dims_help_and_workspace_once_across_resize() {
    let profile = tempfile::tempdir().unwrap();
    let mut workspace = offline_workspace(profile.path());

    draw(&workspace, COLUMNS, ROWS);
    prefix(&mut workspace, 'c');
    press(&mut workspace, KeyCode::Char('x'));
    let reader = draw_with_ready_pdf(&mut workspace, COLUMNS, ROWS);
    let status = label_location(&reader, "Settings");

    prefix(&mut workspace, '?');
    let help = draw(&workspace, COLUMNS, ROWS);
    let title = label_location(&help, "Keybindings");
    assert_eq!(help[title].fg, theme::ACCENT);
    assert_eq!(help[status].symbol(), reader[status].symbol());
    assert_ne!(help[status].fg, reader[status].fg);

    let quit = KeyEvent::new(KeyCode::Char('q'), KeyModifiers::CONTROL);
    assert_eq!(workspace.handle_key(quit), ControlFlow::Continue(()));
    let nested = draw(&workspace, COLUMNS, ROWS);
    let confirmation = label_location(&nested, "Quit Didakt?");
    assert_eq!(nested[confirmation].fg, theme::ACCENT);
    assert_eq!(nested[title].symbol(), help[title].symbol());
    assert_ne!(nested[title].fg, help[title].fg);
    assert_eq!(nested[status], help[status]);

    let compact = draw(&workspace, COMPACT_COLUMNS, ROWS);
    let compact_confirmation = label_location(&compact, "Quit Didakt?");
    assert_eq!(compact[compact_confirmation].fg, theme::ACCENT);

    press(&mut workspace, KeyCode::Esc);
    assert_eq!(draw(&workspace, COLUMNS, ROWS), help);
    press(&mut workspace, KeyCode::Esc);
    assert_eq!(draw_with_ready_pdf(&mut workspace, COLUMNS, ROWS), reader);
}

fn click_tree_action(workspace: &mut Workspace, width: u16, height: u16, label: &str) {
    let screen = text(&draw(workspace, width, height));
    let footer = screen.lines().last().unwrap();
    let index = footer.find(label).expect("tree action in the footer");

    let click = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: footer[..index].chars().count() as u16,
        row: height - 1,
        modifiers: KeyModifiers::NONE,
    };
    assert!(workspace.handle_mouse(click, Rect::new(0, 0, width, height)));
}

fn offline_workspace(profile: &Path) -> Workspace {
    offline_workspace_with_title(profile, "Parity fixture")
}

fn offline_workspace_with_title(profile: &Path, title: &str) -> Workspace {
    let pdf = profile.join("pdf");
    std::fs::create_dir_all(&pdf).unwrap();
    let id = PaperId::new("2501.01234", NonZeroU32::MIN);
    std::fs::write(
        pdf.join(format!("{id}.pdf")),
        include_bytes!("fixtures/graphics-pages.pdf"),
    )
    .unwrap();

    let paper = Paper {
        id,
        title: title.to_owned(),
        authors: vec![],
        summary: String::new(),
        categories: vec!["astro-ph.GA".to_owned()],
        pdf_url: "offline".to_owned(),
        pdf_check_failed: false,
        published_at: Some(OffsetDateTime::UNIX_EPOCH),
        publication: None,
    };
    let mut workspace = Workspace::with_profile(profile.join("library"), pdf).unwrap();
    workspace.open(paper);
    wait_for_worker(&mut workspace, |workspace| {
        workspace.active_document().is_some()
    });

    workspace
}

fn wait_for_worker(workspace: &mut Workspace, ready: impl Fn(&Workspace) -> bool) {
    let deadline = Instant::now() + WAIT_FOR_WORKER;
    while !ready(workspace) {
        workspace.poll();
        assert!(
            Instant::now() < deadline,
            "Offline paper work did not finish"
        );
        thread::sleep(WORKER_POLL_INTERVAL);
    }
}

fn prefix(workspace: &mut Workspace, action: char) {
    assert_eq!(
        workspace.handle_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL)),
        ControlFlow::Continue(())
    );
    press(workspace, KeyCode::Char(action));
}

fn press(workspace: &mut Workspace, key: KeyCode) {
    assert_eq!(
        workspace.handle_key(KeyEvent::new(key, KeyModifiers::NONE)),
        ControlFlow::Continue(())
    );
}

fn draw_with_ready_pdf(workspace: &mut Workspace, width: u16, height: u16) -> Buffer {
    // A resize can show the previous raster while the new one is being prepared.
    wait_for_worker(workspace, |workspace| {
        draw(workspace, width, height);
        workspace.visible_pdf_page() == Some(1) && !workspace.pdf_graphics_pending()
    });

    draw(workspace, width, height)
}

fn draw(workspace: &Workspace, width: u16, height: u16) -> Buffer {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| workspace.draw(frame)).unwrap();
    terminal.backend().buffer().clone()
}

fn text(buffer: &Buffer) -> String {
    buffer
        .content()
        .chunks(usize::from(buffer.area.width))
        .map(|row| row.iter().map(|cell| cell.symbol()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
        .replace('', "☑")
        .replace('', "☐")
}

#[test]
fn mouse_focus_divider_and_browse_routing_follow_the_rendered_workspace() {
    let profile = tempfile::tempdir().unwrap();
    let mut workspace = offline_workspace(profile.path());
    prefix(&mut workspace, 'r');
    let screen = Rect::new(0, 0, COLUMNS, ROWS);
    let click = |kind, column, row| MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    };
    draw(&workspace, COLUMNS, ROWS);

    workspace.handle_mouse(
        click(MouseEventKind::Down(MouseButton::Left), CHAT_LEFT + 5, 5),
        screen,
    );
    let chat = draw(&workspace, COLUMNS, ROWS);
    assert_eq!(chat[(CHAT_LEFT, 1)].fg, didakt::theme::ACCENT);

    workspace.handle_mouse(
        click(MouseEventKind::Down(MouseButton::Left), CHAT_LEFT, 8),
        screen,
    );
    workspace.handle_mouse(
        click(MouseEventKind::Drag(MouseButton::Left), CHAT_LEFT - 6, 8),
        screen,
    );
    workspace.handle_mouse(
        click(MouseEventKind::Up(MouseButton::Left), CHAT_LEFT - 6, 8),
        screen,
    );
    let resized = draw(&workspace, COLUMNS, ROWS);
    assert_eq!(resized[(CHAT_LEFT - 6, 1)].symbol(), "┌");

    prefix(&mut workspace, 'n');
    let browse = draw(&workspace, COLUMNS, ROWS);
    assert!(text(&browse).contains("Subjects"));

    click_label(&mut workspace, &browse, "DISCOVER");
    assert!(text(&draw(&workspace, COLUMNS, ROWS)).contains("Subjects"));

    press(&mut workspace, KeyCode::Esc);
    let restored = draw_with_ready_pdf(&mut workspace, COLUMNS, ROWS);
    assert_eq!(restored[(CHAT_LEFT - 6, 1)].symbol(), "┌");

    let (column, row) = label_location(&restored, "Saved papers");
    // This list fits in the sidebar, and the reader still owns focus.
    for _ in 0..2 {
        assert!(workspace.handle_mouse(click(MouseEventKind::ScrollDown, column, row), screen));
    }
    assert_eq!(draw(&workspace, COLUMNS, ROWS), restored);

    prefix(&mut workspace, 'r');
    press(&mut workspace, KeyCode::Char('j'));
    press(&mut workspace, KeyCode::Char('j'));
    press(&mut workspace, KeyCode::Char('j'));
    press(&mut workspace, KeyCode::Enter);
    let destination = text(&draw(&workspace, COLUMNS, ROWS));
    assert!(destination.contains("Subjects"), "{destination}");

    press(&mut workspace, KeyCode::Esc);
    assert_eq!(text(&draw(&workspace, COLUMNS, ROWS)), destination);
}

#[test]
fn prefix_right_replaces_the_library_with_paper_at_compact_sizes() {
    for (width, height) in [(58, 28), (44, 12)] {
        let mut workspace = Workspace::default();
        prefix(&mut workspace, 'r');
        let tree = text(&draw(&workspace, width, height));
        assert!(tree.contains("Browse"), "{width}x{height}: {tree}");

        prefix(&mut workspace, 'l');
        let paper = text(&draw(&workspace, width, height));
        assert!(paper.contains("Saved papers"), "{width}x{height}: {paper}");
        assert!(
            paper.contains("No saved papers"),
            "{width}x{height}: {paper}"
        );
        assert!(paper.contains("Browse"), "{width}x{height}: {paper}");
    }
}

#[test]
fn compact_browse_aligns_the_heading_and_subjects_with_the_footer() {
    let mut workspace = Workspace::default();
    prefix(&mut workspace, 'n');

    for width in [40, 41, 42, 64] {
        let browse = draw(&workspace, width, 19);
        let (enter, _) = label_location(&browse, "Enter");
        let (subjects, _) = label_location(&browse, "▸ ");
        let (title, row) = label_location_from(&browse, "Browse", 1);

        // The heading can drop its icon. Find its first visible cell inside the frame.
        let heading = (1..=title)
            .find(|&column| browse[(column, row)].symbol() != " ")
            .unwrap();
        let keycap = enter - 1;

        assert_eq!(heading, keycap, "width {width}");
        assert_eq!(subjects, keycap, "width {width}");
    }
}

#[test]
fn prefix_n_opens_browse_and_escape_restores_chat_focus() {
    for (width, height) in [(128, 38), (58, 28)] {
        let profile = tempfile::tempdir().unwrap();
        let mut workspace = offline_workspace(profile.path());
        prefix(&mut workspace, 'p');
        prefix(&mut workspace, 'c');
        assert!(workspace.handle_paste("Unsent question".into()));
        let chat = draw_with_ready_pdf(&mut workspace, width, height);

        prefix(&mut workspace, 'n');
        let browse = text(&draw(&workspace, width, height));
        assert!(browse.contains("Subjects"), "{width}x{height}: {browse}");
        prefix(&mut workspace, 'n');

        press(&mut workspace, KeyCode::Esc);
        assert_eq!(draw(&workspace, width, height), chat);
    }
}

#[test]
fn browse_replaces_the_reader_and_the_sidebar_can_open_saved_directly() {
    for (width, height, compact) in [(160, 44, false), (58, 24, true)] {
        let profile = tempfile::tempdir().unwrap();
        let mut workspace = offline_workspace(profile.path());
        prefix(&mut workspace, 'p');
        prefix(&mut workspace, 'c');
        assert!(workspace.handle_paste("Unsent question".into()));

        prefix(&mut workspace, 'n');
        let browse = text(&draw(&workspace, width, height));
        assert!(browse.contains("Browse"), "{browse}");
        assert!(!browse.contains("Unsent question"), "{browse}");
        assert!(!browse.contains("AI Chat  |  Notes"), "{browse}");
        assert!(!browse.contains("Cancel"), "{browse}");

        press(&mut workspace, KeyCode::Tab);
        if compact {
            prefix(&mut workspace, 'r');
        }
        let tree = draw(&workspace, width, height);
        click_label(&mut workspace, &tree, "Saved papers");

        let saved = text(&draw(&workspace, width, height));
        assert!(saved.contains("Saved papers"), "{saved}");
        assert!(
            !saved.contains("Choose a subject or search papers"),
            "{saved}"
        );
        assert!(workspace.active_document().is_none());
    }
}

#[test]
fn sidebar_focus_moves_without_activating_another_saved_destination() {
    let mut workspace = Workspace::default();
    let initial = draw(&workspace, COLUMNS, ROWS);
    let active = initial
        .area
        .positions()
        .find(|&point| initial[point].symbol() == "▏")
        .unwrap();
    assert!(matches!(
        initial[(active.x + 1, active.y)].symbol(),
        "⚑" | ""
    ));

    press(&mut workspace, KeyCode::Down);
    let moved = draw(&workspace, COLUMNS, ROWS);
    let queue = moved
        .area
        .positions()
        .find(|&point| matches!(moved[point].symbol(), "≡" | ""))
        .unwrap();
    assert_eq!(moved[active].symbol(), "▏");
    for row in queue.y..queue.y + 2 {
        assert_eq!(moved[(active.x, row)].symbol(), "▏");
        assert_eq!(moved[(active.x, row)].fg, didakt::theme::FOCUS);
    }
    assert_eq!(moved[active].fg, didakt::theme::MUTED);
    assert_eq!(moved[active].bg, didakt::theme::SELECTION);
    assert_eq!(moved[queue].bg, didakt::theme::SELECTION);
    assert!(text(&moved).contains("No saved papers"));
}

#[test]
fn paper_sources_distinguish_unknown_and_zero_and_require_one_provider() {
    for (width, height) in [(COLUMNS, ROWS), (58, 18), (58, 12)] {
        let mut workspace = Workspace::default();
        prefix(&mut workspace, 's');
        press(&mut workspace, KeyCode::Down);
        press(&mut workspace, KeyCode::Enter);

        let unknown = text(&draw(&workspace, width, height));
        assert!(unknown.contains("Daily credits"), "{unknown}");
        assert!(unknown.contains("Unavailable"), "{unknown}");

        let quota = didakt::discovery::OpenAlexQuota {
            remaining: 0,
            estimated: false,
            cost: Some(0),
            reset_in: Duration::from_secs(3661),
            ..Default::default()
        };
        assert!(workspace.update_inbox_quota(quota));
        let reported = text(&draw(&workspace, width, height));
        assert!(reported.contains("Daily credits"));
        assert!(reported.contains("0 / 1,000"), "{reported}");
        for detail in [
            "(estimated)",
            "Resets in",
            "Last request",
            "Rate limit",
            "~1 credit",
            "~10 credits",
        ] {
            assert!(!reported.contains(detail), "{reported}");
        }

        let next_tick = didakt::discovery::OpenAlexQuota {
            cost: Some(1),
            reset_in: Duration::from_secs(3660),
            ..quota
        };
        assert!(!workspace.update_inbox_quota(next_tick));

        let new_limit = didakt::discovery::OpenAlexQuota {
            limit: 2000,
            ..next_tick
        };
        assert!(workspace.update_inbox_quota(new_limit));
        assert!(text(&draw(&workspace, width, height)).contains("0 / 2,000"));

        for (index, provider) in PAPER_PROVIDERS.into_iter().enumerate() {
            if index > 0 {
                press(&mut workspace, KeyCode::Down);
            }
            press(&mut workspace, KeyCode::Enter);
            let rendered = text(&draw(&workspace, width, height));
            if index + 1 == PAPER_PROVIDERS.len() {
                assert!(rendered.contains("Keep one provider enabled"), "{rendered}");
                assert!(rendered.contains(&format!("☑ {provider}")), "{rendered}");
            } else {
                assert!(rendered.contains(&format!("☐ {provider}")), "{rendered}");
            }
        }

        press(&mut workspace, KeyCode::Esc);
        prefix(&mut workspace, 's');
        press(&mut workspace, KeyCode::Down);
        assert!(text(&draw(&workspace, width, height)).contains("☑ OpenAlex"));
    }
}

#[test]
fn tab_navigation_keeps_provider_changes_in_the_dialog_until_apply() {
    use didakt::discovery::{DiscoveryError, Query, Request, Route};

    // Without a PDF cache even an enabled OpenAlex route cannot reach the network.
    let mut workspace = Workspace::default();
    let client = workspace.discovery_client().unwrap();
    let search = Request {
        generation: 1,
        query: Query::new(Route::global(), "botany"),
    };

    let search_error = || {
        let rejected = client.submit(search.clone()).unwrap_err();
        rejected.result.unwrap_err()
    };
    let initial_error = search_error();
    assert!(matches!(initial_error, DiscoveryError::Unavailable(_)));

    for apply in [false, true] {
        prefix(&mut workspace, 's');
        press(&mut workspace, KeyCode::Down);
        press(&mut workspace, KeyCode::Tab);
        press(&mut workspace, KeyCode::Tab);
        press(&mut workspace, KeyCode::BackTab);
        press(&mut workspace, KeyCode::Char(' '));

        let draft = text(&draw(&workspace, COMPACT_COLUMNS, 18));
        assert!(draft.contains("☐ OpenAlex"), "{draft}");
        assert!(draft.contains("☑ arXiv"), "{draft}");
        assert_eq!(search_error(), initial_error);

        for _ in PAPER_PROVIDERS {
            press(&mut workspace, KeyCode::Down);
        }
        assert!(text(&draw(&workspace, COMPACT_COLUMNS, 18)).contains("readable PDF"));
        press(&mut workspace, KeyCode::Tab);
        if apply {
            press(&mut workspace, KeyCode::Right);
        }
        press(&mut workspace, KeyCode::Enter);
        assert!(!text(&draw(&workspace, COMPACT_COLUMNS, 18)).contains("Paper provider"));
    }

    let active = workspace.discovery_client().unwrap();
    assert!(std::rc::Rc::ptr_eq(&client, &active));
    assert_eq!(
        search_error(),
        DiscoveryError::Failed("Paper source is disabled".into())
    );
}

#[test]
fn settings_divider_separates_navigation_from_both_provider_rows_and_credit_meter() {
    for (width, height) in [(COLUMNS, ROWS), (80, 24), (64, 18)] {
        let mut workspace = Workspace::default();
        workspace.update_inbox_quota(didakt::discovery::OpenAlexQuota {
            remaining: 824,
            estimated: true,
            ..Default::default()
        });

        prefix(&mut workspace, 's');
        let editor = draw(&workspace, width, height);
        let (input, top) = label_location(&editor, "Input mode");
        let (menu, _) = label_location(&editor, "Paper provider");
        let divider = (menu..input)
            .find(|&x| editor[(x, top)].symbol() == "│")
            .expect("Settings has a sidebar divider");

        click_label(&mut workspace, &editor, "Paper provider");
        let providers = draw(&workspace, width, height);
        let (_, first) = label_location(&providers, "General");
        let (_, last) = label_location(&providers, "Apply");
        assert_eq!(providers[(divider, last - 1)].symbol(), "─");
        for row in first..last - 1 {
            assert_eq!(providers[(divider, row)].symbol(), "│");
        }

        let (left, alex) = label_location(&providers, "☑ OpenAlex");
        let (second, arxiv) = label_location(&providers, "☑ arXiv");
        assert!(left > divider && left == second);
        assert!(alex < arxiv && arxiv < last);
        let (meter, title) = label_location(&providers, "Daily credits (estimated)");
        let (balance, bar) = label_location(&providers, "824 / 1,000");
        assert_eq!(bar, title + 1);
        assert_eq!(providers[(meter, bar)].bg, theme::READING_FILL);
        assert_eq!(providers[(balance - 3, bar)].bg, theme::READING_TRACK);
        let details = text(&providers);
        assert!(details.contains("All disciplines"), "{details}");
        assert!(!details.contains("connection"));
        assert!(!details.contains("500 per"));

        click_label(&mut workspace, &providers, "☑ arXiv");
        for _ in &PAPER_PROVIDERS[2..] {
            press(&mut workspace, KeyCode::Down);
            press(&mut workspace, KeyCode::Enter);
            draw(&workspace, width, height);
        }
        for _ in &PAPER_PROVIDERS[2..] {
            press(&mut workspace, KeyCode::Up);
            draw(&workspace, width, height);
        }
        let paused = draw(&workspace, width, height);
        assert_eq!(label_location(&paused, "☐ arXiv").0, second);
        assert!(text(&paused).contains("Physics, math & computing"));
        assert!(text(&paused).contains("3 seconds"));
        assert!(text(&paused).contains("Disabled"));
        press(&mut workspace, KeyCode::Up);
        press(&mut workspace, KeyCode::Enter);
        let guard = draw(&workspace, width, height);
        assert!(text(&guard).contains("Keep one provider enabled"));
        assert_eq!(guard[(divider, last - 1)].symbol(), "─");
    }
}

#[test]
fn theme_preview_fits_inside_settings_and_covers_adjacent_values() {
    let mut workspace = Workspace::default();
    open_theme_picker(&mut workspace);
    press(&mut workspace, KeyCode::Down);

    for width in [58, 61, 72, COLUMNS] {
        let menu = draw(&workspace, width, 20);
        if width == 58 {
            assert!(text(&menu).contains("Paper provider"));
            assert!(text(&menu).contains("Keybindings"));
        }
        let (x, y) = label_location(&menu, "Theme preview");
        assert!(y < menu.area.bottom() - 1);
        assert!(x < label_location(&menu, "Cancel").0);
        press(&mut workspace, KeyCode::Esc);
        let general = draw(&workspace, width, 20);
        if text(&general).contains("Fit page") {
            let (column, row) = label_location(&general, "Fit page");
            assert_ne!(menu[(column + 7, row)].symbol(), "e");
        }

        press(&mut workspace, KeyCode::Enter);
        press(&mut workspace, KeyCode::Down);
    }
}

#[test]
fn workspace_menu_from_prefix_matches_keyboard_and_respects_cancel() {
    let mut workspace = Workspace::default();
    let initial = draw(&workspace, COLUMNS, ROWS);
    click_label(&mut workspace, &initial, "Prefix");
    let menu = draw(&workspace, COLUMNS, ROWS);
    assert!(text(&menu).contains("Reset pane sizes"));
    assert!(!text(&menu).contains("Zoom or restore pane"));
    press(&mut workspace, KeyCode::Esc);
    assert_eq!(draw(&workspace, COLUMNS, ROWS), initial);

    prefix(&mut workspace, '/');
    assert_eq!(draw(&workspace, COLUMNS, ROWS), menu);
    click_label(&mut workspace, &menu, "Quit");
    assert!(workspace.quit_confirmed());
}

#[test]
fn keybindings_search_supports_word_order_editing_and_recovery() {
    let mut workspace = Workspace::default();
    draw(&workspace, COLUMNS, ROWS);
    prefix(&mut workspace, '?');
    press(&mut workspace, KeyCode::Char('/'));
    assert!(workspace.handle_paste("grid pd".into()));
    press(&mut workspace, KeyCode::Char('f'));
    let results = text(&draw(&workspace, COLUMNS, ROWS));
    assert!(results.contains("PDF Pages grid"), "{results}");

    press(&mut workspace, KeyCode::Home);
    press(&mut workspace, KeyCode::Char('z'));
    let empty = text(&draw(&workspace, COLUMNS, ROWS));
    assert!(empty.contains("No matching shortcuts"));
    press(&mut workspace, KeyCode::Backspace);
    assert_eq!(text(&draw(&workspace, COLUMNS, ROWS)), results);

    press(&mut workspace, KeyCode::Esc);
    press(&mut workspace, KeyCode::Char('/'));
    assert!(workspace.handle_paste("Ctrl+x resize".into()));
    assert!(text(&draw(&workspace, COLUMNS, ROWS)).contains("Resize pane"));
}

#[test]
fn chat_level_picker_preserves_the_draft_on_cancel_and_selection() {
    let profile = tempfile::tempdir().unwrap();
    let mut workspace = offline_workspace(profile.path());
    prefix(&mut workspace, '1');
    assert!(workspace.handle_paste("Unsent question".into()));

    for choice in ["Cancel", "Expert"] {
        let chat = draw(&workspace, COLUMNS, ROWS);
        click_label(&mut workspace, &chat, "Ctrl+x a");

        let actions = draw(&workspace, COLUMNS, ROWS);
        click_label(&mut workspace, &actions, "Change explanation level");

        let picker = draw(&workspace, COLUMNS, ROWS);
        click_label(&mut workspace, &picker, choice);

        let restored = text(&draw(&workspace, COLUMNS, ROWS));
        assert!(restored.contains("Unsent question"), "{restored}");
        assert!(!restored.contains("Explanation level for this chat"));
        assert!(!workspace.assistant_reply_pending());
    }

    prefix(&mut workspace, 'd');
    let stepped = text(&draw(&workspace, COLUMNS, ROWS));
    assert!(stepped.contains("Explanation level: Advanced"), "{stepped}");
    assert!(stepped.contains("Unsent question"));
}

#[test]
fn completing_a_chat_command_by_mouse_leaves_it_unsent() {
    let profile = tempfile::tempdir().unwrap();
    let mut workspace = offline_workspace(profile.path());
    prefix(&mut workspace, '1');
    assert!(workspace.handle_paste("/lev".into()));

    let split = text(&draw(&workspace, 164, ROWS));
    let (_, after_dismiss) = split.split_once("Dismiss").unwrap();
    assert!(after_dismiss.lines().next().unwrap().contains("Actions"));

    prefix(&mut workspace, 'z');
    let chat = draw(&workspace, COLUMNS, ROWS);
    prefix(&mut workspace, 'v');
    click_label(&mut workspace, &chat, "Ctrl+x a");
    let actions = draw(&workspace, COLUMNS, ROWS);
    click_label(&mut workspace, &actions, "Complete command");

    let completed = text(&draw(&workspace, COLUMNS, ROWS));
    assert!(
        completed
            .lines()
            .any(|line| line.contains("› /level") && !line.contains("Choose explanation level")),
        "{completed}"
    );
    assert!(!completed.contains("Explanation level for this chat"));

    press(&mut workspace, KeyCode::Enter);
    assert!(text(&draw(&workspace, COLUMNS, ROWS)).contains("Explanation level for this chat"));
}

#[test]
fn narrow_chat_keeps_command_actions_clickable_beside_the_pdf() {
    let profile = tempfile::tempdir().unwrap();
    let mut workspace = offline_workspace(profile.path());
    draw(&workspace, 144, 43);
    for _ in 0..8 {
        prefix(&mut workspace, 'L');
    }

    prefix(&mut workspace, '1');
    assert!(workspace.handle_paste("/lev".into()));
    let chat = draw(&workspace, 144, 43);
    let (start, row) = label_location(&chat, "Enter Select");
    let column = (start..chat.area.right())
        .find(|&x| chat[(x, row)].symbol() == "A")
        .expect("Actions in the Chat footer");
    let click = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column,
        row,
        modifiers: KeyModifiers::NONE,
    };
    assert!(workspace.handle_mouse(click, chat.area));
    let actions = text(&draw(&workspace, 144, 43));
    assert!(actions.contains("Complete command"), "{actions}");
}

#[test]
fn global_keybindings_opens_workspace_actions_without_leaking_other_shortcuts() {
    let mut workspace = Workspace::default();
    draw(&workspace, COLUMNS, ROWS);
    prefix(&mut workspace, '?');
    prefix(&mut workspace, 'q');
    assert!(!workspace.quit_confirmed());

    prefix(&mut workspace, '/');
    let actions = text(&draw(&workspace, COLUMNS, ROWS));
    assert!(actions.contains("Reset pane sizes"), "{actions}");

    press(&mut workspace, KeyCode::Esc);
    assert!(!text(&draw(&workspace, COLUMNS, ROWS)).contains("Search commands or shortcuts"));
}

#[test]
fn chat_commands_can_be_chosen_entirely_by_mouse() {
    let profile = tempfile::tempdir().unwrap();
    let mut workspace = offline_workspace(profile.path());
    prefix(&mut workspace, '1');
    let chat = draw(&workspace, COLUMNS, ROWS);
    click_label(&mut workspace, &chat, "Ctrl+x a");
    let actions = draw(&workspace, COLUMNS, ROWS);
    click_label(&mut workspace, &actions, "Chat commands");
    for (width, height) in [(144, 43), (58, 18)] {
        let menu = text(&draw(&workspace, width, height));
        let controls = menu.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(controls.contains("Enter Select"), "{menu}");
        assert!(controls.contains("Esc Dismiss"), "{menu}");
        let (_, after_dismiss) = controls.split_once("Esc Dismiss").unwrap();
        assert!(after_dismiss.contains("Actions"), "{menu}");
        if width == COMPACT_COLUMNS {
            assert!(after_dismiss.contains("PDF"), "{menu}");
        }
    }

    let commands = draw(&workspace, COLUMNS, ROWS);
    click_label(&mut workspace, &commands, "/level");
    let levels = draw(&workspace, COLUMNS, ROWS);
    assert!(text(&levels).contains("Explanation level for this chat"));
    click_label(&mut workspace, &levels, "Cancel");
    assert!(!text(&draw(&workspace, COLUMNS, ROWS)).contains("/level"));
}

#[test]
fn compact_workspace_actions_leave_the_tree_and_help_reachable() {
    let mut workspace = Workspace::default();
    let initial = draw(&workspace, 58, 18);
    click_label(&mut workspace, &initial, "Help");
    let help = draw(&workspace, 58, 18);
    click_label(&mut workspace, &help, "Prefix: Ctrl+x");

    let actions = draw(&workspace, 58, 18);
    assert!(text(&actions).contains("Reset pane sizes"));
    click_label(&mut workspace, &actions, "Cancel");
    let restored = draw(&workspace, 58, 18);
    assert!(text(&restored).contains("Hide tree"));
    assert!(text(&restored).contains("Help"));
}

#[test]
fn chat_footer_never_submits_a_hidden_suggestion_or_blank_draft() {
    let profile = tempfile::tempdir().unwrap();
    let mut workspace = offline_workspace(profile.path());
    prefix(&mut workspace, '1');
    press(&mut workspace, KeyCode::Char(' '));
    assert!(!text(&draw(&workspace, 144, 43)).contains("Send"));
    press(&mut workspace, KeyCode::Backspace);

    for ch in "/lev".chars() {
        press(&mut workspace, KeyCode::Char(ch));
    }
    assert!(text(&draw(&workspace, 144, 43)).contains("/level"));
    prefix(&mut workspace, 'p');
    let pdf = draw(&workspace, 144, 43);
    assert!(!text(&pdf).contains("/level"));
    assert!(!text(&pdf).contains("Select"));

    click_label(&mut workspace, &pdf, "Ctrl+x 1");
    let menu = draw(&workspace, 144, 43);
    assert!(text(&menu).contains("/level"));
    assert!(!text(&menu).contains("Explanation level for this chat"));
    click_label(&mut workspace, &menu, "/level");
    assert!(text(&draw(&workspace, 144, 43)).contains("Explanation level for this chat"));
}

#[test]
fn parity_workspace_menu_matches_direct_pane_and_tab_shortcuts() {
    let keyboard_profile = tempfile::tempdir().unwrap();
    let mouse_profile = tempfile::tempdir().unwrap();
    let mut keyboard = offline_workspace(keyboard_profile.path());
    let mut mouse = offline_workspace(mouse_profile.path());

    for workspace in [&mut keyboard, &mut mouse] {
        prefix(workspace, 'p');
        draw(workspace, 144, 43);
        prefix(workspace, 'L');
    }

    for (command, shortcut) in [
        ("Reset pane sizes", '='),
        ("Zoom or restore pane", 'z'),
        ("Zoom or restore pane", 'z'),
        ("Cycle pane", 'c'),
    ] {
        let screen = draw(&mouse, 144, 43);
        click_label(&mut mouse, &screen, "Prefix");
        let menu = draw(&mouse, 144, 43);
        click_label(&mut mouse, &menu, command);

        prefix(&mut keyboard, shortcut);
        assert_eq!(
            draw_with_ready_pdf(&mut mouse, 144, 43),
            draw_with_ready_pdf(&mut keyboard, 144, 43),
            "{command}"
        );
    }

    prefix(&mut mouse, '/');
    let menu = draw(&mouse, 144, 43);
    click_label(&mut mouse, &menu, "Open Browse in a new tab");
    prefix(&mut keyboard, 'n');
    let browse = draw(&mouse, 144, 43);
    assert!(text(&browse).contains("Subjects"));
    assert_eq!(browse, draw(&keyboard, 144, 43));
}

#[test]
fn parity_quit_from_keyboard_menu_exits_the_event_loop() {
    let mut workspace = Workspace::default();
    draw(&workspace, COLUMNS, ROWS);
    prefix(&mut workspace, '/');
    // Skip Browse, Cycle pane and Reset pane sizes to select Quit.
    for _ in 0..3 {
        press(&mut workspace, KeyCode::Down);
    }

    let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(workspace.handle_key(enter), ControlFlow::Break(()));
    assert!(workspace.quit_confirmed());
}

#[test]
fn parity_chat_footer_selects_a_command_and_clear_draft_discards_text() {
    let profile = tempfile::tempdir().unwrap();
    let mut workspace = offline_workspace(profile.path());
    prefix(&mut workspace, '1');
    assert!(workspace.handle_paste("Unsent question".into()));
    prefix(&mut workspace, 'a');
    let actions = draw(&workspace, 144, 43);
    click_label(&mut workspace, &actions, "Clear draft");
    assert!(!text(&draw(&workspace, 144, 43)).contains("Unsent question"));

    for ch in "/lev".chars() {
        press(&mut workspace, KeyCode::Char(ch));
    }
    let suggestions = draw(&workspace, 144, 43);
    click_label(&mut workspace, &suggestions, "Select");
    let levels = text(&draw(&workspace, 144, 43));
    assert!(
        levels.contains("Explanation level for this chat"),
        "{levels}"
    );
    assert!(!workspace.assistant_reply_pending());
}

#[test]
fn parity_pdf_footer_focuses_the_toolbar_and_fit_actions_match_keys() {
    let profile = tempfile::tempdir().unwrap();
    let mut workspace = offline_workspace(profile.path());
    prefix(&mut workspace, 'p');
    let reader = draw_with_ready_pdf(&mut workspace, 144, 43);
    click_label(&mut workspace, &reader, "Toolbar");
    let toolbar = draw(&workspace, 144, 43);
    assert!(!text(&toolbar).contains("Toolbar"));
    press(&mut workspace, KeyCode::Esc);

    for (command, key, other) in [
        ("Fit whole PDF page", '0', 'w'),
        ("Fit PDF width", 'w', '0'),
    ] {
        press(&mut workspace, KeyCode::Char(key));
        let expected = draw_with_ready_pdf(&mut workspace, 144, 43);
        press(&mut workspace, KeyCode::Char(other));
        assert_ne!(draw_with_ready_pdf(&mut workspace, 144, 43), expected);

        press(&mut workspace, KeyCode::Char('a'));
        let actions = draw(&workspace, 144, 43);
        click_label(&mut workspace, &actions, command);
        assert_eq!(draw_with_ready_pdf(&mut workspace, 144, 43), expected);
    }
}

#[test]
fn prefix_key_is_staged_persisted_and_reset_per_profile() {
    let profile = tempfile::tempdir().unwrap();
    let library = profile.path().join("library");
    let settings = library.join("workspace/editor-settings.json");
    fs::create_dir_all(settings.parent().unwrap()).unwrap();
    fs::write(
        &settings,
        r#"{"input_mode":"vim","other":42,"prefix_key":[]}"#,
    )
    .unwrap();

    let reopen = || Workspace::with_profile(library.clone(), profile.path().join("pdf")).unwrap();
    let mut workspace = reopen();
    assert_eq!(workspace.editor_input_mode(), EditorInputMode::Vim);
    let control = |letter| KeyEvent::new(KeyCode::Char(letter), KeyModifiers::CONTROL);

    prefix(&mut workspace, 's');
    for key in [KeyCode::Down, KeyCode::Down, KeyCode::Tab, KeyCode::Enter] {
        press(&mut workspace, key);
    }
    assert_eq!(
        workspace.handle_key(control('q')),
        ControlFlow::Continue(())
    );
    assert!(text(&draw(&workspace, 144, 43)).contains("Ctrl+q s"));
    press(&mut workspace, KeyCode::Enter);
    let _ = workspace.handle_key(control('g'));
    let draft = draw(&workspace, 144, 43);
    assert!(text(&draft).contains("Ctrl+g s"));
    assert!(text(&draft).contains("Ctrl+x t"));
    click_label(&mut workspace, &draft, "Cancel");
    assert!(fs::read_to_string(&settings).unwrap().contains("[]"));

    prefix(&mut workspace, 's');
    for label in ["Keybindings", "Prefix key"] {
        let frame = draw(&workspace, 58, 18);
        click_label(&mut workspace, &frame, label);
    }
    let _ = workspace.handle_key(control('g'));
    let frame = draw(&workspace, 58, 18);
    click_label(&mut workspace, &frame, "Apply");
    let saved: serde_json::Value = serde_json::from_slice(&fs::read(&settings).unwrap()).unwrap();
    assert_eq!(saved["prefix_key"], "Ctrl+g");
    assert_eq!(saved["other"], 42);

    let _ = workspace.handle_key(control('x'));
    assert!(!text(&draw(&workspace, 144, 43)).contains("PREFIX"));
    let _ = workspace.handle_key(control('g'));
    press(&mut workspace, KeyCode::Char('?'));
    press(&mut workspace, KeyCode::Char('/'));
    assert!(workspace.handle_paste("ctrl+g resize".into()));
    let help = text(&draw(&workspace, 144, 43));
    assert!(help.contains("Ctrl+g H/J/K/L"), "{help}");
    assert!(!help.contains("Ctrl+x"));
    drop(workspace);

    let mut workspace = reopen();
    let _ = workspace.handle_key(control('g'));
    press(&mut workspace, KeyCode::Char('s'));
    for label in ["Keybindings", "Reset", "Apply"] {
        let frame = draw(&workspace, 144, 43);
        click_label(&mut workspace, &frame, label);
    }
    assert!(text(&draw(&workspace, 144, 43)).contains("Ctrl+x s"));
    assert_eq!(workspace.editor_input_mode(), EditorInputMode::Vim);
    drop(workspace);
    assert!(text(&draw(&reopen(), 144, 43)).contains("Ctrl+x s"));
}

#[test]
fn prefix_save_failure_preserves_the_live_binding_and_old_file() {
    let profile = tempfile::tempdir().unwrap();
    let library = profile.path().join("library");
    let settings = library.join("workspace/editor-settings.json");
    fs::create_dir_all(settings.parent().unwrap()).unwrap();
    fs::write(&settings, r#"{"prefix_key":"Ctrl+o"}"#).unwrap();
    let mut workspace = Workspace::with_profile(library, profile.path().join("pdf")).unwrap();

    let _ = workspace.handle_key(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL));
    press(&mut workspace, KeyCode::Char('s'));
    for label in ["Keybindings", "Reset"] {
        let frame = draw(&workspace, 144, 43);
        click_label(&mut workspace, &frame, label);
    }

    fs::write(&settings, "{").unwrap();
    let draft = draw(&workspace, 144, 43);
    click_label(&mut workspace, &draft, "Apply");
    let failed = draw(&workspace, 144, 43);
    assert!(text(&failed).contains("Could not save settings"));
    assert_eq!(fs::read_to_string(&settings).unwrap(), "{");
    click_label(&mut workspace, &failed, "Cancel");
    assert!(text(&draw(&workspace, 144, 43)).contains("Ctrl+o s"));
}

#[test]
fn custom_prefix_preserves_typed_chat_and_clickable_reader_actions() {
    let profile = tempfile::tempdir().unwrap();
    let settings = profile
        .path()
        .join("library/workspace/editor-settings.json");
    fs::create_dir_all(settings.parent().unwrap()).unwrap();
    fs::write(settings, r#"{"prefix_key":"Ctrl+l","input_mode":"vim"}"#).unwrap();

    let mut workspace = offline_workspace(profile.path());
    let chord = KeyEvent::new(KeyCode::Char('l'), KeyModifiers::CONTROL);
    let _ = workspace.handle_key(chord);
    press(&mut workspace, KeyCode::Char('1'));
    for letter in "glxo".chars() {
        press(&mut workspace, KeyCode::Char(letter));
    }

    let chat = draw(&workspace, 144, 43);
    assert!(text(&chat).contains("glxo"));
    assert!(!text(&chat).contains("Ctrl+x"));
    click_label(&mut workspace, &chat, "Ctrl+l a");
    assert!(text(&draw(&workspace, 144, 43)).contains("Change explanation level"));
    press(&mut workspace, KeyCode::Esc);
    assert!(text(&draw(&workspace, 144, 43)).contains("glxo"));
}

#[test]
fn arbitrary_prefixes_override_shortcuts_and_keep_settings_reachable() {
    for (key, name) in [
        (KeyCode::Char(' ').into(), "Space"),
        (KeyCode::Char('q').into(), "q"),
        (KeyCode::Esc.into(), "Esc"),
        (KeyCode::Enter.into(), "Enter"),
        (KeyCode::Tab.into(), "Tab"),
        (KeyCode::Left.into(), "Left"),
        (KeyCode::Char('s').into(), "s"),
        (
            KeyEvent::new(KeyCode::Char('q'), KeyModifiers::CONTROL),
            "Ctrl+q",
        ),
        (
            KeyEvent::new(KeyCode::PageDown, KeyModifiers::CONTROL | KeyModifiers::ALT),
            "Ctrl+Alt+PageDown",
        ),
    ] {
        let profile = tempfile::tempdir().unwrap();
        let library = profile.path().join("library");
        let reopen =
            || Workspace::with_profile(library.clone(), profile.path().join("pdf")).unwrap();
        let mut workspace = reopen();
        prefix(&mut workspace, 's');
        for label in ["Keybindings", "Prefix key"] {
            let frame = draw(&workspace, 144, 43);
            click_label(&mut workspace, &frame, label);
        }

        assert_eq!(workspace.handle_key(key), ControlFlow::Continue(()));
        let draft = draw(&workspace, 144, 43);
        assert!(text(&draft).contains(&format!("Prefix key  {name}")));
        assert!(text(&draft).contains("Ctrl+x s"));
        click_label(&mut workspace, &draft, "Apply");
        assert!(text(&draw(&workspace, 144, 43)).contains(&format!("{name} s")));
        drop(workspace);

        let mut workspace = reopen();
        assert_eq!(workspace.handle_key(key), ControlFlow::Continue(()));
        press(&mut workspace, KeyCode::Char('s'));
        for label in ["Keybindings", "Reset", "Apply"] {
            let frame = draw(&workspace, 58, 18);
            click_label(&mut workspace, &frame, label);
        }
        assert!(text(&draw(&workspace, 144, 43)).contains("Ctrl+x s"));
    }
}

#[test]
fn space_prefix_leaves_spaces_in_chat_and_help_search() {
    let profile = tempfile::tempdir().unwrap();
    let settings = profile
        .path()
        .join("library/workspace/editor-settings.json");
    fs::create_dir_all(settings.parent().unwrap()).unwrap();
    fs::write(settings, r#"{"prefix_key":"Space"}"#).unwrap();
    let mut workspace = offline_workspace(profile.path());
    for ch in " ?/Open Settings".chars() {
        press(&mut workspace, KeyCode::Char(ch));
    }
    let help = text(&draw(&workspace, 144, 43));
    assert!(help.contains("Open Settings"), "{help}");
    assert!(help.contains("Space s"));

    press(&mut workspace, KeyCode::Esc);
    press(&mut workspace, KeyCode::Esc);
    for ch in " 1a question with spaces".chars() {
        press(&mut workspace, KeyCode::Char(ch));
    }
    let chat = text(&draw(&workspace, 144, 43));
    assert!(chat.contains("a question with spaces"), "{chat}");
}

#[test]
fn slash_prefix_leaves_help_search_available() {
    let profile = tempfile::tempdir().unwrap();
    let library = profile.path().join("library");
    let settings = library.join("workspace/editor-settings.json");
    fs::create_dir_all(settings.parent().unwrap()).unwrap();
    fs::write(settings, r#"{"prefix_key":"/"}"#).unwrap();
    let mut workspace = Workspace::with_profile(library, profile.path().join("pdf")).unwrap();
    for ch in "/?/resize pane".chars() {
        press(&mut workspace, KeyCode::Char(ch));
    }
    let help = text(&draw(&workspace, 144, 43));
    assert!(help.contains("resize pane"), "{help}");
    assert!(help.contains("/ H/J/K/L"));
    assert!(!help.contains("Open Settings"));
}

#[test]
fn reader_sidebar_defaults_to_show_and_only_apply_changes_the_profile() {
    let profile = tempfile::tempdir().unwrap();
    let open = || {
        Workspace::with_profile(profile.path().join("library"), profile.path().join("pdf")).unwrap()
    };

    let mut workspace = open();
    for action in ["Cancel", "Apply"] {
        prefix(&mut workspace, 's');
        let menu = draw(&workspace, 144, 43);
        assert!(text(&menu).contains("● Show"));
        click_label(&mut workspace, &menu, "○ Hide");

        let staged = draw(&workspace, 144, 43);
        assert!(text(&staged).contains("● Hide"));
        click_label(&mut workspace, &staged, action);
    }
    drop(workspace);

    let mut restored = open();
    prefix(&mut restored, 's');
    assert!(text(&draw(&restored, 144, 43)).contains("● Hide"));
}

#[test]
fn sidebar_tab_cycles_independently_of_visibility_and_persists_on_apply() {
    let profile = tempfile::tempdir().unwrap();
    let open = || {
        Workspace::with_profile(profile.path().join("library"), profile.path().join("pdf")).unwrap()
    };
    let mut workspace = open();
    for action in ["Cancel", "Apply"] {
        prefix(&mut workspace, 's');
        let menu = draw(&workspace, 144, 43);
        click_label(&mut workspace, &menu, "Default tab");
        press(&mut workspace, KeyCode::Left);
        assert!(text(&draw(&workspace, 144, 43)).contains("‹ Last used ›"));
        for label in ["AI Chat", "Notes", "Citations", "Citations"] {
            press(&mut workspace, KeyCode::Right);
            assert!(text(&draw(&workspace, 144, 43)).contains(&format!("‹ {label} ›")));
        }

        press(&mut workspace, KeyCode::Enter);
        let menu = draw(&workspace, 144, 43);
        click_label(&mut workspace, &menu, "‹ Last used");
        let staged = draw(&workspace, 144, 43);
        assert!(text(&staged).contains("‹ Citations ›"));
        click_label(&mut workspace, &staged, action);
    }

    drop(workspace);
    let mut restored = open();
    prefix(&mut restored, 's');
    let settings = text(&draw(&restored, 144, 43));
    assert!(settings.contains("‹ Citations ›"));
    assert!(settings.contains("● Show"));
}
