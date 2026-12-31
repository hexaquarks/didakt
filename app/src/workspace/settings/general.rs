use crossterm::event::{Event, KeyCode};
use ratatui::{
    Frame,
    layout::{Position, Rect},
    text::Line,
};

use super::{
    Control, EditorInputMode, PaperSideMode, PdfFit, SECTION_HEIGHT, SettingsDialog, draw_heading,
};
use crate::{scrollbar::ListRows, theme};

const GENERAL_HEIGHT: u16 = SECTION_HEIGHT + 3;
const GROUPED_ROW_OFFSETS: [u16; 8] = [2, 3, 4, 7, 8, 9, 10, 11];
const SPACIOUS_ROW_OFFSETS: [u16; 8] = [2, 4, 6, 10, 12, 14, 16, 18];
const SPACIOUS_HEIGHT: u16 = 19;
const SIDEBAR_TABS: [Option<PaperSideMode>; 4] = [
    None,
    Some(PaperSideMode::Chat),
    Some(PaperSideMode::Notes),
    Some(PaperSideMode::Citations),
];
// Align both radio columns using the widest pair that fits.
const RADIO_PREFIX: u16 = 2;
const RADIO_GAP: u16 = 2;
const MODE_COLUMN: u16 = RADIO_PREFIX + "Standard".len() as u16 + RADIO_GAP;
const FIT_COLUMN: u16 = RADIO_PREFIX + "Fit width".len() as u16 + RADIO_GAP;
const MODE_WIDTH: u16 = MODE_COLUMN + RADIO_PREFIX + "Vim".len() as u16;
const FIT_WIDTH: u16 = FIT_COLUMN + RADIO_PREFIX + "Fit page".len() as u16;
const COMPACT_COLUMN: u16 = 12;
const MIN_COLUMN: u16 = 16;
const MAX_COLUMN: u16 = 21;
const FULL_WIDTH: u16 = MIN_COLUMN + MODE_WIDTH;
const LEVEL_WIDTH: u16 = "Intermediate".len() as u16 + 2;
pub(super) const MIN_WIDTH: u16 = 24;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Preference {
    InputMode,
    AutoCopy,
    Navigation,
    PdfFit,
    ChatLevel,
    ReaderSidebar,
    SidebarTab,
    Theme,
}

impl Preference {
    const ALL: [Self; 8] = [
        Self::InputMode,
        Self::AutoCopy,
        Self::Navigation,
        Self::PdfFit,
        Self::ChatLevel,
        Self::ReaderSidebar,
        Self::SidebarTab,
        Self::Theme,
    ];

    pub(super) fn next(self) -> Control {
        match self {
            Self::InputMode => Control::Row(Self::AutoCopy),
            Self::AutoCopy => Control::Row(Self::Navigation),
            Self::Navigation => Control::Row(Self::PdfFit),
            Self::PdfFit => Control::Row(Self::ChatLevel),
            Self::ChatLevel => Control::Row(Self::ReaderSidebar),
            Self::ReaderSidebar => Control::Row(Self::SidebarTab),
            Self::SidebarTab => Control::Row(Self::Theme),
            Self::Theme => Control::Row(Self::Theme),
        }
    }

    pub(super) fn previous(self) -> Control {
        match self {
            Self::InputMode => Control::Row(Self::InputMode),
            Self::AutoCopy => Control::Row(Self::InputMode),
            Self::Navigation => Control::Row(Self::AutoCopy),
            Self::PdfFit => Control::Row(Self::Navigation),
            Self::ChatLevel => Control::Row(Self::PdfFit),
            Self::ReaderSidebar => Control::Row(Self::ChatLevel),
            Self::SidebarTab => Control::Row(Self::ReaderSidebar),
            Self::Theme => Control::Row(Self::SidebarTab),
        }
    }

