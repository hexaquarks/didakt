use super::*;

const THREE_PAGES: &[u8] = include_bytes!("../../../tests/fixtures/physical-pages.pdf");

fn present(workspace: &mut Workspace) -> usize {
    wait_for_pdf(workspace);
    workspace.record_pdf_presentation();
    workspace.reader.as_ref().unwrap().position.page
}

fn key(workspace: &mut Workspace, code: KeyCode) -> usize {
    press(workspace, code);
    present(workspace)
}

fn jump(workspace: &mut Workspace, page: usize) {
    let reader = workspace.reader.as_mut().unwrap();
    reader.jump_to_page(page, workspace.graphics.get_mut());
}

#[test]
fn cold_back_cancels_the_request_without_consuming_an_older_stop() {
    let (_profile, mut workspace, _) = open_reader_fixture(THREE_PAGES);
    present(&mut workspace);
    jump(&mut workspace, 2);
    assert_eq!(present(&mut workspace), 2);

    jump(&mut workspace, 3);
    assert_eq!(key(&mut workspace, KeyCode::Char('b')), 2);
    assert_eq!(key(&mut workspace, KeyCode::Char('b')), 1);
    assert_eq!(key(&mut workspace, KeyCode::Char('f')), 2);
    assert_eq!(key(&mut workspace, KeyCode::Char('f')), 2);
}

#[test]
fn pages_round_trip_preserves_forward_until_a_distinct_branch() {
    let (_profile, mut workspace, _) = open_reader_fixture(THREE_PAGES);
    present(&mut workspace);
    jump(&mut workspace, 3);
    present(&mut workspace);
    assert_eq!(key(&mut workspace, KeyCode::Char('b')), 1);

    key(&mut workspace, KeyCode::Tab);
    assert_eq!(key(&mut workspace, KeyCode::Down), 2);
    assert_eq!(key(&mut workspace, KeyCode::Up), 1);
    key(&mut workspace, KeyCode::Enter);
    assert_eq!(key(&mut workspace, KeyCode::Char('f')), 3);

    key(&mut workspace, KeyCode::Char('b'));
    jump(&mut workspace, 2);
    present(&mut workspace);
    assert_eq!(key(&mut workspace, KeyCode::Char('f')), 2);
}

#[test]
fn search_steps_group_until_manual_reading_and_survive_parking() {
    let (_profile, mut workspace, id) = open_reader_fixture(THREE_PAGES);
    present(&mut workspace);
    key(&mut workspace, KeyCode::Right);
    press(&mut workspace, KeyCode::Char('/'));
    workspace.handle_paste("the".to_owned());
    press(&mut workspace, KeyCode::Enter);
    wait_for_frame(&mut workspace, |frame| frame.contains("2 / 2"));
    workspace.record_pdf_presentation();

    press(&mut workspace, KeyCode::Char('n'));
    wait_for_frame(&mut workspace, |frame| frame.contains("1 / 2"));
    workspace.record_pdf_presentation();
    assert_eq!(workspace.reader.as_ref().unwrap().position.page, 1);
    assert!(toolbar_control(&workspace, KeyCode::Char('b')).is_some());
    assert!(toolbar_control(&workspace, KeyCode::Char('f')).is_none());
    assert_eq!(key(&mut workspace, KeyCode::Char('b')), 2);
    assert_eq!(key(&mut workspace, KeyCode::Char('f')), 1);

    key(&mut workspace, KeyCode::Right);
    let reading = present(&mut workspace);
    press(&mut workspace, KeyCode::Char('N'));
    wait_for_frame(&mut workspace, |frame| frame.contains("2 / 2"));
    workspace.record_pdf_presentation();
    workspace.park_reader();
    workspace.resume_tab(&id);
    present(&mut workspace);
    assert_eq!(key(&mut workspace, KeyCode::Char('b')), reading);
}

#[test]
fn same_page_jump_restores_both_axes_and_forward_captures_subsequent_reading() {
    let (_profile, mut workspace, _) = open_graphics_fixture();
    present(&mut workspace);
    key(&mut workspace, KeyCode::Char('+'));
    key(&mut workspace, KeyCode::Char(']'));
    key(&mut workspace, KeyCode::Down);
    let origin = raster_cells(&workspace);

    jump(&mut workspace, 1);
    present(&mut workspace);
    assert_ne!(origin, raster_cells(&workspace));
    key(&mut workspace, KeyCode::Char('0'));
    let reading = raster_cells(&workspace);

    key(&mut workspace, KeyCode::Char('b'));
    assert_eq!(origin, raster_cells(&workspace));
    key(&mut workspace, KeyCode::Char('f'));
    assert_eq!(reading, raster_cells(&workspace));
}

#[test]
fn failed_and_equivalent_jumps_leave_the_forward_target_available() {
    let (_profile, mut workspace, _) = open_reader_fixture(THREE_PAGES);
    present(&mut workspace);
    jump(&mut workspace, 3);
    present(&mut workspace);
    assert_eq!(key(&mut workspace, KeyCode::Char('b')), 1);

    jump(&mut workspace, 1);
    present(&mut workspace);
    workspace.graphics.get_mut().fail_page_for_test(2);
    jump(&mut workspace, 2);
    assert!(render(&workspace).contains("Retry"));
    workspace.record_pdf_presentation();

    assert_eq!(key(&mut workspace, KeyCode::Char('f')), 3);
    assert_eq!(key(&mut workspace, KeyCode::Char('b')), 1);
}

#[test]
fn retrying_a_failed_jump_branches_only_when_the_page_appears() {
    let (_profile, mut workspace, _) = open_reader_fixture(THREE_PAGES);
    present(&mut workspace);
    jump(&mut workspace, 3);
    present(&mut workspace);
    assert_eq!(key(&mut workspace, KeyCode::Char('b')), 1);

    workspace.graphics.get_mut().fail_page_for_test(2);
    jump(&mut workspace, 2);
    assert!(render(&workspace).contains("Retry"));
    workspace.record_pdf_presentation();

    press(&mut workspace, KeyCode::Char(']'));
    assert_eq!(key(&mut workspace, KeyCode::Char('r')), 2);
    assert_eq!(key(&mut workspace, KeyCode::Char('f')), 2);
    assert_eq!(key(&mut workspace, KeyCode::Char('b')), 1);
}

#[test]
fn empty_back_keeps_a_failed_jump_available_for_retry() {
    let (_profile, mut workspace, _) = open_reader_fixture(THREE_PAGES);
    present(&mut workspace);
    workspace.graphics.get_mut().fail_page_for_test(2);
    jump(&mut workspace, 2);
    assert!(render(&workspace).contains("Retry"));
    workspace.record_pdf_presentation();

    press(&mut workspace, KeyCode::Char('b'));
    assert_eq!(key(&mut workspace, KeyCode::Char('r')), 2);
    assert_eq!(key(&mut workspace, KeyCode::Char('b')), 1);
}

#[test]
fn empty_find_steps_and_clear_do_not_discard_pending_links() {
    let (_profile, mut workspace, _) = open_reader_fixture(THREE_PAGES);
    present(&mut workspace);
    press(&mut workspace, KeyCode::Char('/'));
    workspace.handle_paste("missing phrase".to_owned());
    press(&mut workspace, KeyCode::Enter);
    wait_for_frame(&mut workspace, |frame| frame.contains("No matches"));
    workspace.record_pdf_presentation();

    jump(&mut workspace, 2);
    assert_eq!(key(&mut workspace, KeyCode::Char('n')), 2);
    assert_eq!(key(&mut workspace, KeyCode::Char('b')), 1);
    // Cancellation can also return to page one. Only traversal creates Forward.
    assert_eq!(key(&mut workspace, KeyCode::Char('f')), 2);
    assert_eq!(key(&mut workspace, KeyCode::Char('b')), 1);

    jump(&mut workspace, 2);
    assert_eq!(key(&mut workspace, KeyCode::Esc), 2);
    assert!(workspace.reader.as_ref().unwrap().search.borrow().is_none());
    assert_eq!(key(&mut workspace, KeyCode::Char('b')), 1);
}

