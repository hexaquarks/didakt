mod general;
pub(super) mod providers;
mod theme_picker;

use std::{
    cell::RefCell,
    io,
    path::{Path, PathBuf},
};

use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind,
};
use ratatui::{
    Frame,
    layout::{Alignment, Constraint, Layout, Margin, Position, Rect},
    text::{Line, Span},
    widgets::{Block, Borders, Paragraph},
};
use serde::{Deserialize, Serialize};

use super::{
    Workspace, keybindings::PrefixKey, paper_side::PaperSideMode, shortcut_help::ShortcutHelp,
    workspace_state,
};
use crate::{
    assistant::ExplanationLevel,
    discovery::{OpenAlexQuota, Provider, Sources},
    scrollbar::ListScroll,
    theme,
};
use general::Preference;
use theme::ThemeName;
use theme_picker::ThemePicker;

const DIALOG_WIDTH: u16 = 106;
const DIALOG_HEIGHT: u16 = 23;
const SIDEBAR_WIDTH: u16 = 17;
const STACKED_WIDTH: u16 = 61;
const PADDED_HEIGHT: u16 = 12;
const LAST_PROVIDER: &str = "Keep one provider enabled";
const SECTION_HEIGHT: u16 = 9;
const FOOTER_RULE_HEIGHT: u16 = 10;
const STACKED_MENU_GAP_HEIGHT: u16 = 8;
const PROVIDER_LABEL: &str = "Paper provider";
const GENERAL_LABEL: &str = "General";
const MENU_ROW_WIDTH: u16 =
    (GENERAL_LABEL.len() + PROVIDER_LABEL.len() + KEYBINDINGS_LABEL.len() + 2) as u16;
const CANCEL_LABEL: &str = "Cancel";
const APPLY_LABEL: &str = "Apply";
const RECORDING_LABEL: &str = "Press keys…";
const KEYBINDINGS_LABEL: &str = "Keybindings";

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EditorInputMode {
    #[default]
    Standard,
    Vim,
}

impl EditorInputMode {
    fn label(self) -> &'static str {
        match self {
            Self::Standard => "Standard",
            Self::Vim => "Vim",
        }
    }

    fn toggle(self) -> Self {
        match self {
            Self::Standard => Self::Vim,
            Self::Vim => Self::Standard,
        }
    }
}

#[derive(Clone, Copy, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum PdfFit {
    #[default]
    Width,
    Page,
}

#[derive(Clone, Copy, Eq, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub(super) struct EditorSettings {
    pub(super) prefix_key: PrefixKey,
    #[serde(default)]
    pub(super) include_without_pdf: bool,
    pub(super) input_mode: EditorInputMode,
    pub(super) sources: Sources,
    #[serde(
        default,
        deserialize_with = "screen_choice",
        serialize_with = "save_choice"
    )]
    pub(super) browse_provider: Sources,
    #[serde(
        default,
        deserialize_with = "screen_choice",
        serialize_with = "save_choice"
    )]
    pub(super) inbox_provider: Sources,
    pub(super) auto_copy: bool,
    pdf_fit: PdfFit,
    chat_level: ExplanationLevel,
    pub(super) reader_sidebar: bool,
    pub(super) sidebar_tab: Option<PaperSideMode>,
    #[serde(default, deserialize_with = "theme_choice")]
    pub(super) theme: ThemeName,
}

impl Default for EditorSettings {
    fn default() -> Self {
        Self {
            prefix_key: PrefixKey::default(),
            include_without_pdf: false,
            input_mode: EditorInputMode::default(),
            sources: Sources::default(),
            browse_provider: Sources::default(),
            inbox_provider: Sources::default(),
            auto_copy: true,
            pdf_fit: PdfFit::default(),
            chat_level: ExplanationLevel::default(),
            reader_sidebar: true,
            sidebar_tab: None,
            theme: ThemeName::default(),
        }
    }
}

// A bad theme name must not reset the editor or the user's provider choices.
fn theme_choice<'de, D: serde::Deserializer<'de>>(input: D) -> Result<ThemeName, D::Error> {
    let value = serde_json::Value::deserialize(input)?;
    Ok(serde_json::from_value(value).unwrap_or_default())
}

// Keep the historical "both" screen value distinct from an explicit pair.
fn save_choice<S: serde::Serializer>(choice: &Sources, output: S) -> Result<S::Ok, S::Error> {
    if *choice == Sources::ARXIV_OPEN_ALEX {
        return output.serialize_str("arxiv_open_alex");
    }
    choice.serialize(output)
}

fn screen_choice<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Sources, D::Error> {
    let name = String::deserialize(input)?;
    match name.as_str() {
        "both" => Ok(Sources::ALL),
        "arxiv_open_alex" => Ok(Sources::ARXIV_OPEN_ALEX),
        _ => Sources::try_from(name).map_err(serde::de::Error::custom),
    }
}

impl EditorSettings {
    pub(super) fn filter_label(self, choice: Sources) -> Sources {
        if choice == Sources::ALL {
            return Sources::ALL;
        }
        choice.intersect(self.sources)
    }

