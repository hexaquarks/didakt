use std::cell::{Cell, RefCell};

use crossterm::event::{Event, KeyCode, KeyEventKind, MouseButton, MouseEventKind};
use ratatui::{
    Frame,
    layout::{Constraint, Position, Rect},
    text::{Line, Span},
    widgets::Paragraph,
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
    options: [Rect; OPTION_COUNT],
    list: Rect,
    rows: ListRows,
    start: usize,
    rule: Rect,
    footer: Rect,
}

impl Dialog {
    fn labels_visible(&self) -> bool {
        self.options
            .iter()
            .any(|row| row.width > 4 && row.height > 0)
    }

    fn new(screen: Rect, focus: Sources, scroll: &ListScroll) -> Self {
        let area = screen.centered(
            Constraint::Length(view::CHECKLIST_WIDTH),
            Constraint::Length(HEIGHT),
        );
        let content = view::dialog_content(area);
        // Keep actions visible with four rows and scroll the focused choice into view.
        let footer = u16::from(content.height >= 5);
        let [list, rule, footer] = view::shortcut_rows(content, footer, OPTION_COUNT as u16);
        let selected = options()
            .iter()
            .position(|&option| option == focus)
            .unwrap_or_default();
        let rows = ListRows::single_lines(OPTION_COUNT, list.height);
        let body = rows.body(list);
        let start = scroll.visible(&rows, Some(selected)).start;
        let options = std::array::from_fn(|index| {
            let Some(row) = index.checked_sub(start) else {
                return Rect::default();
            };
            if row >= usize::from(list.height) {
                return Rect::default();
            }
            Rect::new(body.x, body.y + row as u16, body.width, 1)
        });

        Self {
            area,
            options,
            list,
            rows,
            start,
            rule,
            footer,
        }
    }
}

impl Picker {
    fn dialog(&self, screen: Rect) -> Dialog {
        Dialog::new(screen, self.focus, &self.scroll.borrow())
    }