#[test]
fn pages_groups_end_on_exit_and_thumbnail_clicks_are_individual() {
    let (_profile, mut workspace, _) = open_reader_fixture(THREE_PAGES);
    present(&mut workspace);
    key(&mut workspace, KeyCode::Tab);
    key(&mut workspace, KeyCode::Down);
    key(&mut workspace, KeyCode::Esc);
    key(&mut workspace, KeyCode::Tab);
    assert_eq!(key(&mut workspace, KeyCode::Down), 3);
    key(&mut workspace, KeyCode::Enter);

    let divider = reader_symbol(&workspace, "«");
    let second_page = Position::new(divider.x - 6, divider.y - 4);
    let click = MouseEventKind::Down(MouseButton::Left);
    mouse(&mut workspace, second_page, click, KeyModifiers::NONE);
    assert_eq!(present(&mut workspace), 2);

    for expected in [3, 2, 1] {
        assert_eq!(key(&mut workspace, KeyCode::Char('b')), expected);
    }
}

#[test]
fn leaving_pages_for_chat_splits_keyboard_browsing_without_moving_focus() {
    use crate::workspace::Focus;

    let (_profile, mut workspace, _) = open_reader_fixture(THREE_PAGES);
    present(&mut workspace);
    key(&mut workspace, KeyCode::Tab);
    key(&mut workspace, KeyCode::Down);
    workspace.focus_pane(Focus::Assistant);
    press(&mut workspace, KeyCode::Char('b'));
    assert!(workspace.focus.get() == Focus::Assistant);
    assert_eq!(present(&mut workspace), 2);

    workspace.focus_pane(Focus::Content);
    key(&mut workspace, KeyCode::Tab);
    key(&mut workspace, KeyCode::Down);
    assert_eq!(key(&mut workspace, KeyCode::Char('b')), 2);
    assert_eq!(key(&mut workspace, KeyCode::Char('b')), 1);
}

fn present_at(workspace: &mut Workspace, width: u16, height: u16) {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    let deadline = Instant::now() + WAIT_FOR_WORKER;
    loop {
        workspace.poll();
        terminal.draw(|frame| workspace.draw(frame)).unwrap();
        workspace.record_pdf_presentation();
        if !workspace.pdf_graphics_pending() {
            return;
        }

        assert!(Instant::now() < deadline);
        thread::sleep(WORKER_POLL_INTERVAL);
    }
}

#[test]
fn compact_traversal_keeps_the_unrounded_source_anchor_across_reflow() {
    let (_profile, mut workspace, _) = open_graphics_fixture();
    present(&mut workspace);
    key(&mut workspace, KeyCode::Char('+'));
    key(&mut workspace, KeyCode::Char(']'));
    key(&mut workspace, KeyCode::Down);
    let source = workspace.reader.as_ref().unwrap().position;
    let pixels = raster_cells(&workspace);

    jump(&mut workspace, 2);
    present(&mut workspace);
    present_at(&mut workspace, 58, HEIGHT);
    for direction in ['b', 'f', 'b'] {
        press(&mut workspace, KeyCode::Char(direction));
        present_at(&mut workspace, 58, HEIGHT);
    }

    present(&mut workspace);
    assert_eq!(workspace.reader.as_ref().unwrap().position, source);
    assert_eq!(raster_cells(&workspace), pixels);
}

#[test]
fn cancelled_previews_and_empty_results_preserve_forward() {
    let (_profile, mut workspace, _) = open_reader_fixture(THREE_PAGES);
    present(&mut workspace);
    jump(&mut workspace, 3);
    present(&mut workspace);
    key(&mut workspace, KeyCode::Char('b'));

    press(&mut workspace, KeyCode::Char('/'));
    for letter in "bf".chars() {
        press(&mut workspace, KeyCode::Char(letter));
    }
    assert_eq!(present(&mut workspace), 1);
    key(&mut workspace, KeyCode::Esc);

    press(&mut workspace, KeyCode::Char('/'));
    workspace.handle_paste("missing phrase".to_owned());
    press(&mut workspace, KeyCode::Enter);
    wait_for_frame(&mut workspace, |frame| frame.contains("No matches"));
    workspace.record_pdf_presentation();
    assert_eq!(key(&mut workspace, KeyCode::Char('f')), 3);
}

#[test]
fn manual_reading_between_hits_starts_a_new_find_trip() {
    let (_profile, mut workspace, _) = open_reader_fixture(THREE_PAGES);
    present(&mut workspace);
    press(&mut workspace, KeyCode::Char('/'));
    workspace.handle_paste("the".to_owned());
    press(&mut workspace, KeyCode::Enter);
    wait_for_frame(&mut workspace, |frame| frame.contains("1 / 2"));
    workspace.record_pdf_presentation();

    key(&mut workspace, KeyCode::Down);
    let reading = workspace.reader.as_ref().unwrap().position;
    press(&mut workspace, KeyCode::Char('n'));

    // A warm redraw can publish the previous position while the next hit is unresolved.
    let reader = workspace.reader.as_mut().unwrap();
    let search = reader.search.get_mut().as_mut().unwrap();
    assert!(search.has_request());
    search.presented = Some(reading);
    workspace.record_pdf_presentation();

    wait_for_frame(&mut workspace, |frame| frame.contains("2 / 2"));
    workspace.record_pdf_presentation();

    key(&mut workspace, KeyCode::Char('b'));
    assert_eq!(workspace.reader.as_ref().unwrap().position, reading);
    assert_eq!(key(&mut workspace, KeyCode::Char('f')), 3);
}

#[test]
fn empty_back_at_an_equivalent_view_does_not_consume_the_stop() {
    let (_profile, mut workspace, _) = open_reader_fixture(THREE_PAGES);
    present(&mut workspace);
    jump(&mut workspace, 2);
    present(&mut workspace);

    key(&mut workspace, KeyCode::Left);
    assert_eq!(key(&mut workspace, KeyCode::Char('b')), 1);
    key(&mut workspace, KeyCode::Right);
    assert_eq!(key(&mut workspace, KeyCode::Char('b')), 1);
}

#[test]
fn history_buttons_follow_the_published_frame_and_reverse_with_clicks_or_enter() {
    let (_profile, mut workspace, _) = open_reader_fixture(THREE_PAGES);
    let back = KeyCode::Char('b');
    let forward = KeyCode::Char('f');
    let frame = wait_for_pdf(&mut workspace);
    assert!(frame.contains("󱞳  󱞷") || frame.contains("<  >"));
    assert!(toolbar_control(&workspace, back).is_none());
    assert!(toolbar_control(&workspace, forward).is_none());

    jump(&mut workspace, 2);
    assert_eq!(present(&mut workspace), 2);
    assert!(toolbar_control(&workspace, forward).is_none());
    click_toolbar(&mut workspace, back);
    assert_eq!(present(&mut workspace), 1);
    assert!(toolbar_control(&workspace, back).is_none());
    click_toolbar(&mut workspace, forward);
    assert_eq!(present(&mut workspace), 2);

    key(&mut workspace, KeyCode::Enter);
    key(&mut workspace, KeyCode::BackTab);
    assert_eq!(
        workspace.reader.as_ref().unwrap().toolbar_focus.get(),
        Some(back)
    );
    assert_eq!(key(&mut workspace, KeyCode::Enter), 1);
    assert_eq!(key(&mut workspace, KeyCode::Enter), 1);
    key(&mut workspace, KeyCode::Right);
    assert_eq!(key(&mut workspace, KeyCode::Enter), 2);
}

