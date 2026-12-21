mod providers;

use std::{
    cell::RefCell,
    io,
    path::{Path, PathBuf},
};

use crossterm::event::{Event, KeyCode, KeyModifiers, MouseButton, MouseEventKind};
use ratatui::{
    Frame,
    layout::{Alignment, Constraint, Layout, Margin, Position, Rect},
    text::Line,
    widgets::{Block, BorderType, Borders, Clear, Paragraph},
};
use serde::{Deserialize, Serialize};

use super::{Workspace, workspace_state};
use crate::{
    discovery::{OpenAlexQuota, Provider, Sources},
    scrollbar::ListScroll,
    theme,
};

const DIALOG_WIDTH: u16 = 76;
const DIALOG_HEIGHT: u16 = 22;
const SIDEBAR_WIDTH: u16 = 17;
const STACKED_WIDTH: u16 = 57;
const PADDED_HEIGHT: u16 = 19;
const EDITOR_CHOICES_WIDTH: u16 = 31;
const LAST_PROVIDER: &str = "Keep one provider enabled";
const STACKED_MENU_GAP_HEIGHT: u16 = 6;
const PROVIDER_LABEL: &str = "Paper provider";
const EDITOR_LABEL: &str = "Editor";
const MENU_ROW_WIDTH: u16 =
    (EDITOR_LABEL.len() + PROVIDER_LABEL.len() + KEYBINDINGS_LABEL.len() + 2) as u16;
const CANCEL_LABEL: &str = "Cancel";
const APPLY_LABEL: &str = "Apply";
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
pub(super) struct EditorSettings {
    #[serde(default)]
    pub(super) input_mode: EditorInputMode,
    #[serde(default)]
    pub(super) sources: Sources,
    #[serde(default, deserialize_with = "screen_choice")]
    pub(super) browse_provider: Sources,
    #[serde(default, deserialize_with = "screen_choice")]
    pub(super) inbox_provider: Sources,
}

// "both" meant All in the picker, but records two explicit switches in Settings.
fn screen_choice<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Sources, D::Error> {
    Ok(match Sources::deserialize(input)? {
        Sources::ArxivOpenAlex => Sources::All,
        choice => choice,
    })
}

impl EditorSettings {
    pub(super) fn browse_sources(self) -> Sources {
        self.browse_provider.intersect(self.sources)
    }

    pub(super) fn inbox_sources(self) -> Sources {
        self.inbox_provider.intersect(self.sources)
    }