    fn target(&self, point: Position, screen: Rect) -> Option<Control> {
        let dialog = self.dialog(screen);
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

    fn scroll_list(&mut self, mouse: crossterm::event::MouseEvent, dialog: &Dialog) -> bool {
        let scroll = self.scroll.get_mut();
        let previous = scroll.start();
        if !scroll.wheel(mouse) && scroll.mouse(mouse).is_none() {
            return false;
        }

        // Keep the draft unchanged while moving focus to the newly revealed edge.
        let start = scroll.start();
        if start != previous {
            scroll.reveal_selection();
            let window = scroll.visible(&dialog.rows, None);
            let choices = &options()[window];
            let enabled = |choice: &Sources| self.available(*choice);
            let next = if start > previous {
                choices.iter().copied().rfind(enabled)
            } else {
                choices.iter().copied().find(enabled)
            };
            // A viewport containing only disabled rows must not toggle an offscreen choice.
            if let Some(choice) = next.or_else(|| choices.first().copied()) {
                self.focus = choice;
            }
        }
        true
    }

    fn handle(&mut self, event: Event, screen: Rect) -> Option<Control> {
        let dialog = self.dialog(screen);
        let visible = dialog.labels_visible();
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
                KeyCode::Enter if visible && key.kind == KeyEventKind::Press => {
                    return Some(Control::Apply);
                }
                KeyCode::Char(' ') if visible && key.kind == KeyEventKind::Press => {
                    return Some(Control::Choice(self.focus));
                }
                _ => {}
            },
            Event::Mouse(mouse) => {
                if visible && self.scroll_list(mouse, &dialog) {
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
        let dialog = self.dialog(frame.area());
        if !dialog.labels_visible() {
            return;
        }
        for (area, choice) in dialog.options.into_iter().zip(options()) {
            if self.available(choice) {
                hover.paint(frame, area);
            }
        }

        hover.paint_all(frame, self.actions.get());
    }

    pub(super) fn draw(&self, frame: &mut Frame) {
        let dialog = self.dialog(frame.area());
        let title = if self.save_failed {
            " Could not save settings "
        } else {
            " Providers "
        };
        theme::draw_dialog(frame, dialog.area, title);

        for (area, choice) in dialog.options.into_iter().zip(options()) {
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

        if !dialog.labels_visible() {
            self.scroll.borrow_mut().clear_geometry();
            self.actions.set([Rect::default(); 3]);
            return;
        }

        self.scroll
            .borrow_mut()
            .draw(frame, dialog.list, dialog.rows, dialog.start, true);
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
        let row = Dialog::new(screen, Sources::ALL, &ListScroll::default()).options[1];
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
        Some(Control::Choice(Sources::ARXIV))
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
    let draw = |workspace: &Workspace, screen: Rect| {
        let picker = workspace.provider_picker.as_ref().unwrap();
        let backend = ratatui::backend::TestBackend::new(screen.width, screen.height);
        let mut terminal = ratatui::Terminal::new(backend).unwrap();
        terminal.draw(|frame| picker.draw(frame)).unwrap();
        picker.dialog(screen)
    };

    for height in [7, 8] {
        let screen = Rect::new(0, 0, 80, height);
        let mut workspace = Workspace::default();
        workspace.screen.set(screen);
        workspace.open_provider_picker();
        let initial = draw(&workspace, screen);
        assert!(initial.options[4].is_empty());

        workspace.handle_provider_picker(mouse(initial.options[1], MouseEventKind::ScrollDown));
        let picker = workspace.provider_picker.as_ref().unwrap();
        let visible = picker.dialog(screen).options;
        let last = visible.iter().rposition(|rect| !rect.is_empty()).unwrap();
        assert_eq!(picker.focus, options()[last]);
        assert_eq!(picker.choice, Sources::ALL);

        draw(&workspace, Rect::new(0, 0, 80, 18));
        let scrolled = draw(&workspace, screen);
        assert!(!scrolled.options[4].is_empty());
        let click = MouseEventKind::Down(MouseButton::Left);
        workspace.handle_provider_picker(mouse(scrolled.options[4], click));
        workspace.handle_provider_picker(Event::Key(KeyCode::Enter.into()));
        assert_eq!(
            workspace.editor_settings.inbox_provider,
            Sources::only(Provider::Doaj)
        );

        workspace.open_provider_picker();
        draw(&workspace, screen);
        workspace.handle_provider_picker(mouse(scrolled.options[1], MouseEventKind::ScrollUp));
        let picker = workspace.provider_picker.as_ref().unwrap();
        assert_eq!(picker.focus, Sources::ALL);
        assert_eq!(picker.choice, Sources::only(Provider::Doaj));

        let top = draw(&workspace, screen);
        let mut track = top.list;
        track.x = top.list.right() - 1;
        assert_eq!(top.options[0].right(), track.x);
        workspace.handle_provider_picker(mouse(track, click));
        track.y = top.list.bottom() - 1;
        workspace.handle_provider_picker(mouse(track, MouseEventKind::Drag(MouseButton::Left)));
        workspace.handle_provider_picker(mouse(track, MouseEventKind::Up(MouseButton::Left)));
        let bottom = draw(&workspace, screen);
        assert!(!bottom.options[OPTION_COUNT - 1].is_empty());
        assert!(bottom.options[0].is_empty());

        let roomy = draw(&workspace, Rect::new(0, 0, 80, 18));
        assert_eq!(roomy.options[4].width, roomy.list.width);
        assert!(roomy.options.iter().all(|row| !row.is_empty()));

        let compact = draw(&workspace, screen);
        assert!(!compact.options[OPTION_COUNT - 1].is_empty());
        workspace.handle_provider_picker(Event::Key(KeyCode::Char(' ').into()));
        workspace.handle_provider_picker(Event::Key(KeyCode::Enter.into()));
        assert_eq!(
            workspace.editor_settings.inbox_provider,
            options()[OPTION_COUNT - 1]
        );
    }
}