#[test]
fn resumed_tab_accepts_history_and_new_jumps_before_the_first_repaint() {
    let (_profile, mut workspace, id) = open_reader_fixture(THREE_PAGES);
    present(&mut workspace);
    jump(&mut workspace, 2);
    assert_eq!(present(&mut workspace), 2);

    workspace.park_reader();
    assert!(workspace.resume_tab(&id));
    assert_eq!(key(&mut workspace, KeyCode::Char('b')), 1);
    assert_eq!(key(&mut workspace, KeyCode::Char('f')), 2);
    assert_eq!(key(&mut workspace, KeyCode::Char('b')), 1);

    workspace.park_reader();
    assert!(workspace.resume_tab(&id));
    jump(&mut workspace, 3);
    assert_eq!(present(&mut workspace), 3);
    assert!(toolbar_control(&workspace, KeyCode::Char('f')).is_none());
    assert_eq!(key(&mut workspace, KeyCode::Char('b')), 1);
    assert_eq!(key(&mut workspace, KeyCode::Char('f')), 3);
}

#[test]
fn sections_controls_keep_the_tab_path_to_chat() {
    use crate::workspace::Focus;

    let (_profile, mut workspace, _) = open_reader_fixture(THREE_PAGES);
    present(&mut workspace);
    press(&mut workspace, KeyCode::Char('t'));
    assert!(wait_for_pdf(&mut workspace).contains("Sections"));

    press(&mut workspace, KeyCode::Tab);
    assert!(workspace.focus.get() == Focus::Assistant);
}

#[test]
fn sections_jump_to_individual_offsets_and_preserve_the_source_on_reflow() {
    let pdf = include_bytes!("../../../tests/fixtures/outline.pdf");
    let (_profile, mut workspace, _) = open_reader_fixture(pdf);
    present(&mut workspace);
    key(&mut workspace, KeyCode::Char('+'));
    key(&mut workspace, KeyCode::Down);
    let origin = workspace.active_document().unwrap().2;

    key(&mut workspace, KeyCode::Char('t'));
    let frame = wait_for_frame(&mut workspace, |frame| frame.contains("Overview"));
    assert!(frame.contains("Sections"));
    assert_eq!(workspace.active_document().unwrap().2, origin);

    key(&mut workspace, KeyCode::Right);
    assert_eq!(key(&mut workspace, KeyCode::Enter), 2);
    let first = workspace.active_document().unwrap().2;
    assert!(first.pdf_scroll_row > 0);

    key(&mut workspace, KeyCode::Down);
    assert_eq!(key(&mut workspace, KeyCode::Enter), 2);
    let second = workspace.active_document().unwrap().2;
    assert!(second.pdf_scroll_row > first.pdf_scroll_row);
    assert_eq!(key(&mut workspace, KeyCode::Char('b')), 2);
    assert_eq!(workspace.active_document().unwrap().2, first);
    assert_eq!(key(&mut workspace, KeyCode::Char('b')), 1);
    assert_eq!(workspace.active_document().unwrap().2, origin);
    assert_eq!(key(&mut workspace, KeyCode::Char('f')), 2);
    assert_eq!(workspace.active_document().unwrap().2, first);
}

#[test]
fn sections_without_bookmarks_keep_the_grid_available() {
    let (_profile, mut workspace, _) = open_reader_fixture(THREE_PAGES);
    present(&mut workspace);
    let click = MouseEventKind::Down(MouseButton::Left);
    let list = toolbar_control(&workspace, KeyCode::Char('t')).unwrap();
    mouse(&mut workspace, list, click, KeyModifiers::NONE);
    wait_for_frame(&mut workspace, |frame| frame.contains("No sections"));

    let close = reader_symbol(&workspace, "×");
    mouse(&mut workspace, close, click, KeyModifiers::NONE);
    assert!(wait_for_pdf(&mut workspace).contains("Pages"));
    key(&mut workspace, KeyCode::Tab);
    assert_eq!(key(&mut workspace, KeyCode::Down), 2);
}

#[test]
fn sections_follow_horizontal_destinations_through_history() {
    let pdf = include_bytes!("../../../tests/fixtures/outline.pdf");
    let (_profile, mut workspace, _) = open_reader_fixture(pdf);
    present(&mut workspace);
    for code in [KeyCode::Char('+'), KeyCode::Char('+'), KeyCode::Char('t')] {
        key(&mut workspace, code);
    }
    wait_for_frame(&mut workspace, |frame| frame.contains("References"));
    key(&mut workspace, KeyCode::Left);

    let current_title = |workspace: &Workspace, title: &str| {
        let mut terminal = Terminal::new(TestBackend::new(WIDTH, HEIGHT)).unwrap();
        terminal.draw(|frame| workspace.draw(frame)).unwrap();
        let buffer = terminal.backend().buffer();
        let highlighted = buffer
            .area
            .positions()
            .filter(|&point| {
                let cell = &buffer[point];
                cell.fg == crate::theme::ACCENT
                    && cell.modifier.contains(ratatui::style::Modifier::BOLD)
            })
            .map(|point| buffer[point].symbol())
            .collect::<String>();
        assert!(highlighted.contains(title), "{highlighted}");
    };
    key(&mut workspace, KeyCode::Down);
    assert_eq!(key(&mut workspace, KeyCode::Enter), 3);
    current_title(&workspace, "References");
    let left = workspace.graphics.borrow().displayed_anchor().unwrap();

    key(&mut workspace, KeyCode::Down);
    assert_eq!(key(&mut workspace, KeyCode::Enter), 3);
    current_title(&workspace, "Appendix");
    let right = workspace.graphics.borrow().displayed_anchor().unwrap();
    assert!(!workspace.graphics.borrow().at_anchor(&left));

    key(&mut workspace, KeyCode::Char('b'));
    current_title(&workspace, "References");
    assert!(workspace.graphics.borrow().at_anchor(&left));

    key(&mut workspace, KeyCode::Char('f'));
    current_title(&workspace, "Appendix");
    assert!(workspace.graphics.borrow().at_anchor(&right));
}

#[test]
fn sections_mouse_disclosure_and_history_survive_tab_and_width_changes() {
    let pdf = include_bytes!("../../../tests/fixtures/outline.pdf");
    let (_profile, mut workspace, id) = open_reader_fixture(pdf);
    present(&mut workspace);
    key(&mut workspace, KeyCode::Char('+'));
    key(&mut workspace, KeyCode::Char(']'));
    key(&mut workspace, KeyCode::Down);
    let source = workspace.graphics.borrow().displayed_anchor().unwrap();

    let click = |workspace: &mut Workspace, point| {
        mouse(
            workspace,
            point,
            MouseEventKind::Down(MouseButton::Left),
            KeyModifiers::NONE,
        );
        present(workspace)
    };
    let list = toolbar_control(&workspace, KeyCode::Char('t')).unwrap();
    click(&mut workspace, list);
    let frame = render(&workspace);
    let overview = frame
        .lines()
        .position(|line| line.contains("Overview"))
        .unwrap();
    let arrow = Position::new(2, overview as u16);
    assert_eq!(click(&mut workspace, arrow), 1);
    assert!(!render(&workspace).contains("Findings"));
    assert_eq!(click(&mut workspace, arrow), 1);
    let title_point = |workspace: &Workspace, title: &str| {
        let frame = render(workspace);
        let row = frame.lines().position(|line| line.contains(title)).unwrap();
        Position::new(arrow.x + 5, row as u16)
    };

    let child = title_point(&workspace, "Findings");
    let backdrop = |workspace: &Workspace| {
        let mut terminal = Terminal::new(TestBackend::new(WIDTH, HEIGHT)).unwrap();
        terminal.draw(|frame| workspace.draw(frame)).unwrap();
        terminal.backend().buffer()[child].bg
    };
    let resting = backdrop(&workspace);
    mouse(
        &mut workspace,
        child,
        MouseEventKind::Moved,
        KeyModifiers::NONE,
    );
    assert_ne!(backdrop(&workspace), resting);
    assert_eq!(workspace.active_document().unwrap().2, source.position);
    assert!(workspace.focus.get() == crate::workspace::Focus::Content);

    mouse(
        &mut workspace,
        Position::new(0, 0),
        MouseEventKind::Moved,
        KeyModifiers::NONE,
    );
    assert_eq!(backdrop(&workspace), resting);

    assert_eq!(click(&mut workspace, child), 2);
    let target = workspace.active_document().unwrap().2;
    assert_eq!(target.pdf_scroll_row, 450_000);
    workspace.park_reader();
    assert!(workspace.resume_tab(&id));
    present_at(&mut workspace, 58, HEIGHT);
    assert!(wait_for_pdf(&mut workspace).contains("Findings"));
    assert_eq!(workspace.active_document().unwrap().2, target);

    assert_eq!(key(&mut workspace, KeyCode::Char('b')), 1);
    let broken = title_point(&workspace, "Broken");
    assert_eq!(click(&mut workspace, broken), 1);
    let close = reader_symbol(&workspace, "×");
    click(&mut workspace, close);
    // Parking retires the terminal image IDs. Compare the source and both axes.
    assert_eq!(workspace.active_document().unwrap().2, source.position);
    assert!(workspace.graphics.borrow().at_anchor(&source));
    assert_eq!(key(&mut workspace, KeyCode::Char('f')), 2);
    assert_eq!(workspace.active_document().unwrap().2, target);
}