    pub(super) fn path(library: &Path) -> PathBuf {
        workspace_state::profile_path(library, "editor-settings.json")
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Control {
    Editor,
    Sources,
    Keybindings,
    Source(Provider),
    Cancel,
    Apply,
}

pub(super) struct SettingsDialog {
    draft: EditorSettings,
    focus: Control,
    show_sources: bool,
    detail: Provider,
    details_scroll: RefCell<ListScroll>,
    error: Option<&'static str>,
}

pub(super) enum SettingsAction {
    Cancel,
    Apply(EditorSettings),
    Keybindings,
}

struct SettingsLayout {
    dialog: Rect,
    sidebar: [Rect; 3],
    divider: Rect,
    content: Rect,
    options: [Rect; 3],
    error: Rect,
    cancel: Rect,
    apply: Rect,
}

pub(super) fn dialog_area(screen: Rect) -> Rect {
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
    fn new(screen: Rect, sources: bool) -> Self {
        let dialog = dialog_area(screen);
        let width = dialog.width;
        let stacked = width < STACKED_WIDTH;
        let inset = if width < MENU_ROW_WIDTH + 4 { 1 } else { 2 };
        let inner = dialog.inner(Margin::new(inset, 1));
        let padded = dialog.height >= PADDED_HEIGHT;
        let [_, body, actions] = Layout::vertical([
            Constraint::Length(u16::from(padded)),
            Constraint::Min(0),
            Constraint::Length(1),
        ])
        .areas(inner);

        let (sidebar, divider, content) = if stacked {
            let (menu, content) = stacked_menu(body);
            (menu, Rect::default(), content)
        } else {
            let gap = if width >= DIALOG_WIDTH { 2 } else { 1 };
            let [menu, mut divider, content] = Layout::horizontal([
                Constraint::Length(SIDEBAR_WIDTH),
                Constraint::Length(1),
                Constraint::Min(0),
            ])
            .spacing(gap)
            .areas(body);
            divider.height += actions.height;

            let [editor, providers, keys, _] = Layout::vertical([
                Constraint::Length(1),
                Constraint::Length(1),
                Constraint::Length(1),
                Constraint::Min(0),
            ])
            .areas(menu);
            ([editor, providers, keys], divider, content)
        };

        let options = if sources {
            providers::options(content)
        } else {
            let offset = content.height.saturating_sub(1).min(2);
            let row = Rect::new(
                content.x,
                content.y + offset,
                content.width.min(EDITOR_CHOICES_WIDTH),
                1,
            );
            let [first, second] = Layout::horizontal([Constraint::Fill(1); 2])
                .spacing(1)
                .areas(row);
            [first, second, Rect::default()]
        };

        let footer = if stacked {
            actions
        } else {
            Rect {
                x: content.x,
                width: content.width,
                ..actions
            }
        };
        let [mut error, cancel, apply] = Layout::horizontal([
            Constraint::Min(0),
            Constraint::Length(CANCEL_LABEL.len() as u16 + 2),
            Constraint::Length(APPLY_LABEL.len() as u16 + 2),
        ])
        .spacing(1)
        .areas(footer);

        // A very narrow footer needs its full width for the two actions.
        if error.width < LAST_PROVIDER.len() as u16 {
            error = Rect::new(inner.x, inner.bottom(), inner.width, 1);
        }

        Self {
            dialog,
            sidebar,
            divider,
            content,
            options,
            error,
            cancel,
            apply,
        }
    }
}

fn stacked_menu(body: Rect) -> ([Rect; 3], Rect) {
    let single_row = body.width >= MENU_ROW_WIDTH;
    let [menu, content] = Layout::vertical([
        Constraint::Length(if single_row { 1 } else { 2 }),
        Constraint::Min(0),
    ])
    .spacing(u16::from(body.height >= STACKED_MENU_GAP_HEIGHT))
    .areas(body);

    if single_row {
        let sidebar = Layout::horizontal([
            Constraint::Length(EDITOR_LABEL.len() as u16),
            Constraint::Length(PROVIDER_LABEL.len() as u16),
            Constraint::Length(KEYBINDINGS_LABEL.len() as u16),
        ])
        .flex(ratatui::layout::Flex::SpaceBetween)
        .areas(menu);
        return (sidebar, content);
    }

    let [top, bottom] = Layout::vertical([Constraint::Length(1); 2]).areas(menu);
    let [editor, keys] = Layout::horizontal([Constraint::Length(9), Constraint::Min(0)]).areas(top);
    ([editor, bottom, keys], content)
}

impl SettingsDialog {
    pub(super) fn new(draft: EditorSettings) -> Self {
        Self {
            draft,
            focus: Control::Editor,
            show_sources: false,
            detail: Provider::OpenAlex,
            details_scroll: RefCell::default(),
            error: None,
        }
    }

    pub(super) fn handle(&mut self, event: Event, screen: Rect) -> Option<SettingsAction> {
        if self.show_sources && self.scroll_details(&event) {
            return None;
        }

        match event {
            Event::Key(key) if key.modifiers == KeyModifiers::SHIFT && key.code == KeyCode::Tab => {
                self.move_focus(KeyCode::BackTab, screen);
            }
            Event::Key(key) if key.modifiers.is_empty() || key.code == KeyCode::BackTab => {
                match key.code {
                    KeyCode::Esc => return Some(SettingsAction::Cancel),
                    KeyCode::Enter | KeyCode::Char(' ') => return self.activate(),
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

    fn scroll_details(&mut self, event: &Event) -> bool {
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

    fn select(&mut self, control: Control) {
        self.focus = control;
        match control {
            Control::Editor => {
                self.error = None;
                self.show_sources = false;
            }
            Control::Sources => self.show_sources = true,
            Control::Source(provider) if self.detail != provider => {
                self.detail = provider;
                *self.details_scroll.get_mut() = ListScroll::default();
            }
            _ => {}
        }
    }

    fn move_focus(&mut self, key: KeyCode, screen: Rect) {
        use Control::*;
        use Provider::*;

        let side_by_side = || {
            let [first, second, _] = SettingsLayout::new(screen, true).options;
            first.y == second.y
        };
        let page = if self.show_sources { Sources } else { Editor };
        let target = match key {
            KeyCode::Tab => match self.focus {
                Sources => Source(OpenAlex),
                Source(OpenAlex) => Source(Arxiv),
                Source(Arxiv) => Source(EuropePmc),
                Cancel => Apply,
                Apply => page,
                _ => Cancel,
            },
            KeyCode::BackTab => match self.focus {
                Apply => Cancel,
                Cancel if self.show_sources => Source(EuropePmc),
                Cancel => page,
                Source(Arxiv) => Source(OpenAlex),
                Source(EuropePmc) => Source(Arxiv),
                Source(OpenAlex) => Sources,
                _ => Apply,
            },
            KeyCode::Down | KeyCode::Char('j') => match self.focus {
                Editor => Sources,
                Sources => Keybindings,
                Source(OpenAlex) => Source(Arxiv),
                Source(Arxiv) => Source(EuropePmc),
                Cancel | Apply => page,
                _ => Cancel,
            },
            KeyCode::Up | KeyCode::Char('k') => match self.focus {
                Editor => Apply,
                Sources => Editor,
                Keybindings | Source(OpenAlex) => Sources,
                Source(Arxiv) => Source(OpenAlex),
                Source(EuropePmc) => Source(Arxiv),
                Cancel | Apply => page,
            },
            KeyCode::Left | KeyCode::Char('h') => match self.focus {
                Editor => {
                    self.draft.input_mode = EditorInputMode::Standard;
                    return;
                }
                Source(EuropePmc) if side_by_side() => Source(Arxiv),
                Source(Arxiv) if side_by_side() => Source(OpenAlex),
                Source(_) => Sources,
                Apply => Cancel,
                _ => return,
            },
            KeyCode::Right | KeyCode::Char('l') => match self.focus {
                Editor => {
                    self.draft.input_mode = EditorInputMode::Vim;
                    return;
                }
                Sources => Source(self.detail),
                Source(Arxiv) if side_by_side() => Source(EuropePmc),
                Source(OpenAlex) if side_by_side() => Source(Arxiv),
                Cancel => Apply,
                _ => return,
            },
            _ => return,
        };
        self.select(target);
    }

    fn handle_click(&mut self, screen: Rect, point: Position) -> Option<SettingsAction> {
        let layout = SettingsLayout::new(screen, self.show_sources);
        let [editor, sources, keys] = layout.sidebar;
        let [first, second, third] = layout.options;

        if editor.contains(point) {
            self.select(Control::Editor);
        } else if sources.contains(point) {
            self.select(Control::Sources);
        } else if keys.contains(point) {
            self.select(Control::Keybindings);
            return self.activate();
        } else if layout.cancel.contains(point) {
            return Some(SettingsAction::Cancel);
        } else if layout.apply.contains(point) {
            self.select(Control::Apply);
            return self.activate();
        } else if first.contains(point) || second.contains(point) || third.contains(point) {
            if self.show_sources {
                let provider = if first.contains(point) {
                    Provider::OpenAlex
                } else if third.contains(point) {
                    Provider::EuropePmc
                } else {
                    Provider::Arxiv
                };
                self.select(Control::Source(provider));
                return self.activate();
            }

            self.select(Control::Editor);
            self.draft.input_mode = if first.contains(point) {
                EditorInputMode::Standard
            } else {
                EditorInputMode::Vim
            };
        }
        None
    }

    fn activate(&mut self) -> Option<SettingsAction> {
        match self.focus {
            Control::Editor => self.draft.input_mode = self.draft.input_mode.toggle(),
            Control::Sources => self.select(Control::Source(self.detail)),
            Control::Source(provider) => {
                if let Some(next) = self.draft.sources.toggle(provider) {
                    self.draft.sources = next;
                    self.error = None;
                } else {
                    self.error = Some(LAST_PROVIDER);
                }
            }
            Control::Cancel => return Some(SettingsAction::Cancel),
            Control::Apply => return Some(SettingsAction::Apply(self.draft)),
            Control::Keybindings => return Some(SettingsAction::Keybindings),
        }
        None
    }

    pub(super) fn hover_actions(&self, frame: &mut Frame, hover: &theme::Hover) {
        let layout = SettingsLayout::new(frame.area(), self.show_sources);
        hover.paint_all(frame, layout.sidebar);
        hover.paint_all(frame, layout.options);
        hover.paint_all(frame, [layout.cancel, layout.apply]);
    }

    pub(super) fn draw(&self, frame: &mut Frame, quota: Option<OpenAlexQuota>) {
        let layout = SettingsLayout::new(frame.area(), self.show_sources);
        frame.render_widget(Clear, layout.dialog);
        frame.render_widget(
            Block::bordered()
                .border_type(BorderType::Rounded)
                .title(Line::styled(" Settings ", theme::title(true)))
                .border_style(theme::focus_rail(true))
                .style(theme::dialog()),
            layout.dialog,
        );

        frame.render_widget(
            Block::new()
                .borders(Borders::LEFT)
                .border_style(theme::muted()),
            layout.divider,
        );
        let monochrome = crossterm::style::Colored::ansi_color_disabled_memoized();
        let menu = [
            (Control::Editor, EDITOR_LABEL, !self.show_sources),
            (Control::Sources, PROVIDER_LABEL, self.show_sources),
            (Control::Keybindings, KEYBINDINGS_LABEL, false),
        ];
        for (area, (control, label, active)) in layout.sidebar.into_iter().zip(menu) {
            let focused = self.focus == control;
            let style = if focused {
                theme::selected_control(theme::TEXT)
            } else if active {
                theme::page_title(true)
            } else {
                theme::title(false)
            };

            let item = if layout.divider.is_empty() {
                label.to_owned()
            } else if focused || (!monochrome && active && self.focus != Control::Keybindings) {
                format!("{} {label}", theme::LIST_POINTER)
            } else {
                format!("  {label}")
            };
            frame.render_widget(Paragraph::new(item).style(style), area);
        }

        if self.show_sources {
            self.draw_sources(frame, &layout, quota);
        } else {
            self.draw_editor(frame, &layout);
        }

        draw_control(
            frame,
            layout.cancel,
            CANCEL_LABEL,
            self.focus == Control::Cancel,
        );
        draw_control(
            frame,
            layout.apply,
            APPLY_LABEL,
            self.focus == Control::Apply,
        );
        if let Some(message) = self.error {
            let style = theme::title(false).fg(theme::ERROR);
            frame.render_widget(Line::styled(message, style), layout.error);
        }

        if monochrome {
            self.draw_focus_marker(frame, &layout);
        }
    }

    // Without colors a terminal can reset reverse video before drawing the label.
    fn draw_focus_marker(&self, frame: &mut Frame, layout: &SettingsLayout) {
        let area = match self.focus {
            Control::Cancel => layout.cancel,
            Control::Apply => layout.apply,
            Control::Source(Provider::OpenAlex) => layout.options[0],
            Control::Source(Provider::Arxiv) => layout.options[1],
            Control::Source(Provider::EuropePmc) => layout.options[2],
            // The vertical menu already marks the focused item.
            _ if !layout.divider.is_empty() => return,
            Control::Editor => layout.sidebar[0],
            Control::Sources => layout.sidebar[1],
            Control::Keybindings => layout.sidebar[2],
        };
        if area.is_empty() {
            return;
        }

        let x = if matches!(self.focus, Control::Cancel | Control::Apply) {
            area.x
        } else {
            area.x.saturating_sub(1)
        };
        let marker = Rect::new(x, area.y, 1, 1);
        frame.render_widget(Line::raw(theme::LIST_POINTER), marker);
    }

    fn draw_editor(&self, frame: &mut Frame, layout: &SettingsLayout) {
        frame.render_widget(
            Line::styled("Input mode", theme::title(true)),
            layout.content,
        );
        let modes = [EditorInputMode::Standard, EditorInputMode::Vim];
        for (area, mode) in layout.options.into_iter().zip(modes) {
            let selected = mode == self.draft.input_mode;
            let label = if selected {
                format!("[{}]", mode.label())
            } else {
                mode.label().to_owned()
            };
            let style = if selected {
                theme::selected_control(theme::TEXT)
            } else {
                theme::title(false).bg(theme::SELECTION)
            };
            frame.render_widget(Paragraph::new(label).centered().style(style), area);
        }
    }
}

fn draw_control(frame: &mut Frame, area: Rect, label: &str, focused: bool) {
    let style = if focused {
        theme::primary_action()
    } else {
        theme::title(false).bg(theme::SELECTION)
    };
    frame.render_widget(
        Paragraph::new(label)
            .alignment(Alignment::Center)
            .style(style),
        area,
    );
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
            workspace_state::save(path, &settings)?;
        }

        if let Some(loads) = &self.pdf_loads {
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
        if settings.inbox_sources() != self.editor_settings.inbox_sources()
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
        Ok(())
    }

    pub(super) fn handle_settings(&mut self, event: Event, screen: Rect) -> bool {
        let Some(dialog) = &mut self.settings else {
            return false;
        };

        match dialog.handle(event, screen) {
            Some(SettingsAction::Cancel) => self.settings = None,
            Some(SettingsAction::Apply(settings)) => {
                if self.apply_settings(settings).is_ok() {
                    self.settings = None;
                } else if let Some(dialog) = &mut self.settings {
                    dialog.error = Some("Could not save settings");
                }
            }
            Some(SettingsAction::Keybindings) => self.open_shortcut_help(),
            None => {}
        }

        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contextual_provider_choices_intersect_settings_independently() {
        use Sources::{All, Arxiv, OpenAlex, Unavailable};

        let choices = [All, Arxiv, OpenAlex];
        let cases = [
            (All, [All, Arxiv, OpenAlex]),
            (Arxiv, [Arxiv, Arxiv, Unavailable]),
            (OpenAlex, [OpenAlex, Unavailable, OpenAlex]),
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
