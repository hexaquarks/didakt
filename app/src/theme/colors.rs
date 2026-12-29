use ratatui::{
    buffer::{Buffer, Cell},
    style::{Color, Modifier},
};

use super::hover::*;
use super::*;
use crate::page_graphics::KITTY_PLACEHOLDER;

const TEXT_CONTRAST: f64 = 4.5;
const INDICATOR_CONTRAST: f64 = 3.0;
const HOVER_TINT: f64 = 0.35;
// Leave enough of the canvas visible for code, links and emphasis to keep their hues.
const SELECTION_TINT: f64 = 1.0 / 3.0;

impl Theme {
    // A terminal configured for dark backgrounds can keep its white cursor
    // even when the app switches to a light palette.
    pub(crate) fn needs_dark_caret(&self) -> bool {
        self.is_light()
    }

    pub(crate) fn is_light(&self) -> bool {
        self.background != Color::Reset && luminance(self.elevated) > luminance(self.foreground)
    }

    fn color(&self, role: Color) -> Color {
        if std::ptr::eq(self, &DIDAKT)
            && let Some(color) = didakt_role_color(role)
        {
            return color;
        }

        match role {
            CANVAS => self.background,
            ELEVATED => self.elevated,
            SELECTION | PICKER_SELECTION => self.selection,
            TEXT_SELECTION => blend(self.background, self.primary, SELECTION_TINT),
            MENU if self.selection == self.elevated => self.background,
            MENU => self.selection,
            FOCUS_TINT => self.hover,
            DIVIDER | READING_TRACK => self.divider,
            TEXT | HOVER_TEXT => self.foreground,
            MUTED | METADATA | SCROLLBAR => self.subdued,
            ACCENT | REFERENCE_TEXT => self.primary,
            LAVENDER => self.secondary,
            TEAL | READING_FILL => self.tertiary,
            PRIMARY_ACTION | GREEN => self.success,
            ERROR | CHAT_STRONG => self.error,
            ATTENTION | HOVER_ATTENTION => self.warning,
            BUTTON => self.button,
            KEYCAP => self.keycap,
            HOVER_ROW | HOVER_DIALOG_ROW | HOVER_BUTTON => self.hover,
            HOVER_KEYCAP => self.hover_keycap,
            HOVER_ACCENT => self.hover_primary,
            HOVER_PRIMARY => self.hover_success,
            HOVER_ERROR => self.hover_error,
            HOVER_ON_PRIMARY | HOVER_ON_ERROR | HOVER_ON_ACCENT => self.background,
            SYNTAX_COMMAND => self.syntax_command,
            SYNTAX_ARGUMENT => self.syntax_argument,
            other => other,
        }
    }

    pub(crate) fn paint(&self, buffer: &mut Buffer, modal: bool) {
        for cell in &mut buffer.content {
            // The first placeholder can have a Kitty upload prefix.
            let kitty = cell.symbol().contains(KITTY_PLACEHOLDER);
            // Flat pairs of PDF pixels are encoded as a space with matching colors.
            let solid =
                cell.symbol() == " " && matches!(cell.bg, Color::Rgb(..)) && cell.fg == cell.bg;
            let document =
                solid || (matches!(cell.symbol(), "▀" | "▄") && matches!(cell.bg, Color::Rgb(..)));

            // Half blocks contain document pixels. Kitty stores an image ID in the foreground.
            if kitty {
                cell.bg = if cell.bg == HOVER_ROW {
                    self.hover
                } else if cell.bg == ELEVATED {
                    self.elevated
                } else {
                    self.background
                };
            } else if !document {
                self.paint_control(cell);
            }

            // Terminal dim only affects foreground ink, leaving half of a PDF bright.
            if modal
                && cell.modifier.contains(Modifier::DIM)
                && (document || self.background != Color::Reset)
            {
                cell.modifier.remove(Modifier::DIM);
                if !kitty {
                    cell.fg = dim(cell.fg);
                }
                cell.bg = dim(cell.bg);
            }
        }
    }

