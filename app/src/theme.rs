mod colors;
mod hover;
mod palette;
mod palettes;

pub(crate) use hover::{HOVER_BUTTON, Hover};
use palette::DIDAKT;
pub use palette::{Theme, ThemeName};

use ratatui::{
    Frame,
    buffer::Buffer,
    layout::{Margin, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Clear},
};

// Kitty image cells keep their protocol colors when the theme is applied.
pub(crate) const KITTY_PLACEHOLDER: char = '\u{10eeee}';
pub(crate) const BACKDROP_CHANNEL_DIVISOR: u8 = 2;

// Controls use the default palette as their style vocabulary. Resolve it once at
// the frame boundary so cached lines and the hover pass share the same roles.
pub const CANVAS: Color = DIDAKT.background;
pub const BACKGROUND: Color = CANVAS;
pub const EDITOR: Color = BACKGROUND;
pub const PREVIEW: Color = CANVAS;
pub const SIDEBAR: Color = BACKGROUND;
pub const ELEVATED: Color = DIDAKT.elevated;
pub const DIALOG_BACKGROUND: Color = ELEVATED;
pub const HOVER_ROW: Color = DIDAKT.hover;
// RGB themes share one tint for these surfaces. Terminal and monochrome
// need to distinguish the idle toolbar and keyboard cursor from mouse hover.
pub(crate) const INSET: Color = Color::Indexed(15);
pub(crate) const SECONDARY_SELECTION: Color = Color::Indexed(16);
pub(crate) const RAISED_BUTTON: Color = Color::Indexed(17);
pub const SELECTION: Color = DIDAKT.selection;
pub const DIVIDER: Color = DIDAKT.divider;
pub const TEXT: Color = DIDAKT.foreground;
pub const MUTED: Color = DIDAKT.subdued;
pub const METADATA: Color = Color::Rgb(162, 168, 189);
pub const CHAT_STRONG: Color = Color::Rgb(255, 116, 148);
pub const REFERENCE_TEXT: Color = Color::Rgb(154, 183, 226);
pub const FOCUS: Color = DIDAKT.primary;
pub const ACCENT: Color = FOCUS;
const FOCUS_TINT: Color = Color::Indexed(1);
pub const PRIMARY_ACTION: Color = DIDAKT.success;
pub const ON_PRIMARY_ACTION: Color = CANVAS;
pub const ATTENTION: Color = DIDAKT.warning;
pub const SYNTAX_COMMAND: Color = Color::Indexed(2);
pub const SYNTAX_ARGUMENT: Color = Color::Indexed(3);
pub const BUTTON: Color = DIDAKT.button;
pub const KEYCAP: Color = DIDAKT.keycap;
pub const LAVENDER: Color = DIDAKT.secondary;
pub const GREEN: Color = Color::Rgb(166, 227, 161);
pub const READING_FILL: Color = Color::Rgb(145, 219, 186);
pub const READING_TRACK: Color = Color::Rgb(78, 81, 93);
pub const TEAL: Color = DIDAKT.tertiary;
pub const ERROR: Color = DIDAKT.error;
pub(crate) const SCROLLBAR: Color = Color::Indexed(4);
pub(crate) const MENU: Color = Color::Indexed(5);
pub(crate) const PICKER_SELECTION: Color = Color::Indexed(13);
pub(crate) const TEXT_SELECTION: Color = Color::Indexed(14);
pub const PANEL_PADDING: u16 = 2;
pub(crate) const LIST_POINTER: &str = "❯";

pub fn apply_monochrome(buffer: &mut Buffer) {
    for cell in &mut buffer.content {
        // Reverse just the glyphs at normal weight. Focus retains its bold, padded fill.
        if colors::is_terminal_hover(cell) {
            if cell.symbol() != " " {
                cell.modifier.remove(Modifier::BOLD);
                cell.modifier.insert(Modifier::REVERSED);
            }
        } else if cell.bg == SECONDARY_SELECTION {
            cell.modifier.insert(Modifier::REVERSED | Modifier::BOLD);
        } else if matches!(cell.bg, TEXT_SELECTION | LAVENDER) {
            cell.modifier
                .insert(Modifier::REVERSED | Modifier::UNDERLINED);
        } else if matches!(cell.bg, FOCUS | FOCUS_TINT | PRIMARY_ACTION | ERROR | TEXT) {
            cell.modifier.insert(Modifier::REVERSED);
        } else if matches!(cell.bg, SELECTION | PICKER_SELECTION) {
            // Some terminals use the same font weight for plain and bold text.
            cell.modifier.insert(Modifier::BOLD);
            if cell.symbol() != " " {
                cell.modifier.insert(Modifier::UNDERLINED);
            }
        } else if cell.fg == FOCUS {
            cell.modifier.insert(Modifier::BOLD);
        }

        // An empty SGR color command under NO_COLOR would reset those attributes.
        cell.fg = Color::Reset;
        cell.bg = Color::Reset;
    }
}

pub fn text() -> Style {
    Style::default().fg(TEXT).bg(BACKGROUND)
}