    fn label(self, compact: bool) -> &'static str {
        match (self, compact) {
            (Self::InputMode, false) => "Input mode",
            (Self::AutoCopy, false) => "Auto-copy text",
            (Self::Navigation, false) => "Navigation",
            (Self::PdfFit, false) => "Open PDFs at",
            (Self::ChatLevel, false) => "Chat level",
            (Self::InputMode, true) => "Mode",
            (Self::AutoCopy, true) => "Auto-copy",
            (Self::Navigation, true) => "Keys",
            (Self::PdfFit, true) => "PDF",
            (Self::ChatLevel, true) => "Level",
            (Self::ReaderSidebar, false) => "Reader sidebar",
            (Self::ReaderSidebar, true) => "Sidebar",
            (Self::SidebarTab, false) => "Default tab",
            (Self::SidebarTab, true) => "Tab",
            (Self::Theme, _) => "Theme",
        }
    }
}

struct Row {
    preference: Preference,
    area: Rect,
    choices: Vec<(Rect, String, bool)>,
}

fn stepper(area: Rect, label: &str) -> Vec<(Rect, String, bool)> {
    let text = if area.width >= label.len() as u16 + 4 {
        format!("‹ {label} ›")
    } else {
        format!("‹{label}›")
    };
    let width = Line::raw(&text).width() as u16;
    vec![(Rect::new(area.x, area.y, width, 1), text, true)]
}

impl SettingsDialog {
    // Directional keys stop at the ends. Enter still cycles the current choice.
    pub(super) fn step_choice(&mut self, preference: Preference, right: bool) {
        let draft = &mut self.draft;
        match preference {
            Preference::InputMode => {
                draft.input_mode = if right {
                    EditorInputMode::Vim
                } else {
                    EditorInputMode::Standard
                };
            }
            Preference::Navigation => {
                draft.navigation = if right {
                    EditorInputMode::Vim
                } else {
                    EditorInputMode::Standard
                };
            }
            Preference::AutoCopy => draft.auto_copy = !right,
            Preference::PdfFit => draft.pdf_fit = if right { PdfFit::Page } else { PdfFit::Width },
            Preference::ChatLevel => {
                let levels = super::ExplanationLevel::ALL;
                let edge = if right { levels.last() } else { levels.first() };
                if edge != Some(&draft.chat_level) {
                    draft.chat_level = draft.chat_level.step(right);
                }
            }
            Preference::ReaderSidebar => draft.reader_sidebar = !right,
            Preference::SidebarTab => self.step_sidebar_tab(right, false),
            Preference::Theme => {}
        }
    }

    fn step_sidebar_tab(&mut self, forward: bool, wrap: bool) {
        let current = SIDEBAR_TABS
            .iter()
            .position(|&tab| tab == self.draft.sidebar_tab)
            .expect("known sidebar tab");
        let count = SIDEBAR_TABS.len();
        if !wrap && ((forward && current == count - 1) || (!forward && current == 0)) {
            return;
        }

        let offset = if forward { 1 } else { count - 1 };
        self.draft.sidebar_tab = SIDEBAR_TABS[(current + offset) % count];
    }

    pub(super) fn change(&mut self, preference: Preference, forward: bool) {
        self.general_scroll.get_mut().reveal_selection();
        let draft = &mut self.draft;

        match preference {
            Preference::InputMode => draft.input_mode = draft.input_mode.toggle(),
            Preference::Navigation => draft.navigation = draft.navigation.toggle(),
            Preference::AutoCopy => draft.auto_copy = !draft.auto_copy,
            Preference::PdfFit => {
                draft.pdf_fit = match draft.pdf_fit {
                    PdfFit::Width => PdfFit::Page,
                    PdfFit::Page => PdfFit::Width,
                };
            }
            Preference::ChatLevel => draft.chat_level = draft.chat_level.step(forward),
            Preference::ReaderSidebar => draft.reader_sidebar = !draft.reader_sidebar,
            Preference::SidebarTab => self.step_sidebar_tab(forward, true),
            Preference::Theme => self.picker = Some(super::ThemePicker::new(draft.theme)),
        }
    }

