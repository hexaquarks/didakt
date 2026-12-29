pub(super) mod release;

use std::{cell::Cell, io, thread::JoinHandle};

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{
    Frame,
    layout::{Constraint, Margin, Position, Rect},
    text::{Line, Span},
    widgets::{Block, Clear, Paragraph},
};

use super::sidebar::brand::Brand;
use crate::theme;
use release::Status;

const VERSION: &str = concat!("Didakt v", env!("CARGO_PKG_VERSION"));
const DESCRIPTION: &str = "Find, read and organize research papers in your terminal.";
const LINKS: [(&str, &str); 4] = [
    ("GitHub", env!("CARGO_PKG_HOMEPAGE")),
    ("Releases", concat!(env!("CARGO_PKG_HOMEPAGE"), "/releases")),
    ("Website", "https://didakt.vercel.app/"),
    ("Docs", "https://didakt.vercel.app/docs/"),
];
const CLOSE: usize = 0;
const ACTIONS: usize = LINKS.len() + 1;

#[derive(Default)]
pub(super) struct Dialog {
    focus: Cell<usize>,
    area: Cell<Rect>,
    buttons: Cell<[Rect; ACTIONS]>,
    status: Status,
    launch: Option<JoinHandle<io::Result<()>>>,
    failed: bool,
    #[cfg(test)]
    opened: Option<&'static str>,
}

impl Dialog {
    pub(super) fn poll(&mut self, check: &mut release::Check) -> bool {
        let mut changed = false;
        if self.status == Status::Checking
            && let Some(status) = check.poll()
        {
            self.status = status;
            changed = true;
        }

        if self.launch.as_ref().is_some_and(JoinHandle::is_finished) {
            let launch = self.launch.take().expect("finished project link");
            self.failed = !matches!(launch.join(), Ok(Ok(())));
            changed = true;
        }
        changed
    }

    fn activate(&mut self, index: usize) -> bool {
        if index == CLOSE {
            return true;
        }

        self.focus.set(index);
        if self.launch.is_none() {
            self.failed = false;
            let url = LINKS[index - 1].1;
            #[cfg(not(test))]
            {
                self.launch = Some(open::that_in_background(url));
            }
            #[cfg(test)]
            {
                self.opened = Some(url);
            }
        }
        false
    }

    pub(super) fn key(&mut self, key: KeyEvent) -> bool {
        let step = match key.code {
            KeyCode::Esc => return true,
            KeyCode::Left | KeyCode::BackTab => ACTIONS - 1,
            KeyCode::Right | KeyCode::Tab => 1,
            KeyCode::Enter if key.kind == KeyEventKind::Press && key.modifiers.is_empty() => {
                return self.activate(self.focus.get());
            }
            _ => return false,
        };

        let buttons = self.buttons.get();
        for offset in 1..=ACTIONS {
            let index = (self.focus.get() + step * offset) % ACTIONS;
            if !buttons[index].is_empty() {
                self.focus.set(index);
                break;
            }
        }
        false
    }

    pub(super) fn mouse(&mut self, mouse: MouseEvent) -> bool {
        if mouse.kind != MouseEventKind::Down(MouseButton::Left) {
            return false;
        }

        let point = Position::new(mouse.column, mouse.row);
        if let Some(index) = self
            .buttons
            .get()
            .iter()
            .position(|area| area.contains(point))
        {
            return self.activate(index);
        }
        !self.area.get().contains(point)
    }

    pub(super) fn hover(&self, frame: &mut Frame, hover: &theme::Hover) {
        hover.paint_all(frame, self.buttons.get());
    }

    pub(super) fn draw(&self, frame: &mut Frame, logo: &Brand) {
        let area = frame
            .area()
            .centered(Constraint::Length(66), Constraint::Length(13));
        self.area.set(area);
        frame.render_widget(Clear, area);
        frame.render_widget(Block::default().style(theme::dialog()), area);
        let content = area.inner(Margin::new(2, 1));
        let mut buttons = [Rect::ZERO; ACTIONS];
        if !content.is_empty() {
            buttons[CLOSE] = Rect::new(
                content.right() - content.width.min(9),
                content.y,
                content.width.min(9),
                1,
            );
            if content.height >= 5 {
                Self::place_links(content, &mut buttons);
            }
        }
        self.buttons.set(buttons);
        if buttons[self.focus.get()].is_empty() {
            self.focus.set(CLOSE);
        }
        if content.is_empty() {
            return;
        }

        if content.width >= 16 {
            frame.render_widget(Line::styled("About", theme::title(true)), content);
        }
        self.draw_button(frame, CLOSE, "Close");
        if content.height < 3 {
            return;
        }

        let artwork = Rect::new(content.x, content.y + 2, content.width, 3);
        let branded = content.height >= 10 && logo.draw_centered(frame, artwork);
        let y = if branded {
            artwork.bottom()
        } else {
            content.y + content.height / 3
        };
        let row = Rect::new(content.x, y, content.width, 1);
        frame.render_widget(self.version_line(row.width).centered(), row);

        let links_start = buttons[1].y;
        if y + 2 < links_start {
            let message = if self.failed {
                Line::styled("Could not open link", theme::text().fg(theme::ERROR))
            } else if content.width >= DESCRIPTION.len() as u16 {
                Line::styled(DESCRIPTION, theme::title(false))
            } else if content.width >= 40 {
                Line::styled(
                    "A terminal workspace for research papers.",
                    theme::title(false),
                )
            } else {
                Line::styled("Research in your terminal", theme::title(false))
            };
            frame.render_widget(message.centered(), Rect { y: y + 2, ..row });
        }

        for (index, (label, _)) in LINKS.iter().enumerate() {
            self.draw_button(frame, index + 1, label);
        }
    }

