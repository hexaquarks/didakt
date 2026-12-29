use std::cell::RefCell;

use crossterm::event::MouseEvent;
use ratatui::{
    Frame,
    layout::{Position, Rect},
    style::{Style, Stylize},
    text::{Line, Span},
    widgets::{Block, Clear, Padding, Paragraph},
};

use crate::{
    scrollbar::{ListRows, ListScroll, Scroll, clamp_selection},
    theme,
};

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Command {
    Login,
    Logout,
    Model,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum SlashCommand {
    Provider(Command),
    Level,
}

const COMMANDS: [SlashCommand; 4] = [
    SlashCommand::Provider(Command::Login),
    SlashCommand::Provider(Command::Logout),
    SlashCommand::Provider(Command::Model),
    SlashCommand::Level,
];

impl SlashCommand {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Provider(Command::Login) => "/login",
            Self::Provider(Command::Logout) => "/logout",
            Self::Provider(Command::Model) => "/model",
            Self::Level => "/level",
        }
    }

    fn description(self) -> &'static str {
        match self {
            Self::Provider(Command::Login) => "Connect a provider",
            Self::Provider(Command::Logout) => "Disconnect provider",
            Self::Provider(Command::Model) => "Choose a model",
            Self::Level => "Choose explanation level",
        }
    }
}

#[derive(Default)]
pub(super) struct Suggestions {
    selected: usize,
    rows: RefCell<Vec<(Rect, SlashCommand)>>,
    dismissed: bool,
    scroll: RefCell<ListScroll>,
}

impl Suggestions {
    pub(super) fn matching(input: &str) -> Vec<SlashCommand> {
        let draft = input.trim();
        if input.contains('\n') || !draft.starts_with('/') || draft.contains(char::is_whitespace) {
            return Vec::new();
        }

        COMMANDS
            .into_iter()
            .filter(|command| command.name().starts_with(draft))
            .collect()
    }

    pub(super) fn open(&self, input: &str) -> bool {
        !self.dismissed && !Self::matching(input).is_empty()
    }

    pub(super) fn selected(&self, input: &str) -> Option<SlashCommand> {
        let choices = Self::matching(input);
        if self.dismissed {
            return choices
                .into_iter()
                .find(|command| command.name() == input.trim());
        }

        choices
            .get(self.selected.min(choices.len().saturating_sub(1)))
            .copied()
    }

    pub(super) fn advance(&mut self, input: &str, down: bool) {
        self.scroll.get_mut().reveal_selection();
        let count = Self::matching(input).len();
        self.selected = if down {
            (self.selected + 1).min(count.saturating_sub(1))
        } else {
            self.selected.saturating_sub(1)
        };
    }

    pub(super) fn dismiss(&mut self) {
        self.dismissed = true;
    }

    pub(super) fn cancel_drag(&mut self) {
        self.scroll.get_mut().cancel_drag();
    }

    pub(super) fn select_at(&mut self, point: Position, draft: &str) -> bool {
        let Some(&(_, command)) = self
            .rows
            .get_mut()
            .iter()
            .find(|(row, _)| row.contains(point))
        else {
            return false;
        };

        let choices = Self::matching(draft);
        let Some(index) = choices.iter().position(|choice| *choice == command) else {
            return false;
        };

        self.selected = index;
        true
    }

    pub(super) fn mouse(&mut self, mouse: MouseEvent, draft: &str) -> bool {
        if !self.open(draft) {
            self.cancel_drag();
            return false;
        }

        if self.scroll.get_mut().wheel(mouse) {
            return true;
        }
        if let Some(update) = self.scroll.get_mut().mouse(mouse) {
            if let Scroll::To(window) = update {
                self.selected = clamp_selection(self.selected, &window);
            }
            return true;
        }

        false
    }

