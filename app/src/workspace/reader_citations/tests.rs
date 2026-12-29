use std::{fs, thread, time::Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{Terminal, backend::TestBackend};

use super::*;
use crate::{
    page_graphics::PageGraphics,
    paper::PaperId,
    paper_files,
    workspace::{Focus, cite, pdf_loading::PdfLoading, terminal_icons},
};

const PDF: &[u8] = include_bytes!("../../../tests/fixtures/raster-retention.pdf");

fn paper(work: &str, title: &str, pdf: bool) -> Paper {
    let id = if pdf {
        PaperId::openalex(work, blake3::hash(PDF).to_hex().as_str()).unwrap()
    } else {
        PaperId::record(work).unwrap()
    };
    Paper {
        id,
        title: title.into(),
        authors: vec!["Arun Singh".into()],
        summary: String::new(),
        categories: vec![],
        pdf_url: String::new(),
        pdf_check_failed: false,
        published_at: None,
        publication: None,
    }
}

fn page() -> CitationPage {
    CitationPage {
        provider: Provider::OpenAlex,
        rows: vec![
            CitationRow {
                paper: paper("W22", "A field atlas of wetland soils", false),
                availability: CitationAvailability::External,
            },
            CitationRow {
                paper: paper("W33", "Snowmelt timing", true),
                availability: CitationAvailability::Readable,
            },
        ],
        total: Some(18),
        next: Some(2),
        cached_age: None,
    }
}

fn fixture() -> (tempfile::TempDir, Workspace) {
    let profile = tempfile::tempdir().unwrap();
    let pdf_dir = profile.path().join("pdf");
    fs::create_dir_all(&pdf_dir).unwrap();
    let source = paper("W11", "Mapping alpine wetlands", true);
    for id in [&source.id, &page().rows[1].paper.id] {
        let stem = paper_files::file_stem(id).unwrap();
        fs::write(pdf_dir.join(format!("{stem}.pdf")), PDF).unwrap();
    }

    let mut workspace = Workspace::with_profile(profile.path().join("library"), pdf_dir).unwrap();
    *workspace.graphics.get_mut() = PageGraphics::for_test();
    workspace.open(source);
    wait_for_reader(&mut workspace);
    (profile, workspace)
}

fn wait_for_reader(workspace: &mut Workspace) {
    let start = Instant::now();
    while workspace.active_document().is_none() {
        workspace.poll();
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "{}",
            render(workspace, 120, 28)
        );
        thread::sleep(Duration::from_millis(5));
    }
}

fn render(workspace: &Workspace, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| workspace.draw(frame)).unwrap();
    terminal.backend().to_string()
}

fn press(workspace: &mut Workspace, code: KeyCode) {
    let _ = workspace.handle_key(code.into());
}

fn prefix(workspace: &mut Workspace, command: char) {
    let _ = workspace.handle_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL));
    press(workspace, KeyCode::Char(command));
    if command == 'g' {
        let dialog = workspace.source_dialog.as_deref().unwrap();
        let mut terminal = Terminal::new(TestBackend::new(120, 28)).unwrap();
        terminal
            .draw(|frame| workspace.draw_source_dialog(frame, dialog))
            .unwrap();
    }
}

fn seed(workspace: &mut Workspace) {
    prefix(workspace, '3');
    assert!(workspace.showing_citations());
    let panel = &mut workspace.citations;
    panel.sources = Some(workspace.editor_settings.sources);
    panel.current_mut().state = State::Pending(3);
    assert!(panel.complete(CitationCompletion {
        generation: 3,
        result: Ok(page())
    }));
}

#[test]
fn cite_external_then_return_from_a_readable_tab_with_page_and_draft() {
    let (_profile, mut workspace) = fixture();
    workspace
        .reader
        .as_mut()
        .unwrap()
        .jump_to_page(7, workspace.graphics.get_mut());
    prefix(&mut workspace, '1');
    assert!(workspace.handle_paste("unsent draft".into()));
    seed(&mut workspace);
    let wide = render(&workspace, 138, 30);
    assert!(wide.contains("Snowmelt timing"), "{wide}");
    assert!(!wide.contains("A field atlas"));

    press(&mut workspace, KeyCode::Char(' '));
    press(&mut workspace, KeyCode::Home);
    let compact = render(&workspace, 58, 18);
    assert!(compact.contains("External"), "{compact}");
    assert!(!workspace.handle_paste("stray text".into()));
    press(&mut workspace, KeyCode::Char(cite::KEY));
    let dialog = render(&workspace, 120, 28);
    assert!(
        workspace.cite.is_some() && dialog.contains("A field atlas"),
        "{dialog}"
    );
    press(&mut workspace, KeyCode::Esc);
    press(&mut workspace, KeyCode::Down);
    press(&mut workspace, KeyCode::Enter);
    wait_for_reader(&mut workspace);
    assert_eq!(workspace.active_document().unwrap().0.id.work_id(), "W33");

    prefix(&mut workspace, '[');
    let (source, _, position) = workspace.active_document().unwrap();
    assert_eq!(source.id.work_id(), "W11");
    assert_eq!(position.page, 7);
    assert!(workspace.showing_citations() && workspace.focus.get() == Focus::Assistant);
    assert!(!workspace.citations.only());
    assert_eq!(workspace.citations.selected().unwrap().id.work_id(), "W33");
    prefix(&mut workspace, '1');
    let chat = render(&workspace, 138, 30);
    assert!(
        chat.contains("unsent draft") && !chat.contains("stray text"),
        "{chat}"
    );
}

#[test]
fn a_partial_page_never_claims_no_pdfs_and_can_continue_after_an_offline_error() {
    let mut panel = Panel::default();
    let mut first = page();
    first.rows.truncate(1);
    panel.references.append(first, true);
    assert!(panel.selected().is_none());
    assert_eq!(panel.current().tail_action(), Some("Load more"));
    assert!(!panel.current().summary(80).contains("0 readable"));

    let empty = render_panel(&panel, 46, 12);
    assert!(empty.contains("No verified PDFs yet"), "{empty}");
    assert!(empty.contains("Load more (+5)"), "{empty}");

    panel.references.state = State::Pending(12);
    let stale = CitationCompletion {
        generation: 11,
        result: Ok(page()),
    };
    assert!(!panel.complete(stale));
    assert!(matches!(panel.references.state, State::Pending(12)));

    let offline = DiscoveryError::Unavailable("Timed out".into());
    assert!(panel.complete(CitationCompletion {
        generation: 12,
        result: Err(offline)
    }));
    assert_eq!(panel.current().next, Some(2));
    assert_eq!(panel.current().tail_action(), Some("Retry"));

    let failed = render_panel(&panel, 46, 12);
    assert!(failed.contains("Retry"), "{failed}");
    assert!(!failed.contains("(+"), "{failed}");

    let mut next = page();
    next.next = None;
    next.cached_age = Some(Duration::from_secs(120));
    panel.references.state = State::Pending(13);
    assert!(panel.complete(CitationCompletion {
        generation: 13,
        result: Ok(next)
    }));
    assert_eq!(panel.references.rows.len(), 2);
    assert_eq!(panel.selected().unwrap().id.work_id(), "W33");
    assert_eq!(panel.references.tail_action(), None);
    assert_eq!(panel.references.cached_age, Some(Duration::from_secs(120)));
    let cached = render_panel(&panel, 46, 12);
    assert!(cached.contains("Cached 2 min ago"), "{cached}");
    assert!(!cached.contains("Load more"), "{cached}");
}

