use std::cell::{Cell, RefCell};

use crossterm::event::{Event, KeyCode, KeyEventKind, MouseButton, MouseEventKind};
use ratatui::{
    Frame,
    layout::{Constraint, Position, Rect},
    text::{Line, Span},
    widgets::{Block, Clear, Paragraph},
};

use super::{Workspace, terminal_icons, view};
use crate::{
    discovery::{Provider, Sources},
    scrollbar::{ListRows, ListScroll},
    theme,
};

const OPTION_COUNT: usize = Provider::ALL.len() + 1;
const HEIGHT: u16 = OPTION_COUNT as u16 + 5;

fn options() -> [Sources; OPTION_COUNT] {
    let mut choices = [Sources::ALL; OPTION_COUNT];
    for (choice, provider) in choices[1..].iter_mut().zip(Provider::ALL) {
        *choice = Sources::only(provider);
    }
    choices
}

fn label(choice: Sources) -> &'static str {
    if choice == Sources::ALL {
        return "All providers";
    }

    Provider::ALL
        .into_iter()
        .find(|&provider| Sources::only(provider) == choice)
        .map_or("Unavailable", Provider::name)
}

pub(super) fn button(choice: Sources, available: u16) -> Line<'static> {
    let full = theme::subject_picker("u", label(choice));
    if full.width() <= usize::from(available) {
        return full;
    }

    compact_button(choice)
}

pub(super) fn compact_button(choice: Sources) -> Line<'static> {
    let compact = if choice == Sources::ALL {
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
    scroll: RefCell<ListScroll>,
    enabled: Sources,
    save_failed: bool,
}

struct Dialog {
    area: Rect,
    list: Rect,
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
        let [list, rule, footer] = view::shortcut_rows(content, 1, OPTION_COUNT as u16);
        Self {
            area,
            list,
            rule,
            footer,
        }
    }
}

impl Picker {
    fn visible_options(&self, list: Rect) -> [Rect; OPTION_COUNT] {
        let mut areas = [Rect::ZERO; OPTION_COUNT];
        let rows = ListRows::single_lines(OPTION_COUNT, list.height);
        let selected = options().iter().position(|&choice| choice == self.focus);
        let visible = self.scroll.borrow().visible(&rows, selected);
        for (index, area) in visible.zip(rows.body(list).rows()) {
            areas[index] = area;
        }
        areas
    }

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

        self.visible_options(dialog.list)
            .into_iter()
            .zip(options())
            .find_map(|(row, choice)| row.contains(point).then_some(Control::Choice(choice)))
    }

    fn available(&self, choice: Sources) -> bool {
        choice.intersect(self.enabled) != Sources::UNAVAILABLE
    }

    fn navigate(&mut self, forward: bool) {
        self.scroll.get_mut().reveal_selection();
        let mut choices = options();
        if !forward {
            choices.reverse();
        }

        let mut remaining = choices.into_iter();
        remaining.find(|&choice| choice == self.focus);

        self.focus = remaining
            .chain(choices)
            .find(|&choice| self.available(choice))
            .unwrap_or(Sources::ALL);
    }

    fn handle(&mut self, event: Event, screen: Rect) -> Option<Control> {
        match event {
            Event::Key(key) if key.kind != KeyEventKind::Release => match key.code {
                KeyCode::Esc => return Some(Control::Cancel),
                KeyCode::Home | KeyCode::End => {
                    self.focus = Sources::ALL;
                    self.scroll.get_mut().reveal_selection();
                    if key.code == KeyCode::End {
                        self.navigate(false);
                    }
                }
                KeyCode::Up | KeyCode::Char('k') | KeyCode::BackTab => self.navigate(false),
                KeyCode::Down | KeyCode::Char('j') | KeyCode::Tab => self.navigate(true),
                KeyCode::Enter if key.kind == KeyEventKind::Press => return Some(Control::Apply),
                KeyCode::Char(' ') if key.kind == KeyEventKind::Press => {
                    return Some(Control::Choice(self.focus));
                }
                _ => {}
            },
            Event::Mouse(mouse) => {
                let scroll = self.scroll.get_mut();
                if scroll.wheel(mouse) || scroll.mouse(mouse).is_some() {
                    return None;
                }
                if mouse.kind == MouseEventKind::Down(MouseButton::Left) {
                    return self.target(Position::new(mouse.column, mouse.row), screen);
                }
            }
            _ => {}
        }
        None
    }

    pub(super) fn hover_actions(&self, frame: &mut Frame, hover: &theme::Hover) {
        let dialog = Dialog::new(frame.area());
        for (area, choice) in self.visible_options(dialog.list).into_iter().zip(options()) {
            if !area.is_empty() && self.available(choice) {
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

        for (area, choice) in self.visible_options(dialog.list).into_iter().zip(options()) {
            if area.is_empty() {
                continue;
            }
            let label = Line::from(vec![
                terminal_icons::checkbox(choice == self.choice),
                Span::raw(label(choice)),
            ]);
            let mut line = theme::choice_line(label, self.focus == choice, true);
            if !self.available(choice) {
                line = line.style(theme::muted());
            }
            frame.render_widget(Paragraph::new(line).style(theme::dialog()), area);
            if !self.available(choice) && area.width >= 22 {
                frame.render_widget(
                    Line::styled("Disabled", theme::muted()).right_aligned(),
                    area,
                );
            }
        }

        let rows = ListRows::single_lines(OPTION_COUNT, dialog.list.height);
        let selected = options().iter().position(|&choice| choice == self.focus);
        let mut scroll = self.scroll.borrow_mut();
        let start = scroll.visible(&rows, selected).start;
        scroll.draw(frame, dialog.list, rows, start, true);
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

        let focus = if choice.intersect(settings.sources) == Sources::UNAVAILABLE {
            Sources::ALL
        } else {
            choice
        };
        self.provider_picker = Some(Picker {
            choice,
            focus,
            actions: Cell::default(),
            scroll: RefCell::default(),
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
                picker.scroll.get_mut().reveal_selection();
                picker.focus = choice;
                picker.choice = if picker.choice == choice {
                    Sources::ALL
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