    fn version_line(&self, width: u16) -> Line<'static> {
        let status = match &self.status {
            Status::Checking => Span::styled("Checking for updates…", theme::muted()),
            Status::Current => Span::styled(
                "✓ Up to date",
                theme::title(false).fg(theme::PRIMARY_ACTION),
            ),
            Status::Available(tag) => Span::styled(
                format!("{tag} available"),
                theme::title(true).fg(theme::ACCENT),
            ),
            Status::Unavailable => Span::styled("Check failed", theme::muted()),
        };
        let mut line = Line::styled(VERSION, theme::title(true));
        if line.width() + 2 + status.width() <= usize::from(width) {
            line.push_span("  ");
            line.push_span(status);
        }
        line
    }

    fn place_links(content: Rect, buttons: &mut [Rect; ACTIONS]) {
        let widths = LINKS.map(|(label, _)| label.len() as u16 + 4);
        let full_width = widths.iter().sum::<u16>() + LINKS.len() as u16 - 1;
        let columns = if full_width <= content.width {
            LINKS.len()
        } else {
            2
        };
        let rows = widths.len() / columns;
        let top = content.bottom() - rows as u16;
        for (row, group) in widths.chunks(columns).enumerate() {
            let width = group.iter().sum::<u16>() + columns as u16 - 1;
            if width > content.width {
                return;
            }
            let mut x = content.x + (content.width - width) / 2;
            for (column, &size) in group.iter().enumerate() {
                let index = 1 + row * columns + column;
                buttons[index] = Rect::new(x, top + row as u16, size, 1);
                x += size + 1;
            }
        }
    }

    fn draw_button(&self, frame: &mut Frame, index: usize, label: &str) {
        let area = self.buttons.get()[index];
        if area.is_empty() {
            return;
        }
        let action = if self.focus.get() == index {
            Paragraph::new(format!("› {label}"))
                .style(theme::title(true).fg(theme::CANVAS).bg(theme::ACCENT))
        } else {
            Paragraph::new(label).style(theme::title(false).fg(theme::ACCENT).bg(theme::BUTTON))
        };
        frame.render_widget(action.centered(), area);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend};

    #[test]
    fn update_results_keep_the_installed_version_visible_without_opening_links() {
        for (status, message) in [
            (Status::Current, "Up to date"),
            (Status::Available("v1.2.3".into()), "v1.2.3 available"),
        ] {
            let dialog = Dialog {
                status,
                ..Dialog::default()
            };
            let mut terminal = Terminal::new(TestBackend::new(52, 18)).unwrap();
            terminal
                .draw(|frame| dialog.draw(frame, &Brand::default()))
                .unwrap();

            let screen = terminal.backend().to_string();
            assert!(screen.contains(VERSION), "{screen}");
            assert!(screen.contains(message), "{screen}");
            assert!(screen.contains("A terminal workspace for research papers."));
            assert!(dialog.opened.is_none());
        }
    }

    #[test]
    fn only_explicit_activation_opens_each_destination() {
        let mut dialog = Dialog::default();
        let mut terminal = Terminal::new(TestBackend::new(80, 20)).unwrap();
        terminal
            .draw(|frame| dialog.draw(frame, &Brand::default()))
            .unwrap();
        for (index, (_, url)) in LINKS.iter().enumerate() {
            assert!(!dialog.key(KeyCode::Tab.into()));
            assert!(dialog.opened.is_none());
            assert!(!dialog.key(KeyCode::Enter.into()));
            assert_eq!(dialog.opened.take(), Some(*url));

            let point = dialog.buttons.get()[index + 1].as_position();
            assert!(!dialog.mouse(MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: point.x,
                row: point.y,
                modifiers: crossterm::event::KeyModifiers::NONE,
            }));
            assert_eq!(dialog.opened.take(), Some(*url));
        }
        assert!(!dialog.key(KeyCode::Right.into()));
        assert!(dialog.key(KeyCode::Enter.into()));
    }

    #[test]
    fn link_failure_keeps_about_open_and_resize_resets_hidden_focus() {
        let mut dialog = Dialog::default();
        let mut terminal = Terminal::new(TestBackend::new(40, 18)).unwrap();
        terminal
            .draw(|frame| dialog.draw(frame, &Brand::default()))
            .unwrap();
        assert!(!dialog.key(KeyCode::BackTab.into()));
        assert_eq!(dialog.focus.get(), LINKS.len());

        dialog.launch = Some(std::thread::spawn(|| Err(io::Error::other("offline"))));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        let mut check = release::Check::default();
        while dialog.launch.is_some() {
            assert!(std::time::Instant::now() < deadline);
            dialog.poll(&mut check);
            std::thread::yield_now();
        }
        terminal
            .draw(|frame| dialog.draw(frame, &Brand::default()))
            .unwrap();
        let text = terminal.backend().to_string();
        assert!(text.contains("Could not open link"));
        assert!(text.contains("Check failed"));

        let mut narrow = Terminal::new(TestBackend::new(18, 9)).unwrap();
        narrow
            .draw(|frame| dialog.draw(frame, &Brand::default()))
            .unwrap();
        assert_eq!(dialog.focus.get(), CLOSE);
        assert!(dialog.key(KeyCode::Enter.into()));
    }
}