#[test]
fn replacing_a_document_drops_its_pending_sections() {
    let pdf = include_bytes!("../../../tests/fixtures/outline.pdf");
    let (_first, mut workspace, _) = open_reader_fixture(pdf);
    let (_second, mut replacement, _) = open_reader_fixture(THREE_PAGES);
    present(&mut workspace);
    present(&mut replacement);
    let document = replacement.active_document().unwrap().1.clone();

    let click = MouseEventKind::Down(MouseButton::Left);
    let list = toolbar_control(&workspace, KeyCode::Char('t')).unwrap();
    mouse(&mut workspace, list, click, KeyModifiers::NONE);
    thread::sleep(Duration::from_millis(180));
    assert!(render(&workspace).contains("Loading…"));
    let reader = workspace.reader.as_mut().unwrap();
    reader.finish_open(Ok(document), ReadingPosition::default());
    assert!(wait_for_pdf(&mut workspace).contains("Pages"));

    mouse(&mut workspace, list, click, KeyModifiers::NONE);
    let frame = wait_for_frame(&mut workspace, |frame| frame.contains("No sections"));
    assert!(!frame.contains("Overview"));
}

#[test]
fn sections_cover_pages_below_a_fixed_toolbar_and_filter_nested_titles() {
    let pdf = include_bytes!("../../../tests/fixtures/outline.pdf");
    let (_profile, mut workspace, _) = open_reader_fixture(pdf);
    present(&mut workspace);
    let toggle = KeyCode::Char('t');
    let button = toolbar_control(&workspace, toggle).unwrap();
    let origin = workspace.graphics.borrow().displayed_anchor().unwrap();
    let original = raster_cells(&workspace);
    click_toolbar(&mut workspace, toggle);
    let frame = wait_for_frame(&mut workspace, |frame| frame.contains("Findings"));
    assert!(!frame.contains("Pages"));
    assert_eq!(toolbar_control(&workspace, toggle), Some(button));
    assert_eq!(reader_symbol(&workspace, "×").y, button.y);
    assert!(
        frame
            .lines()
            .nth(button.y as usize)
            .unwrap()
            .contains("Filter sections")
    );
    assert!(frame.contains("PAPER"));
    assert_eq!(raster_cells(&workspace), original);
    let layout = workspace.workspace_layout(Rect::new(0, 0, WIDTH, HEIGHT));
    let reader_rows = frame
        .lines()
        .skip(layout.paper.y.into())
        .take(layout.paper.height.into());
    assert!(
        !reader_rows.clone().any(|line| line.contains("LIBRARY")),
        "{frame}"
    );
    assert!(reader_rows.clone().next().unwrap().contains("┌──"));
    assert!(workspace.graphics.borrow().at_anchor(&origin));

    press(&mut workspace, KeyCode::Char('/'));
    press(&mut workspace, KeyCode::Char('q'));
    assert!(render(&workspace).contains("No matching sections"));
    press(&mut workspace, KeyCode::Backspace);
    assert!(workspace.accepts_paste());
    workspace.handle_paste("FiNd".to_owned());
    let filtered = render(&workspace);
    assert!(filtered.contains("Findings"));
    assert!(!filtered.contains("Overview"));
    assert_eq!(key(&mut workspace, KeyCode::Enter), 2);
    assert!(render(&workspace).contains("FiNd"));

    key(&mut workspace, KeyCode::Esc);
    assert!(render(&workspace).contains("Pages"));
    key(&mut workspace, KeyCode::Char('p'));
    key(&mut workspace, toggle);
    assert!(render(&workspace).contains("Findings"));
    click_toolbar(&mut workspace, toggle);
    assert!(!wait_for_pdf(&mut workspace).contains("Pages"));

    key(&mut workspace, toggle);
    click_toolbar(&mut workspace, KeyCode::Char('p'));
    assert!(wait_for_pdf(&mut workspace).contains("Pages"));
}

#[test]
fn tab_commits_the_sections_filter_and_moves_to_chat() {
    let pdf = include_bytes!("../../../tests/fixtures/outline.pdf");
    let (_profile, mut workspace, _) = open_reader_fixture(pdf);
    present(&mut workspace);
    key(&mut workspace, KeyCode::Char('t'));
    press(&mut workspace, KeyCode::Char('/'));
    workspace.handle_paste("FiNd".to_owned());
    press(&mut workspace, KeyCode::Tab);

    assert!(workspace.focus.get() == crate::workspace::Focus::Assistant);
    assert!(render(&workspace).contains("FiNd"));
}

#[test]
fn compact_highlight_palette_stays_above_sections() {
    let (_profile, mut workspace, _) = open_reader_fixture(THREE_PAGES);
    present(&mut workspace);
    key(&mut workspace, KeyCode::Char('t'));
    let mut terminal = Terminal::new(TestBackend::new(32, HEIGHT)).unwrap();
    terminal.draw(|frame| workspace.draw(frame)).unwrap();
    press(&mut workspace, KeyCode::Char('c'));
    terminal.draw(|frame| workspace.draw(frame)).unwrap();
    assert!(terminal.backend().to_string().contains("Yellow"));
}

#[test]
fn releasing_a_pdf_drag_over_sections_ends_the_selection() {
    let (_profile, mut workspace, _) = open_graphics_fixture();
    present(&mut workspace);
    key(&mut workspace, KeyCode::Char('t'));
    let mut terminal = Terminal::new(TestBackend::new(WIDTH, HEIGHT)).unwrap();
    terminal.draw(|frame| workspace.draw(frame)).unwrap();
    let buffer = terminal.backend().buffer();
    let point = buffer
        .area
        .positions()
        .find(|&point| buffer[point].symbol().contains(IMAGE_CELL))
        .unwrap();
    let end = Position::new(4, point.y + 2);

    mouse(
        &mut workspace,
        point,
        MouseEventKind::Down(MouseButton::Left),
        KeyModifiers::NONE,
    );
    assert!(workspace.graphics.get_mut().drag_to(point));
    mouse(
        &mut workspace,
        end,
        MouseEventKind::Up(MouseButton::Left),
        KeyModifiers::NONE,
    );
    assert!(!workspace.graphics.get_mut().drag_to(point));
}