    fn choices(&self, preference: Preference, area: Rect) -> Vec<(Rect, String, bool)> {
        let draft = &self.draft;
        let (labels, first_selected) = match preference {
            Preference::InputMode | Preference::Navigation => {
                let current = match preference {
                    Preference::InputMode => draft.input_mode,
                    _ => draft.navigation,
                };
                (
                    [
                        EditorInputMode::Standard.label(),
                        EditorInputMode::Vim.label(),
                    ],
                    current == EditorInputMode::Standard,
                )
            }
            Preference::AutoCopy => (["On", "Off"], draft.auto_copy),
            Preference::PdfFit => (["Fit width", "Fit page"], draft.pdf_fit == PdfFit::Width),
            Preference::ChatLevel => return stepper(area, draft.chat_level.label()),
            Preference::ReaderSidebar => (["Show", "Hide"], draft.reader_sidebar),
            Preference::SidebarTab => {
                let label = draft
                    .sidebar_tab
                    .map_or("Last used", |mode| mode.label(true));
                return stepper(area, label);
            }
            Preference::Theme => {
                let label = draft.theme.label();
                let width = area.width.min(FIT_WIDTH);
                let text = if Line::raw(label).width() + 2 <= usize::from(width) {
                    format!("{label} ▾")
                } else {
                    format!(
                        "{}… ▾",
                        label
                            .chars()
                            .take(usize::from(width - 3))
                            .collect::<String>()
                    )
                };
                return vec![(Rect { width, ..area }, text, true)];
            }
        };

        let second_column = if area.width >= FIT_WIDTH {
            FIT_COLUMN
        } else if area.width >= MODE_WIDTH
            && !matches!(preference, Preference::PdfFit | Preference::ReaderSidebar)
        {
            MODE_COLUMN
        } else {
            let current = if first_selected { labels[0] } else { labels[1] };
            return stepper(area, current);
        };

        let mut choices = Vec::new();
        let options = [
            (area.x, labels[0], first_selected),
            (area.x + second_column, labels[1], !first_selected),
        ];
        for (x, label, selected) in options {
            let mark = if selected { "●" } else { "○" };
            let rect = Rect::new(x, area.y, label.len() as u16 + RADIO_PREFIX, 1);
            choices.push((rect, format!("{mark} {label}"), selected));
        }
        choices
    }

    pub(super) fn scroll_general(&mut self, event: &Event) -> bool {
        let scroll = self.general_scroll.get_mut();
        match event {
            Event::Key(key) if matches!(key.code, KeyCode::PageUp | KeyCode::PageDown) => {
                let selected = match self.focus {
                    Control::Row(row) => row as usize,
                    _ => scroll.start(),
                };
                if let Some(index) = scroll.page(selected, key.code == KeyCode::PageDown) {
                    self.select(Control::Row(Preference::ALL[index]));
                }
                true
            }
            Event::Mouse(mouse) => {
                if !scroll.wheel(*mouse) && scroll.mouse(*mouse).is_none() {
                    return false;
                }
                if let Control::Row(row) = self.focus {
                    let window = scroll.start()..scroll.visible_end(Preference::ALL.len());
                    let index = crate::scrollbar::clamp_selection(row as usize, &window);
                    self.select(Control::Row(Preference::ALL[index]));
                }
                true
            }
            _ => false,
        }
    }

    fn general_rows(&self, content: Rect) -> Vec<Row> {
        let rows = ListRows::single_lines(Preference::ALL.len(), content.height);
        let body = rows.body(content);
        let selected = match self.focus {
            Control::Row(row) => Some(row as usize),
            Control::Sidebar => Some(0),
            _ => None,
        };
        let visible = self.general_scroll.borrow().visible(&rows, selected);
        let compact = body.width < FULL_WIDTH;
        let column = if compact {
            COMPACT_COLUMN
        } else {
            (body.width / 2).clamp(MIN_COLUMN, MAX_COLUMN)
        };
        let mut result = Vec::new();

        for (offset, index) in visible.enumerate() {
            let preference = Preference::ALL[index];
            let y = if body.height >= SPACIOUS_HEIGHT {
                body.y + SPACIOUS_ROW_OFFSETS[index]
            } else if body.height >= GENERAL_HEIGHT {
                body.y + GROUPED_ROW_OFFSETS[index]
            } else {
                body.y + offset as u16
            };
            let area = Rect::new(body.x, y, body.width, 1);
            let mut x = body.x + column;
            if preference == Preference::ChatLevel {
                x = x.min(body.right() - LEVEL_WIDTH);
            } else if preference == Preference::Theme {
                x = x
                    .min(body.right().saturating_sub(FIT_WIDTH))
                    .max(body.x + 8);
            }

            let values = Rect::new(x, y, body.right() - x, 1);
            let choices = self.choices(preference, values);

            result.push(Row {
                preference,
                area,
                choices,
            });
        }
        result
    }