#[test]
fn reader_actions_target_the_external_record_and_note_escape_restores_the_reader() {
    let (_profile, mut workspace) = fixture();
    seed(&mut workspace);
    press(&mut workspace, KeyCode::Char(' '));
    press(&mut workspace, KeyCode::Home);
    render(&workspace, 120, 28);
    press(&mut workspace, KeyCode::Enter);
    assert!(workspace.paper_information.is_some());
    let information = render(&workspace, 120, 28);
    assert!(information.contains("y  Cite"), "{information}");
    press(&mut workspace, KeyCode::Char(cite::KEY));
    let cited = render(&workspace, 120, 28);
    assert!(cited.contains("OpenAlex W22"), "{cited}");
    press(&mut workspace, KeyCode::Esc);
    press(&mut workspace, KeyCode::Esc);

    press(&mut workspace, KeyCode::Char('a'));
    let menu = render(&workspace, 120, 28);
    for label in [
        "Bookmark",
        "Paper notes",
        "Open externally",
        "Paper details",
        "Cite…",
    ] {
        assert!(menu.contains(label), "{menu}");
    }
    assert!(
        !menu.contains("Add to queue") && !menu.contains("Bookmark & queue"),
        "{menu}"
    );
    press(&mut workspace, KeyCode::Esc);
    press(&mut workspace, KeyCode::Char('n'));
    assert!(workspace.reader.is_none());
    assert!(render(&workspace, 120, 28).contains("A field atlas"));
    press(&mut workspace, KeyCode::Esc);
    assert_eq!(workspace.active_document().unwrap().0.id.work_id(), "W11");
    assert_eq!(workspace.citations.selected().unwrap().id.work_id(), "W22");
}

#[test]
fn settings_are_initial_only_and_disabled_indexes_never_launch() {
    let (_profile, mut workspace) = fixture();
    workspace.editor_settings.sources = Sources::EUROPE_PMC;
    workspace.editor_settings.include_without_pdf = true;
    prefix(&mut workspace, '3');
    workspace.poll();
    assert!(matches!(
        workspace.citations.current().state,
        State::Unsupported(_)
    ));
    let disabled = render_panel(&workspace.citations, 40, 10);
    assert!(
        disabled.contains("OpenAlex is disabled in Settings."),
        "{disabled}"
    );
    assert!(!workspace.citations.only());

    press(&mut workspace, KeyCode::Char(' '));
    press(&mut workspace, KeyCode::Right);
    workspace.poll();
    assert!(workspace.citations.only());
    assert!(workspace.citations.incoming);
    assert!(matches!(
        workspace.citations.current().state,
        State::Unsupported(_)
    ));
    press(&mut workspace, KeyCode::Left);
    assert!(workspace.citations.only());
    assert!(!workspace.citations.incoming);
}

fn render_panel(panel: &Panel, width: u16, height: u16) -> String {
    render_for_source(panel, width, height, None)
}

fn render_for_source(panel: &Panel, width: u16, height: u16, source: Option<&PaperId>) -> String {
    panel_frame(panel, width, height, source, true, &PdfLoading::default()).to_string()
}

fn panel_frame(
    panel: &Panel,
    width: u16,
    height: u16,
    source: Option<&PaperId>,
    focused: bool,
    loading: &PdfLoading,
) -> TestBackend {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    loading.begin_frame(Instant::now());
    terminal
        .draw(|frame| panel.draw(frame, frame.area(), focused, source, loading))
        .unwrap();
    loading.end_frame();
    terminal.backend().clone()
}

#[test]
fn citation_rows_keep_the_year_at_the_right_and_selection_on_the_whole_entry() {
    use crate::theme;

    let mut panel = Panel::default();
    let mut papers = page();
    papers.rows[0].paper.authors = vec!["An exceptionally long author name".repeat(4)];
    papers.rows[0].paper.published_at = Some(time::OffsetDateTime::UNIX_EPOCH);
    papers.rows[1].paper.authors.clear();
    panel.references.append(papers, false);

    for width in [46, 90] {
        for focused in [true, false] {
            let frame = panel_frame(&panel, width, 18, None, focused, &PdfLoading::default());
            let output = frame.to_string();
            assert!(output.contains("Unknown author"), "{output}");
            assert_eq!(output.matches("1970").count(), 1, "{output}");

            let cells = frame.buffer();
            for x in 0..width {
                assert_eq!(cells[(x, 1)].symbol(), " ");
            }
            assert_eq!(cells[(0, 6)].symbol(), "▌");
            assert_eq!(cells[(0, 7)].symbol(), "▌");
            assert_eq!(cells[(2, 6)].bg, theme::SELECTION);
            assert_ne!(cells[(2, 9)].bg, theme::SELECTION);
            assert_eq!(cells[(width - 5, 7)].symbol(), "1");
            assert_eq!(cells[(width - 2, 7)].symbol(), "0");
            assert_eq!(cells[(width - 2, 7)].fg, theme::METADATA);
        }
    }
}

#[test]
fn loading_and_summary_share_the_row_after_the_filter_gap() {
    for incoming in [false, true] {
        let mut panel = Panel {
            incoming,
            ..Panel::default()
        };
        for (height, filter_row) in [(13, 1), (14, 2), (20, 2)] {
            *panel.current_mut() = Results::default();
            let loading = render_panel(&panel, 46, height);
            panel.current_mut().append(page(), false);
            let loaded = render_panel(&panel, 46, height);

            for (frame, status) in [(loading, "Loading papers…"), (loaded, "18 indexed")] {
                let lines: Vec<_> = frame.lines().collect();
                assert!(lines[filter_row].contains("Available PDF"), "{frame}");
                assert!(
                    lines[filter_row + 1].trim_matches([' ', '"']).is_empty(),
                    "{frame}"
                );
                assert!(lines[filter_row + 2].contains(status), "{frame}");
            }
        }
    }
}

