use std::{cell::Cell, io, thread::JoinHandle};

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{
    Frame,
    layout::{Constraint, Margin, Position, Rect},
    text::Line,
    widgets::{Block, Clear, Paragraph},
};

use super::sidebar::brand::Brand;
use crate::theme;

const DIALOG_WIDTH: u16 = 46;
const DIALOG_HEIGHT: u16 = 11;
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
        hover.paint_all(frame, [self.link.get(), self.close.get()]);
    }

    pub(super) fn draw(&self, frame: &mut Frame, logo: &Brand) {
        let area = frame.area().centered(
            Constraint::Length(DIALOG_WIDTH),
            Constraint::Length(DIALOG_HEIGHT),
        );
        self.area.set(area);
        self.link.set(Rect::ZERO);
        self.close.set(Rect::ZERO);

        frame.render_widget(Clear, area);
        frame.render_widget(Block::default().style(theme::dialog()), area);
        let content = area.inner(Margin::new(2, 1));
        if content.is_empty() {
            return;
        }

        let mut row = Rect {
            height: 1,
            ..content
        };
        let artwork = Rect::new(row.x, row.y + 1, row.width, 3);
        let title = if content.height >= 8 && logo.draw_centered(frame, artwork) {
            row.y = artwork.bottom();
            concat!("Version ", env!("CARGO_PKG_VERSION"))
        } else {
            row.y += content.height.saturating_sub(4) / 2;
            VERSION
        };
        let heading = Line::styled(title, theme::title(true).fg(theme::ACCENT));
        frame.render_widget(heading.centered(), row);

        if content.height < 3 {
            return;
        }

        let message = if self.failed {
            Line::styled("Could not open GitHub", theme::text().fg(theme::ERROR))
        } else {
            Line::styled(PROJECT.trim_start_matches("https://"), theme::muted())
        };
        row.y += 1;
        frame.render_widget(message.centered(), row);

        row.y = (row.y + 2).min(content.bottom() - 1);
        self.draw_actions(frame, row);
    }

    fn draw_actions(&self, frame: &mut Frame, row: Rect) {
        let close_width = (CLOSE.len() as u16 + BUTTON_PADDING).min(row.width);
        let label = if row.width > LINK.len() as u16 + BUTTON_PADDING + close_width {
            LINK
        } else {
            "GitHub"
        };
        let link_width = label.len() as u16 + BUTTON_PADDING;
        let show_link = row.width > link_width + close_width;
        let mut close = row.centered(Constraint::Length(close_width), Constraint::Length(1));
        if show_link {
            let left = row.x + (row.width - link_width - close_width - 1) / 2;
            let link = Rect::new(left, row.y, link_width, 1);
            self.link.set(link);
            draw_action(frame, link, label, self.link_focused);
            close.x = link.right() + 1;
        }

        self.close.set(close);
        draw_action(frame, close, CLOSE, !show_link || !self.link_focused);
    }
}

fn draw_action(frame: &mut Frame, area: Rect, label: &str, focused: bool) {
    let action = if focused {
        Paragraph::new(format!("› {label}"))
            .style(theme::title(true).fg(theme::CANVAS).bg(theme::ACCENT))
    } else {
        Paragraph::new(label).style(theme::title(false).bg(theme::BUTTON))
    };
    frame.render_widget(action.centered(), area);
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend};

    #[test]
    fn link_failure_keeps_about_open_and_allows_dismissal_after_resize() {
        let mut dialog = Dialog::default();
        let mut terminal = Terminal::new(TestBackend::new(58, 18)).unwrap();
        terminal
            .draw(|frame| dialog.draw(frame, &Brand::default()))
            .unwrap();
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
        terminal
            .draw(|frame| dialog.draw(frame, &Brand::default()))
            .unwrap();
        assert!(
            terminal
                .backend()
                .to_string()
                .contains("Could not open GitHub")
        );

        let mut narrow = Terminal::new(TestBackend::new(18, 9)).unwrap();
        narrow
            .draw(|frame| dialog.draw(frame, &Brand::default()))
            .unwrap();
        assert!(dialog.link.get().is_empty());
        assert!(dialog.key(KeyCode::Enter.into()));
    }
}