    pub(super) fn draw(&self, frame: &mut Frame, chat: Rect, draft: &str, inset: u16) {
        let mut scroll = self.scroll.borrow_mut();
        scroll.clear_geometry();
        let mut rows = self.rows.borrow_mut();
        rows.clear();
        if chat.is_empty() {
            return;
        }

        let choices = Self::matching(draft);
        if self.dismissed || choices.is_empty() {
            return;
        }

        let visible = (choices.len() as u16).min(chat.height);
        let area = Rect::new(chat.x, chat.bottom() - visible, chat.width, visible);
        let selected = self.selected.min(choices.len() - 1);
        let heights = ListRows::single_lines(choices.len(), area.height);
        let window = scroll.visible(&heights, Some(selected));

        frame.render_widget(Clear, area);

        // Keep the description column fixed even as typing filters the list.
        let name_width = COMMANDS
            .iter()
            .map(|command| command.name().len())
            .max()
            .unwrap_or_default();

        // Paint through the scrollbar column, but keep text out of its track.
        let track_width = area.width - heights.body(area).width;
        let padding = Padding::new(inset, track_width, 0, 0);
        let choices = choices.iter().enumerate().skip(window.start);

        for ((index, choice), row) in choices.zip(area.rows()) {
            let hit = row.intersection(heights.body(area));
            if usize::from(hit.width) >= usize::from(inset) + 2 + choice.name().len() {
                rows.push((hit, *choice));
            }

            let active = index == selected;
            let marker = if active { "› " } else { "  " };
            let name = format!("{:<name_width$}", choice.name());
            let description = format!("  {}", choice.description());

            let line = if active {
                Line::from(vec![marker.bold(), name.bold(), description.into()])
                    .style(Style::new().fg(theme::CANVAS).bg(theme::ACCENT))
            } else {
                Line::from(vec![
                    marker.into(),
                    name.into(),
                    Span::styled(description, theme::muted()),
                ])
                .style(theme::text())
            };

            let block = Block::default().padding(padding);
            let style = line.style;
            frame.render_widget(Paragraph::new(line).style(style).block(block), row);
        }

        scroll.draw(frame, area, heights, window.start, true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend, buffer::CellWidth};

    #[test]
    fn a_stale_suggestion_cannot_run_the_command_now_at_that_index() {
        let mut suggestions = Suggestions::default();
        let mut terminal = Terminal::new(TestBackend::new(44, 4)).unwrap();
        terminal
            .draw(|frame| suggestions.draw(frame, frame.area(), "/", 0))
            .unwrap();

        let first = Position::new(3, 0);
        assert!(!suggestions.select_at(first, "/logout"));
        assert!(suggestions.select_at(Position::new(3, 1), "/logout"));
        assert!(matches!(
            suggestions.selected("/logout"),
            Some(SlashCommand::Provider(Command::Logout))
        ));
    }

    #[test]
    fn moving_selection_keeps_both_columns_and_fills_only_the_menu_width() {
        for (width, inset) in [(25, 0), (52, 1)] {
            let mut terminal = Terminal::new(TestBackend::new(width + 2, 4)).unwrap();
            let menu = Rect::new(1, 0, width, 4);
            let mut suggestions = Suggestions::default();

            for selected in 0..menu.height {
                terminal
                    .draw(|frame| suggestions.draw(frame, menu, "/", inset))
                    .unwrap();

                let buffer = terminal.backend().buffer();
                let marker = menu.x + inset;
                let name = marker + "› ".cell_width();
                let description = name + "/logout  ".cell_width();

                for (row, initial) in [(0, "C"), (1, "D"), (2, "C"), (3, "C")] {
                    assert_eq!(buffer[(name, row)].symbol(), "/");
                    assert_eq!(buffer[(description, row)].symbol(), initial);

                    if row != selected {
                        assert_eq!(buffer[(description, row)].fg, theme::MUTED);
                        assert_eq!(buffer[(marker, row)].bg, theme::CANVAS);
                    }
                }

                assert_eq!(buffer[(marker, selected)].symbol(), "›");
                assert_eq!(buffer[(description, selected)].fg, theme::CANVAS);

                for x in 0..buffer.area.width {
                    assert_eq!(
                        buffer[(x, selected)].bg == theme::ACCENT,
                        menu.contains((x, selected).into())
                    );
                }

                suggestions.advance("/", true);
            }
        }
    }
}