#[test]
fn loading_stays_visible_during_initial_and_later_requests_in_short_panels() {
    let loading = PdfLoading::default();
    let mut panel = Panel::default();

    for incoming in [false, true] {
        panel.incoming = incoming;
        for height in [1, 2, 3, 12] {
            let initial = panel_frame(&panel, 46, height, None, true, &loading);
            assert!(initial.to_string().contains("Loading papers…"));
            assert!(loading.needs_redraw(Instant::now() + Duration::from_secs(1)));
        }

        let results = panel.current_mut();
        results.append(page(), false);
        results.state = State::Pending(4);
        for height in [1, 2, 3, 6, 12] {
            let pending = panel_frame(&panel, 46, height, None, true, &loading).to_string();
            assert!(
                pending.lines().last().unwrap().contains("Loading papers…"),
                "{pending}"
            );
            assert!(!pending.contains("Load more"), "{pending}");
            assert!(loading.needs_redraw(Instant::now() + Duration::from_secs(1)));
        }

        panel.current_mut().state = State::Loaded;
        panel_frame(&panel, 46, 12, None, true, &loading);
        assert!(!loading.needs_redraw(Instant::now() + Duration::from_secs(1)));
    }
}

#[test]
fn load_more_counts_indexed_pages_independently_of_the_pdf_filter() {
    for incoming in [false, true] {
        for only in [false, true] {
            let mut panel = Panel {
                incoming,
                readable_only: Some(only),
                ..Panel::default()
            };
            panel.current_mut().append(page(), only);
            for (total, count) in [
                (Some(18), Some(5)),
                (Some(8), Some(3)),
                (None, None),
                (Some(5), None),
            ] {
                panel.current_mut().total = total;
                let output = render_panel(&panel, 46, 16);
                assert!(output.contains("Load more"), "{output}");
                if let Some(count) = count {
                    assert!(output.contains(&format!("(+{count})")), "{output}");
                } else {
                    assert!(!output.contains("(+"), "{output}");
                }
            }
        }
    }
}

#[test]
fn compact_workspace_keeps_pagination_and_progress_visible() {
    let (_profile, mut workspace) = fixture();
    seed(&mut workspace);
    press(&mut workspace, KeyCode::End);

    for height in [8, 9, 10] {
        workspace.citations.references.state = State::Loaded;
        let ready = render(&workspace, 66, height);
        assert!(ready.contains("Load more (+5)"), "{ready}");

        workspace.citations.references.state = State::Pending(5);
        let pending = render(&workspace, 66, height);
        assert!(pending.contains("Loading papers…"), "{pending}");
        assert!(!pending.contains("Load more"), "{pending}");
    }
}

#[test]
fn short_workspace_keeps_the_failure_reason_with_retry() {
    let (_profile, mut workspace) = fixture();
    seed(&mut workspace);
    let reason = "Offline or unavailable. Timed out";

    let continuation = std::mem::take(&mut workspace.citations.references);
    for (height, mut results) in [(12, Results::default()), (13, continuation)] {
        results.state = State::Failed(reason.into());
        workspace.citations.references = results;
        press(&mut workspace, KeyCode::End);

        let frame = render(&workspace, 66, height);
        assert!(frame.contains(reason), "{frame}");
        assert!(frame.contains("Retry"), "{frame}");
    }
}

#[test]
fn plus_activates_only_a_visible_load_more_row() {
    let (_profile, mut workspace) = fixture();
    seed(&mut workspace);
    workspace.editor_settings.sources = Sources::EUROPE_PMC;

    let hidden = render(&workspace, 66, 4);
    assert!(!hidden.contains("Load more"), "{hidden}");
    press(&mut workspace, KeyCode::Char('+'));
    assert!(matches!(workspace.citations.current().state, State::Loaded));

    let visible = render(&workspace, 66, 5);
    assert!(visible.contains("Snowmelt timing"), "{visible}");
    press(&mut workspace, KeyCode::End);
    for width in 1..=5 {
        render(&workspace, width, 5);
        press(&mut workspace, KeyCode::Char('+'));
        press(&mut workspace, KeyCode::Enter);
        assert!(matches!(workspace.citations.current().state, State::Loaded));
    }

    let expanded = render(&workspace, 138, 30);
    assert!(expanded.contains("Load more"), "{expanded}");
    press(&mut workspace, KeyCode::Char('+'));
    assert!(matches!(
        workspace.citations.current().state,
        State::Unsupported(_)
    ));
}

#[test]
fn only_versioned_openalex_sources_show_paper_level_counts_in_both_directions() {
    let arxiv = PaperId::new("2401.12345", std::num::NonZeroU32::MIN);
    let ordinary = paper("W11", "Wetland mapping", true);
    let mut panel = Panel::default();

    for incoming in [false, true] {
        panel.incoming = incoming;
        panel.current_mut().append(page(), false);
        for width in [80, 32] {
            let frame = render_for_source(&panel, width, 10, Some(&arxiv));
            assert!(frame.contains("Paper-level"), "{frame}");
            assert!(frame.contains("OpenAlex"), "{frame}");
            assert!(frame.contains("18 indexed"), "{frame}");

            let frame = render_for_source(&panel, width, 10, Some(&ordinary.id));
            assert!(!frame.contains("Paper-level"), "{frame}");
        }

        panel.current_mut().provider = Some(Provider::EuropePmc);
        let frame = render_for_source(&panel, 80, 10, Some(&arxiv));
        assert!(!frame.contains("Paper-level"), "{frame}");
    }
}

#[test]
fn compact_paper_level_counts_keep_the_provider_and_filter_in_both_directions() {
    let arxiv = PaperId::new("2401.12345", std::num::NonZeroU32::MIN);

    for incoming in [false, true] {
        for only in [true, false] {
            let mut panel = Panel {
                incoming,
                readable_only: Some(only),
                ..Panel::default()
            };
            panel.current_mut().append(page(), only);

            let checkbox = terminal_icons::checkbox(only);
            let filter = format!("{}Available PDF", checkbox.content);
            for (widths, height, state) in [
                (21..=38, 10, State::Loaded),
                (21..=38, 5, State::Loaded),
                (21..=38, 6, State::Pending(4)),
                (28..=38, 4, State::Loaded),
                (28..=38, 5, State::Pending(4)),
            ] {
                panel.current_mut().state = state;
                for width in widths {
                    let frame = render_for_source(&panel, width, height, Some(&arxiv));
                    assert!(frame.contains("References"), "{frame}");
                    assert!(frame.contains("Cited by"), "{frame}");
                    assert!(frame.contains("OpenAlex"), "{frame}");
                    assert!(frame.contains(&filter), "{frame}");
                    assert!(frame.contains("Paper-level"), "{frame}");
                    assert!(frame.contains("18 indexed"), "{frame}");
                    assert!(frame.contains('▌'), "{frame}");
                    if matches!(panel.current().state, State::Pending(_)) {
                        assert!(frame.contains("Loading papers…"), "{frame}");
                    }
                }
            }
        }
    }
}

#[test]
fn unsupported_paper_is_distinct_from_an_empty_result() {
    let (_profile, mut workspace) = fixture();
    workspace.reader.as_mut().unwrap().paper.id = PaperId::Record {
        record_id: "unknown".into(),
    };
    workspace.request_citations();
    let frame = render_panel(&workspace.citations, 48, 10);
    assert!(
        frame.contains("Citations unavailable for this paper."),
        "{frame}"
    );
}

