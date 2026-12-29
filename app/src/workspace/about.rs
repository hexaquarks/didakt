use std::{cell::Cell, io, thread::JoinHandle};

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{
    Frame,
    layout::{Constraint, Position, Rect},
    text::Line,
};

use super::confirmation::draw_button;
use crate::theme;

const DIALOG_WIDTH: u16 = 46;
const DIALOG_HEIGHT: u16 = 8;
const BUTTON_PADDING: u16 = 4;
const PROJECT: &str = env!("CARGO_PKG_HOMEPAGE");
const VERSION: &str = concat!("Didakt ", env!("CARGO_PKG_VERSION"));
const LINK: &str = "View on GitHub";
const CLOSE: &str = "Close";

#[derive(Default)]
pub(super) struct Dialog {
    link_focused: bool,
    area: Cell<Rect>,
    link: Cell<Rect>,
    close: Cell<Rect>,
    launch: Option<JoinHandle<io::Result<()>>>,
    failed: bool,
    #[cfg(test)]
    opened: Option<&'static str>,
}

impl Dialog {
    pub(super) fn poll(&mut self) -> bool {
        if !self.launch.as_ref().is_some_and(JoinHandle::is_finished) {
            return false;
        }

        let launch = self.launch.take().expect("finished project link");
        self.failed = !matches!(launch.join(), Ok(Ok(())));
        true
    }

    fn open_project(&mut self) {
        if self.launch.is_none() && !self.link.get().is_empty() {
            self.failed = false;
            #[cfg(not(test))]
            {
                self.launch = Some(open::that_in_background(PROJECT));
            }
            #[cfg(test)]
            {
                self.opened = Some(PROJECT);
            }
        }
    }

    pub(super) fn key(&mut self, key: KeyEvent) -> bool {
        match key.code {
            KeyCode::Esc => return true,
            KeyCode::Left => self.link_focused = !self.link.get().is_empty(),
            KeyCode::Right => self.link_focused = false,
            KeyCode::Tab | KeyCode::BackTab => {
                self.link_focused = !self.link_focused && !self.link.get().is_empty();
            }
            KeyCode::Enter if key.kind == KeyEventKind::Press && key.modifiers.is_empty() => {
                if !self.link_focused || self.link.get().is_empty() {
                    return true;
                }
                self.open_project();
            }
            _ => {}
        }
        false
    }

    pub(super) fn mouse(&mut self, mouse: MouseEvent) -> bool {
        if mouse.kind != MouseEventKind::Down(MouseButton::Left) {
            return false;
        }

        let point = Position::new(mouse.column, mouse.row);
        if self.link.get().contains(point) {
            self.link_focused = true;
            self.open_project();
        }
        self.close.get().contains(point) || !self.area.get().contains(point)
    }

    pub(super) fn hover(&self, frame: &mut Frame, hover: &theme::Hover) {
        hover.paint_rows(frame, [self.link.get(), self.close.get()]);
    }

    pub(super) fn draw(&self, frame: &mut Frame) {
        let area = frame.area().centered(
            Constraint::Length(DIALOG_WIDTH),
            Constraint::Length(DIALOG_HEIGHT),
        );
        self.area.set(area);
        theme::draw_dialog(frame, area, "About");

        let content = super::view::dialog_content(area);
        self.link.set(Rect::ZERO);
        self.close.set(Rect::ZERO);
        if content.is_empty() {
            return;
        }

        let title = Line::styled(VERSION, theme::title(true)).centered();
        frame.render_widget(title, content);
        if content.height < 3 {
            return;
        }

        let message = if self.failed {
            Line::styled("Could not open GitHub", theme::text().fg(theme::ERROR))
        } else {
            Line::styled(PROJECT.trim_start_matches("https://"), theme::muted())
        };
        frame.render_widget(
            message.centered(),
            Rect::new(content.x, content.y + 1, content.width, 1),
        );

        let close_width = (CLOSE.len() as u16 + BUTTON_PADDING).min(content.width);
        let close = Rect::new(
            content.right() - close_width,
            content.bottom() - 1,
            close_width,
            1,
        );
        let label = if content.width > LINK.len() as u16 + BUTTON_PADDING + close_width {
            LINK
        } else {
            "GitHub"
        };
        let link_width = label.len() as u16 + BUTTON_PADDING;
        if content.width > link_width + close_width {
            let link = Rect::new(content.x, close.y, link_width, 1);
            self.link.set(link);
            draw_button(frame, link, label, self.link_focused, false);
        }

        self.close.set(close);
        draw_button(
            frame,
            close,
            CLOSE,
            !self.link_focused || self.link.get().is_empty(),
            false,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend};

    #[test]
    fn link_failure_keeps_about_open_and_allows_dismissal_after_resize() {
        let mut dialog = Dialog::default();
        let mut terminal = Terminal::new(TestBackend::new(58, 18)).unwrap();
        terminal.draw(|frame| dialog.draw(frame)).unwrap();
        assert!(!dialog.key(KeyCode::Left.into()));
        assert!(dialog.opened.is_none());
        assert!(!dialog.key(KeyCode::Enter.into()));
        assert_eq!(dialog.opened.take(), Some(PROJECT));

        let point = dialog.link.get().as_position();
        assert!(!dialog.mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: point.x,
            row: point.y,
            modifiers: crossterm::event::KeyModifiers::NONE,
        }));
        assert_eq!(dialog.opened.take(), Some(PROJECT));

        dialog.launch = Some(std::thread::spawn(|| Err(io::Error::other("offline"))));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while !dialog.poll() {
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
        }
        terminal.draw(|frame| dialog.draw(frame)).unwrap();
        assert!(
            terminal
                .backend()
                .to_string()
                .contains("Could not open GitHub")
        );

        let mut narrow = Terminal::new(TestBackend::new(18, 9)).unwrap();
        narrow.draw(|frame| dialog.draw(frame)).unwrap();
        assert!(dialog.link.get().is_empty());
        assert!(dialog.key(KeyCode::Enter.into()));
    }
}