pub(crate) fn text_selection() -> Style {
    // Apply over the existing Markdown, including its ink and emphasis.
    Style::new().bg(TEXT_SELECTION)
}

pub(crate) fn field_selection() -> Style {
    // A search field can already have a tinted background.
    text_selection().underlined()
}

pub(crate) fn copy_confirmation(available: usize) -> Span<'static> {
    let style = text().fg(READING_FILL);
    let label = Span::styled("✓ Copied", style);
    if label.width() <= available {
        label
    } else {
        Span::styled("✓", style)
    }
}

pub fn dialog() -> Style {
    Style::default().fg(TEXT).bg(DIALOG_BACKGROUND)
}

// Callers choose how many key rows fit. Only spend another row if the body can spare it.
pub(crate) fn shortcut_rows(area: Rect, rows: u16, min_body: u16) -> [Rect; 3] {
    let height = rows.min(area.height);
    let body_rows = area.height - height;
    let rule_height = u16::from(height > 0 && body_rows > min_body);

    let keys = Rect::new(area.x, area.bottom() - height, area.width, height);
    let rule = Rect::new(area.x, keys.y - rule_height, area.width, rule_height);
    let body = Rect {
        height: rule.y - area.y,
        ..area
    };

    [body, rule, keys]
}

pub(crate) fn draw_footer_rule(frame: &mut Frame, area: Rect) {
    if area.is_empty() {
        return;
    }

    frame.render_widget(footer_rule(area.width), area);
}

pub(crate) fn footer_rule(width: u16) -> Line<'static> {
    Line::styled("─".repeat(usize::from(width)), muted().fg(DIVIDER))
}

pub(crate) fn draw_dialog(frame: &mut Frame, area: Rect, title: &str) {
    let border = Block::bordered()
        .style(dialog())
        .border_style(focus_rail(true))
        .title(Line::styled(format!(" {} ", title.trim()), dialog_title()));

    frame.render_widget(Clear, area);
    frame.render_widget(border, area);
}

pub(crate) fn dialog_keys(bindings: &[(&str, &str)], primary: bool) -> Line<'static> {
    let mut line = shortcuts(bindings);
    if primary && let Some(key) = line.spans.first_mut() {
        key.style = primary_action();
    }
    line
}

pub(crate) fn draw_keys(frame: &mut Frame, area: Rect, bindings: &[(&str, &str)], primary: bool) {
    for count in (1..=bindings.len()).rev() {
        let line = dialog_keys(&bindings[..count], primary);
        if line.width() <= usize::from(area.width) {
            frame.render_widget(line, area);
            break;
        }
    }
}

pub fn dialog_title() -> Style {
    dialog().fg(ACCENT)
}

pub fn muted() -> Style {
    Style::default().fg(MUTED)
}

pub fn title(focused: bool) -> Style {
    let style = Style::new().fg(TEXT);

    if focused { style.bold() } else { style }
}

pub(crate) fn page_title(focused: bool) -> Style {
    title(focused).fg(ACCENT)
}

pub fn focus_rail(focused: bool) -> Style {
    Style::new().fg(if focused { FOCUS } else { MUTED })
}

pub fn primary_action() -> Style {
    Style::new().fg(ON_PRIMARY_ACTION).bg(PRIMARY_ACTION).bold()
}

pub(crate) fn selected_control(foreground: Color) -> Style {
    Style::new().fg(foreground).bg(FOCUS_TINT).bold()
}

pub fn active_tab(active: bool) -> Style {
    if active {
        selected_control(TEXT)
    } else {
        muted()
    }
}

pub(crate) fn choice_line<'a>(label: Line<'a>, selected: bool, focused: bool) -> Line<'a> {
    let active = selected && focused;
    let marker = if selected { LIST_POINTER } else { " " };
    let mut style = title(active);
    if selected {
        style = style.bg(SELECTION);
    }

    let mut line = Line::from(Span::styled(format!("{marker} "), focus_rail(active)));
    line.extend(label.spans);
    line.style(style)
}

pub fn attention(active: bool) -> Style {
    Style::new().fg(if active { ATTENTION } else { MUTED })
}

pub fn pane_title(focused: bool) -> Style {
    focus_rail(focused)
}

const KEYCAP_PADDING: &str = " ";
const MIN_PADDED_PANE_WIDTH: u16 = 38;
const MIN_PADDED_PANE_HEIGHT: u16 = 15;

pub(crate) fn pane_inset(area: Rect) -> Margin {
    if area.width >= MIN_PADDED_PANE_WIDTH && area.height >= MIN_PADDED_PANE_HEIGHT {
        Margin::new(PANEL_PADDING, 1)
    } else {
        Margin::new(0, 0)
    }
}

pub(crate) const COMPACT_TAB_WIDTH: u16 = "AI Chat | Notes | Citations".len() as u16;

pub(crate) fn paper_side_content(area: Rect) -> Rect {
    // All three reader tabs share this inset, including when their labels compact.
    if area.width >= COMPACT_TAB_WIDTH + 2 * PANEL_PADDING && area.height >= MIN_PADDED_PANE_HEIGHT
    {
        area.inner(Margin::new(PANEL_PADDING, 1))
    } else {
        area
    }
}