#[test]
fn series_heading_and_gaps_are_not_targets_and_cite_keeps_the_original_title() {
    use ratatui::layout::Position;

    let (_profile, mut workspace) = fixture();
    seed(&mut workspace);
    press(&mut workspace, KeyCode::Char(' '));
    let first = "Wetland atlas v2.40 — Peat depth";
    let second = "Wetland atlas v2.49 — Spring runoff";
    let rows = &mut workspace.citations.references.rows;
    for (row, title) in rows.iter_mut().zip([first, second]) {
        row.paper.title = title.into();
        row.paper.published_at = Some(time::OffsetDateTime::UNIX_EPOCH);
    }

    for (width, height) in [(80, 20), (32, 13)] {
        let frame = render_panel(&workspace.citations, width, height);
        assert_eq!(frame.matches("Wetland atlas").count(), 1, "{frame}");
        assert_eq!(frame.matches("Arun Singh").count(), 1, "{frame}");
        assert_eq!(frame.matches("1970").count(), 1, "{frame}");
        assert!(frame.contains("Peat depth"), "{frame}");
        assert!(frame.contains("v2.40   External"), "{frame}");
        assert!(frame.contains("Spring runoff"), "{frame}");
        assert!(frame.contains("v2.49   Readable"), "{frame}");
    }

    workspace.click_reader_citation(Position::new(2, 4));
    workspace.click_reader_citation(Position::new(2, 9));
    assert_eq!(workspace.citations.selected().unwrap().title, second);
    workspace.click_reader_citation(Position::new(2, 7));
    assert_eq!(workspace.citations.selected().unwrap().title, first);

    press(&mut workspace, KeyCode::Char(cite::KEY));
    let dialog = render(&workspace, 120, 28);
    assert!(
        workspace.cite.is_some() && dialog.contains("Wetland atlas v2.40"),
        "{dialog}"
    );
    press(&mut workspace, KeyCode::Esc);
    press(&mut workspace, KeyCode::Char(' '));
    let filtered = render_panel(&workspace.citations, 80, 20);
    assert!(filtered.contains(second), "{filtered}");
    assert!(!filtered.contains("Peat depth"), "{filtered}");
}

#[test]
fn series_heading_follows_scrolled_papers_and_leaves_load_more_reachable() {
    let mut panel = Panel {
        incoming: true,
        readable_only: Some(false),
        ..Panel::default()
    };
    let mut batch = page();
    batch.rows.clear();
    for n in 40..44 {
        let title = format!("Wetland atlas v2.{n} — Site {n}");
        batch.rows.push(CitationRow {
            paper: paper(&format!("W{n}"), &title, true),
            availability: CitationAvailability::Readable,
        });
    }
    panel.cited_by.append(batch, false);
    panel.cited_by.selected = 3;
    let scrolled = render_panel(&panel, 32, 13);
    assert_eq!(scrolled.matches("Wetland atlas").count(), 1, "{scrolled}");
    assert!(!scrolled.contains("Site 40"), "{scrolled}");
    assert!(scrolled.contains("Site 43"), "{scrolled}");
    assert!(scrolled.contains("v2.43   Readable"), "{scrolled}");

    panel.cited_by.selected = 4;
    let tail = render_panel(&panel, 32, 13);
    assert!(tail.contains("Load more"), "{tail}");
    assert!(tail.contains("Wetland atlas"), "{tail}");

    panel.cited_by.selected = 0;
    let short = render_panel(&panel, 60, 9);
    assert!(short.contains("Wetland atlas v2.40 — Site 40"), "{short}");

    panel.cited_by.rows[0].paper.title =
        "Wetland atlas v2.40 — Seasonal changes in the alpine water table across five valleys during spring".into();
    let long = render_panel(&panel, 32, 18);
    let lines: Vec<_> = long.lines().collect();
    assert!(lines[9].contains("Seasonal changes"), "{long}");
    assert!(lines[10].contains('…'), "{long}");
    assert!(lines[11].contains("v2.40   Readable"), "{long}");
}

#[test]
fn similar_titles_need_matching_authors_year_and_distinct_series_numbers() {
    let first = paper("W22", "Atlas v2.40 — Peat", false);
    let mut second = paper("W33", "Atlas v2.49 — Runoff", true);
    let separate = |other: &Paper| {
        assert!(
            series::shared_titles(&[&first, other], 7)
                .iter()
                .all(Option::is_none)
        );
    };
    second.authors.push("Kim Lee".into());
    separate(&second);
    second.authors.clone_from(&first.authors);
    second.published_at = Some(time::OffsetDateTime::UNIX_EPOCH);
    separate(&second);

    second.published_at = None;
    for title in [
        "Atlas v2.40 — Runoff",
        "Atlas — Runoff",
        "Atlas v2.49",
        "Other v2.49 — Runoff",
    ] {
        second.title = title.into();
        separate(&second);
    }
}

#[test]
fn citation_titles_wrap_before_truncation_and_share_one_click_target() {
    use ratatui::layout::Position;

    let (_profile, mut workspace) = fixture();
    seed(&mut workspace);
    press(&mut workspace, KeyCode::Char(' '));
    let title = "A field atlas of wetland soils across alpine valleys";
    workspace.citations.references.rows[0].paper.title = title.into();

    let wide = render_panel(&workspace.citations, 80, 10);
    assert!(wide.contains(title), "{wide}");

    let compact = render_panel(&workspace.citations, 32, 10);
    let lines: Vec<_> = compact.lines().collect();
    assert!(
        lines[4].contains("A field atlas of wetland soils"),
        "{compact}"
    );
    assert!(lines[5].contains("  across alpine valleys"), "{compact}");
    assert!(lines[6].contains("External"), "{compact}");
    assert!(lines[7].contains("Snowmelt timing"), "{compact}");
    assert!(lines[8].contains("Readable"), "{compact}");
    assert!(lines[9].contains("Load more"), "{compact}");

    workspace.click_reader_citation(Position::new(3, 5));
    assert_eq!(workspace.citations.selected().unwrap().title, title);

    workspace.citations.references.rows[0]
        .paper
        .title
        .push_str(" during the spring thaw");
    let clipped = render_panel(&workspace.citations, 32, 10);
    let lines: Vec<_> = clipped.lines().collect();
    assert!(!lines[4].contains('…'), "{clipped}");
    assert!(lines[5].contains('…'), "{clipped}");
    assert!(lines[6].contains("External"), "{clipped}");
    assert!(lines[9].contains("Load more"), "{clipped}");
}

#[test]
fn scrollbar_reflows_exact_fit_titles_and_keeps_load_more_reachable() {
    let mut panel = Panel::default();
    panel.references.append(page(), false);

    let wide = render_panel(&panel, 32, 9);
    assert!(wide.contains("A field atlas of wetland soils"), "{wide}");
    assert!(wide.contains("Load more"), "{wide}");

    let narrow = render_panel(&panel, 32, 8);
    assert!(narrow.lines().nth(5).unwrap().contains("soils"), "{narrow}");
    assert!(!narrow.contains("Load more"), "{narrow}");

    panel.references.selected = 2;
    let tail = render_panel(&panel, 32, 8);
    assert!(tail.contains("Snowmelt timing"), "{tail}");
    assert!(tail.contains("Load more"), "{tail}");
}