#[test]
fn section_filter_yields_to_settings_and_sidebar_navigation() {
    use crate::workspace::Focus;

    let pdf = include_bytes!("../../../tests/fixtures/outline.pdf");
    let (_profile, mut workspace, _) = open_reader_fixture(pdf);
    workspace.wide_tree_visible = true;
    present(&mut workspace);
    let anchor = workspace.graphics.borrow().displayed_anchor().unwrap();
    key(&mut workspace, KeyCode::Char('t'));
    press(&mut workspace, KeyCode::Char('/'));
    workspace.handle_paste("FiNd".to_owned());
    assert!(render(&workspace).contains("FiNd"));

    let prefix = KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL);
    let _ = workspace.handle_key(prefix);
    press(&mut workspace, KeyCode::Char('s'));
    assert!(workspace.settings.is_some());
    assert!(!workspace.prefix.armed);
    press(&mut workspace, KeyCode::Esc);
    assert!(!render(&workspace).contains("FiNds"));

    press(&mut workspace, KeyCode::BackTab);
    assert!(workspace.focus.get() == Focus::Navigation);
    press(&mut workspace, KeyCode::Down);
    let sidebar = render(&workspace);
    assert!(sidebar.contains("Reading queue"));
    assert!(!sidebar.contains("FiNd"));

    press(&mut workspace, KeyCode::Tab);
    assert!(workspace.focus.get() == Focus::Content);
    assert!(wait_for_pdf(&mut workspace).contains("FiNd"));
    assert!(workspace.graphics.borrow().at_anchor(&anchor));
}

fn searchable_link_reader() -> (tempfile::TempDir, Workspace) {
    let pdf = crate::pdf::link_fixture("app/tests/fixtures/searchable-link.js");
    let (profile, mut workspace, _) = open_reader_fixture(&pdf);
    assert_eq!(present(&mut workspace), 1);
    press(&mut workspace, KeyCode::Char('/'));
    workspace.poll();
    render(&workspace);
    workspace.record_pdf_presentation();
    (profile, workspace)
}

#[derive(Clone, Copy)]
enum FindDelivery {
    EveryEvent,
    HeldUntilFocus,
}

fn check_find_escape(delivery: FindDelivery, focus_link: bool) {
    let (_profile, mut workspace) = searchable_link_reader();
    let redraw = |workspace: &mut Workspace| {
        if matches!(delivery, FindDelivery::EveryEvent) {
            workspace.poll();
        }
        render(workspace);
        workspace.record_pdf_presentation();
    };

    assert!(workspace.handle_paste("the".to_owned()));
    redraw(&mut workspace);
    press(&mut workspace, KeyCode::Enter);
    redraw(&mut workspace);
    press(&mut workspace, KeyCode::Char('n'));
    redraw(&mut workspace);

    if matches!(delivery, FindDelivery::HeldUntilFocus) {
        let reader = workspace.reader.as_ref().unwrap();
        assert_eq!(reader.position.page, 1);
        assert!(reader.search.borrow().as_ref().unwrap().has_request());
        assert!(
            workspace
                .graphics
                .borrow()
                .presented_request(reader.position)
        );
    }

    if focus_link {
        press(&mut workspace, KeyCode::Char('v'));
        if matches!(delivery, FindDelivery::HeldUntilFocus) {
            assert!(workspace.graphics.borrow().has_link_focus());
        }
        redraw(&mut workspace);
    }

    wait_for_frame(&mut workspace, |frame| frame.contains("2 / 2"));
    workspace.record_pdf_presentation();
    let reader = workspace.reader.as_ref().unwrap();
    assert_eq!(reader.position.page, 3);
    assert!(
        workspace
            .graphics
            .borrow()
            .presented_request(reader.position)
    );
    assert!(reader.search.borrow().is_some());
    assert!(!workspace.graphics.borrow().has_link_focus());

    assert_eq!(key(&mut workspace, KeyCode::Esc), 3);
    assert!(workspace.reader.as_ref().unwrap().search.borrow().is_none());
}

#[test]
fn internal_links_find_reveal_drops_offscreen_focus_on_event_redraw() {
    check_find_escape(FindDelivery::EveryEvent, true);
}

#[test]
fn internal_links_find_reveal_drops_focus_acquired_while_pending() {
    check_find_escape(FindDelivery::HeldUntilFocus, true);
}

#[test]
fn internal_links_find_escape_without_link_focus_clears_the_search() {
    check_find_escape(FindDelivery::HeldUntilFocus, false);
}

#[test]
fn internal_links_visible_focus_takes_escape_before_submitted_find() {
    let (_profile, mut workspace) = searchable_link_reader();
    assert!(workspace.handle_paste("missing phrase".to_owned()));
    press(&mut workspace, KeyCode::Enter);
    wait_for_frame(&mut workspace, |frame| frame.contains("No matches"));
    workspace.record_pdf_presentation();

    assert_eq!(key(&mut workspace, KeyCode::Char('v')), 1);
    assert!(workspace.graphics.borrow().has_link_focus());
    assert_eq!(key(&mut workspace, KeyCode::Esc), 1);
    assert!(!workspace.graphics.borrow().has_link_focus());
    assert!(workspace.reader.as_ref().unwrap().search.borrow().is_some());

    assert_eq!(key(&mut workspace, KeyCode::Esc), 1);
    assert!(workspace.reader.as_ref().unwrap().search.borrow().is_none());
}

#[test]
fn internal_links_handle_keys_before_the_focus_outline_is_ready() {
    for next in [KeyCode::Esc, KeyCode::Enter, KeyCode::Char('v')] {
        let (_profile, mut workspace, _) =
            open_reader_fixture(&crate::pdf::internal_link_fixture());
        present(&mut workspace);
        let origin = workspace.graphics.borrow().displayed_anchor().unwrap();
        let requested = workspace.active_document().unwrap().2;

        press(&mut workspace, KeyCode::Char('v'));
        render(&workspace);
        assert!(!workspace.graphics.borrow().presented_request(requested));

        press(&mut workspace, next);
        if next == KeyCode::Esc {
            assert_eq!(present(&mut workspace), 1);
            assert!(!workspace.graphics.borrow().has_link_focus());
            continue;
        }

        if next == KeyCode::Enter {
            assert_eq!(present(&mut workspace), 2);
        } else {
            assert_eq!(key(&mut workspace, KeyCode::Enter), 1);
            assert!(workspace.active_document().unwrap().2.pdf_scroll_row > 0);
        }
        assert_eq!(key(&mut workspace, KeyCode::Char('b')), 1);
        assert!(workspace.graphics.borrow().at_anchor(&origin));
    }
}

const TALL_HEIGHT: u16 = 50;

fn focus_before_shrink(page: usize) -> (tempfile::TempDir, Workspace) {
    let (profile, mut workspace, _) = open_reader_fixture(&crate::pdf::internal_link_fixture());
    workspace.zoom = Some(crate::workspace::Focus::Content);
    present(&mut workspace);

    // Page two's return link is near the bottom. Page one's citation stays at the top.
    if page != 1 {
        jump(&mut workspace, page);
    }
    present_at(&mut workspace, WIDTH, TALL_HEIGHT);
    press(&mut workspace, KeyCode::Char('v'));
    assert!(workspace.graphics.borrow().has_link_focus());
    (profile, workspace)
}

fn assert_first_shrink_footer(workspace: &Workspace, expected_escape: &str) {
    use crate::workspace::view::{StatusCommand, status_command};

    // A second draw would rebuild the footer from the already reconciled focus.
    let mut terminal = Terminal::new(TestBackend::new(WIDTH, HEIGHT)).unwrap();
    terminal.draw(|frame| workspace.draw(frame)).unwrap();
    let buffer = terminal.backend().buffer();

    let mut layout = workspace.workspace_layout(Rect::new(0, 0, WIDTH, HEIGHT));
    let mut escape = String::new();
    let mut actions = String::new();
    for point in layout.paper.positions() {
        match status_command(&mut layout, workspace, point) {
            Some(StatusCommand::Key(KeyCode::Esc)) => escape.push_str(buffer[point].symbol()),
            Some(StatusCommand::Actions) => actions.push_str(buffer[point].symbol()),
            _ => {}
        }
    }

    assert_eq!(escape.trim(), expected_escape);
    assert_eq!(actions.trim(), "a  Actions");
}