    fn paint_control(&self, cell: &mut Cell) {
        let hovered = self.background == Color::Reset && is_terminal_hover(cell);

        // The tab strip also uses its button fill as ink on the left half-cell.
        let ink = match cell.fg {
            RAISED_BUTTON => SELECTION,
            other => other,
        };
        let surface = match cell.bg {
            SECONDARY_SELECTION if self.background == Color::Reset => FOCUS_TINT,
            INSET | SECONDARY_SELECTION => HOVER_ROW,
            RAISED_BUTTON => SELECTION,
            other => other,
        };
        cell.bg = if surface == Color::Reset {
            self.background
        } else {
            self.color(surface)
        };
        cell.fg = if ink == Color::Reset {
            self.foreground
        } else {
            self.color(ink)
        };

        // The inactive tab edge continues the tab fill up to the pane border.
        if cell.symbol() == "▐" && ink == SELECTION && surface == CANVAS {
            return;
        }

        // The reader's ink swatches describe document annotations, even on light surfaces.
        if surface != TEXT_SELECTION && cell.symbol() == "■" && matches!(ink, Color::Rgb(..)) {
            cell.fg = ink;
            return;
        }

        if hovered {
            cell.fg = Color::Black;
            cell.bg = self.hover_keycap;
            return;
        }

        let filled = matches!(
            surface,
            ACCENT | PRIMARY_ACTION | ERROR | LAVENDER | HOVER_ACCENT | HOVER_PRIMARY | HOVER_ERROR
        );

        if self.background == Color::Reset {
            paint_terminal_control(cell, surface, filled);
        } else {
            self.paint_rgb_control(cell, ink, surface, filled);
        }
    }

    fn paint_rgb_control(&self, cell: &mut Cell, ink: Color, surface: Color, filled: bool) {
        if surface == FOCUS_TINT && self.hover == self.elevated {
            // Solarized uses the same color for hover, selection and dialog backgrounds.
            (cell.fg, cell.bg) = self.filled(self.primary);
            // The filled surface already distinguishes focus from the toolbar.
            cell.modifier.remove(Modifier::REVERSED);
            if cell.symbol() != " " {
                cell.modifier.insert(Modifier::UNDERLINED);
            }
            return;
        }

        // Keep hover distinct on palettes that reuse a selection or dialog fill.
        let tint_hover = matches!(surface, HOVER_ROW | HOVER_DIALOG_ROW | HOVER_BUTTON)
            && (self.hover == self.selection || self.hover == self.elevated);
        if tint_hover {
            cell.bg = blend(self.hover, self.primary, HOVER_TINT);
        }

        if surface == HOVER_KEYCAP && contrast(self.foreground, cell.bg) < TEXT_CONTRAST {
            // Some palettes use a midtone hover fill with no legible neutral on it.
            cell.bg = self.keycap;
            cell.modifier.insert(Modifier::BOLD);
        }

        if is_hover_label(ink)
            && !matches!(surface, HOVER_ROW | HOVER_DIALOG_ROW)
            && cell.symbol() != " "
        {
            cell.modifier.insert(Modifier::BOLD);
        }

        // A thin scrollbar uses the same glyph for its thumb and track.
        // Boost only the thumb so the track cannot become the same color.
        let track_ink = matches!(ink, DIVIDER | READING_TRACK | SELECTION);
        if cell.symbol() == "▕" && track_ink {
            return;
        }

        // A tinted surface can leave both neutral text colors below the contrast threshold.
        if surface == TEXT_SELECTION || (tint_hover && !track_ink) {
            cell.fg = readable_tone(cell.fg, cell.bg);
        } else if surface == PICKER_SELECTION && self.selection == self.elevated {
            (cell.fg, cell.bg) = self.filled(self.primary);
        } else if filled {
            (cell.fg, cell.bg) = self.filled(cell.bg);
        } else if matches!(cell.symbol(), "▏" | "▌" | "▐" | "▕" | "❯" | "›") {
            if contrast(cell.fg, cell.bg) < INDICATOR_CONTRAST {
                cell.fg = self.foreground;
            }
        } else if !track_ink && cell.symbol() != " " {
            cell.fg = self.ink(cell.fg, cell.bg);
        }
    }