    pub(super) fn browse_sources(self) -> Sources {
        self.browse_provider.intersect(self.sources)
    }

    pub(super) fn inbox_sources(self) -> Sources {
        self.inbox_provider.intersect(self.sources)
    }

    fn save(self, path: &Path, previous: Self) -> io::Result<()> {
        // The provider picker shares this file. Merge only changed fields, preserving
        // unknown keys and unrelated changes made since this workspace opened.
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return workspace_state::save(path, &self);
            }
            Err(error) => return Err(error),
        };
        let mut saved: serde_json::Map<String, serde_json::Value> = serde_json::from_slice(&bytes)?;
        let before = serde_json::to_value(previous)?;
        let after = serde_json::to_value(self)?;
        for (name, value) in after.as_object().expect("settings serialize as an object") {
            if before.get(name) != Some(value) {
                saved.insert(name.clone(), value.clone());
            }
        }

        let saved = serde_json::Value::Object(saved);
        Self::deserialize(&saved)?;
        workspace_state::save(path, &saved)
    }

    pub(super) fn path(library: &Path) -> PathBuf {
        workspace_state::profile_path(library, "editor-settings.json")
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Section {
    General,
    Sources,
    Keybindings,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Control {
    Sidebar,
    Row(Preference),
    Prefix,
    Reset,
    Bindings,
    Source(Provider),
    ReadableOnly,
    Cancel,
    Apply,
}

pub(super) struct SettingsDialog {
    draft: EditorSettings,
    original_theme: ThemeName,
    picker: Option<ThemePicker>,
    focus: Control,
    section: Section,
    recording: bool,
    bindings: ShortcutHelp,
    detail: Provider,
    general_scroll: RefCell<ListScroll>,
    sources_scroll: RefCell<ListScroll>,
    details_scroll: RefCell<ListScroll>,
    error: Option<&'static str>,
}

pub(super) enum SettingsAction {
    Cancel,
    Apply(EditorSettings),
}

struct SettingsLayout {
    dialog: Rect,
    sidebar: [Rect; 3],
    divider: Rect,
    content: Rect,
    hints: Rect,
    cancel: Rect,
    apply: Rect,
}

fn dialog_area(screen: Rect) -> Rect {
    let width = screen.width.min(DIALOG_WIDTH);
    let height = screen.height.min(DIALOG_HEIGHT);
    Rect::new(
        screen.x + (screen.width - width) / 2,
        screen.y + (screen.height - height) / 2,
        width,
        height,
    )
}

impl SettingsLayout {
    fn usable(&self) -> bool {
        self.content.width >= general::MIN_WIDTH && self.content.height > 0
    }

    fn new(screen: Rect) -> Self {
        let dialog = dialog_area(screen);
        let width = dialog.width;
        let stacked = width < STACKED_WIDTH;
        let inset = if width < MENU_ROW_WIDTH + 6 {
            1
        } else {
            1 + theme::PANEL_PADDING
        };
        let inner = dialog.inner(Margin::new(inset, 1));
        let padded = dialog.height >= PADDED_HEIGHT;
        let separate = inner.width < LAST_PROVIDER.len() as u16 + 22 && padded;
        let [_, body, _, actions] = Layout::vertical([
            Constraint::Length(u16::from(padded)),
            Constraint::Min(0),
            Constraint::Length(u16::from(dialog.height >= FOOTER_RULE_HEIGHT)),
            Constraint::Length(if separate { 2 } else { 1 }),
        ])
        .areas(inner);

        let (sidebar, divider, content) = if stacked {
            let (menu, content) = stacked_menu(body, dialog);
            (menu, Rect::default(), content)
        } else {
            let gap = if width >= DIALOG_WIDTH { 2 } else { 1 };
            let [menu, divider, content] = Layout::horizontal([
                Constraint::Length(SIDEBAR_WIDTH),
                Constraint::Length(1),
                Constraint::Min(0),
            ])
            .spacing(gap)
            .areas(body);

            let grouped = menu.height >= SECTION_HEIGHT;
            let [general, providers, _, keys, _] = Layout::vertical([
                Constraint::Length(1),
                Constraint::Length(1),
                Constraint::Length(u16::from(grouped)),
                Constraint::Length(1),
                Constraint::Min(0),
            ])
            .areas(menu);
            ([general, providers, keys], divider, content)
        };

        let [hints, footer] =
            Layout::vertical([Constraint::Length(u16::from(separate)), Constraint::Min(0)])
                .areas(actions);
        let [mut shortcuts, cancel, apply] = Layout::horizontal([
            Constraint::Min(0),
            Constraint::Length(CANCEL_LABEL.len() as u16 + 4),
            Constraint::Length(APPLY_LABEL.len() as u16 + 4),
        ])
        .spacing(1)
        .areas(footer);

        if separate {
            shortcuts = hints;
        }

        Self {
            dialog,
            sidebar,
            divider,
            content,
            hints: shortcuts,
            cancel,
            apply,
        }
    }
}

fn with_marker_space(mut area: Rect, dialog: Rect) -> Rect {
    if area.x == dialog.x + 1 && area.width > 0 {
        area.x += 1;
        area.width -= 1;
    }
    area
}

fn stacked_menu(body: Rect, dialog: Rect) -> ([Rect; 3], Rect) {
    let single_row = body.width >= MENU_ROW_WIDTH;
    let [menu, content] = Layout::vertical([
        Constraint::Length(if single_row { 1 } else { 2 }),
        Constraint::Min(0),
    ])
    .spacing(u16::from(body.height >= STACKED_MENU_GAP_HEIGHT))
    .areas(body);

    // At exactly 36 columns, wrapping would hide provider details on six-line screens.
    let menu = if menu.width == MENU_ROW_WIDTH {
        menu
    } else {
        with_marker_space(menu, dialog)
    };

    if single_row {
        let sidebar = Layout::horizontal([
            Constraint::Length(GENERAL_LABEL.len() as u16),
            Constraint::Length(PROVIDER_LABEL.len() as u16),
            Constraint::Length(KEYBINDINGS_LABEL.len() as u16),
        ])
        .flex(ratatui::layout::Flex::SpaceBetween)
        .areas(menu);
        return (sidebar, content);
    }

    let [top, bottom] = Layout::vertical([Constraint::Length(1); 2]).areas(menu);
    let [general, providers] = Layout::horizontal([
        Constraint::Length(GENERAL_LABEL.len() as u16 + 2),
        Constraint::Min(0),
    ])
    .areas(top);
    ([general, providers, bottom], content)
}

impl SettingsDialog {
    pub(super) fn providers(draft: EditorSettings) -> Self {
        let mut dialog = Self::new(draft);
        dialog.select_section(Section::Sources);
        dialog.select(Control::Source(dialog.detail));
        dialog
    }

    pub(super) fn new(draft: EditorSettings) -> Self {
        Self {
            draft,
            original_theme: draft.theme,
            picker: None,
            focus: Control::Sidebar,
            section: Section::General,
            recording: false,
            bindings: ShortcutHelp::new(draft.prefix_key),
            detail: Provider::OpenAlex,
            general_scroll: RefCell::default(),
            sources_scroll: RefCell::default(),
            details_scroll: RefCell::default(),
            error: None,
        }
    }

    pub(super) fn recording(&self) -> bool {
        self.recording
    }

    fn set_prefix(&mut self, key: PrefixKey) {
        self.recording = false;
        self.error = None;
        self.draft.prefix_key = key;
        self.bindings.prefix_key = key;
    }

    fn capture(&mut self, key: KeyEvent) {
        if key.kind != KeyEventKind::Press {
            return;
        }

        self.set_prefix(PrefixKey::record(key));
    }

    pub(super) fn handle(&mut self, event: Event, screen: Rect) -> Option<SettingsAction> {
        if self.recording {
            match event {
                Event::Key(key) => {
                    self.capture(key);
                    return None;
                }
                Event::Mouse(mouse) if mouse.kind == MouseEventKind::Down(MouseButton::Left) => {
                    self.recording = false;
                    self.error = None;
                }
                _ => return None,
            }
        }

        if self.picker.is_some() {
            self.handle_theme_picker(event, screen);
            return None;
        }

        // Keyboard input can arrive before the first frame supplies a terminal size.
        if screen != Rect::ZERO && !SettingsLayout::new(screen).usable() {
            return matches!(event, Event::Key(key) if key.code == KeyCode::Esc)
                .then_some(SettingsAction::Cancel);
        }

        let mouse = matches!(event, Event::Mouse(_));
        let handled = match self.section {
            Section::General if mouse || matches!(self.focus, Control::Row(_)) => {
                self.scroll_general(&event)
            }
            Section::Sources
                if mouse || matches!(self.focus, Control::Source(_) | Control::ReadableOnly) =>
            {
                self.scroll_details(&event)
            }
            Section::Keybindings => self.handle_bindings(&event, screen),
            _ => false,
        };
        if handled {
            return None;
        }

        match event {
            Event::Key(key) if key.modifiers == KeyModifiers::SHIFT && key.code == KeyCode::Tab => {
                self.move_focus(KeyCode::BackTab, screen);
            }
            Event::Key(key) if key.modifiers.is_empty() || key.code == KeyCode::BackTab => {
                match key.code {
                    KeyCode::Esc if matches!(self.focus, Control::Prefix | Control::Reset) => {
                        self.select(Control::Sidebar);
                    }
                    KeyCode::Esc => return Some(SettingsAction::Cancel),
                    KeyCode::Enter | KeyCode::Char(' ') => {
                        if screen.is_empty()
                            || !self.focus_area(&SettingsLayout::new(screen)).is_empty()
                        {
                            return self.activate();
                        }
                    }
                    code => self.move_focus(code, screen),
                }
            }
            Event::Mouse(mouse) if mouse.kind == MouseEventKind::Down(MouseButton::Left) => {
                return self.handle_click(screen, Position::new(mouse.column, mouse.row));
            }
            _ => {}
        }
        None
    }

    pub(super) fn paste(&mut self, text: &str) -> bool {
        self.focus == Control::Bindings && self.bindings.paste(text)
    }

    fn handle_bindings(&mut self, event: &Event, screen: Rect) -> bool {
        let layout = SettingsLayout::new(screen);
        let [_, _, area] = self.binding_areas(&layout);
        match event {
            Event::Key(key) if matches!(key.code, KeyCode::Tab | KeyCode::BackTab) => return false,
            Event::Key(key)
                if !area.is_empty()
                    && key.code == KeyCode::Char('/')
                    && matches!(
                        self.focus,
                        Control::Sidebar | Control::Prefix | Control::Reset
                    ) =>
            {
                self.select(Control::Bindings);
                if self.bindings.searching() {
                    return true;
                }
            }
            Event::Key(_) if self.focus == Control::Bindings => {}
            Event::Mouse(mouse) if area.contains(Position::new(mouse.column, mouse.row)) => {
                if mouse.kind == MouseEventKind::Down(MouseButton::Left) {
                    self.select(Control::Bindings);
                }
            }
            Event::Mouse(mouse)
                if matches!(mouse.kind, MouseEventKind::Drag(_) | MouseEventKind::Up(_)) => {}
            _ => return false,
        }

        if self.bindings.handle_settings(event.clone(), area) {
            self.select(Control::Sidebar);
        }
        true
    }

    fn scroll_details(&mut self, event: &Event) -> bool {
        if let Event::Mouse(mouse) = event {
            let sources = self.sources_scroll.get_mut();
            if sources.wheel(*mouse) || sources.mouse(*mouse).is_some() {
                if let Control::Source(provider) = self.focus {
                    let window = sources.start()..sources.visible_end(providers::ORDER.len());
                    let index =
                        crate::scrollbar::clamp_selection(providers::index(provider), &window);
                    self.select(Control::Source(providers::ORDER[index]));
                }
                return true;
            }
        }
        let scroll = self.details_scroll.get_mut();
        match event {
            Event::Key(key) if matches!(key.code, KeyCode::PageUp | KeyCode::PageDown) => {
                scroll.page(scroll.start(), key.code == KeyCode::PageDown);
                true
            }
            Event::Mouse(mouse) => scroll.wheel(*mouse) || scroll.mouse(*mouse).is_some(),
            _ => false,
        }
    }

    fn select_section(&mut self, section: Section) {
        self.section = section;
        self.error = None;
        self.select(Control::Sidebar);
    }

    fn select(&mut self, control: Control) {
        self.focus = control;
        if control != Control::Bindings {
            self.bindings.cancel_drag();
        }

        if let Control::Source(provider) = control {
            self.sources_scroll.get_mut().reveal_selection();
            if self.detail != provider {
                self.detail = provider;
                *self.details_scroll.get_mut() = ListScroll::default();
            }
        }

        if matches!(control, Control::Sidebar | Control::Row(_)) {
            self.general_scroll.get_mut().reveal_selection();
        }
    }

    fn content_focus(&self) -> Control {
        match self.section {
            Section::General => Control::Row(Preference::InputMode),
            Section::Sources => Control::Source(self.detail),
            Section::Keybindings => Control::Prefix,
        }
    }

    fn move_focus(&mut self, key: KeyCode, screen: Rect) {
        use Control::*;

        let target = match key {
            KeyCode::Tab => match self.focus {
                Sidebar => self.content_focus(),
                Prefix | Reset => Bindings,
                Cancel | Apply => Sidebar,
                _ => Cancel,
            },
            KeyCode::BackTab => match self.focus {
                Sidebar => Apply,
                Cancel | Apply if self.section == Section::Keybindings => Bindings,
                Bindings => Prefix,
                Cancel | Apply => self.content_focus(),
                _ => Sidebar,
            },
            KeyCode::Down | KeyCode::Char('j') => return self.move_within_section(true),
            KeyCode::Up | KeyCode::Char('k') => return self.move_within_section(false),
            KeyCode::Left | KeyCode::Right | KeyCode::Char('h' | 'l') => {
                let right = matches!(key, KeyCode::Right | KeyCode::Char('l'));
                match self.focus {
                    Sidebar | Prefix | Reset | Cancel | Apply => {
                        return self.move_within_section(right);
                    }
                    Row(row) => return self.step_choice(row, right),
                    _ => return,
                }
            }
            KeyCode::Home if matches!(self.focus, Source(_)) => Source(providers::ORDER[0]),
            KeyCode::End if matches!(self.focus, Source(_)) => {
                Source(*providers::ORDER.last().unwrap())
            }
            _ => return,
        };
        if target == Bindings
            && !screen.is_empty()
            && self.binding_areas(&SettingsLayout::new(screen))[2].is_empty()
        {
            self.select(if key == KeyCode::Tab { Cancel } else { Prefix });
        } else {
            self.select(target);
        }
    }

    fn move_within_section(&mut self, forward: bool) {
        use Control::*;

        let target = match self.focus {
            Sidebar => {
                let section = match (self.section, forward) {
                    (Section::General, true) | (Section::Keybindings, false) => Section::Sources,
                    (Section::Sources, true) => Section::Keybindings,
                    (Section::Sources, false) => Section::General,
                    _ => return,
                };
                return self.select_section(section);
            }
            Row(row) if forward => row.next(),
            Row(row) => row.previous(),
            Source(provider) => {
                let index = providers::index(provider);
                if forward {
                    providers::ORDER
                        .get(index + 1)
                        .copied()
                        .map_or(ReadableOnly, Source)
                } else {
                    Source(providers::ORDER[index.saturating_sub(1)])
                }
            }
            ReadableOnly if !forward => Source(*providers::ORDER.last().unwrap()),
            Prefix if forward => Reset,
            Reset if !forward => Prefix,
            Cancel if forward => Apply,
            Apply if !forward => Cancel,
            _ => return,
        };
        self.select(target);
    }

    fn handle_click(&mut self, screen: Rect, point: Position) -> Option<SettingsAction> {
        let layout = SettingsLayout::new(screen);
        let [general, sources, keys] = layout.sidebar;

        if general.contains(point) {
            self.select_section(Section::General);
        } else if sources.contains(point) {
            self.select_section(Section::Sources);
        } else if keys.contains(point) {
            self.select_section(Section::Keybindings);
        } else if layout.cancel.contains(point) {
            return Some(SettingsAction::Cancel);
        } else if layout.apply.contains(point) {
            self.select(Control::Apply);
            return self.activate();
        } else if self.section == Section::General {
            self.click_general(layout.content, point);
        } else if self.section == Section::Keybindings {
            let [prefix, reset, _] = self.binding_areas(&layout);
            if prefix.contains(point) {
                self.select(Control::Prefix);
            } else if reset.contains(point) {
                self.select(Control::Reset);
            } else {
                return None;
            }
            return self.activate();
        } else if providers::pdf_row(&layout).contains(point) {
            self.select(Control::ReadableOnly);
            return self.activate();
        } else if let Some(index) = self
            .provider_rows(&layout)
            .options
            .iter()
            .position(|area| area.contains(point))
        {
            let provider = providers::ORDER[index];
            self.select(Control::Source(provider));
            return self.activate();
        }
        None
    }

    fn binding_areas(&self, layout: &SettingsLayout) -> [Rect; 3] {
        let area = with_marker_space(layout.content, layout.dialog);
        let [row, list] = Layout::vertical([Constraint::Length(1), Constraint::Min(0)])
            .spacing(u16::from(area.height >= SECTION_HEIGHT))
            .areas(area);
        let value_width = Line::raw(self.draft.prefix_key.label())
            .width()
            .max(RECORDING_LABEL.chars().count());
        let prefix_width = ("  Prefix key    ".len() + value_width) as u16;
        let reset_width = "  Reset  ".len() as u16;
        let [prefix, reset, _] = Layout::horizontal([
            Constraint::Length(prefix_width.min(row.width.saturating_sub(reset_width + 1))),
            Constraint::Length(reset_width),
            Constraint::Min(0),
        ])
        .spacing(1)
        .areas(row);
        [prefix, reset, list]
    }

    fn focus_area(&self, layout: &SettingsLayout) -> Rect {
        match self.focus {
            Control::Sidebar => layout.sidebar[self.section as usize],
            Control::Prefix => self.binding_areas(layout)[0],
            Control::Reset => self.binding_areas(layout)[1],
            Control::Bindings => self.binding_areas(layout)[2],
            Control::ReadableOnly => providers::pdf_row(layout),
            Control::Source(provider) => {
                self.provider_rows(layout).options[providers::index(provider)]
            }
            Control::Cancel => layout.cancel,
            Control::Apply => layout.apply,
            Control::Row(_) => layout.content,
        }
    }

    fn activate(&mut self) -> Option<SettingsAction> {
        match self.focus {
            Control::Sidebar => self.select(self.content_focus()),
            Control::Row(row) => self.change(row, true),
            Control::Source(provider) => {
                if let Some(next) = self.draft.sources.toggle(provider) {
                    self.draft.sources = next;
                    self.error = None;
                } else {
                    self.error = Some(LAST_PROVIDER);
                }
            }
            Control::ReadableOnly => {
                self.draft.include_without_pdf = !self.draft.include_without_pdf
            }
            Control::Cancel => return Some(SettingsAction::Cancel),
            Control::Apply => return Some(SettingsAction::Apply(self.draft)),
            Control::Prefix => {
                self.recording = true;
                self.error = None;
            }
            Control::Reset => self.set_prefix(PrefixKey::default()),
            Control::Bindings => return None,
        }
        None
    }

    pub(super) fn hover_actions(&self, frame: &mut Frame, hover: &theme::Hover) {
        let layout = SettingsLayout::new(frame.area());
        if !layout.usable() {
            return;
        }
        if let Some(picker) = &self.picker {
            picker.hover(frame, hover, self.theme_menu_area(&layout));
            return;
        }

        hover.paint_all(frame, layout.sidebar);
        if self.section == Section::Sources {
            hover.paint_all(frame, self.provider_rows(&layout).options);
            hover.paint_all(frame, [providers::pdf_row(&layout)]);
        } else if self.section == Section::Keybindings {
            let [prefix, reset, area] = self.binding_areas(&layout);
            hover.paint_all(frame, [prefix, reset]);
            self.bindings.hover_settings(frame, hover, area);
        } else {
            self.hover_general(frame, hover, layout.content);
        }
        hover.paint_all(frame, [layout.cancel, layout.apply]);
    }

    pub(super) fn draw(&self, frame: &mut Frame, quota: Option<OpenAlexQuota>) {
        let layout = SettingsLayout::new(frame.area());
        let previewing =
            self.preview_theme() != self.draft.theme || self.draft.theme != self.original_theme;
        let notice = self.error.or(previewing.then_some("Theme preview"));
        let title = match notice {
            Some(message) if layout.dialog.width as usize >= message.len() + 15 => {
                format!("Settings — {message}")
            }
            Some(message) => message.to_owned(),
            None => "Settings".to_owned(),
        };
        theme::draw_dialog(frame, layout.dialog, &title);
        if !layout.usable() {
            frame.render_widget(
                Line::raw("Resize terminal"),
                layout.dialog.inner(Margin::new(1, 1)),
            );
            return;
        }

        frame.render_widget(
            Block::new()
                .borders(Borders::LEFT)
                .border_style(theme::muted()),
            layout.divider,
        );
        self.draw_menu(frame, &layout);

        match self.section {
            Section::Sources => self.draw_sources(frame, &layout, quota),
            Section::General => self.draw_general(frame, layout.content),
            Section::Keybindings => {
                let [prefix, reset, area] = self.binding_areas(&layout);
                let value = if self.recording {
                    RECORDING_LABEL.to_owned()
                } else {
                    self.draft.prefix_key.label()
                };
                let width = RECORDING_LABEL.chars().count();
                self.draw_control(
                    frame,
                    prefix,
                    &format!("Prefix key  {value:<width$}"),
                    Control::Prefix,
                );
                self.draw_control(frame, reset, "Reset", Control::Reset);
                self.bindings
                    .draw_settings(frame, area, self.focus == Control::Bindings);
            }
        }

        if layout.dialog.height >= FOOTER_RULE_HEIGHT {
            draw_rule(
                frame,
                layout.sidebar[0].union(layout.content),
                layout.hints.y.saturating_sub(1),
            );
        }

        self.draw_control(frame, layout.cancel, CANCEL_LABEL, Control::Cancel);
        self.draw_control(frame, layout.apply, APPLY_LABEL, Control::Apply);

        let action = match self.focus {
            Control::Apply | Control::Cancel => "Select",
            Control::Row(_) | Control::ReadableOnly | Control::Source(_) => "Change",
            Control::Bindings if self.bindings.searching() => "Filter",
            Control::Bindings => "Search",
            Control::Prefix => "Record",
            Control::Reset => "Reset",
            Control::Sidebar => "Open",
        };
        let mut hints = layout.hints;
        if self.section == Section::Sources {
            let checkbox = providers::pdf_row(&layout);
            if hints.intersects(checkbox) {
                hints.width = checkbox.x.saturating_sub(hints.x);
            }
        }
        let escape = if self.focus == Control::Bindings && self.bindings.searching() {
            "Clear"
        } else {
            "Back"
        };
        let keys = [("Enter", action), ("Esc", escape)];
        let visible = !self.focus_area(&layout).is_empty();
        if !self.recording {
            theme::draw_keys(
                frame,
                hints,
                &keys[usize::from(!visible)..],
                visible && self.focus != Control::Cancel,
            );
        }

        self.draw_focus_marker(frame, &layout);
        if let Some(picker) = &self.picker {
            picker.draw(frame, self.theme_menu_area(&layout), self.draft.theme);
        }
    }

    fn draw_control(&self, frame: &mut Frame, area: Rect, label: &str, control: Control) {
        // Primary and focused fills both use reverse video in monochrome.
        let button_focused = matches!(
            self.focus,
            Control::Prefix | Control::Reset | Control::Cancel | Control::Apply
        );
        let style = if self.focus == control {
            theme::selected_control(theme::TEXT)
        } else if control == Control::Apply && !button_focused {
            theme::primary_action()
        } else {
            theme::title(false).bg(theme::KEYCAP)
        };

        frame.render_widget(
            Paragraph::new(label)
                .alignment(Alignment::Center)
                .style(style),
            area,
        );
    }

    fn draw_menu(&self, frame: &mut Frame, layout: &SettingsLayout) {
        let content = layout.content;
        if layout.divider.is_empty()
            && layout.sidebar[2].bottom() < content.y
            && content.height < SECTION_HEIGHT
        {
            draw_rule(frame, content, content.y - 1);
        }

        let menu = [
            (Section::General, GENERAL_LABEL),
            (Section::Sources, PROVIDER_LABEL),
            (Section::Keybindings, KEYBINDINGS_LABEL),
        ];
        for (area, (section, label)) in layout.sidebar.into_iter().zip(menu) {
            let active = self.section == section;
            let focused = active && self.focus == Control::Sidebar;
            let style = if focused {
                theme::selected_control(theme::TEXT)
            } else if active {
                theme::page_title(true)
            } else {
                theme::title(false)
            };

            let item = if layout.divider.is_empty() {
                label.to_owned()
            } else {
                let marker = if focused { theme::LIST_POINTER } else { " " };
                format!("{marker} {label}")
            };
            frame.render_widget(Paragraph::new(item).style(style), area);
        }
    }

    // Without colors a terminal can reset reverse video before drawing the label.
    fn draw_focus_marker(&self, frame: &mut Frame, layout: &SettingsLayout) {
        match self.focus {
            // General rows draw their own pointers. Buttons use a highlight only.
            Control::Row(_)
            | Control::Prefix
            | Control::Reset
            | Control::Cancel
            | Control::Apply => return,
            // The vertical menu already marks the focused item.
            Control::Sidebar if !layout.divider.is_empty() => {
                return;
            }
            _ => {}
        }

        let area = self.focus_area(layout);
        if area.is_empty() {
            return;
        }

        // A flush menu label has only its highlight. Keep the border intact.
        if area.x <= layout.dialog.x + 1 {
            return;
        }

        // Tight horizontal menus can have just one cell between labels.
        let spaced = area.x - 2;
        let x = if spaced > layout.dialog.x && frame.buffer_mut()[(spaced, area.y)].symbol() == " "
        {
            spaced
        } else {
            area.x - 1
        };
        let marker = Rect::new(x, area.y, 1, 1);
        frame.render_widget(Line::raw(theme::LIST_POINTER), marker);
    }
}

fn draw_rule(frame: &mut Frame, column: Rect, y: u16) {
    let area = Rect::new(column.x, y, column.width, 1);
    let rule = "─".repeat(area.width as usize);
    frame.render_widget(Line::styled(rule, theme::muted().fg(theme::DIVIDER)), area);
}

fn draw_heading(frame: &mut Frame, area: Rect, label: &str) {
    let remaining = (area.width as usize).saturating_sub(label.len() + 1);
    let heading = Line::from(vec![
        Span::styled(label, theme::page_title(true)),
        Span::styled(
            format!(" {}", "─".repeat(remaining)),
            theme::muted().fg(theme::DIVIDER),
        ),
    ]);
    frame.render_widget(heading, area);
}

impl Workspace {
    /// Return the active profile preference, including only changes saved with Apply.
    pub fn editor_input_mode(&self) -> EditorInputMode {
        self.editor_settings.input_mode
    }

    pub(super) fn apply_settings(&mut self, settings: EditorSettings) -> io::Result<()> {
        if settings == self.editor_settings {
            return Ok(());
        }

        if let Some(path) = &self.editor_settings_path {
            settings.save(path, self.editor_settings)?;
        }

        if settings.prefix_key != self.editor_settings.prefix_key {
            self.prefix.cancel();
        }

        if settings.reader_sidebar != self.editor_settings.reader_sidebar {
            self.reset_reader_sidebars(settings.reader_sidebar);
        }

        if self.reader.is_some()
            && let Some(tab) = settings.sidebar_tab
            && (settings.sidebar_tab != self.editor_settings.sidebar_tab
                || (settings.reader_sidebar && !self.editor_settings.reader_sidebar))
        {
            self.set_paper_side(tab);
        }

        let display_settings = EditorSettings {
            prefix_key: settings.prefix_key,
            reader_sidebar: settings.reader_sidebar,
            sidebar_tab: settings.sidebar_tab,
            theme: settings.theme,
            ..self.editor_settings
        };
        if settings == display_settings {
            self.editor_settings = settings;
            return Ok(());
        }

        if let Some(loads) = &self.pdf_loads {
            loads.cache().repositories.configure(settings.sources);
            loads
                .cache()
                .europe
                .set_enabled(settings.sources.allows(Provider::EuropePmc));
        }

        if settings.sources != self.editor_settings.sources
            && let Some(client) = &self.client
        {
            client.set_sources(settings.sources);
        }

        self.discovery.set_sources(settings.browse_sources());
        self.discovery.filter_pdfs(settings.include_without_pdf);
        self.inbox.filter_pdfs(settings.include_without_pdf);
        if settings.include_without_pdf != self.editor_settings.include_without_pdf
            || settings.inbox_sources() != self.editor_settings.inbox_sources()
            || settings.inbox_provider != self.editor_settings.inbox_provider
        {
            self.inbox
                .filter_providers(settings.inbox_sources(), settings.inbox_provider);
        }

        if settings.input_mode != self.editor_input_mode() {
            self.all_notes.editor.reset_input_mode();
            self.notes.reset_input_mode();
            self.tabs.input_mode_changed();
            self.notebook.set_input_mode(settings.input_mode);
        }

        self.editor_settings = settings;
        self.apply_reading_defaults();
        Ok(())
    }

    pub(super) fn apply_reading_defaults(&mut self) {
        self.assistant
            .set_default_level(self.editor_settings.chat_level);
        self.graphics
            .get_mut()
            .set_initial_fit_page(self.editor_settings.pdf_fit == PdfFit::Page);
    }

    pub(super) fn handle_settings(&mut self, event: Event, screen: Rect) -> bool {
        let Some(dialog) = &mut self.settings else {
            return false;
        };

        match dialog.handle(event, screen) {
            Some(SettingsAction::Cancel) => self.settings = None,
            Some(SettingsAction::Apply(settings)) => {
                let sidebar = self.workspace_layout(screen).chat;
                if self.apply_settings(settings).is_ok() {
                    self.settings = None;
                    if sidebar.is_empty() != self.workspace_layout(screen).chat.is_empty() {
                        self.start_sidebar_slide(sidebar);
                    }

                    if let Some(picker) = &mut self.provider_picker {
                        picker.refresh(settings.sources);
                    }
                } else if let Some(dialog) = &mut self.settings {
                    dialog.error = Some("Could not save settings");
                }
            }
            None => {}
        }

        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doaj_keyboard_focus_returns_to_adjacent_sources_on_short_screens() {
        use Control::Source;
        use KeyCode::{Down, Up};
        use Provider::{Arxiv, Doaj, EuropePmc};

        let mut dialog = SettingsDialog::new(Default::default());
        dialog.select_section(Section::Sources);
        dialog.select(Source(Arxiv));
        let hal = Provider::Repository(crate::discovery::Repository::Hal);
        for (key, expected) in [
            (Down, EuropePmc),
            (Down, Doaj),
            (Down, hal),
            (Up, Doaj),
            (Up, EuropePmc),
            (Up, Arxiv),
        ] {
            dialog.move_focus(key, Rect::ZERO);
            assert!(
                dialog.focus == Source(expected),
                "unexpected focus after {key:?}"
            );
        }
    }

    #[test]
    fn dialog_hidden_settings_menu_cannot_open_keybindings() {
        let mut dialog = SettingsDialog::new(Default::default());
        dialog.select_section(Section::Keybindings);
        let enter = Event::Key(KeyCode::Enter.into());
        let short = Rect::new(0, 0, 100, 4);
        assert!(dialog.handle(enter.clone(), short).is_none());

        let wide = Rect::new(0, 0, 100, 24);
        assert!(dialog.focus == Control::Sidebar);
        dialog.handle(enter, wide);
        assert!(dialog.focus == Control::Prefix);
    }

    #[test]
    fn dialog_source_settings() {
        let mut dialog = SettingsDialog::new(Default::default());
        dialog.select_section(Section::Sources);
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(66, 4)).unwrap();
        terminal.draw(|frame| dialog.draw(frame, None)).unwrap();
        let screen = terminal.backend().to_string();
        assert!(screen.contains("Readable PDFs only"), "{screen}");

        for error in [None, Some(LAST_PROVIDER)] {
            dialog.error = error;
            crate::workspace::dialog_tests::assert_dialog("Settings", "Esc", |frame| {
                dialog.draw(frame, None)
            });
        }
    }

    #[test]
    fn readable_only_defaults_on_and_does_not_expand_provider_choices() {
        let settings: EditorSettings = serde_json::from_str("{}").unwrap();
        assert!(!settings.include_without_pdf);

        let mut dialog = SettingsDialog::new(EditorSettings {
            browse_provider: Sources::ARXIV,
            inbox_provider: Sources::OPEN_ALEX,
            ..settings
        });
        dialog.select(Control::ReadableOnly);
        dialog.activate();
        let saved = serde_json::to_vec(&dialog.draft).unwrap();
        let restored: EditorSettings = serde_json::from_slice(&saved).unwrap();
        assert!(restored.include_without_pdf);
        assert_eq!(restored.browse_sources(), Sources::ARXIV);
        assert_eq!(restored.inbox_sources(), Sources::OPEN_ALEX);
    }

    #[test]
    fn contextual_provider_choices_intersect_settings_independently() {
        let choices = [Sources::ALL, Sources::ARXIV, Sources::OPEN_ALEX];
        let cases = [
            (
                Sources::ALL,
                [Sources::ALL, Sources::ARXIV, Sources::OPEN_ALEX],
            ),
            (
                Sources::ARXIV,
                [Sources::ARXIV, Sources::ARXIV, Sources::UNAVAILABLE],
            ),
            (
                Sources::OPEN_ALEX,
                [Sources::OPEN_ALEX, Sources::UNAVAILABLE, Sources::OPEN_ALEX],
            ),
        ];

        for (sources, expected) in cases {
            for (browse_provider, browse) in choices.into_iter().zip(expected) {
                for (inbox_provider, inbox) in choices.into_iter().zip(expected) {
                    let settings = EditorSettings {
                        sources,
                        browse_provider,
                        inbox_provider,
                        ..EditorSettings::default()
                    };

                    let saved = serde_json::to_vec(&settings).unwrap();
                    let restored: EditorSettings = serde_json::from_slice(&saved).unwrap();
                    assert_eq!(restored.browse_sources(), browse);
                    assert_eq!(restored.inbox_sources(), inbox);
                }
            }
        }
    }
}