#[test]
fn internal_links_shrink_clips_pending_focus_before_escape_or_enter() {
    for next in [KeyCode::Esc, KeyCode::Enter] {
        let (_profile, mut workspace) = focus_before_shrink(2);
        let requested = workspace.active_document().unwrap().2;
        assert_first_shrink_footer(&workspace, "Esc  Back");
        assert!(!workspace.graphics.borrow().presented_request(requested));
        workspace.record_pdf_presentation();
        assert!(!workspace.graphics.borrow().has_link_focus());

        press(&mut workspace, next);
        if next == KeyCode::Esc {
            assert!(workspace.reader.is_none());
        } else {
            assert_eq!(present(&mut workspace), 2);
        }
    }
}

#[test]
fn internal_links_shrink_drops_a_painted_link_outside_the_new_view() {
    let (_profile, mut workspace) = focus_before_shrink(2);
    present_at(&mut workspace, WIDTH, TALL_HEIGHT);
    assert!(workspace.graphics.borrow().has_link_focus());

    assert_first_shrink_footer(&workspace, "Esc  Back");
    let settled = wait_for_pdf(&mut workspace);
    assert!(settled.contains("Esc  Back"));
    assert!(!settled.contains("Esc  Clear"));
    workspace.record_pdf_presentation();
    assert_eq!(workspace.reader.as_ref().unwrap().position.page, 2);
    assert!(!workspace.graphics.borrow().has_link_focus());
    press(&mut workspace, KeyCode::Esc);
    assert!(workspace.reader.is_none());
}

#[test]
fn internal_links_shrink_keeps_a_visible_link_actionable_during_redraw() {
    for next in [KeyCode::Esc, KeyCode::Enter] {
        let (_profile, mut workspace) = focus_before_shrink(1);
        assert_first_shrink_footer(&workspace, "Esc  Clear");
        workspace.record_pdf_presentation();
        assert!(workspace.graphics.borrow().has_link_focus());

        let expected = if next == KeyCode::Esc { 1 } else { 2 };
        assert_eq!(key(&mut workspace, next), expected);
        assert!(!workspace.graphics.borrow().has_link_focus());
    }
}

#[test]
fn internal_links_footer_clears_focus_before_leaving_the_reader() {
    let (_profile, mut workspace, _) = open_reader_fixture(&crate::pdf::internal_link_fixture());
    present(&mut workspace);
    key(&mut workspace, KeyCode::Char('v'));
    click_pdf_footer_escape(&mut workspace, "Esc  Clear");
    assert_eq!(present(&mut workspace), 1);
    assert!(!workspace.graphics.borrow().has_link_focus());

    click_pdf_footer_escape(&mut workspace, "Esc  Back");
    assert!(workspace.reader.is_none());
}

#[test]
fn internal_links_ignore_hidden_and_no_view_clicks_beside_a_visible_link() {
    let (_profile, mut workspace, _) = open_reader_fixture(&crate::pdf::internal_link_fixture());
    present(&mut workspace);
    let origin = workspace.graphics.borrow().displayed_anchor().unwrap();
    let mut terminal = Terminal::new(TestBackend::new(WIDTH, HEIGHT)).unwrap();
    terminal.draw(|frame| workspace.draw(frame)).unwrap();
    let buffer = terminal.backend().buffer();
    let mut cells = buffer
        .area
        .positions()
        .filter(|&point| buffer[point].symbol().contains(IMAGE_CELL));
    let first = cells.next().unwrap();
    let width = 1 + cells.take_while(|point| point.y == first.y).count() as u16;

    let click = |workspace: &mut Workspace, x: u16| {
        let point = Position::new(first.x + x * width / 240, first.y + 1);
        let down = MouseEventKind::Down(MouseButton::Left);
        let up = MouseEventKind::Up(MouseButton::Left);
        mouse(workspace, point, down, KeyModifiers::NONE);
        mouse(workspace, point, up, KeyModifiers::NONE);
        assert_eq!(present(workspace), 1);
    };

    for x in [170, 210] {
        click(&mut workspace, x);
        assert!(workspace.graphics.borrow().at_anchor(&origin));
    }

    click(&mut workspace, 140);
    assert!(workspace.active_document().unwrap().2.pdf_scroll_row > 0);
    key(&mut workspace, KeyCode::Char('b'));
    assert!(workspace.graphics.borrow().at_anchor(&origin));
}

#[test]
fn internal_links_keep_each_keyboard_stop_and_restore_the_view() {
    let (_profile, mut workspace, _) = open_reader_fixture(&crate::pdf::internal_link_fixture());
    present(&mut workspace);
    let origin = raster_cells(&workspace);
    key(&mut workspace, KeyCode::Char('v'));
    assert_ne!(raster_cells(&workspace), origin);
    key(&mut workspace, KeyCode::Esc);
    assert_eq!(raster_cells(&workspace), origin);

    key(&mut workspace, KeyCode::Char('v'));
    assert_eq!(key(&mut workspace, KeyCode::Enter), 2);
    let destination = workspace.active_document().unwrap().2;
    assert!(destination.pdf_scroll_row > 0);
    key(&mut workspace, KeyCode::Char('v'));
    assert_eq!(key(&mut workspace, KeyCode::Enter), 1);

    assert_eq!(key(&mut workspace, KeyCode::Char('b')), 2);
    assert_eq!(workspace.active_document().unwrap().2, destination);
    assert_eq!(key(&mut workspace, KeyCode::Char('b')), 1);
    assert_eq!(raster_cells(&workspace), origin);
    assert_eq!(key(&mut workspace, KeyCode::Char('f')), 2);
    assert_eq!(key(&mut workspace, KeyCode::Char('f')), 1);
}

#[test]
fn internal_links_distinguish_clicks_from_drags_on_zoomed_scrolled_pages() {
    let (_profile, mut workspace, _) = open_reader_fixture(&crate::pdf::internal_link_fixture());
    present(&mut workspace);
    key(&mut workspace, KeyCode::Char('+'));
    key(&mut workspace, KeyCode::Down);
    let origin = workspace.graphics.borrow().displayed_anchor().unwrap();

    let mut terminal = Terminal::new(TestBackend::new(WIDTH, HEIGHT)).unwrap();
    terminal.draw(|frame| workspace.draw(frame)).unwrap();
    let buffer = terminal.backend().buffer();
    let first = buffer
        .area
        .positions()
        .find(|&point| buffer[point].symbol().contains(IMAGE_CELL))
        .unwrap();
    let citation = Position::new(first.x + 6, first.y + 1);
    let away = Position::new(citation.x + 12, citation.y + 3);
    let down = MouseEventKind::Down(MouseButton::Left);
    let drag = MouseEventKind::Drag(MouseButton::Left);
    let up = MouseEventKind::Up(MouseButton::Left);

    mouse(&mut workspace, citation, down, KeyModifiers::SHIFT);
    mouse(&mut workspace, citation, up, KeyModifiers::NONE);
    assert_eq!(present(&mut workspace), 1);

    mouse(&mut workspace, citation, down, KeyModifiers::NONE);
    mouse(&mut workspace, away, drag, KeyModifiers::NONE);
    mouse(&mut workspace, citation, up, KeyModifiers::NONE);
    assert_eq!(present(&mut workspace), 1);

    mouse(&mut workspace, citation, down, KeyModifiers::NONE);
    assert_eq!(present(&mut workspace), 1);
    mouse(&mut workspace, citation, up, KeyModifiers::NONE);
    assert_eq!(present(&mut workspace), 2);
    assert_eq!(key(&mut workspace, KeyCode::Char('b')), 1);
    assert!(workspace.graphics.borrow().at_anchor(&origin));
}