    pub(super) fn theme_anchor(&self, content: Rect) -> Option<Rect> {
        self.general_rows(content)
            .into_iter()
            .find(|row| row.preference == Preference::Theme)
            .map(|row| row.choices[0].0)
    }

    pub(super) fn click_general(&mut self, content: Rect, point: Position) {
        for row in self.general_rows(content) {
            if !row.area.contains(point) {
                continue;
            }

            self.select(Control::Row(row.preference));
            for (area, _, selected) in &row.choices {
                if !area.contains(point) {
                    continue;
                }

                if row.choices.len() == 1 {
                    // Only the leading arrow steps backwards.
                    self.change(row.preference, point.x != area.x);
                } else if !selected {
                    self.change(row.preference, true);
                }
            }
        }
    }

    pub(super) fn hover_general(&self, frame: &mut Frame, hover: &theme::Hover, content: Rect) {
        for row in self.general_rows(content) {
            hover.paint_all(frame, row.choices.into_iter().map(|(area, _, _)| area));
        }
    }

    pub(super) fn draw_general(&self, frame: &mut Frame, content: Rect) {
        if content.height >= GENERAL_HEIGHT {
            let offsets = if content.height >= SPACIOUS_HEIGHT {
                SPACIOUS_ROW_OFFSETS
            } else {
                GROUPED_ROW_OFFSETS
            };
            let second = offsets[Preference::PdfFit as usize] - 2;

            draw_heading(frame, content, "Editing");
            draw_heading(
                frame,
                Rect {
                    y: content.y + second,
                    height: 1,
                    ..content
                },
                "Reading and chat",
            );
        }

        let rows = self.general_rows(content);
        let Some(first) = rows.first() else {
            return;
        };
        let geometry = ListRows::single_lines(Preference::ALL.len(), content.height);
        let focused = matches!(self.focus, Control::Row(_));
        self.general_scroll.borrow_mut().draw(
            frame,
            content,
            geometry,
            first.preference as usize,
            focused,
        );

        for row in rows {
            let focused = self.focus == Control::Row(row.preference);
            let pointer = if focused { theme::LIST_POINTER } else { " " };
            // At the first width that fits both modes, shorten the two longest labels.
            let compact = row.area.width < FULL_WIDTH
                || (row.area.width == FULL_WIDTH
                    && matches!(
                        row.preference,
                        Preference::AutoCopy | Preference::ReaderSidebar
                    ));
            let label = row.preference.label(compact);

            if focused {
                frame
                    .buffer_mut()
                    .set_style(row.area, theme::selected_control(theme::TEXT));
            }

            let style = theme::title(focused);
            frame.render_widget(Line::styled(format!("{pointer} {label}"), style), row.area);

            for (area, text, selected) in row.choices {
                if row.preference == Preference::Theme {
                    let style = if focused && self.picker.is_none() {
                        theme::title(true).fg(theme::CANVAS).bg(theme::ACCENT)
                    } else {
                        theme::dialog().bg(theme::MENU)
                    };
                    frame.buffer_mut().set_style(area, style);
                    frame.render_widget(Line::styled(text, style).centered(), area);
                    continue;
                }

                let style = if selected {
                    theme::page_title(true)
                } else {
                    theme::title(false)
                };
                frame.render_widget(Line::styled(text, style), area);
            }
        }
    }
}