    pub(crate) fn filled(&self, surface: Color) -> (Color, Color) {
        if contrast(self.background, surface) >= TEXT_CONTRAST {
            (self.background, surface)
        } else if contrast(self.foreground, surface) >= TEXT_CONTRAST {
            (self.foreground, surface)
        } else {
            (self.background, self.foreground)
        }
    }

    fn ink(&self, ink: Color, surface: Color) -> Color {
        if contrast(ink, surface) >= TEXT_CONTRAST {
            ink
        } else if ink != self.subdued && ink != self.foreground && ink != self.background {
            // A neutral fallback would turn every low-contrast accent into body text.
            readable_tone(ink, surface)
        } else if contrast(self.foreground, surface) >= contrast(self.background, surface) {
            self.foreground
        } else {
            self.background
        }
    }
}

// Didakt gives these roles their own colors. The other palettes still share
// their existing text, accent, control and hover colors across these roles.
fn didakt_role_color(role: Color) -> Option<Color> {
    let color = match role {
        METADATA | CHAT_STRONG | REFERENCE_TEXT | GREEN | READING_FILL | READING_TRACK => role,
        FOCUS_TINT => Color::Rgb(53, 76, 102),
        SCROLLBAR => Color::Rgb(108, 112, 134),
        HOVER_DIALOG_ROW => Color::Rgb(37, 39, 52),
        HOVER_BUTTON => Color::Rgb(44, 46, 52),
        HOVER_TEXT => Color::Rgb(248, 249, 255),
        HOVER_ATTENTION => Color::Rgb(255, 208, 137),
        _ => return None,
    };

    Some(color)
}

fn paint_terminal_control(cell: &mut Cell, surface: Color, filled: bool) {
    if surface == TEXT_SELECTION {
        // Keep the terminal's own ANSI colors. Reverse colored spans against black
        // so they remain distinct even when the host background is light.
        if cell.fg == Color::Reset {
            cell.fg = Color::White;
            cell.bg = Color::DarkGray;
        } else {
            cell.bg = Color::Black;
            cell.modifier.insert(Modifier::REVERSED);
        }
    } else if filled || surface == FOCUS_TINT {
        cell.fg = Color::Reset;
        cell.bg = Color::Reset;
        cell.modifier.insert(Modifier::REVERSED | Modifier::BOLD);
    } else if matches!(surface, SELECTION | PICKER_SELECTION | KEYCAP | MENU) {
        cell.fg = Color::White;
    }
}

fn is_hover_label(ink: Color) -> bool {
    matches!(
        ink,
        HOVER_TEXT | HOVER_ACCENT | HOVER_ATTENTION | HOVER_PRIMARY | HOVER_ERROR
    )
}

pub(super) fn is_terminal_hover(cell: &Cell) -> bool {
    let hover_surface = matches!(
        cell.bg,
        HOVER_ROW
            | HOVER_DIALOG_ROW
            | HOVER_BUTTON
            | HOVER_KEYCAP
            | HOVER_ACCENT
            | HOVER_PRIMARY
            | HOVER_ERROR
    );

    // A hovered label can share its cell with the keyboard selection.
    let selected = matches!(
        cell.bg,
        FOCUS_TINT | SELECTION | PICKER_SELECTION | SECONDARY_SELECTION | TEXT_SELECTION
    );

    hover_surface || (is_hover_label(cell.fg) && !selected)
}

fn blend(from: Color, to: Color, fraction: f64) -> Color {
    let (Color::Rgb(r, g, b), Color::Rgb(red, green, blue)) = (from, to) else {
        return from;
    };
    let channel = |start: u8, end: u8| {
        (f64::from(start) * (1.0 - fraction) + f64::from(end) * fraction).round() as u8
    };
    Color::Rgb(channel(r, red), channel(g, green), channel(b, blue))
}