#[test]
fn internal_links_can_jump_within_one_page() {
    let (_profile, mut workspace, _) = open_reader_fixture(&crate::pdf::internal_link_fixture());
    present(&mut workspace);
    let origin = workspace.graphics.borrow().displayed_anchor().unwrap();
    key(&mut workspace, KeyCode::Char('V'));
    assert_eq!(key(&mut workspace, KeyCode::Enter), 1);
    let target = workspace.graphics.borrow().displayed_anchor().unwrap();
    assert!(target.position.pdf_scroll_row > 0);

    key(&mut workspace, KeyCode::Char('b'));
    assert!(workspace.graphics.borrow().at_anchor(&origin));
    key(&mut workspace, KeyCode::Char('f'));
    assert!(workspace.graphics.borrow().at_anchor(&target));
}

#[test]
fn internal_links_preserve_forward_on_failed_render_and_branch_after_retry() {
    let (_profile, mut workspace, _) = open_reader_fixture(&crate::pdf::internal_link_fixture());
    present(&mut workspace);
    jump(&mut workspace, 3);
    present(&mut workspace);
    assert_eq!(key(&mut workspace, KeyCode::Char('b')), 1);

    key(&mut workspace, KeyCode::Char('v'));
    workspace.graphics.get_mut().fail_page_for_test(2);
    press(&mut workspace, KeyCode::Enter);
    assert!(render(&workspace).contains("Retry"));
    workspace.record_pdf_presentation();
    assert_eq!(key(&mut workspace, KeyCode::Char('f')), 3);
    assert_eq!(key(&mut workspace, KeyCode::Char('b')), 1);

    key(&mut workspace, KeyCode::Char('v'));
    workspace.graphics.get_mut().fail_page_for_test(2);
    press(&mut workspace, KeyCode::Enter);
    assert!(render(&workspace).contains("Retry"));
    workspace.record_pdf_presentation();
    assert_eq!(key(&mut workspace, KeyCode::Char('r')), 2);
    assert_eq!(key(&mut workspace, KeyCode::Char('f')), 2);
    assert_eq!(key(&mut workspace, KeyCode::Char('b')), 1);
}

fn focused_mark(workspace: &Workspace) -> Option<usize> {
    workspace.graphics.borrow().focused_mark_for_test()
}

fn annotation_tab(workspace: &Workspace) -> Position {
    let frame = render(workspace);
    let row = frame.lines().position(|line| line.contains("Annotations"));
    Position::new(13, row.unwrap_or_else(|| panic!("{frame}")) as u16)
}

fn drawer_click(workspace: &mut Workspace, point: Position) {
    mouse(
        workspace,
        point,
        MouseEventKind::Down(MouseButton::Left),
        KeyModifiers::NONE,
    );
}

#[test]
fn annotation_rows_jump_to_distinct_passages_and_restore_both_history_stops() {
    let (_profile, mut workspace, _) = open_reader_fixture(THREE_PAGES);
    present(&mut workspace);
    for (page, top) in [(3, 0.2), (2, 0.7), (2, 0.3)] {
        workspace.graphics.get_mut().save_mark_for_test(page, top);
    }

    key(&mut workspace, KeyCode::Char('t'));
    let tab = annotation_tab(&workspace);
    drawer_click(&mut workspace, tab);
    present(&mut workspace);
    assert_eq!(key(&mut workspace, KeyCode::Enter), 2);
    assert_eq!(focused_mark(&workspace), Some(0));

    drawer_click(&mut workspace, Position::new(5, tab.y + 3));
    assert_eq!(present(&mut workspace), 2);
    assert_eq!(focused_mark(&workspace), Some(1));
    key(&mut workspace, KeyCode::Char('b'));
    assert_eq!(focused_mark(&workspace), Some(0));
    assert_eq!(key(&mut workspace, KeyCode::Char('b')), 1);
    assert_eq!(key(&mut workspace, KeyCode::Char('f')), 2);
    assert_eq!(focused_mark(&workspace), Some(0));
    key(&mut workspace, KeyCode::Char('f'));
    assert_eq!(focused_mark(&workspace), Some(1));
}

#[test]
fn compact_annotation_jumps_uncover_the_passage_for_enter_and_click() {
    const WIDTH: u16 = 58;

    for click in [false, true] {
        let (_profile, mut workspace, _) = open_reader_fixture(THREE_PAGES);
        present(&mut workspace);
        workspace.wide_tree_visible = false;
        workspace.pane_sizes.pages_visible = false;
        present_at(&mut workspace, WIDTH, HEIGHT);
        workspace.graphics.get_mut().save_mark_for_test(2, 0.3);
        press(&mut workspace, KeyCode::Char('A'));
        present_at(&mut workspace, WIDTH, HEIGHT);

        let mut terminal = Terminal::new(TestBackend::new(WIDTH, HEIGHT)).unwrap();
        terminal.draw(|frame| workspace.draw(frame)).unwrap();
        let frame = terminal.backend().to_string();
        if click {
            let header = frame
                .lines()
                .position(|row| row.contains("EXCERPT"))
                .unwrap();
            let event = MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: 5,
                row: header as u16 + 1,
                modifiers: KeyModifiers::NONE,
            };
            workspace.handle_mouse(event, Rect::new(0, 0, WIDTH, HEIGHT));
        } else {
            press(&mut workspace, KeyCode::Enter);
        }

        present_at(&mut workspace, WIDTH, HEIGHT);
        assert_eq!(focused_mark(&workspace), Some(0), "click={click}\n{frame}");
        assert!(workspace.graphics.borrow().focused_mark_visible_for_test());

        press(&mut workspace, KeyCode::Char('b'));
        present_at(&mut workspace, WIDTH, HEIGHT);
        assert_eq!(workspace.reader.as_ref().unwrap().position.page, 1);
        assert_eq!(focused_mark(&workspace), None);

        press(&mut workspace, KeyCode::Char('A'));
        present_at(&mut workspace, WIDTH, HEIGHT);
        press(&mut workspace, KeyCode::Char('f'));
        present_at(&mut workspace, WIDTH, HEIGHT);
        assert_eq!(workspace.reader.as_ref().unwrap().position.page, 2);
        assert_eq!(focused_mark(&workspace), Some(0), "click={click}\n{frame}");
        assert!(workspace.graphics.borrow().focused_mark_visible_for_test());
    }
}

#[test]
fn annotation_rows_reject_deleted_passages_before_repaint() {
    let (_profile, mut workspace, _) = open_reader_fixture(THREE_PAGES);
    present(&mut workspace);
    workspace.graphics.get_mut().save_mark_for_test(3, 0.2);
    key(&mut workspace, KeyCode::Char('A'));
    let tab = annotation_tab(&workspace);

    workspace.graphics.get_mut().clear_highlights();
    press(&mut workspace, KeyCode::Enter);
    drawer_click(&mut workspace, Position::new(5, tab.y + 2));
    assert_eq!(present(&mut workspace), 1);
    assert!(render(&workspace).contains("No annotations"));
    assert_eq!(key(&mut workspace, KeyCode::Enter), 1);
    assert_eq!(key(&mut workspace, KeyCode::Char('b')), 1);
}

