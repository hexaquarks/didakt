use image::{DynamicImage, GenericImageView, Rgba, RgbaImage, imageops};
use ratatui::{
    Frame,
    buffer::CellWidth,
    layout::{Margin, Position, Rect, Size},
    style::Color,
    text::Line,
    widgets::{Block, Borders, Clear},
};

use crate::theme;

const BORDER: u16 = 1;
const SIDE_PADDING: u16 = 1;
const SINGLE_ACTION_HEIGHT: u16 = 2;

// The strip contains printable ASCII in order. Three glyphs fit in two cells.
// Keep the frame, padding and text on the same grid when scaling to terminal pixels.
const CELL_WIDTH: u32 = 36;
const CELL_HEIGHT: u32 = 80;
const GLYPH_WIDTH: u32 = 24;

pub(crate) fn image_height(label: &str) -> u16 {
    // Keep the original two-cell button for Close. In a menu, each hit
    // target must align with a full terminal row, even on native graphics.
    (label.lines().count() as u16).max(SINGLE_ACTION_HEIGHT)
}

pub(crate) fn position(area: Rect, anchor: Position, label: &str, graphics: bool) -> Rect {
    let text_width = label
        .lines()
        .map(CellWidth::cell_width)
        .max()
        .unwrap_or_default();
    let size = if graphics
        && label
            .lines()
            .flat_map(str::bytes)
            .all(|byte| (b' '..=b'~').contains(&byte))
    {
        let pixels = u32::from(text_width) * GLYPH_WIDTH;
        let columns = pixels.div_ceil(CELL_WIDTH) as u16;
        Size::new(columns + 2 * (BORDER + SIDE_PADDING), image_height(label))
    } else {
        let minimum = text_width + BORDER * 2;
        if area.width < minimum {
            return Rect::ZERO;
        }

        // In a short reader, keep one hit row per action and omit the top and bottom edges.
        let rows = label.lines().count() as u16;
        let framed = rows + BORDER * 2;
        let height = if rows > 1 && framed > area.height {
            rows
        } else {
            framed
        };
        Size::new((minimum + SIDE_PADDING * 2).min(area.width), height)
    };

    if area.width < size.width || area.height < size.height {
        return Rect::ZERO;
    }

    Rect::new(anchor.x, anchor.y, size.width, size.height).clamp(area)
}

pub(crate) fn option(area: Rect) -> Rect {
    // The compact action straddles the row boundary. Either row accepts a click.
    let vertical = if area.height == SINGLE_ACTION_HEIGHT {
        0
    } else {
        BORDER
    };
    area.inner(Margin::new(BORDER, vertical))
}

pub(crate) fn menu_rows(area: Rect, label: &str) -> Rect {
    if area.height == image_height(label) {
        area.inner(Margin::new(BORDER, 0))
    } else {
        option(area)
    }
}

pub(crate) fn draw_text(frame: &mut Frame, area: Rect, label: &str, active: Option<usize>) {
    let rows = menu_rows(area, label);
    let borders = if rows.height == area.height {
        Borders::LEFT | Borders::RIGHT
    } else {
        Borders::ALL
    };
    let border = Block::new()
        .borders(borders)
        .style(theme::dialog())
        .border_style(theme::dialog_title());
    frame.render_widget(Clear, area);
    frame.render_widget(border, area);

    let selected = theme::dialog().bg(theme::ACCENT).fg(theme::ELEVATED);
    if let Some(row) = active.and_then(|index| rows.rows().nth(index)) {
        frame.buffer_mut().set_style(row, selected);
    }

    let padded = label
        .lines()
        .all(|line| line.cell_width() + 2 * SIDE_PADDING <= rows.width);
    for (row, text) in rows.rows().zip(label.lines()) {
        let line = if rows.height == 1 {
            Line::raw(text).centered()
        } else if padded {
            Line::raw(format!(" {text}"))
        } else {
            Line::raw(text)
        };
        frame.render_widget(line, row);
    }
}

fn opaque(color: Color) -> Option<Rgba<u8>> {
    let Color::Rgb(red, green, blue) = color else {
        return None;
    };

    Some(Rgba([red, green, blue, u8::MAX]))
}

pub(crate) fn raster(
    label: &str,
    size: Size,
    active: Option<usize>,
    palette: &theme::Theme,
) -> Option<DynamicImage> {
    let (selected_text, fill) = palette.filled(palette.primary);
    let ink = opaque(palette.elevated)?;
    let accent = opaque(fill)?;
    let width = u32::from(size.width) * CELL_WIDTH;
    let height = u32::from(size.height) * CELL_HEIGHT;
    let mut canvas = RgbaImage::from_pixel(width, height, ink);
    let mut inset = |x: u32, y: u32, color| {
        let fill = RgbaImage::from_pixel(width - 2 * x, height - 2 * y, color);
        imageops::replace(&mut canvas, &fill, x.into(), y.into());
    };

    const OUTER_INSET: u32 = 10;
    const STROKE: u32 = 3;
    const INNER_INSET: u32 = OUTER_INSET + STROKE;
    inset(OUTER_INSET, OUTER_INSET, accent);
    inset(INNER_INSET, INNER_INSET, ink);
    if !label.contains('\n') {
        inset(CELL_WIDTH, CELL_HEIGHT / 2, accent);
    } else if let Some(row) = active.filter(|&row| row < usize::from(size.height)) {
        let top = (row as u32 * CELL_HEIGHT).max(INNER_INSET);
        let bottom = ((row as u32 + 1) * CELL_HEIGHT).min(height - INNER_INSET);
        let fill = RgbaImage::from_pixel(width - 2 * CELL_WIDTH, bottom - top, accent);
        imageops::replace(&mut canvas, &fill, CELL_WIDTH.into(), top.into());
    }

    paint_label(
        &mut canvas,
        label,
        active,
        selected_text,
        palette.foreground,
    )?;
    Some(canvas.into())
}

