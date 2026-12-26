use std::time::{Duration, Instant};

use didakt::workspace::Workspace;
use ratatui::{Terminal, backend::TestBackend};

const WAIT_FOR_WORKER: Duration = Duration::from_secs(5);
const POLL_INTERVAL: Duration = Duration::from_millis(5);

#[track_caller]
pub(super) fn wait_for_page(
    workspace: &mut Workspace,
    width: u16,
    height: u16,
    expected: &str,
) -> String {
    // The toolbar updates before the page paints. Neighbor prefetch and thumbnails
    // can keep running after the requested page is already on screen.
    wait_for_screen(workspace, width, height, expected, |workspace| {
        workspace
            .active_document()
            .is_some_and(|(_, _, position)| workspace.visible_pdf_page() == Some(position.page))
    })
}

#[track_caller]
pub(super) fn wait_for_screen(
    workspace: &mut Workspace,
    width: u16,
    height: u16,
    expected: &str,
    ready: impl Fn(&Workspace) -> bool,
) -> String {
    let deadline = Instant::now() + WAIT_FOR_WORKER;
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();

    loop {
        workspace.poll();
        terminal.draw(|frame| workspace.draw(frame)).unwrap();
        let screen = terminal.backend().to_string();
        if screen.contains(expected) && ready(workspace) {
            return screen;
        }

        assert!(
            Instant::now() < deadline,
            "Waiting for {expected:?}, visible PDF page {:?}, graphics pending {}:\n{screen}",
            workspace.visible_pdf_page(),
            workspace.pdf_graphics_pending(),
        );
        std::thread::sleep(POLL_INTERVAL);
    }
}
