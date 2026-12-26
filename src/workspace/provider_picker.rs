use std::cell::Cell;

use crossterm::event::{Event, KeyCode, KeyEventKind, MouseButton, MouseEventKind};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Position, Rect},
    text::{Line, Span},
    widgets::{Block, Clear, Paragraph},
};

use super::{Workspace, terminal_icons, view};
use crate::{discovery::Sources, theme};

const HEIGHT: u16 = 10;
const OPTIONS: [Sources; 5] = [
    Sources::All,
    Sources::Arxiv,
    Sources::OpenAlex,
    Sources::EuropePmc,
    Sources::Doaj,
];

fn label(choice: Sources) -> &'static str {
    match choice {
        Sources::All => "All providers",
        Sources::Arxiv => "arXiv",
        Sources::OpenAlex => "OpenAlex",
        Sources::EuropePmc => "Europe PMC",
        Sources::Doaj => "DOAJ",
        _ => "Unavailable",
    }
}

pub(super) fn button(choice: Sources, available: u16) -> Line<'static> {
    let full = theme::subject_picker("u", label(choice));
    if full.width() <= usize::from(available) {
        return full;
    }

    compact_button(choice)
}

pub(super) fn compact_button(choice: Sources) -> Line<'static> {
    let compact = if choice == Sources::All {
        "All"
    } else {
        label(choice)
    };
    theme::shortcuts(&[("u", compact)])
}

#[derive(Clone, Copy, PartialEq)]
enum Control {
    Choice(Sources),
    Apply,
    Cancel,
}

pub(super) struct Picker {
    choice: Sources,
    focus: Sources,
    actions: Cell<[Rect; 3]>,
    enabled: Sources,
    save_failed: bool,
}

struct Dialog {
    area: Rect,
    options: [Rect; 5],
    rule: Rect,
    footer: Rect,
}

impl Dialog {
    fn new(screen: Rect) -> Self {
        let area = screen.centered(
            Constraint::Length(view::CHECKLIST_WIDTH),
            Constraint::Length(HEIGHT),
        );
        let content = view::dialog_content(area);
        let [list, rule, footer] = view::shortcut_rows(content, 1, OPTIONS.len() as u16);
        let [_, first, second, third, fourth, fifth] = Layout::vertical([
            Constraint::Fill(1),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .areas(list);

        Self {
            area,
            options: [first, second, third, fourth, fifth],
            rule,
            footer,
        }
    }
}

impl Picker {
    fn target(&self, point: Position, screen: Rect) -> Option<Control> {
        let dialog = Dialog::new(screen);
        let [apply, cancel, toggle] = self.actions.get();
        if !dialog.area.contains(point) || cancel.contains(point) {
            return Some(Control::Cancel);
        }
        if apply.contains(point) {
            return Some(Control::Apply);
        }
        if toggle.contains(point) {
            return Some(Control::Choice(self.focus));
        }

        dialog
            .options
            .into_iter()
            .zip(OPTIONS)
            .find_map(|(row, choice)| row.contains(point).then_some(Control::Choice(choice)))
    }

    fn available(&self, choice: Sources) -> bool {
        choice.intersect(self.enabled) != Sources::Unavailable
    }

    fn navigate(&mut self, forward: bool) {
        let mut choices = OPTIONS;
        if !forward {
            choices.reverse();
        }

        let mut remaining = choices.into_iter();
        remaining.find(|&choice| choice == self.focus);

        self.focus = remaining
            .chain(choices)
            .find(|&choice| self.available(choice))
            .unwrap_or(Sources::All);
    }

    fn handle(&mut self, event: Event, screen: Rect) -> Option<Control> {
        match event {
            Event::Key(key) if key.kind != KeyEventKind::Release => match key.code {
                KeyCode::Esc => return Some(Control::Cancel),
                KeyCode::Up | KeyCode::Char('k') | KeyCode::BackTab => self.navigate(false),
                KeyCode::Down | KeyCode::Char('j') | KeyCode::Tab => self.navigate(true),
                KeyCode::Enter if key.kind == KeyEventKind::Press => return Some(Control::Apply),
                KeyCode::Char(' ') if key.kind == KeyEventKind::Press => {
                    return Some(Control::Choice(self.focus));
                }
                _ => {}
            },
            Event::Mouse(mouse) if mouse.kind == MouseEventKind::Down(MouseButton::Left) => {
                return self.target(Position::new(mouse.column, mouse.row), screen);
            }
            _ => {}
        }
        None
    }

    pub(super) fn hover_actions(&self, frame: &mut Frame, hover: &theme::Hover) {
        let dialog = Dialog::new(frame.area());
        for (area, choice) in dialog.options.into_iter().zip(OPTIONS) {
            if self.available(choice) {
                hover.paint(frame, area);
            }
        }

        hover.paint_all(frame, self.actions.get());
    }

    pub(super) fn draw(&self, frame: &mut Frame) {
        let dialog = Dialog::new(frame.area());
        let title = if self.save_failed {
            " Could not save settings "
        } else {
            " Providers "
        };
        let block = Block::bordered()
            .border_style(theme::focus_rail(true))
            .style(theme::dialog())
            .title(Line::styled(title, theme::dialog_title()));
        frame.render_widget(Clear, dialog.area);
        frame.render_widget(block, dialog.area);

        for (area, choice) in dialog.options.into_iter().zip(OPTIONS) {
            let style = if !self.available(choice) {
                theme::muted()
            } else if self.focus == choice {
                theme::title(true).bg(theme::SELECTION)
            } else {
                theme::dialog()
            };

            let line = Line::from(vec![
                terminal_icons::checkbox(choice == self.choice),
                Span::raw(label(choice)),
            ]);
            frame.render_widget(Paragraph::new(line).style(style), area);
            if !self.available(choice) {
                frame.render_widget(
                    Line::styled("Disabled", theme::muted()).right_aligned(),
                    area,
                );
            }
        }

        view::draw_footer_rule(frame, dialog.rule);
        self.actions
            .set(view::draw_checklist_actions(frame, dialog.footer));
    }
}

impl Workspace {
    pub(super) fn open_provider_picker(&mut self) {
        let settings = self.editor_settings;
        let choice = if self.browse.is_some() {
            settings.browse_provider
        } else {
            settings.inbox_provider
        };

        let focus = if choice.intersect(settings.sources) == Sources::Unavailable {
            Sources::All
        } else {
            choice
        };
        self.provider_picker = Some(Picker {
            choice,
            focus,
            actions: Cell::default(),
            enabled: settings.sources,
            save_failed: false,
        });
    }

    pub(super) fn handle_provider_picker(&mut self, event: Event) -> bool {
        let Some(picker) = &mut self.provider_picker else {
            return false;
        };

        match picker.handle(event, self.screen.get()) {
            Some(Control::Choice(choice)) if picker.available(choice) => {
                picker.focus = choice;
                picker.choice = if picker.choice == choice {
                    Sources::All
                } else {
                    choice
                };
                picker.save_failed = false;
            }
            Some(Control::Cancel) => self.provider_picker = None,
            Some(Control::Apply) => {
                let mut settings = self.editor_settings;
                if self.browse.is_some() {
                    settings.browse_provider = picker.choice;
                } else {
                    settings.inbox_provider = picker.choice;
                }

                if self.apply_settings(settings).is_ok() {
                    self.provider_picker = None;
                } else if let Some(picker) = &mut self.provider_picker {
                    picker.save_failed = true;
                }
            }
            _ => {}
        }
        true
    }
}