pub fn keycap(key: &str) -> Span<'static> {
    Span::styled(
        format!("{KEYCAP_PADDING}{key}{KEYCAP_PADDING}"),
        Style::default().fg(TEXT).bg(KEYCAP),
    )
}

pub(crate) fn action_label(label: &str, style: Style) -> Span<'static> {
    Span::styled(format!(" {label} "), style)
}

pub(crate) fn keycap_action(key: &str, label: &str, style: Style) -> Line<'static> {
    Line::from(vec![keycap(key), action_label(label, style)])
}

pub(crate) fn subject_picker(key: &str, subject: &str) -> Line<'static> {
    keycap_action(key, &format!("{subject} ▾"), active_tab(true))
}

pub(crate) fn disabled_control(mut line: Line<'static>) -> Line<'static> {
    for span in &mut line.spans {
        if span.style.bg == Some(FOCUS_TINT) {
            span.style = span.style.bg(KEYCAP).remove_modifier(Modifier::BOLD);
        }
        span.style = span.style.add_modifier(Modifier::DIM);
    }
    line
}

pub fn shortcuts(bindings: &[(&str, &str)]) -> Line<'static> {
    let mut spans = Vec::new();

    for (index, (key, description)) in bindings.iter().enumerate() {
        if index > 0 {
            spans.push(Span::raw("  "));
        }

        spans.push(keycap(key));
        // Descriptions inherit the panel background; only the key gets a shaded box.
        spans.push(Span::styled(
            format!(" {description}"),
            Style::default().fg(MUTED),
        ));
    }

    Line::from(spans)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{
        layout::Rect,
        widgets::{Paragraph, Widget},
    };

    #[test]
    fn monochrome_keeps_selected_text_visible_without_erasing_emphasis() {
        let mut buffer = Buffer::empty(Rect::new(0, 0, 2, 1));
        buffer[(0, 0)].set_symbol("a").set_style(text().italic());
        buffer.set_style(buffer.area, text_selection());

        apply_monochrome(&mut buffer);

        assert_eq!(
            buffer[(0, 0)].modifier,
            Modifier::ITALIC | Modifier::REVERSED | Modifier::UNDERLINED
        );
        assert_eq!(
            buffer[(1, 0)].modifier,
            Modifier::REVERSED | Modifier::UNDERLINED
        );
    }

    #[test]
    fn monochrome_keeps_the_caret_distinct_from_the_selection_and_plain_text() {
        let mut buffer = Buffer::empty(Rect::new(0, 0, 7, 1));
        buffer[(0, 0)].set_style(text().underlined());
        buffer[(1, 0)]
            .set_symbol("a")
            .set_style(text().bg(SELECTION));
        buffer[(2, 0)].set_style(text().fg(CANVAS).bg(FOCUS));
        buffer[(3, 0)].set_style(active_tab(true));
        buffer[(4, 0)].set_style(text().bg(SELECTION));
        buffer[(5, 0)].set_style(text().fg(CANVAS).bg(TEXT));
        buffer[(6, 0)]
            .set_symbol("b")
            .set_style(text().bg(PICKER_SELECTION).dim());

        apply_monochrome(&mut buffer);

        assert_eq!(buffer[(0, 0)].modifier, Modifier::UNDERLINED);
        assert_eq!(
            buffer[(1, 0)].modifier,
            Modifier::BOLD | Modifier::UNDERLINED
        );
        assert_eq!(buffer[(2, 0)].modifier, Modifier::REVERSED);
        assert_eq!(buffer[(3, 0)].modifier, Modifier::BOLD | Modifier::REVERSED);
        // Padding around a selected thumbnail must not turn into a grid of rules.
        assert_eq!(buffer[(4, 0)].modifier, Modifier::BOLD);
        assert_eq!(buffer[(5, 0)].modifier, Modifier::REVERSED);
        assert_eq!(
            buffer[(6, 0)].modifier,
            Modifier::DIM | Modifier::BOLD | Modifier::UNDERLINED
        );
        for cell in buffer.content {
            assert_eq!(cell.fg, Color::Reset);
            assert_eq!(cell.bg, Color::Reset);
        }
    }

    #[test]
    fn shortcut_keys_are_shaded_and_descriptions_keep_the_panel_background() {
        let hints = shortcuts(&[("Ctrl+a u", "Maximize"), ("Esc", "cancel")]);
        let mut buffer = Buffer::empty(Rect::new(0, 0, 60, 1));

        Paragraph::new(hints)
            .style(Style::default().bg(ELEVATED))
            .render(buffer.area, &mut buffer);

        assert_eq!(buffer[(1, 0)].symbol(), "C");
        assert_eq!(buffer[(1, 0)].bg, KEYCAP);
        assert_eq!(buffer[(11, 0)].symbol(), "M");
        assert_eq!(buffer[(11, 0)].bg, ELEVATED);
        assert_eq!(buffer[(11, 0)].fg, MUTED);
    }
}