#[test]
fn hovering_citation_rows_uses_visible_hits_without_changing_selection_or_focus() {
    use crossterm::event::{MouseEvent, MouseEventKind};
    use ratatui::layout::{Position, Rect};

    let (_profile, mut workspace) = fixture();
    seed(&mut workspace);
    workspace.citations.readable_only = Some(false);

    let mut results = page();
    results.rows[0].paper.title =
        "A field atlas of wetland soils across high mountain catchments".into();
    workspace.citations.references = Results::default();
    workspace
        .citations
        .references
        .append(results.clone(), false);
    workspace.citations.cited_by.append(results, false);

    let screen = Rect::new(0, 0, 144, 43);
    let mut terminal = Terminal::new(TestBackend::new(screen.width, screen.height)).unwrap();
    let move_mouse = |workspace: &mut Workspace, Position { x, y }| {
        workspace.handle_mouse(
            MouseEvent {
                kind: MouseEventKind::Moved,
                column: x,
                row: y,
                modifiers: KeyModifiers::NONE,
            },
            screen,
        )
    };

    press(&mut workspace, KeyCode::Esc);
    for incoming in [false, true] {
        workspace.citations.incoming = incoming;
        workspace.citations.current_mut().selected = 1;
        terminal.draw(|frame| workspace.draw(frame)).unwrap();

        let paper_hit = |index| {
            workspace
                .citations
                .hits
                .borrow()
                .iter()
                .find(|hit| matches!(hit.target, view::Target::Row(row) if row == index))
                .unwrap_or_else(|| panic!("Citation row {index} missing\n{}", terminal.backend()))
                .area
        };
        let external = paper_hit(0);
        let readable = paper_hit(1);
        assert_eq!(external.height, 3);

        let metadata = Position::new(external.right() - 1, external.bottom() - 1);
        assert!(move_mouse(&mut workspace, metadata));
        terminal.draw(|frame| workspace.draw(frame)).unwrap();
        let buffer = terminal.backend().buffer();
        for position in external.positions() {
            assert_eq!(buffer[position].bg, crate::theme::HOVER_ROW);
        }
        assert_eq!(workspace.citations.current().selected, 1);
        assert!(workspace.focus.get() == Focus::Content);
        assert!(!workspace.overlay_open());

        assert!(move_mouse(&mut workspace, readable.as_position()));
        terminal.draw(|frame| workspace.draw(frame)).unwrap();
        let buffer = terminal.backend().buffer();
        assert_eq!(buffer[metadata].bg, crate::theme::CANVAS);
        assert_eq!(buffer[readable.as_position()].bg, crate::theme::SELECTION);

        assert!(move_mouse(&mut workspace, Position::new(screen.width, 0)));
        terminal.draw(|frame| workspace.draw(frame)).unwrap();
        assert_eq!(
            terminal.backend().buffer()[metadata].bg,
            crate::theme::CANVAS
        );
    }
}

#[test]
fn mouse_filter_direction_and_scroll_survive_switching_tabs() {
    use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
    use ratatui::layout::Rect;

    let (_profile, mut workspace) = fixture();
    seed(&mut workspace);
    let results = &mut workspace.citations.references;
    let mut extra = page();
    for n in 40..65 {
        extra.rows.push(CitationRow {
            paper: paper(&format!("W{n}"), &format!("Paper {n}"), true),
            availability: CitationAvailability::Readable,
        });
    }
    extra.total = Some(extra.rows.len());
    results.append(extra, true);
    let screen = Rect::new(0, 0, 58, 18);
    let click = MouseEventKind::Down(MouseButton::Left);
    let mouse = |workspace: &mut Workspace, label: &str, kind| {
        let mut terminal = Terminal::new(TestBackend::new(screen.width, screen.height)).unwrap();
        terminal.draw(|frame| workspace.draw(frame)).unwrap();
        let buffer = terminal.backend().buffer();
        let (column, row) = (0..screen.height)
            .find_map(|y| {
                let line: String = (0..screen.width).map(|x| buffer[(x, y)].symbol()).collect();
                line.find(label)
                    .map(|index| (line[..index].chars().count() as u16, y))
            })
            .unwrap_or_else(|| panic!("Missing {label} in {}", terminal.backend()));
        let event = MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        };
        assert!(workspace.handle_mouse(event, screen));
    };

    mouse(&mut workspace, "Available PDF", click);
    assert!(!workspace.citations.only());
    mouse(&mut workspace, "Cite ", click);
    let dialog = render(&workspace, 120, 28);
    assert!(
        workspace.cite.is_some() && dialog.contains("Snowmelt"),
        "{dialog}"
    );
    press(&mut workspace, KeyCode::Esc);
    assert!(workspace.focus.get() == Focus::Assistant);

    mouse(&mut workspace, "Snowmelt", MouseEventKind::ScrollDown);
    render(&workspace, 58, 18);
    let offset = workspace.citations.references.scroll.borrow().start();
    assert!(offset > 0);
    mouse(&mut workspace, "Cited by", click);
    assert!(workspace.citations.incoming);
    mouse(&mut workspace, "References", click);
    assert!(!workspace.citations.incoming);
    assert_eq!(
        workspace.citations.references.scroll.borrow().start(),
        offset
    );

    press(&mut workspace, KeyCode::Enter);
    wait_for_reader(&mut workspace);
    prefix(&mut workspace, '[');
    render(&workspace, 58, 18);
    assert_eq!(
        workspace.citations.references.scroll.borrow().start(),
        offset
    );
    mouse(&mut workspace, "Notes", click);
    assert!(workspace.notes.visible);
}

#[test]
fn unresolved_rows_and_unknown_totals_do_not_hide_a_continuation() {
    let mut results = Results::default();
    let mut only_external = page();
    only_external.rows.truncate(1);
    only_external.next = None;
    only_external.total = Some(1);
    results.append(only_external, true);
    assert_eq!(results.summary(36), "0 readable / 1 indexed");
    results.rows[0].availability = CitationAvailability::Unchecked;
    assert!(results.summary(36).contains("unconfirmed"));
    results.rows.clear();
    results.total = None;
    assert!(results.summary(36).contains("Total unknown"));
    results.next = Some(2);
    assert_eq!(results.tail_action(), Some("Load more"));
}

