use std::cell::Cell;

use crossterm::event::{Event, KeyCode, KeyEventKind, MouseButton, MouseEventKind};
use ratatui::{
    Frame,
    layout::{Constraint, Position, Rect},
    text::{Line, Span},
    widgets::Paragraph,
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
    fn labels_visible(&self) -> bool {
        self.options
            .iter()
            .any(|row| row.width > 4 && row.height > 0)
    }

    fn new(screen: Rect, focus: Sources) -> Self {
        let area = screen.centered(
            Constraint::Length(view::CHECKLIST_WIDTH),
            Constraint::Length(HEIGHT),
        );
        let content = view::dialog_content(area);
        // Keep actions visible with four rows and scroll the focused choice into view.
        let footer = u16::from(content.height >= 5);
        let [list, rule, footer] = view::shortcut_rows(content, footer, OPTIONS.len() as u16);
        let selected = OPTIONS
            .iter()
            .position(|&option| option == focus)
            .unwrap_or_default();
        let start = (selected + 1).saturating_sub(usize::from(list.height));
        let options = std::array::from_fn(|index| {
            let Some(row) = index.checked_sub(start) else {
                return Rect::default();
            };
            if row >= usize::from(list.height) {
                return Rect::default();
            }
            Rect::new(list.x, list.y + row as u16, list.width, 1)
        });

        Self {
            area,
            options,
            rule,
            footer,
        }
    }
}

impl Picker {
    fn target(&self, point: Position, screen: Rect) -> Option<Control> {
        let dialog = Dialog::new(screen, self.focus);
        let [apply, cancel, toggle] = self.actions.get();
        if !dialog.area.contains(point) || cancel.contains(point) {
            return Some(Control::Cancel);
        }
        if !dialog.labels_visible() {
            return None;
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

    fn scroll(&mut self, dialog: &Dialog, forward: bool) {
        // Reveal the next enabled row beyond the viewport without toggling it.
        let mut indices = std::array::from_fn::<_, { OPTIONS.len() }, _>(|index| index);
        if !forward {
            indices.reverse();
        }
        let mut seen_visible_row = false;
        for index in indices {
            if !dialog.options[index].is_empty() {
                seen_visible_row = true;
            } else if seen_visible_row && self.available(OPTIONS[index]) {
                self.focus = OPTIONS[index];
                break;
            }
        }
    }

    fn handle(&mut self, event: Event, screen: Rect) -> Option<Control> {
        let dialog = Dialog::new(screen, self.focus);
        let visible = dialog.labels_visible();
        match event {
            Event::Key(key) if key.kind != KeyEventKind::Release => match key.code {
                KeyCode::Esc => return Some(Control::Cancel),
                KeyCode::Up | KeyCode::Char('k') | KeyCode::BackTab => self.navigate(false),
                KeyCode::Down | KeyCode::Char('j') | KeyCode::Tab => self.navigate(true),
                KeyCode::Enter if visible && key.kind == KeyEventKind::Press => {
                    return Some(Control::Apply);
                }
                KeyCode::Char(' ') if visible && key.kind == KeyEventKind::Press => {
                    return Some(Control::Choice(self.focus));
                }
                _ => {}
            },
            Event::Mouse(mouse) => {
                let point = Position::new(mouse.column, mouse.row);
                if mouse.kind == MouseEventKind::Down(MouseButton::Left) {
                    return self.target(point, screen);
                }

                if visible && dialog.options.iter().any(|row| row.contains(point)) {
                    match mouse.kind {
                        MouseEventKind::ScrollDown => self.scroll(&dialog, true),
                        MouseEventKind::ScrollUp => self.scroll(&dialog, false),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
        None
    }

    pub(super) fn hover_actions(&self, frame: &mut Frame, hover: &theme::Hover) {
        let dialog = Dialog::new(frame.area(), self.focus);
        if !dialog.labels_visible() {
            return;
        }
        for (area, choice) in dialog.options.into_iter().zip(OPTIONS) {
            if self.available(choice) {
                hover.paint(frame, area);
            }
        }

        hover.paint_all(frame, self.actions.get());
    }

    pub(super) fn draw(&self, frame: &mut Frame) {
        let dialog = Dialog::new(frame.area(), self.focus);
        let title = if self.save_failed {
            " Could not save settings "
        } else {
            " Providers "
        };
        theme::draw_dialog(frame, dialog.area, title);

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

        if !dialog.labels_visible() {
            self.actions.set([Rect::default(); 3]);
            return;
        }

        view::draw_footer_rule(frame, dialog.rule);
        self.actions.set(view::draw_checklist_actions(
            frame,
            dialog.footer,
            self.available(self.focus),
        ));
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

#[test]
fn dialog_save_failure() {
    let mut workspace = Workspace::default();
    workspace.open_provider_picker();
    let picker = workspace.provider_picker.as_mut().unwrap();
    picker.save_failed = true;
    super::dialog_tests::assert_dialog("Could not save settings", "Esc", |frame| {
        picker.draw(frame)
    });
}

#[test]
fn dialog_ignores_unlabelled_provider_clicks_and_keys() {
    let mut workspace = Workspace::default();
    workspace.open_provider_picker();
    let picker = workspace.provider_picker.as_mut().unwrap();
    let click = |screen| {
        let row = Dialog::new(screen, Sources::All).options[1];
        Event::Mouse(crossterm::event::MouseEvent {
            column: row.x,
            row: row.y,
            kind: MouseEventKind::Down(MouseButton::Left),
            modifiers: crossterm::event::KeyModifiers::NONE,
        })
    };

    let tiny = Rect::new(0, 0, 4, 8);
    for event in [
        click(tiny),
        Event::Key(KeyCode::Char(' ').into()),
        Event::Key(KeyCode::Enter.into()),
    ] {
        assert!(picker.handle(event, tiny).is_none());
    }
    let wide = Rect::new(0, 0, 120, 32);
    assert!(matches!(
        picker.handle(click(wide), wide),
        Some(Control::Choice(Sources::Arxiv))
    ));
}

#[test]
fn short_picker_scrolls_to_doaj_and_back_without_changing_the_draft() {
    use crossterm::event::{KeyModifiers, MouseEvent};

    let mouse = |row: Rect, kind| {
        Event::Mouse(MouseEvent {
            column: row.x,
            row: row.y,
            kind,
            modifiers: KeyModifiers::NONE,
        })
    };
    for height in [7, 8] {
        let screen = Rect::new(0, 0, 80, height);
        let mut workspace = Workspace::default();
        workspace.screen.set(screen);
        workspace.open_provider_picker();
        let initial = Dialog::new(screen, Sources::All);
        assert!(initial.options[4].is_empty());

        workspace.handle_provider_picker(mouse(initial.options[1], MouseEventKind::ScrollDown));
        let picker = workspace.provider_picker.as_ref().unwrap();
        assert_eq!(picker.focus, Sources::Doaj);
        assert_eq!(picker.choice, Sources::All);

        let scrolled = Dialog::new(screen, picker.focus);
        let click = MouseEventKind::Down(MouseButton::Left);
        workspace.handle_provider_picker(mouse(scrolled.options[4], click));
        workspace.handle_provider_picker(Event::Key(KeyCode::Enter.into()));
        assert_eq!(workspace.editor_settings.inbox_provider, Sources::Doaj);

        workspace.open_provider_picker();
        workspace.handle_provider_picker(mouse(scrolled.options[1], MouseEventKind::ScrollUp));
        let picker = workspace.provider_picker.as_ref().unwrap();
        assert_eq!(picker.focus, Sources::All);
        assert_eq!(picker.choice, Sources::Doaj);
    }
}
