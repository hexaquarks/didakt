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

fn present_compact(workspace: &mut Workspace) {
    let mut terminal = Terminal::new(TestBackend::new(58, HEIGHT)).unwrap();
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
    present_compact(&mut workspace);
    for direction in ['b', 'f', 'b'] {
        press(&mut workspace, KeyCode::Char(direction));
        present_compact(&mut workspace);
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
    assert!(frame.contains("󱞳  󱞷"));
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
    assert!(!workspace.graphics.borrow().at_anchor(left));

    key(&mut workspace, KeyCode::Char('b'));
    current_title(&workspace, "References");
    assert!(workspace.graphics.borrow().at_anchor(left));

    key(&mut workspace, KeyCode::Char('f'));
    current_title(&workspace, "Appendix");
    assert!(workspace.graphics.borrow().at_anchor(right));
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
    assert_eq!(click(&mut workspace, child), 2);
    let target = workspace.active_document().unwrap().2;
    assert_eq!(target.pdf_scroll_row, 450_000);
    workspace.park_reader();
    assert!(workspace.resume_tab(&id));
    present_compact(&mut workspace);
    assert!(wait_for_pdf(&mut workspace).contains("Findings"));
    assert_eq!(workspace.active_document().unwrap().2, target);

    assert_eq!(key(&mut workspace, KeyCode::Char('b')), 1);
    let broken = title_point(&workspace, "Broken");
    assert_eq!(click(&mut workspace, broken), 1);
    let close = reader_symbol(&workspace, "×");
    click(&mut workspace, close);
    // Parking retires the terminal image IDs. Compare the source and both axes.
    assert_eq!(workspace.active_document().unwrap().2, source.position);
    assert!(workspace.graphics.borrow().at_anchor(source));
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
    assert!(workspace.graphics.borrow().at_anchor(origin));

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
    assert!(workspace.graphics.borrow().at_anchor(anchor));
}