#[test]
fn later_pages_keep_the_verified_edition_in_either_order() {
    let mut unchecked = page();
    unchecked.rows.truncate(1);
    unchecked.rows[0].availability = CitationAvailability::Unchecked;
    let mut verified = page();
    verified.rows.remove(0);
    verified.rows[0].paper = paper("W22", "Verified atlas", true);

    for pages in [[&unchecked, &verified], [&verified, &unchecked]] {
        let mut results = Results::default();
        for page in pages {
            results.append(page.clone(), true);
        }

        assert_eq!(results.rows.len(), 1);
        let selected = results.selected_row().unwrap();
        assert_eq!(selected.paper.id, verified.rows[0].paper.id);
        assert!(results.summary(80).starts_with("1 readable"));
    }
}

#[test]
fn bookmark_failure_and_retry_follow_the_selected_citation() {
    let (profile, mut workspace) = fixture();
    seed(&mut workspace);
    press(&mut workspace, KeyCode::Char(' '));
    press(&mut workspace, KeyCode::Home);
    render(&workspace, 120, 28);
    let id = workspace.citations.selected().unwrap().id.clone();
    let path = profile.path().join("library/record-W22.json");
    fs::create_dir_all(&path).unwrap();

    press(&mut workspace, KeyCode::Char('a'));
    press(&mut workspace, KeyCode::Enter);

    let start = Instant::now();
    while workspace.dashboard.membership_error(&id).is_none() {
        workspace.poll();
        assert!(start.elapsed() < Duration::from_secs(5));
        thread::sleep(Duration::from_millis(5));
    }

    for (width, height) in [(150, 38), (66, 20)] {
        let output = render(&workspace, width, height);
        assert!(output.contains("Bookmark failed"), "{output}");
    }

    fs::remove_dir(&path).unwrap();
    press(&mut workspace, KeyCode::Char('a'));
    press(&mut workspace, KeyCode::Enter);

    let start = Instant::now();
    while workspace.dashboard.saved().position(&id).is_none() {
        workspace.poll();
        assert!(start.elapsed() < Duration::from_secs(5));
        thread::sleep(Duration::from_millis(5));
    }

    assert!(path.is_file());
    assert!(!render(&workspace, 66, 20).contains("Bookmark failed"));
}

fn open_outer_note(workspace: &mut Workspace, target: InnerNote) -> usize {
    workspace
        .reader
        .as_mut()
        .unwrap()
        .jump_to_page(7, workspace.graphics.get_mut());
    prefix(workspace, '1');
    assert!(workspace.handle_paste("unsent draft".into()));

    seed(workspace);
    press(workspace, KeyCode::Right);
    press(workspace, KeyCode::Char(' '));
    let mut incoming = page();
    incoming.next = None;
    incoming.rows.truncate(1);
    if matches!(target, InnerNote::SameEdition) {
        incoming.rows[0].paper = paper("W22", "Wetland soils PDF", true);
        incoming.rows[0].availability = CitationAvailability::Readable;
    }
    for n in 40..65 {
        incoming.rows.insert(
            0,
            CitationRow {
                paper: paper(&format!("W{n}"), &format!("Paper {n}"), true),
                availability: CitationAvailability::Readable,
            },
        );
    }
    incoming.total = Some(incoming.rows.len());
    workspace.citations.cited_by.append(incoming, false);
    press(workspace, KeyCode::End);
    render(workspace, 58, 18);
    let offset = workspace.citations.current().scroll.borrow().start();
    assert!(offset > 0);
    assert_eq!(workspace.citations.selected().unwrap().id.work_id(), "W22");
    press(workspace, KeyCode::Char('n'));
    offset
}

#[derive(Clone, Copy)]
enum InnerNote {
    DifferentPaper,
    SameRecord,
    SameEdition,
    ReadableEdition,
}

fn nested_note(target: InnerNote) -> (tempfile::TempDir, Workspace, usize) {
    let (profile, mut workspace) = fixture();
    let offset = open_outer_note(&mut workspace, target);

    let link = format!(
        "[Snowmelt](didakt://openalex/W33/{}?p=3)",
        blake3::hash(PDF)
    );
    assert!(workspace.handle_paste(format!("tail\n{link}")));
    press(&mut workspace, KeyCode::Home);
    press(&mut workspace, KeyCode::Up);
    press(&mut workspace, KeyCode::Right);
    prefix(&mut workspace, 'g');
    press(&mut workspace, KeyCode::Enter);
    wait_for_reader(&mut workspace);
    assert_eq!(workspace.active_document().unwrap().0.id.work_id(), "W33");

    seed(&mut workspace);
    let row = &mut workspace.citations.references.rows[0];
    match target {
        InnerNote::DifferentPaper => row.paper = paper("W44", "Stream flow", false),
        InnerNote::SameRecord => {}
        InnerNote::SameEdition | InnerNote::ReadableEdition => {
            row.paper = paper("W22", "Wetland soils PDF", true);
            row.availability = CitationAvailability::Readable;
        }
    }

    press(&mut workspace, KeyCode::Char(' '));
    press(&mut workspace, KeyCode::Home);
    render(&workspace, 120, 28);
    if matches!(target, InnerNote::DifferentPaper) {
        press(&mut workspace, KeyCode::Char('a'));
        for _ in ["Bookmark", "Paper details", "Open externally"] {
            press(&mut workspace, KeyCode::Down);
        }
        press(&mut workspace, KeyCode::Enter);
    } else {
        press(&mut workspace, KeyCode::Char('n'));
    }

    assert!(workspace.all_notes.editing());
    assert!(workspace.handle_paste("X".into()));
    (profile, workspace, offset)
}

fn return_to_outer_note(workspace: &mut Workspace) {
    press(workspace, KeyCode::Esc);
    assert_eq!(workspace.active_document().unwrap().0.id.work_id(), "W33");
    assert_eq!(workspace.active_document().unwrap().2.page, 3);
    assert!(workspace.showing_citations());
    assert!(!workspace.citations.only());
    prefix(workspace, 'p');
    press(workspace, KeyCode::Esc);
    assert!(workspace.all_notes.editing());
}

#[test]
fn nested_note_returns_to_the_first_reader() {
    let (profile, mut workspace, offset) = nested_note(InnerNote::DifferentPaper);
    return_to_outer_note(&mut workspace);
    let store = crate::paper_notes::PaperNotes::new(&profile.path().join("library"));
    let inner = PaperId::record("W44").unwrap();
    assert_eq!(store.read(&inner).unwrap().as_deref(), Some("X"));
    press(&mut workspace, KeyCode::Esc);

    let (source, _, position) = workspace.active_document().unwrap();
    assert_eq!(source.id, paper("W11", "", true).id);
    assert_eq!(position.page, 7);
    assert!(workspace.showing_citations() && workspace.citations.incoming);
    assert!(!workspace.citations.only());
    assert_eq!(workspace.citations.selected().unwrap().id.work_id(), "W22");
    assert_eq!(
        workspace.citations.current().scroll.borrow().start(),
        offset
    );
    prefix(&mut workspace, '1');
    assert!(render(&workspace, 138, 30).contains("unsent draft"));
}

