use std::cell::{Cell, RefCell};

use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind};
use ratatui::{
    Frame,
    layout::{Constraint, Position, Rect},
    text::{Line, Span},
    widgets::Paragraph,
};

use super::{
    Workspace, provider_catalog,
    settings::{SettingsDialog, providers::ORDER},
    terminal_icons, view,
};
use crate::{
    discovery::{Provider, Sources},
    scrollbar::{ListRows, ListScroll},
    theme,
};

const OPTION_COUNT: usize = Provider::ALL.len() + 1;
const CUSTOM_MIN_WIDTH: u16 = 30;
const HEIGHT: u16 = 23;
const SECTION_HEIGHT: u16 = OPTION_COUNT as u16 + 4;

fn options(enabled: Sources) -> [Sources; OPTION_COUNT] {
    let mut providers = ORDER;
    providers.sort_by_key(|&provider| !enabled.allows(provider));
    let mut choices = [Sources::ALL; OPTION_COUNT];
    for (choice, provider) in choices[1..].iter_mut().zip(providers) {
        *choice = Sources::only(provider);
    }
    choices
}

fn label(choice: Sources, compact: bool) -> String {
    if choice == Sources::ALL {
        return if compact { "All" } else { "All enabled" }.into();
    }
    let names: Vec<_> = ORDER
        .into_iter()
        .filter(|&p| choice.allows(p))
        .map(Provider::name)
        .collect();
    match names.as_slice() {
        [] => "Unavailable".into(),
        [name] => (*name).into(),
        [a, b] if !compact => format!("{a}, {b}"),
        _ if compact => format!("{} sources", names.len()),
        _ => format!("{} providers", names.len()),
    }
}

pub(super) fn button(choice: Sources, available: u16) -> Line<'static> {
    let full = theme::subject_picker("u", &label(choice, false));
    if full.width() <= usize::from(available) {
        return full;
    }
    compact_button(choice)
}

pub(super) fn compact_button(choice: Sources) -> Line<'static> {
    theme::shortcuts(&[("u", &label(choice, true))])
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Control {
    Choice(Sources),
    Settings,
    Custom,
    Toggle,
    Apply,
    Cancel,
}

pub(super) struct Picker {
    choice: Sources,
    // Keep the list anchored to the last choice while the footer has focus.
    cursor: Cell<Control>,
    footer_focus: Cell<Option<Control>>,
    browse: bool,
    all: Cell<Rect>,
    custom: Cell<Rect>,
    settings: Cell<Rect>,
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