fn paint_label(
    canvas: &mut RgbaImage,
    label: &str,
    active: Option<usize>,
    selected: Color,
    normal: Color,
) -> Option<()> {
    let mut glyphs = image::load_from_memory(include_bytes!("../assets/picker-glyphs.png"))
        .ok()?
        .into_rgba8();
    let multiline = label.contains('\n');
    for (row, text) in label.lines().enumerate() {
        let ink = if !multiline || active == Some(row) {
            opaque(selected)?
        } else {
            opaque(normal)?
        };
        for pixel in glyphs.pixels_mut() {
            let alpha = pixel[3];
            *pixel = ink;
            pixel[3] = alpha;
        }

        let (mut x, y) = if multiline {
            let top = row as u32 * CELL_HEIGHT;
            (
                CELL_WIDTH + GLYPH_WIDTH / 2,
                top + (CELL_HEIGHT - glyphs.height()) / 2,
            )
        } else {
            let width = text.len() as u32 * GLYPH_WIDTH;
            (
                (canvas.width() - width) / 2,
                (canvas.height() - glyphs.height()) / 2,
            )
        };

        for byte in text.bytes() {
            let offset = u32::from(byte - b' ') * GLYPH_WIDTH;
            let glyph = glyphs.view(offset, 0, GLYPH_WIDTH, glyphs.height());
            imageops::overlay(canvas, &*glyph, x.into(), y.into());
            x += GLYPH_WIDTH;
        }
    }

    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_graphical_actions_fit_at_the_pointer_and_clamp_to_the_corner() {
        let area = Rect::new(2, 3, 24, 10);
        let click = Position::new(8, 3);
        let corner = Position::new(area.right() - 1, area.bottom() - 1);

        for (label, width) in [("Close", 8), ("Ask AI chat", 12)] {
            let menu = position(area, click, label, true);
            assert_eq!(menu, Rect::new(click.x, click.y, width, 2));
            assert!(
                raster(
                    label,
                    menu.as_size(),
                    Some(0),
                    theme::ThemeName::Texo.palette()
                )
                .is_some()
            );

            let clamped = position(area, corner, label, true);
            assert_eq!(clamped.right(), area.right());
            assert_eq!(clamped.bottom(), area.bottom());
            assert_eq!(clamped.as_size(), menu.as_size());

            for row in menu.rows() {
                assert!(!option(menu).contains(row.as_position()));
                assert!(option(menu).contains(Position::new(row.x + 1, row.y)));
            }
        }
    }

    #[test]
    fn menu_rows_fit_above_the_lower_corner_in_both_renderers() {
        let area = Rect::new(2, 3, 24, 10);
        let corner = Position::new(area.right() - 1, area.bottom() - 1);
        let label = "Ask AI chat\nCopy\nAdd to notes";

        for native in [true, false] {
            let menu = position(area, corner, label, native);
            let rows = menu_rows(menu, label);
            assert_eq!(menu.bottom(), area.bottom());
            assert_eq!(menu.right(), area.right());
            assert_eq!(rows.height, 3);
            assert_eq!(rows.y - menu.y, u16::from(!native));
            assert!(!rows.contains(corner));

            let short = Rect::new(area.x, area.y, area.width, rows.height - 1);
            assert!(position(short, corner, label, native).is_empty());
        }
    }

    #[test]
    fn only_the_active_row_has_an_accent_background() {
        let area = Rect::new(0, 0, 24, 10);
        let label = "Ask AI chat\nCopy\nAdd to notes";
        let native = position(area, Position::ORIGIN, label, true);
        let text = position(area, Position::ORIGIN, label, false);
        let backend = ratatui::backend::TestBackend::new(area.width, area.height);
        let mut terminal = ratatui::Terminal::new(backend).unwrap();

        for active in [Some(0), Some(1), Some(2), None] {
            let image = raster(
                label,
                native.as_size(),
                active,
                theme::ThemeName::Texo.palette(),
            )
            .unwrap();
            let frame = terminal
                .draw(|frame| draw_text(frame, text, label, active))
                .unwrap();

            for (index, row) in menu_rows(text, label).rows().enumerate() {
                let (background, foreground) = if active == Some(index) {
                    (theme::ACCENT, theme::ELEVATED)
                } else {
                    (theme::ELEVATED, theme::TEXT)
                };

                let cell = &frame.buffer[(row.x + SIDE_PADDING, row.y)];
                assert_eq!(cell.bg, background);
                assert_eq!(cell.fg, foreground);

                // Sample the padding beside the text, away from the glyphs.
                let y = index as u32 * CELL_HEIGHT + CELL_HEIGHT / 2;
                assert_eq!(image.get_pixel(CELL_WIDTH, y), opaque(background).unwrap());
            }
        }
    }

    #[test]
    fn text_terminal_keeps_a_border_and_single_cell_padding() {
        let area = Rect::new(0, 0, 24, 10);
        let label = "Ask AI chat";
        let menu = position(area, Position::ORIGIN, label, false);
        let backend = ratatui::backend::TestBackend::new(area.width, area.height);
        let mut terminal = ratatui::Terminal::new(backend).unwrap();
        let frame = terminal
            .draw(|frame| draw_text(frame, menu, label, Some(0)))
            .unwrap();

        let row: String = (menu.x..menu.right())
            .map(|column| frame.buffer[(column, 1)].symbol())
            .collect();
        assert_eq!(row, "│ Ask AI chat │");
        assert_eq!(option(menu).height, 1);
        assert!(position(Rect::new(0, 0, 12, 3), Position::ORIGIN, label, false).is_empty());
    }
}