#[test]
fn nested_note_reuses_the_suspended_caret_and_edits() {
    let (profile, mut workspace, _) = nested_note(InnerNote::SameRecord);
    return_to_outer_note(&mut workspace);
    assert!(render(&workspace, 120, 28).contains("tXail"));
    let _ = workspace.handle_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
    assert!(render(&workspace, 120, 28).contains("tail"));
    let _ = workspace.handle_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL));
    assert!(workspace.handle_paste("Y".into()));
    let screen = render(&workspace, 120, 28);
    assert!(screen.contains("tXYail"), "{screen}");
    press(&mut workspace, KeyCode::Esc);
    assert_eq!(workspace.active_document().unwrap().0.id.work_id(), "W11");

    drop(workspace);
    let store = crate::paper_notes::PaperNotes::new(&profile.path().join("library"));
    let saved = store
        .read(&PaperId::record("W22").unwrap())
        .unwrap()
        .unwrap();
    assert!(saved.starts_with("tXYail\n[Snowmelt]"), "{saved}");
}

#[test]
fn nested_note_save_failures_preserve_both_return_paths() {
    let (profile, mut workspace, _) = nested_note(InnerNote::SameRecord);
    let store = crate::paper_notes::PaperNotes::new(&profile.path().join("library"));
    let path = store.path(&PaperId::record("W22").unwrap()).unwrap();
    let fail_save = |workspace: &mut Workspace| {
        let previous = fs::read(&path).unwrap();
        fs::write(&path, "external edit").unwrap();
        press(workspace, KeyCode::Esc);
        assert!(workspace.all_notes.editing());
        assert!(workspace.focus.get() == Focus::Content);
        assert_eq!(fs::read_to_string(&path).unwrap(), "external edit");
        fs::write(&path, previous).unwrap();
    };

    fail_save(&mut workspace);
    return_to_outer_note(&mut workspace);
    assert!(workspace.handle_paste("Y".into()));
    fail_save(&mut workspace);
    press(&mut workspace, KeyCode::Esc);
    assert_eq!(workspace.active_document().unwrap().0.id.work_id(), "W11");
    assert!(fs::read_to_string(path).unwrap().starts_with("tXYail"));
}

#[test]
fn nested_note_does_not_reopen_a_closed_origin() {
    let (_profile, mut workspace, _) = nested_note(InnerNote::SameRecord);
    press(&mut workspace, KeyCode::Esc);
    prefix(&mut workspace, '[');
    assert_eq!(workspace.active_document().unwrap().0.id.work_id(), "W11");
    prefix(&mut workspace, 'w');
    assert_eq!(workspace.active_document().unwrap().0.id.work_id(), "W33");

    prefix(&mut workspace, 'p');
    press(&mut workspace, KeyCode::Esc);
    assert!(render(&workspace, 120, 28).contains("tXail"));
    press(&mut workspace, KeyCode::Esc);
    assert!(workspace.reader.is_none());
    assert!(!workspace.all_notes.editing());
    assert!(!workspace.activate_edition(&paper("W11", "", true).id));
}

#[test]
fn nested_note_keeps_a_readable_edition_separate_from_its_metadata_record() {
    let (profile, mut workspace, _) = nested_note(InnerNote::ReadableEdition);
    return_to_outer_note(&mut workspace);
    assert!(workspace.handle_paste("Y".into()));
    press(&mut workspace, KeyCode::Esc);

    let store = crate::paper_notes::PaperNotes::new(&profile.path().join("library"));
    let edition = paper("W22", "", true).id;
    let record = PaperId::record("W22").unwrap();
    assert_eq!(store.read(&edition).unwrap().as_deref(), Some("X"));
    assert!(store.read(&record).unwrap().unwrap().starts_with("tYail"));
}

#[test]
fn nested_note_survives_leaving_an_inner_source_out_of_order() {
    check_inner_source_return(InnerNote::SameRecord, "W55");
}

#[test]
fn nested_note_survives_leaving_its_own_pdf_out_of_order() {
    check_inner_source_return(InnerNote::SameEdition, "W22");
}

fn check_inner_source_return(target: InnerNote, work: &str) {
    for leave in ['w', '[', 'p'] {
        let (profile, mut workspace, _) = nested_note(target);
        let source = paper(work, "River basins", true);
        let stem = paper_files::file_stem(&source.id).unwrap();
        fs::write(profile.path().join("pdf").join(format!("{stem}.pdf")), PDF).unwrap();

        let page = if matches!(target, InnerNote::SameEdition) {
            ""
        } else {
            "?p=4"
        };
        let link = format!(
            "\n[River](didakt://openalex/{work}/{}{page})\n",
            blake3::hash(PDF)
        );
        assert!(workspace.handle_paste(link));
        press(&mut workspace, KeyCode::Up);
        press(&mut workspace, KeyCode::Up);
        press(&mut workspace, KeyCode::End);
        prefix(&mut workspace, 'g');
        press(&mut workspace, KeyCode::Enter);
        wait_for_reader(&mut workspace);
        assert_eq!(workspace.active_document().unwrap().0.id, source.id);

        prefix(&mut workspace, leave);
        if leave == 'p' {
            press(&mut workspace, KeyCode::Esc);
            assert!(workspace.all_notes.editing());
            assert!(render(&workspace, 120, 28).contains("tX"));
            press(&mut workspace, KeyCode::Esc);
        }

        assert_eq!(workspace.active_document().unwrap().0.id.work_id(), "W33");
        prefix(&mut workspace, 'p');
        press(&mut workspace, KeyCode::Esc);
        assert!(workspace.all_notes.editing());
        assert!(workspace.handle_paste("Y".into()));
        assert!(render(&workspace, 120, 28).contains("tXY"));
        press(&mut workspace, KeyCode::Esc);
        assert_eq!(workspace.active_document().unwrap().0.id.work_id(), "W11");
    }
}

#[test]
fn nested_note_finds_the_draft_under_a_second_visit_to_the_same_reader() {
    let (_profile, mut workspace, _) = nested_note(InnerNote::DifferentPaper);
    let link = format!("\n[Snow](didakt://openalex/W33/{}?p=4)", blake3::hash(PDF));
    assert!(workspace.handle_paste(link));
    prefix(&mut workspace, 'g');
    press(&mut workspace, KeyCode::Enter);
    wait_for_reader(&mut workspace);
    assert_eq!(workspace.active_document().unwrap().2.page, 4);

    seed(&mut workspace);
    press(&mut workspace, KeyCode::Char(' '));
    press(&mut workspace, KeyCode::Home);
    render(&workspace, 120, 28);
    press(&mut workspace, KeyCode::Char('n'));
    assert!(workspace.handle_paste("Z".into()));
    assert!(render(&workspace, 120, 28).contains("tZail"));

    press(&mut workspace, KeyCode::Esc);
    prefix(&mut workspace, 'p');
    press(&mut workspace, KeyCode::Esc);
    assert!(workspace.all_notes.editing());
    return_to_outer_note(&mut workspace);
    assert!(workspace.handle_paste("Y".into()));
    assert!(render(&workspace, 120, 28).contains("tZYail"));
}