fn readable_tone(ink: Color, surface: Color) -> Color {
    if contrast(ink, surface) >= TEXT_CONTRAST {
        return ink;
    }

    let black = Color::Rgb(0, 0, 0);
    let white = Color::Rgb(255, 255, 255);
    let target = if contrast(white, surface) > contrast(black, surface) {
        white
    } else {
        black
    };

    // Find the lightest adjustment that restores contrast at 8-bit precision.
    let mut low = 0.0;
    let mut high = 1.0;
    for _ in 0..u8::BITS {
        let middle = (low + high) / 2.0;
        if contrast(blend(ink, target, middle), surface) >= TEXT_CONTRAST {
            high = middle;
        } else {
            low = middle;
        }
    }
    blend(ink, target, high)
}

fn dim(color: Color) -> Color {
    let shade = |channel| channel / BACKDROP_CHANNEL_DIVISOR;
    match color {
        Color::Rgb(r, g, b) => Color::Rgb(shade(r), shade(g), shade(b)),
        _ => color,
    }
}

fn contrast(ink: Color, surface: Color) -> f64 {
    let a = luminance(ink);
    let b = luminance(surface);
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn luminance(color: Color) -> f64 {
    // Cache the sRGB transfer curve, not a workspace's current palette.
    static LINEAR: std::sync::LazyLock<[f64; 256]> = std::sync::LazyLock::new(|| {
        std::array::from_fn(|i| {
            let value = i as f64 / 255.0;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        })
    });

    let Color::Rgb(r, g, b) = color else {
        return 0.0;
    };
    0.2126 * LINEAR[r as usize] + 0.7152 * LINEAR[g as usize] + 0.0722 * LINEAR[b as usize]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn didakt_paints_the_original_colors_for_its_visual_roles() {
        let palette = ThemeName::default().palette();
        for (role, expected) in [
            (FOCUS, Color::Rgb(104, 226, 251)),
            (TEXT, Color::Rgb(228, 229, 237)),
            (METADATA, Color::Rgb(162, 168, 189)),
            (PRIMARY_ACTION, Color::Rgb(161, 222, 112)),
            (DIVIDER, Color::Rgb(60, 62, 73)),
            (SELECTION, Color::Rgb(43, 44, 52)),
            (FOCUS_TINT, Color::Rgb(53, 76, 102)),
            (HOVER_ROW, Color::Rgb(26, 28, 36)),
            (HOVER_DIALOG_ROW, Color::Rgb(37, 39, 52)),
            (HOVER_BUTTON, Color::Rgb(44, 46, 52)),
            (HOVER_TEXT, Color::Rgb(248, 249, 255)),
        ] {
            assert_eq!(palette.color(role), expected, "{role:?}");
        }
    }

    #[test]
    fn solarized_focus_stands_out_on_a_dialog() {
        for name in [ThemeName::SolarizedDark, ThemeName::SolarizedLight] {
            let palette = name.palette();
            let mut cancel = Cell::new("C");
            cancel.set_style(selected_control(TEXT));
            palette.paint_control(&mut cancel);

            assert_ne!(cancel.bg, palette.elevated);
            assert!(cancel.modifier.contains(Modifier::UNDERLINED));
            assert!(contrast(cancel.fg, cancel.bg) >= TEXT_CONTRAST);
        }
    }

    #[test]
    fn solarized_keeps_toolbar_focus_visible_and_thumbnail_padding_clear() {
        for name in [ThemeName::SolarizedDark, ThemeName::SolarizedLight] {
            let palette = name.palette();
            let mut arrow = Cell::new("→");
            arrow.set_style(selected_control(TEXT).add_modifier(Modifier::REVERSED));
            palette.paint_control(&mut arrow);

            assert!(!arrow.modifier.contains(Modifier::REVERSED));
            assert!(contrast(arrow.bg, palette.elevated) >= INDICATOR_CONTRAST);

            let mut padding = Cell::new(" ");
            padding.set_style(selected_control(TEXT));
            palette.paint_control(&mut padding);

            assert_eq!(padding.bg, arrow.bg);
            assert!(!padding.modifier.contains(Modifier::UNDERLINED));
        }
    }

    #[test]
    fn terminal_dims_both_halves_of_a_document_behind_a_dialog() {
        let mut frame = Buffer::empty(ratatui::layout::Rect::new(0, 0, 2, 1));
        let white = Color::Rgb(255, 255, 255);
        frame[(1, 0)]
            .set_fg(white)
            .set_bg(white)
            .modifier
            .insert(Modifier::DIM);

        let cell = &mut frame[(0, 0)];
        cell.set_symbol("▀")
            .set_fg(Color::Rgb(220, 0, 0))
            .set_bg(Color::Rgb(0, 200, 0));
        cell.modifier.insert(Modifier::DIM);

        ThemeName::Terminal.palette().paint(&mut frame, true);
        let cell = &frame[(0, 0)];
        assert_eq!(cell.fg, Color::Rgb(110, 0, 0));
        assert_eq!(cell.bg, Color::Rgb(0, 100, 0));
        assert!(!cell.modifier.contains(Modifier::DIM));

        let solid = &frame[(1, 0)];
        assert_eq!(solid.bg, Color::Rgb(127, 127, 127));
        assert_eq!(solid.fg, solid.bg);
        assert!(!solid.modifier.contains(Modifier::DIM));
    }

    #[test]
    fn palette_text_and_filled_controls_have_readable_contrast() {
        let surfaces = [
            CANVAS,
            ELEVATED,
            SELECTION,
            FOCUS_TINT,
            KEYCAP,
            MENU,
            HOVER_ROW,
            HOVER_KEYCAP,
        ];
        let inks = [
            TEXT,
            MUTED,
            ACCENT,
            LAVENDER,
            TEAL,
            ERROR,
            ATTENTION,
            PRIMARY_ACTION,
        ];
        for name in ThemeName::ALL {
            if name == ThemeName::Terminal {
                continue;
            }

            let palette = name.palette();
            for surface in surfaces {
                for ink in inks {
                    let mut cell = Cell::new("A");
                    cell.set_bg(surface).set_fg(ink);
                    palette.paint_control(&mut cell);
                    assert!(
                        contrast(cell.fg, cell.bg) >= TEXT_CONTRAST,
                        "{name:?} {ink:?} on {surface:?}"
                    );
                }
            }

            for surface in [ACCENT, PRIMARY_ACTION, ERROR, HOVER_PRIMARY, HOVER_ERROR] {
                let (text, fill) = palette.filled(palette.color(surface));
                assert!(
                    contrast(text, fill) >= TEXT_CONTRAST,
                    "{name:?} {surface:?}"
                );
            }
        }
    }

    #[test]
    fn selected_text_keeps_distinct_readable_inks_in_every_named_palette() {
        for name in ThemeName::ALL {
            if name == ThemeName::Terminal {
                continue;
            }

            let palette = name.palette();
            let surface = palette.color(TEXT_SELECTION);
            assert_ne!(surface, palette.elevated, "{name:?}");
            assert_ne!(surface, palette.background, "{name:?}");
            assert_ne!(surface, palette.filled(palette.primary).1, "{name:?}");

            let mut inks = Vec::new();
            for role in [TEXT, ACCENT, TEAL, CHAT_STRONG, LAVENDER] {
                let mut cell = Cell::new("A");
                cell.set_fg(role).set_style(text_selection().underlined());
                palette.paint_control(&mut cell);

                assert_eq!(cell.bg, surface);
                assert!(cell.modifier.contains(Modifier::UNDERLINED));
                assert!(
                    contrast(cell.fg, surface) >= TEXT_CONTRAST,
                    "{name:?} {role:?}"
                );
                let original = palette.color(role);
                if contrast(original, surface) >= TEXT_CONTRAST {
                    assert_eq!(cell.fg, original, "{name:?} {role:?}");
                }
                assert!(!inks.contains(&cell.fg), "{name:?} {role:?}");
                inks.push(cell.fg);
            }
        }
    }

    #[test]
    fn selected_block_characters_are_text_not_document_pixels() {
        let mut frame = Buffer::empty(ratatui::layout::Rect::new(0, 0, 3, 1));
        for (cell, symbol) in frame.content.iter_mut().zip(["▀", "▄", "■"]) {
            cell.set_symbol(symbol)
                .set_fg(TEAL)
                .set_style(text_selection());
        }

        let palette = ThemeName::SolarizedLight.palette();
        palette.paint(&mut frame, false);
        for cell in frame.content {
            assert_eq!(cell.bg, palette.color(TEXT_SELECTION));
            assert!(contrast(cell.fg, cell.bg) >= TEXT_CONTRAST);
        }
    }

    #[test]
    fn kitty_upload_and_continuation_cells_keep_the_same_image_id() {
        let mut buffer = Buffer::empty(ratatui::layout::Rect::new(0, 0, 2, 1));
        let id = Color::Rgb(42, 30, 52);
        let upload = format!("upload{KITTY_PLACEHOLDER}");
        let next = KITTY_PLACEHOLDER.to_string();
        buffer[(0, 0)].set_symbol(&upload).set_fg(id);
        buffer[(1, 0)].set_symbol(&next).set_fg(id);

        for name in ThemeName::ALL {
            let mut frame = buffer.clone();
            name.palette().paint(&mut frame, false);
            assert_eq!(frame[(0, 0)].fg, id, "{name:?}");
            assert_eq!(frame[(1, 0)].fg, id, "{name:?}");
        }
    }

    #[test]
    fn hover_keeps_rows_and_controls_distinct_without_underlining() {
        for name in ThemeName::ALL {
            let palette = name.palette();
            for (normal, hovered) in [
                (CANVAS, HOVER_ROW),
                (ELEVATED, HOVER_DIALOG_ROW),
                (BUTTON, HOVER_BUTTON),
                (KEYCAP, HOVER_KEYCAP),
            ] {
                let mut idle = Cell::new("A");
                idle.set_fg(TEXT).set_bg(normal);
                palette.paint_control(&mut idle);

                let mut active = Cell::new("A");
                active.set_fg(TEXT).set_bg(hovered);
                palette.paint_control(&mut active);

                assert_ne!(idle, active, "{name:?} {hovered:?}");
                assert!(!active.modifier.contains(Modifier::UNDERLINED));

                if name == ThemeName::Terminal {
                    continue;
                }

                assert!(contrast(active.fg, active.bg) >= TEXT_CONTRAST, "{name:?}");
                if hovered == HOVER_ROW {
                    assert_ne!(active.bg, palette.selection, "{name:?}");
                }
            }
        }
    }

    #[test]
    fn hovered_labels_keep_existing_link_underlines_only() {
        for name in ThemeName::ALL {
            for surface in [CANVAS, HOVER_ROW, HOVER_DIALOG_ROW, SELECTION] {
                for symbol in [" ", "A"] {
                    let mut label = Cell::new(symbol);
                    label.set_fg(HOVER_TEXT).set_bg(surface);
                    let mut link = label.clone();
                    link.modifier.insert(Modifier::UNDERLINED);

                    name.palette().paint_control(&mut label);
                    name.palette().paint_control(&mut link);

                    assert!(!label.modifier.contains(Modifier::UNDERLINED));
                    assert!(link.modifier.contains(Modifier::UNDERLINED));
                }
            }
        }
    }

    #[test]
    fn monochrome_hover_stands_out_even_on_bold_titles() {
        let mut frame = Buffer::empty(ratatui::layout::Rect::new(0, 0, 3, 1));
        for (cell, surface) in frame.content.iter_mut().zip([CANVAS, HOVER_ROW, SELECTION]) {
            cell.set_symbol("A").set_fg(TEXT).set_bg(surface);
            cell.modifier.insert(Modifier::BOLD);
        }

        apply_monochrome(&mut frame);

        let hovered = &frame[(1, 0)];
        assert_ne!(hovered, &frame[(0, 0)]);
        assert_ne!(hovered, &frame[(2, 0)]);
        assert!(!hovered.modifier.contains(Modifier::UNDERLINED));
    }

    #[test]
    fn idle_toolbar_and_keyboard_cursor_do_not_look_hovered() {
        let mut frame = Buffer::empty(Rect::new(0, 0, 3, 1));
        let surfaces = [INSET, HOVER_KEYCAP, SECONDARY_SELECTION];
        for (cell, surface) in frame.content.iter_mut().zip(surfaces) {
            cell.set_symbol("A").set_fg(TEXT).set_bg(surface);
        }

        let mut colored = frame.clone();
        ThemeName::Terminal.palette().paint(&mut colored, false);
        assert_eq!(colored[(0, 0)].bg, Color::Reset);
        assert_eq!(colored[(1, 0)].bg, Color::Gray);
        assert!(colored[(2, 0)].modifier.contains(Modifier::REVERSED));

        apply_monochrome(&mut frame);
        assert!(frame[(0, 0)].modifier.is_empty());
        assert_eq!(frame[(1, 0)].modifier, Modifier::REVERSED);
        assert_eq!(frame[(2, 0)].modifier, Modifier::REVERSED | Modifier::BOLD);
    }

    #[test]
    fn terminal_hover_preserves_emphasis_without_adding_italics_or_underlines() {
        for (ink, surface) in [
            (TEXT, HOVER_ROW),
            (HOVER_TEXT, HOVER_BUTTON),
            (HOVER_ACCENT, CANVAS),
            (HOVER_ACCENT, RAISED_BUTTON),
            (HOVER_TEXT, RAISED_BUTTON),
            (TEXT, HOVER_KEYCAP),
            (HOVER_ON_PRIMARY, HOVER_PRIMARY),
        ] {
            for emphasis in [
                Modifier::empty(),
                Modifier::BOLD,
                Modifier::ITALIC | Modifier::UNDERLINED,
            ] {
                let mut frame = Buffer::empty(Rect::new(0, 0, 1, 1));
                let cell = &mut frame[(0, 0)];
                cell.set_symbol("A").set_fg(ink).set_bg(surface);
                cell.modifier = emphasis;

                let mut colored = cell.clone();
                ThemeName::Terminal.palette().paint_control(&mut colored);
                assert_eq!((colored.fg, colored.bg), (Color::Black, Color::Gray));
                assert_eq!(colored.modifier, emphasis);

                apply_monochrome(&mut frame);
                let hovered = &frame[(0, 0)];
                assert_eq!(
                    hovered.modifier,
                    (emphasis - Modifier::BOLD) | Modifier::REVERSED
                );
            }
        }
    }

    #[test]
    fn hovering_a_selected_row_keeps_its_keyboard_highlight() {
        for surface in [SELECTION, PICKER_SELECTION, FOCUS_TINT, SECONDARY_SELECTION] {
            let mut frame = Buffer::empty(Rect::new(0, 0, 2, 1));
            frame[(0, 0)].set_symbol("A").set_fg(TEXT).set_bg(surface);
            frame[(1, 0)]
                .set_symbol("A")
                .set_fg(HOVER_TEXT)
                .set_bg(surface);

            let mut colored = frame.clone();
            ThemeName::Terminal.palette().paint(&mut colored, false);
            assert_eq!(colored[(0, 0)], colored[(1, 0)]);

            apply_monochrome(&mut frame);
            assert_eq!(frame[(0, 0)], frame[(1, 0)]);
        }
    }

    #[test]
    fn terminal_uses_host_defaults_and_distinguishes_hover_from_selection() {
        let terminal = ThemeName::Terminal.palette();
        let mut normal = Cell::new("A");
        normal.set_fg(TEXT).set_bg(CANVAS);
        let mut selected = normal.clone();
        selected.set_bg(FOCUS_TINT);
        let mut hovered = normal.clone();
        hovered.set_bg(HOVER_ROW);

        for cell in [&mut normal, &mut selected] {
            terminal.paint_control(cell);
            assert_eq!((cell.fg, cell.bg), (Color::Reset, Color::Reset));
        }
        assert!(normal.modifier.is_empty());
        assert!(selected.modifier.contains(Modifier::REVERSED));

        terminal.paint_control(&mut hovered);
        assert_eq!((hovered.fg, hovered.bg), (Color::Black, Color::Gray));
        assert!(hovered.modifier.is_empty());
    }
}