    fn new(screen: Rect, focus: Sources, enabled: Sources, scroll: &ListScroll) -> Self {
        let area = screen.centered(Constraint::Length(78), Constraint::Length(HEIGHT));
        let content = view::dialog_content(area);
        // Keep actions visible with four rows and scroll the focused choice into view.
        let footer = u16::from(content.height >= 5);
        let [list, rule, footer] = view::shortcut_rows(content, footer, OPTION_COUNT as u16);
        let choices = options(enabled);
        let selected = choices
            .iter()
            .position(|&option| option == focus)
            .unwrap_or_default();
        let mut heights = [1; OPTION_COUNT];
        if list.height >= SECTION_HEIGHT {
            heights[0] = 3;
            if let Some(last) = choices
                .iter()
                .rposition(|choice| choice.intersect(enabled) != Sources::UNAVAILABLE)
            {
                heights[last] = if last < OPTION_COUNT - 1 { 3 } else { 1 };
            }
        }
        let rows = ListRows::new(heights, list.height);
        let body = rows.body(list);
        let start = scroll.visible(&rows, Some(selected)).start;
        let options = std::array::from_fn(|index| {
            let Some(row) = index.checked_sub(start) else {
                return Rect::default();
            };
            let row: usize = heights[start..start + row].iter().sum();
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
    pub(super) fn refresh(&mut self, enabled: Sources) {
        self.enabled = enabled;
        if !self.available(self.cursor_row()) {
            self.focus_choice(Sources::ALL);
        }
        self.scroll.get_mut().reveal_selection();
    }

    fn draw_modes(&self, frame: &mut Frame, area: Rect, active: Sources) {
        let all = self.choice == Sources::ALL;
        let (on, off) = if terminal_icons::ghostty_icons_available() {
            ("●", "○")
        } else {
            ("(*)", "( )")
        };
        let mode = |selected, text, control| {
            let mark = if selected { on } else { off };
            let style = if self.focus() == control {
                theme::selected_control(theme::TEXT)
            } else if selected {
                theme::page_title(true)
            } else {
                theme::muted()
            };
            Span::styled(format!("{mark} {text}"), style)
        };
        let all_control = Control::Choice(Sources::ALL);
        let mut label = Line::from(mode(all, "All enabled", all_control));
        self.all
            .set(Rect::new(area.x, area.y, 2 + label.width() as u16, 1));
        if area.width >= CUSTOM_MIN_WIDTH {
            let gap = if self.focus() == Control::Custom {
                format!(" {} ", theme::LIST_POINTER)
            } else {
                "   ".into()
            };
            label.push_span(gap);
            let custom = mode(!all, "Custom", Control::Custom);
            self.custom.set(Rect::new(
                area.x + 2 + label.width() as u16,
                area.y,
                custom.width() as u16,
                1,
            ));
            label.push_span(custom);
        }
        let total = ORDER.iter().filter(|&&p| self.enabled.allows(p)).count();
        let count = ORDER.iter().filter(|&&p| active.allows(p)).count();
        let summary = if count == 0 {
            "Unavailable".into()
        } else {
            format!("{count} of {total} selected")
        };
        let gap = usize::from(area.width).saturating_sub(2 + label.width() + summary.len());
        if gap > 0 {
            label.push_span(" ".repeat(gap));
            label.push_span(summary);
        }
        frame.render_widget(
            theme::choice_line(label, self.focus() == all_control, true),
            area,
        );
    }

    fn toggle(&mut self, choice: Sources) {
        self.focus_choice(choice);
        self.save_failed = false;
        if choice == Sources::ALL {
            self.choice = Sources::ALL;
            return;
        }
        let provider = ORDER.into_iter().find(|&p| choice.allows(p)).unwrap();
        let current = if self.choice == Sources::ALL {
            self.enabled
        } else {
            self.choice
        };
        let Some(updated) = current.toggle(provider) else {
            return;
        };
        let active = updated.intersect(self.enabled);
        if active != Sources::UNAVAILABLE {
            self.choice = if active == self.enabled {
                Sources::ALL
            } else {
                updated
            };
        }
    }

    fn dialog(&self, screen: Rect) -> Dialog {
        Dialog::new(
            screen,
            self.cursor_row(),
            self.enabled,
            &self.scroll.borrow(),
        )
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
        if self.settings.get().contains(point) {
            return Some(Control::Settings);
        }
        if self.all.get().contains(point) {
            return Some(Control::Choice(Sources::ALL));
        }
        if self.custom.get().contains(point) {
            return Some(Control::Custom);
        }
        if apply.contains(point) {
            return Some(Control::Apply);
        }
        if toggle.contains(point) {
            return Some(self.cursor.get());
        }

        dialog
            .options
            .into_iter()
            .zip(options(self.enabled))
            .skip(1)
            .find_map(|(row, choice)| row.contains(point).then_some(Control::Choice(choice)))
    }

    fn available(&self, choice: Sources) -> bool {
        choice.intersect(self.enabled) != Sources::UNAVAILABLE
    }

    fn focus_choice(&mut self, choice: Sources) {
        self.footer_focus.set(None);
        self.cursor.set(Control::Choice(choice));
        self.scroll.get_mut().reveal_selection();
    }

    fn focus(&self) -> Control {
        self.footer_focus.get().unwrap_or(self.cursor.get())
    }

    fn cursor_row(&self) -> Sources {
        match self.cursor.get() {
            Control::Choice(choice) => choice,
            _ => Sources::ALL,
        }
    }

    fn footer_controls(&self) -> impl Iterator<Item = (Control, Rect)> {
        let [apply, cancel, toggle] = self.actions.get();
        [
            (Control::Apply, apply),
            (Control::Cancel, cancel),
            (Control::Toggle, toggle),
            (Control::Settings, self.settings.get()),
        ]
        .into_iter()
        .filter(|(_, area)| !area.is_empty())
    }

    fn change_section(&mut self, forward: bool) {
        let first_provider = options(self.enabled)[1];
        let footer = self.footer_controls().next().map(|(control, _)| control);
        let modes = Control::Choice(Sources::ALL);
        let providers = Control::Choice(first_provider);

        let next = match (self.focus(), forward) {
            (Control::Choice(Sources::ALL) | Control::Custom, true) => providers,
            (Control::Choice(Sources::ALL) | Control::Custom, false) => footer.unwrap_or(providers),
            (Control::Choice(_), true) => footer.unwrap_or(modes),
            (Control::Choice(_), false) => modes,
            (_, true) => modes,
            (_, false) => providers,
        };
        match next {
            Control::Choice(choice) => self.focus_choice(choice),
            action => self.footer_focus.set(Some(action)),
        }
    }

    fn navigate(&mut self, forward: bool, dialog: &Dialog) {
        match self.focus() {
            Control::Choice(Sources::ALL) | Control::Custom => {
                if forward && dialog.options[0].width >= CUSTOM_MIN_WIDTH {
                    self.cursor.set(Control::Custom);
                } else if !forward {
                    self.focus_choice(Sources::ALL);
                }
            }
            Control::Choice(current) => {
                let mut providers = ORDER;
                if !forward {
                    providers.reverse();
                }

                let mut choices = providers.into_iter().map(Sources::only);
                choices.find(|&choice| choice == current);
                if let Some(next) = choices.find(|&choice| self.available(choice)) {
                    self.focus_choice(next);
                }
            }
            current => {
                let controls: Vec<_> = self.footer_controls().map(|(control, _)| control).collect();
                let Some(index) = controls.iter().position(|&control| control == current) else {
                    return;
                };
                let next = if forward {
                    index + 1
                } else {
                    index.saturating_sub(1)
                };
                if let Some(&action) = controls.get(next) {
                    self.footer_focus.set(Some(action));
                }
            }
        }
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
            let choices = &options(self.enabled)[window];
            let enabled = |choice: &Sources| self.available(*choice);
            let next = if start > previous {
                choices.iter().copied().rfind(enabled)
            } else {
                choices.iter().copied().find(enabled)
            };
            // A viewport containing only disabled rows must not toggle an offscreen choice.
            if let Some(choice) = next.or_else(|| choices.first().copied()) {
                self.focus_choice(choice);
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
                KeyCode::Char('s') if visible => return Some(Control::Settings),
                KeyCode::Tab => self.change_section(!key.modifiers.contains(KeyModifiers::SHIFT)),
                KeyCode::BackTab => self.change_section(false),
                KeyCode::Home => self.focus_choice(Sources::ALL),
                KeyCode::End => {
                    if let Some(last) = ORDER.into_iter().rfind(|&p| self.enabled.allows(p)) {
                        self.focus_choice(Sources::only(last));
                    }
                }
                KeyCode::Up | KeyCode::Left | KeyCode::Char('k' | 'h') => {
                    self.navigate(false, &dialog)
                }
                KeyCode::Down | KeyCode::Right | KeyCode::Char('j' | 'l') => {
                    self.navigate(true, &dialog);
                }
                KeyCode::Enter | KeyCode::Char(' ')
                    if visible && key.kind == KeyEventKind::Press =>
                {
                    return Some(match self.focus() {
                        Control::Choice(_) | Control::Custom if key.code == KeyCode::Enter => {
                            Control::Apply
                        }
                        Control::Choice(_) | Control::Custom | Control::Toggle => self.cursor.get(),
                        action => action,
                    });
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
        hover.paint_all(frame, [self.all.get(), self.custom.get()]);
        for (area, choice) in dialog
            .options
            .into_iter()
            .zip(options(self.enabled))
            .skip(1)
        {
            if self.available(choice) {
                hover.paint(frame, area);
            }
        }

        hover.paint_all(frame, self.actions.get());
        hover.paint(frame, self.settings.get());
    }

    pub(super) fn draw(&self, frame: &mut Frame) {
        let dialog = self.dialog(frame.area());
        let title = if self.save_failed {
            " Could not save settings "
        } else if self.browse {
            " Browse providers "
        } else {
            " What's new providers "
        };
        theme::draw_dialog(frame, dialog.area, title);

        if self.cursor.get() == Control::Custom && dialog.options[0].width < CUSTOM_MIN_WIDTH {
            self.cursor.set(Control::Choice(Sources::ALL));
        }
        self.all.set(Rect::ZERO);
        self.custom.set(Rect::ZERO);
        self.settings.set(Rect::ZERO);
        self.draw_footer(frame, &dialog);
        let active = self.choice.intersect(self.enabled);
        let mut first_disabled = true;
        for (area, choice) in dialog.options.into_iter().zip(options(self.enabled)) {
            if area.is_empty() {
                continue;
            }
            if choice == Sources::ALL {
                self.draw_modes(frame, area, active);
                if dialog.list.height >= SECTION_HEIGHT {
                    view::draw_footer_rule(
                        frame,
                        Rect {
                            y: area.y + 1,
                            ..area
                        },
                    );
                    provider_catalog::columns(
                        frame,
                        Rect {
                            y: area.y + 2,
                            ..area
                        },
                        None,
                        false,
                    );
                }
                continue;
            }

            let provider = ORDER.into_iter().find(|&p| choice.allows(p)).unwrap();
            let disabled = !self.available(choice);
            if disabled && first_disabled && dialog.list.height >= SECTION_HEIGHT {
                let heading = Rect {
                    y: area.y - 1,
                    ..area
                };
                view::draw_footer_rule(frame, heading);
                let label = Line::styled(" Off in Settings ", theme::title(true));
                let title = Rect::new(area.x + 3, heading.y, area.width.saturating_sub(3), 1);
                frame.render_widget(label, title);
                first_disabled = false;
            }
            let focused = self.focus() == Control::Choice(choice);
            let mut line = if disabled {
                Line::from(vec![
                    Span::raw("  "),
                    terminal_icons::checkbox(false),
                    Span::raw(provider.name()),
                ])
                .style(theme::muted())
            } else {
                let checked = active.allows(provider);
                let label = Line::from(vec![
                    terminal_icons::checkbox(checked),
                    Span::raw(provider.name()),
                ]);
                theme::choice_line(label, focused, true)
            };
            if focused {
                frame
                    .buffer_mut()
                    .set_style(area, theme::selected_control(theme::TEXT));
                line = line.style(theme::selected_control(theme::TEXT));
            }
            frame.render_widget(Paragraph::new(line), area);
            provider_catalog::columns(frame, area, Some(provider), disabled);
        }

        if dialog.labels_visible() {
            self.scroll
                .borrow_mut()
                .draw(frame, dialog.list, dialog.rows, dialog.start, true);
        }
    }

    fn draw_footer(&self, frame: &mut Frame, dialog: &Dialog) {
        if !dialog.labels_visible() {
            self.scroll.borrow_mut().clear_geometry();
            self.actions.set([Rect::default(); 3]);
            self.footer_focus.set(None);
            return;
        }

        view::draw_footer_rule(frame, dialog.rule);
        let mut footer = dialog.footer;
        for label in ["Provider settings", "Settings"] {
            let settings = Line::from(vec![
                theme::keycap("s"),
                Span::styled(format!(" {label}"), theme::ACCENT),
            ]);
            let width = settings.width() as u16;
            if footer.width >= width + 37 && !footer.is_empty() {
                let target = Rect::new(footer.right() - width, footer.y, width, 1);
                frame.render_widget(settings, target);
                self.settings.set(target);
                footer.width -= width + 1;
                break;
            }
        }
        self.actions.set(view::draw_checklist_actions(
            frame,
            footer,
            self.available(self.cursor_row()),
        ));

        if let Some(focused) = self.footer_focus.get() {
            if let Some((_, area)) = self
                .footer_controls()
                .find(|(action, _)| *action == focused)
            {
                frame
                    .buffer_mut()
                    .set_style(area, theme::selected_control(theme::TEXT).underlined());
            } else {
                self.footer_focus.set(None);
            }
        }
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

        let focus = if options(settings.sources).contains(&choice)
            && choice.intersect(settings.sources) != Sources::UNAVAILABLE
        {
            choice
        } else {
            Sources::ALL
        };
        self.provider_picker = Some(Picker {
            choice,
            cursor: Cell::new(Control::Choice(focus)),
            footer_focus: Cell::default(),
            browse: self.browse.is_some(),
            settings: Cell::default(),
            all: Cell::default(),
            custom: Cell::default(),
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
                picker.toggle(choice);
            }
            Some(Control::Custom) => {
                if picker.choice == Sources::ALL
                    && let Some(provider) = ORDER.into_iter().find(|&p| picker.enabled.allows(p))
                {
                    let first = Sources::only(provider);
                    picker.focus_choice(first);
                    if first != picker.enabled {
                        picker.choice = first;
                    }
                }
            }
            Some(Control::Settings) => {
                self.settings = Some(SettingsDialog::providers(self.editor_settings));
            }
            Some(Control::Cancel) => self.provider_picker = None,
            Some(Control::Apply) => {
                let mut settings = self.editor_settings;
                if picker.browse {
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
fn mode_navigation_stops_at_each_edge_without_changing_the_draft() {
    let mut workspace = Workspace::default();
    workspace.open_provider_picker();
    let picker = workspace.provider_picker.as_mut().unwrap();
    let screen = Rect::new(0, 0, 144, 43);

    for (next, previous) in [
        (KeyCode::Down, KeyCode::Up),
        (KeyCode::Right, KeyCode::Left),
        (KeyCode::Char('j'), KeyCode::Char('k')),
        (KeyCode::Char('l'), KeyCode::Char('h')),
    ] {
        for _ in 0..2 {
            assert_eq!(picker.handle(Event::Key(next.into()), screen), None);
            assert_eq!(picker.focus(), Control::Custom);
        }
        for _ in 0..2 {
            assert_eq!(picker.handle(Event::Key(previous.into()), screen), None);
            assert_eq!(picker.focus(), Control::Choice(Sources::ALL));
        }
        assert_eq!(picker.choice, Sources::ALL);
    }
}

#[test]
fn tab_cycles_visible_sections_and_arrows_skip_disabled_providers() {
    let mut workspace = Workspace::default();
    workspace.open_provider_picker();
    let picker = workspace.provider_picker.as_mut().unwrap();
    let screen = Rect::new(0, 0, 144, 43);
    let backend = ratatui::backend::TestBackend::new(screen.width, screen.height);
    let mut terminal = ratatui::Terminal::new(backend).unwrap();

    for enabled in [Sources::ARXIV_OPEN_ALEX, Sources::ARXIV] {
        picker.refresh(enabled);
        terminal.draw(|frame| picker.draw(frame)).unwrap();
        let first = Control::Choice(options(enabled)[1]);
        let all = Control::Choice(Sources::ALL);

        for (key, expected) in [
            (KeyCode::Tab, first),
            (KeyCode::Up, first),
            (KeyCode::Down, Control::Choice(Sources::ARXIV)),
            (KeyCode::Down, Control::Choice(Sources::ARXIV)),
            (KeyCode::Tab, Control::Apply),
            (KeyCode::Left, Control::Apply),
            (KeyCode::Right, Control::Cancel),
            (KeyCode::Char('j'), Control::Toggle),
            (KeyCode::Down, Control::Settings),
            (KeyCode::Right, Control::Settings),
            (KeyCode::Tab, all),
            (KeyCode::BackTab, Control::Apply),
            (KeyCode::BackTab, first),
            (KeyCode::BackTab, all),
        ] {
            assert_eq!(picker.handle(Event::Key(key.into()), screen), None);
            assert_eq!(picker.focus(), expected, "{key:?}");
            assert_eq!(picker.choice, Sources::ALL);
        }
    }
}

#[test]
fn footer_activates_the_focused_action_and_preserves_the_draft_through_settings() {
    let mut workspace = Workspace::default();
    let screen = Rect::new(0, 0, 144, 43);
    workspace.screen.set(screen);
    workspace.open_provider_picker();
    let backend = ratatui::backend::TestBackend::new(screen.width, screen.height);
    let mut terminal = ratatui::Terminal::new(backend).unwrap();
    let picker = workspace.provider_picker.as_ref().unwrap();
    terminal.draw(|frame| picker.draw(frame)).unwrap();

    for key in [
        KeyCode::Tab,
        KeyCode::Char(' '),
        KeyCode::Tab,
        KeyCode::Right,
        KeyCode::Right,
        KeyCode::Right,
        KeyCode::Enter,
    ] {
        let _ = workspace.handle_key(key.into());
    }
    assert!(workspace.settings.is_some());
    let _ = workspace.handle_key(KeyCode::Esc.into());

    let picker = workspace.provider_picker.as_ref().unwrap();
    assert_eq!(picker.focus(), Control::Settings);
    assert_eq!(
        picker.choice,
        Sources::ALL.toggle(Provider::OpenAlex).unwrap()
    );

    for key in [KeyCode::Left, KeyCode::Left, KeyCode::Enter] {
        let _ = workspace.handle_key(key.into());
    }
    assert!(workspace.provider_picker.is_none());
    assert_eq!(workspace.editor_settings.inbox_provider, Sources::ALL);
}

#[test]
fn compact_picker_skips_hidden_actions_and_recovers_focus_after_resize() {
    let mut workspace = Workspace::default();
    workspace.open_provider_picker();
    let picker = workspace.provider_picker.as_mut().unwrap();
    let draw = |picker: &Picker, width, height| {
        let backend = ratatui::backend::TestBackend::new(width, height);
        let mut terminal = ratatui::Terminal::new(backend).unwrap();
        terminal.draw(|frame| picker.draw(frame)).unwrap();
        Rect::new(0, 0, width, height)
    };

    let short = draw(picker, 36, 7);
    picker.handle(Event::Key(KeyCode::BackTab.into()), short);
    assert_eq!(picker.focus(), Control::Apply);
    for _ in 0..3 {
        picker.handle(Event::Key(KeyCode::Right.into()), short);
    }
    assert_eq!(picker.focus(), Control::Toggle);
    assert_eq!(
        picker.handle(Event::Key(KeyCode::Enter.into()), short),
        Some(Control::Choice(Sources::ALL))
    );

    let tiny = draw(picker, 26, 5);
    assert_eq!(picker.focus(), Control::Choice(Sources::ALL));
    picker.handle(Event::Key(KeyCode::Down.into()), tiny);
    assert_eq!(picker.focus(), Control::Choice(Sources::ALL));

    picker.handle(Event::Key(KeyCode::BackTab.into()), tiny);
    assert_eq!(picker.focus(), Control::Choice(Sources::OPEN_ALEX));
    picker.handle(Event::Key(KeyCode::Tab.into()), tiny);
    assert_eq!(picker.focus(), Control::Choice(Sources::ALL));
}

#[test]
fn off_section_divider_sits_directly_above_the_first_disabled_provider() {
    let mut workspace = Workspace::default();
    workspace.open_provider_picker();
    let picker = workspace.provider_picker.as_mut().unwrap();
    let backend = ratatui::backend::TestBackend::new(144, 43);
    let mut terminal = ratatui::Terminal::new(backend).unwrap();

    picker.refresh(Sources::ARXIV_OPEN_ALEX);
    terminal.draw(|frame| picker.draw(frame)).unwrap();
    let screen = terminal.backend().to_string();
    let mut lines = screen.lines();
    let heading = lines.find(|line| line.contains("Off in Settings")).unwrap();
    assert!(heading.contains("─── Off in Settings ─"));
    let checkbox = terminal_icons::checkbox(false);
    let disabled = format!("{}Europe PMC", checkbox.content);
    assert!(lines.next().unwrap().contains(&disabled));

    let row = picker.dialog(Rect::new(0, 0, 144, 43)).options[3];
    let buffer = terminal.backend().buffer();
    assert_eq!(buffer[(row.x + 2, row.y)].fg, theme::MUTED);
    assert_eq!(buffer[(row.x + 4, row.y)].fg, theme::MUTED);

    picker.refresh(Sources::ALL);
    terminal.draw(|frame| picker.draw(frame)).unwrap();
    assert!(!terminal.backend().to_string().contains("Off in Settings"));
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
        let row =
            Dialog::new(screen, Sources::ALL, Sources::ALL, &ListScroll::default()).options[1];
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
        Some(Control::Choice(Sources::OPEN_ALEX))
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
        assert_eq!(picker.cursor_row(), options(Sources::ALL)[last]);
        assert_eq!(picker.choice, Sources::ALL);

        draw(&workspace, Rect::new(0, 0, 80, 18));
        let scrolled = draw(&workspace, screen);
        assert!(!scrolled.options[4].is_empty());
        let click = MouseEventKind::Down(MouseButton::Left);
        workspace.handle_provider_picker(mouse(scrolled.options[4], click));
        workspace.handle_provider_picker(Event::Key(KeyCode::Enter.into()));
        assert_eq!(
            workspace.editor_settings.inbox_provider,
            Sources::ALL.toggle(Provider::Doaj).unwrap()
        );

        workspace.open_provider_picker();
        draw(&workspace, screen);
        workspace.handle_provider_picker(mouse(scrolled.options[1], MouseEventKind::ScrollUp));
        let picker = workspace.provider_picker.as_ref().unwrap();
        assert_eq!(picker.cursor_row(), Sources::ALL);
        assert_eq!(picker.choice, Sources::ALL.toggle(Provider::Doaj).unwrap());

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
            Sources::ALL
                .toggle(Provider::Doaj)
                .unwrap()
                .toggle(ORDER[9])
                .unwrap()
        );
    }
}

#[test]
fn provider_subsets_keep_disabled_preferences_and_follow_all_after_rechecking() {
    let mut workspace = Workspace::default();
    workspace.open_provider_picker();
    let picker = workspace.provider_picker.as_mut().unwrap();
    picker.refresh(Sources::ARXIV_OPEN_ALEX);
    picker.toggle(Sources::OPEN_ALEX);
    assert_eq!(picker.choice, Sources::ARXIV);

    picker.toggle(Sources::ARXIV);
    assert_eq!(picker.choice, Sources::ARXIV);
    picker.refresh(Sources::OPEN_ALEX);
    assert_eq!(
        picker.choice.intersect(picker.enabled),
        Sources::UNAVAILABLE
    );
    picker.refresh(Sources::ARXIV_OPEN_ALEX);
    assert_eq!(picker.choice, Sources::ARXIV);

    picker.toggle(Sources::OPEN_ALEX);
    assert_eq!(picker.choice, Sources::ALL);
    picker.refresh(Sources::ALL);
    assert!(picker.choice.allows(Provider::Doaj));
}

#[test]
fn provider_settings_return_to_the_draft_and_persist_an_explicit_pair() {
    let root = tempfile::tempdir().unwrap();
    let open =
        || Workspace::with_profile(root.path().join("library"), root.path().join("pdf")).unwrap();
    let mut workspace = open();
    workspace.screen.set(Rect::new(0, 0, 144, 43));
    workspace.open_provider_picker();
    for provider in &ORDER[2..] {
        workspace
            .provider_picker
            .as_mut()
            .unwrap()
            .toggle(Sources::only(*provider));
    }
    let _ = workspace.handle_key(KeyCode::Char('s').into());
    assert!(workspace.settings.is_some());
    let _ = workspace.handle_key(KeyCode::Esc.into());
    assert!(workspace.settings.is_none());
    assert_eq!(
        workspace.provider_picker.as_ref().unwrap().choice,
        Sources::ARXIV_OPEN_ALEX
    );
    let _ = workspace.handle_key(KeyCode::Enter.into());
    drop(workspace);

    let restored = open().editor_settings;
    assert_eq!(restored.inbox_provider, Sources::ARXIV_OPEN_ALEX);
    assert_eq!(restored.browse_provider, Sources::ALL);
    assert_eq!(restored.sources, Sources::ALL);
}