#[test]
fn nested_note_shows_the_citation_title_instead_of_the_notes_list() {
    let (_profile, workspace, _) = nested_note(InnerNote::SameRecord);
    for (width, height) in [(62, 19), (144, 36)] {
        let screen = render(&workspace, width, height);
        assert!(
            screen.contains("A field atlas of wetland soils"),
            "{screen}"
        );
        assert!(!screen.contains("No notes yet"));
    }
}

#[test]
fn clipped_citation_waits_for_a_visible_row_before_acting() {
    let (_profile, mut workspace) = fixture();
    seed(&mut workspace);
    press(&mut workspace, KeyCode::Home);
    let wide = render(&workspace, 138, 30);
    assert!(wide.contains("Snowmelt timing"));
    assert!(render(&workspace, 66, 13).contains("Snowmelt timing"));

    let clipped = render(&workspace, 66, 4);
    assert!(clipped.contains("References"));
    assert!(!clipped.contains("Snowmelt timing"));
    for key in [
        KeyCode::Char('y'),
        KeyCode::Char('a'),
        KeyCode::Char('n'),
        KeyCode::Enter,
    ] {
        press(&mut workspace, key);
        assert!(workspace.cite.is_none());
        assert!(workspace.actions.is_none());
        assert!(workspace.focus.get() == Focus::Assistant);
        assert_eq!(workspace.active_document().unwrap().0.id.work_id(), "W11");
    }

    press(&mut workspace, KeyCode::Esc);
    assert!(workspace.focus.get() == Focus::Content);
    prefix(&mut workspace, '3');
    let visible = render(&workspace, 66, 5);
    assert!(visible.contains("Snowmelt timing"), "{visible}");
    press(&mut workspace, KeyCode::Char('y'));
    assert!(workspace.cite.is_some());
    press(&mut workspace, KeyCode::Esc);
    press(&mut workspace, KeyCode::Enter);
    wait_for_reader(&mut workspace);
    assert_eq!(workspace.active_document().unwrap().0.id.work_id(), "W33");
}

#[test]
fn scrolled_actions_activate_the_visible_citation_command() {
    use crossterm::event::{MouseEvent, MouseEventKind};
    use ratatui::layout::Rect;

    let (_profile, mut workspace) = fixture();
    seed(&mut workspace);
    press(&mut workspace, KeyCode::Char(' '));
    press(&mut workspace, KeyCode::Home);
    assert!(render(&workspace, 66, 13).contains("A field atlas"));
    press(&mut workspace, KeyCode::Char('a'));
    assert!(render(&workspace, 66, 13).contains("❯ Bookmark"));
    press(&mut workspace, KeyCode::Down);
    assert!(render(&workspace, 66, 4).contains("❯ Paper details"));

    let wheel = MouseEvent {
        kind: MouseEventKind::ScrollDown,
        column: 6,
        row: 2,
        modifiers: KeyModifiers::NONE,
    };
    let area = Rect::new(0, 0, 66, 4);
    for label in [
        "Open externally",
        "Paper notes",
        "Bookmark & add to project…",
        "Cite…",
    ] {
        assert!(workspace.handle_mouse(wheel, area));
        let menu = render(&workspace, 66, 4);
        assert!(menu.contains(&format!("❯ {label}")), "{menu}");
    }

    press(&mut workspace, KeyCode::Enter);
    assert!(workspace.paper_information.is_none());
    assert!(render(&workspace, 120, 28).contains("OpenAlex W22"));
    press(&mut workspace, KeyCode::Esc);
    assert!(workspace.focus.get() == Focus::Assistant);
    assert_eq!(workspace.active_document().unwrap().0.id.work_id(), "W11");
    assert_eq!(workspace.citations.selected().unwrap().id.work_id(), "W22");
}

#[test]
fn compact_citations_keep_the_result_clear_of_the_footer() {
    let (_profile, mut workspace) = fixture();
    seed(&mut workspace);
    press(&mut workspace, KeyCode::Char(' '));
    press(&mut workspace, KeyCode::Home);
    for height in [13, 9, 8, 10] {
        let frame = render(&workspace, 66, height);
        assert!(
            frame.contains("▌ A field atlas of wetland soils"),
            "{frame}"
        );
    }
}

#[test]
fn an_actions_marker_without_a_label_cannot_run_a_command() {
    use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
    use ratatui::layout::Rect;

    let (_profile, mut workspace) = fixture();
    seed(&mut workspace);
    render(&workspace, 66, 13);
    press(&mut workspace, KeyCode::Char('a'));
    let clipped = render(&workspace, 4, 4);
    assert!(clipped.contains('❯'), "{clipped}");

    press(&mut workspace, KeyCode::Enter);
    assert!(workspace.actions.is_some());
    let click = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 1,
        row: 2,
        modifiers: KeyModifiers::NONE,
    };
    workspace.handle_mouse(click, Rect::new(0, 0, 4, 4));
    assert!(workspace.actions.is_some());
    press(&mut workspace, KeyCode::Esc);
    assert!(workspace.actions.is_none());
}

#[test]
fn a_citation_needs_text_beyond_the_marker_and_ellipsis() {
    let (_profile, mut workspace) = fixture();
    seed(&mut workspace);
    render(&workspace, 66, 13);

    for width in 1..=4 {
        let clipped = render(&workspace, width, 5);
        assert!(clipped.contains('▌'), "{clipped}");
        press(&mut workspace, KeyCode::Char('y'));
        assert!(workspace.cite.is_none());

        workspace.click_reader_citation(ratatui::layout::Position::new(0, 3));
        press(&mut workspace, KeyCode::Enter);
        assert_eq!(workspace.active_document().unwrap().0.id.work_id(), "W11");
        assert!(workspace.focus.get() == Focus::Assistant);
    }

    assert!(render(&workspace, 66, 5).contains("Snowmelt timing"));
    workspace.click_reader_citation(ratatui::layout::Position::new(0, 3));
    wait_for_reader(&mut workspace);
    assert_eq!(workspace.active_document().unwrap().0.id.work_id(), "W33");
}

#[test]
fn a_double_width_title_must_fit_before_the_row_can_open() {
    let (_profile, mut workspace) = fixture();
    seed(&mut workspace);
    workspace.citations.references.rows[1].paper.title = "雪解け".into();

    let clipped = render(&workspace, 5, 5);
    assert!(clipped.contains("▌ …"), "{clipped}");
    press(&mut workspace, KeyCode::Char('y'));
    assert!(workspace.cite.is_none());
    workspace.click_reader_citation(ratatui::layout::Position::new(0, 3));
    press(&mut workspace, KeyCode::Enter);
    assert_eq!(workspace.active_document().unwrap().0.id.work_id(), "W11");

    let visible = render(&workspace, 6, 5);
    assert!(visible.contains("▌ 雪"), "{visible}");
    press(&mut workspace, KeyCode::Char('y'));
    assert!(workspace.cite.is_some());
}