#[test]
fn annotations_shortcut_dismisses_the_palette_before_enter() {
    for shortcut in [
        KeyEvent::new(KeyCode::Char('A'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('A'), KeyModifiers::SHIFT),
        KeyEvent::new(KeyCode::Char('a'), KeyModifiers::SHIFT),
    ] {
        let (_profile, mut workspace, _) = open_reader_fixture(THREE_PAGES);
        present(&mut workspace);
        workspace.graphics.get_mut().save_mark_for_test(2, 0.3);
        key(&mut workspace, KeyCode::Char('c'));
        assert!(workspace.graphics.borrow().palette.is_some());

        let _ = workspace.handle_key(shortcut);
        present(&mut workspace);
        assert!(workspace.graphics.borrow().palette.is_none());
        assert_eq!(key(&mut workspace, KeyCode::Enter), 2);
        assert_eq!(focused_mark(&workspace), Some(0));
        assert_eq!(workspace.graphics.borrow().saved_highlights().count(), 1);
    }
}

#[test]
fn shrinking_a_scrolled_annotation_list_keeps_the_enter_target_visible() {
    let (_profile, mut workspace, _) = open_reader_fixture(THREE_PAGES);
    present(&mut workspace);
    for i in 1..=28 {
        workspace
            .graphics
            .get_mut()
            .save_mark_for_test(2, i as f32 / 32.0);
    }
    workspace.graphics.get_mut().save_mark_for_test(3, 0.2);
    workspace.graphics.get_mut().save_mark_for_test(3, 0.6);

    key(&mut workspace, KeyCode::Char('A'));
    key(&mut workspace, KeyCode::End);
    let tab = annotation_tab(&workspace);
    mouse(
        &mut workspace,
        Position::new(5, tab.y + 2),
        MouseEventKind::ScrollUp,
        KeyModifiers::NONE,
    );
    present(&mut workspace);

    let mut terminal = Terminal::new(TestBackend::new(WIDTH, 14)).unwrap();
    terminal.draw(|frame| workspace.draw(frame)).unwrap();
    let buffer = terminal.backend().buffer();
    let selected = crate::theme::ThemeName::default().palette().hover;
    let target_visible = buffer
        .content
        .iter()
        .any(|cell| cell.symbol() == "3" && cell.bg == selected);
    assert!(target_visible);

    press(&mut workspace, KeyCode::Enter);
    assert_eq!(present(&mut workspace), 3);
    assert_eq!(focused_mark(&workspace), Some(28));
}

#[test]
fn annotations_scroll_in_a_compact_drawer_and_keep_selection_across_tabs() {
    let (_profile, mut workspace, id) = open_reader_fixture(THREE_PAGES);
    present(&mut workspace);
    for i in 1..=30 {
        workspace
            .graphics
            .get_mut()
            .save_mark_for_test(2, i as f32 / 32.0);
    }

    key(&mut workspace, KeyCode::Char('A'));
    press(&mut workspace, KeyCode::End);
    present_at(&mut workspace, 58, HEIGHT);
    press(&mut workspace, KeyCode::Up);
    present_at(&mut workspace, 58, HEIGHT);
    workspace.park_reader();
    workspace.resume_tab(&id);
    present(&mut workspace);
    key(&mut workspace, KeyCode::Char('t'));
    key(&mut workspace, KeyCode::Char('A'));
    assert_eq!(key(&mut workspace, KeyCode::Enter), 2);
    assert_eq!(focused_mark(&workspace), Some(28));

    key(&mut workspace, KeyCode::Home);
    let tab = annotation_tab(&workspace);
    mouse(
        &mut workspace,
        Position::new(5, tab.y + 2),
        MouseEventKind::ScrollDown,
        KeyModifiers::NONE,
    );
    present(&mut workspace);
    drawer_click(&mut workspace, Position::new(5, tab.y + 2));
    present(&mut workspace);
    assert!(focused_mark(&workspace).is_some_and(|index| index > 0 && index < 28));
}

#[test]
fn annotations_show_saved_text_and_preserve_sections_filter() {
    let (_profile, mut workspace, _) = open_graphics_fixture();
    present(&mut workspace);
    let select = KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT);
    let _ = workspace.handle_key(select);
    wait_for_frame(&mut workspace, |frame| frame.contains("Selected"));
    key(&mut workspace, KeyCode::Char('h'));

    key(&mut workspace, KeyCode::Char('t'));
    press(&mut workspace, KeyCode::Char('/'));
    press(&mut workspace, KeyCode::Char('a'));
    let tab = annotation_tab(&workspace);
    drawer_click(&mut workspace, tab);
    let frame = wait_for_pdf(&mut workspace);
    assert!(frame.contains("EXCERPT"), "{frame}");
    let page = frame
        .lines()
        .find_map(|line| line.split_once("Portrait page"));
    assert!(
        page.is_some_and(|(_, tail)| tail.trim_start().starts_with('1')),
        "{frame}"
    );

    drawer_click(&mut workspace, Position::new(3, tab.y));
    let sections = wait_for_pdf(&mut workspace);
    assert!(sections.contains("/ a"), "{sections}");
}

#[test]
fn annotations_are_scoped_to_the_active_paper() {
    let (profile, mut workspace, id) = open_graphics_fixture();
    present(&mut workspace);
    workspace.graphics.get_mut().save_mark_for_test(2, 0.3);
    key(&mut workspace, KeyCode::Char('A'));
    workspace.park_reader();

    let other = PaperId::new("2501.02345", NonZeroU32::MIN);
    let path = profile.path().join("pdf").join(format!("{other}.pdf"));
    fs::write(path, THREE_PAGES).unwrap();
    open_discovery_result(&mut workspace, test_paper(other));
    present(&mut workspace);
    let shortcut = KeyEvent::new(KeyCode::Char('A'), KeyModifiers::SHIFT);
    let _ = workspace.handle_key(shortcut);
    assert!(wait_for_pdf(&mut workspace).contains("No annotations"));
    assert_eq!(key(&mut workspace, KeyCode::Enter), 1);

    workspace.park_reader();
    assert!(workspace.resume_tab(&id));
    present(&mut workspace);
    key(&mut workspace, KeyCode::Tab);
    assert_eq!(key(&mut workspace, KeyCode::Enter), 2);
    assert_eq!(focused_mark(&workspace), Some(0));
}

#[test]
fn annotations_confirm_the_selected_highlight_in_graphics_and_text_views() {
    for text_view in [false, true] {
        let (profile, mut workspace, id) = open_reader_fixture(THREE_PAGES);
        present(&mut workspace);
        if text_view {
            *workspace.graphics.get_mut() = PageGraphics::plain_for_test();
            workspace
                .graphics
                .get_mut()
                .open_highlights(Some(&profile.path().join("library")), &id);
            wait_for_frame(&mut workspace, |screen| screen.contains("m PDF"));
        }

        workspace.graphics.get_mut().save_mark_for_test(1, 0.2);
        workspace.graphics.get_mut().save_mark_for_test(2, 0.4);
        press(&mut workspace, KeyCode::Char('A'));
        let drawer = wait_for_frame(&mut workspace, |frame| frame.contains("EXCERPT"));
        let header = drawer
            .lines()
            .position(|line| line.contains("EXCERPT"))
            .unwrap();

        mouse(
            &mut workspace,
            Position::new(5, header as u16 + 1),
            MouseEventKind::Down(MouseButton::Right),
            KeyModifiers::NONE,
        );
        assert!(render(&workspace).contains("Remove annotation?"));
        press(&mut workspace, KeyCode::Enter);
        assert_eq!(workspace.graphics.borrow().highlight_count(), 2);

        render(&workspace);
        press(&mut workspace, KeyCode::Down);
        press(&mut workspace, KeyCode::Char('T'));
        assert!(render(&workspace).contains("Remove annotation?"));
        press(&mut workspace, KeyCode::Esc);
        assert_eq!(workspace.graphics.borrow().highlight_count(), 2);

        press(&mut workspace, KeyCode::Char('T'));
        render(&workspace);
        press(&mut workspace, KeyCode::Right);
        press(&mut workspace, KeyCode::Enter);
        let graphics = workspace.graphics.borrow();
        assert_eq!(graphics.highlight_count(), 1);
        assert_eq!(graphics.saved_highlights().next().unwrap().page, 1);
    }
}
