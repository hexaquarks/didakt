use image::{DynamicImage, GenericImageView, Rgba, RgbaImage, imageops};
use ratatui::{
    Frame,
    buffer::CellWidth,
    layout::{Margin, Position, Rect, Size},
    style::Color,
    text::Line,
    widgets::{Block, Clear},
};

use crate::theme;

const BORDER: u16 = 1;
const SIDE_PADDING: u16 = 1;
const TEXT_HEIGHT: u16 = BORDER * 2 + 1;
pub(crate) const IMAGE_HEIGHT: u16 = 2;

// The strip contains printable ASCII in order. Three glyphs fit in two cells.
// Keep the frame, padding and text on the same grid when scaling to terminal pixels.
const CELL_WIDTH: u32 = 36;
const CELL_HEIGHT: u32 = 80;
const GLYPH_WIDTH: u32 = 24;

pub(crate) fn position(area: Rect, anchor: Position, label: &str, graphics: bool) -> Rect {
    let text_width = label.cell_width();
    let size = if graphics && label.bytes().all(|byte| (b' '..=b'~').contains(&byte)) {
        let pixels = u32::from(text_width) * GLYPH_WIDTH;
        let columns = pixels.div_ceil(CELL_WIDTH) as u16;
        Size::new(columns + 2 * (BORDER + SIDE_PADDING), IMAGE_HEIGHT)
    } else {
        let minimum = text_width + BORDER * 2;
        if area.width < minimum {
            return Rect::ZERO;
        }
        Size::new((minimum + SIDE_PADDING * 2).min(area.width), TEXT_HEIGHT)
    };

    if area.width < size.width || area.height < size.height {
        return Rect::ZERO;
    }

    Rect::new(anchor.x, anchor.y, size.width, size.height).clamp(area)
}

pub(crate) fn option(area: Rect) -> Rect {
    // The compact action straddles the row boundary. Either row accepts a click.
    let vertical = if area.height == IMAGE_HEIGHT {
        0
    } else {
        BORDER
    };
    area.inner(Margin::new(BORDER, vertical))
}

pub(crate) fn draw_text(frame: &mut Frame, area: Rect, label: &str) {
    let border = Block::bordered()
        .style(theme::dialog())
        .border_style(theme::dialog_title());
    frame.render_widget(Clear, area);
    frame.render_widget(border, area);

    let row = option(area);
    let selected = theme::dialog().bg(theme::ACCENT).fg(theme::ELEVATED);
    frame.buffer_mut().set_style(row, selected);
    frame.render_widget(Line::raw(label).centered(), row);
}

fn opaque(color: Color) -> Option<Rgba<u8>> {
    let Color::Rgb(red, green, blue) = color else {
        return None;
    };

    Some(Rgba([red, green, blue, u8::MAX]))
}

pub(crate) fn raster(label: &str, size: Size) -> Option<DynamicImage> {
    let ink = opaque(theme::ELEVATED)?;
    let accent = opaque(theme::ACCENT)?;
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
    inset(CELL_WIDTH, CELL_HEIGHT / 2, accent);

    paint_label(&mut canvas, label, ink)?;
    Some(canvas.into())
}

fn paint_label(canvas: &mut RgbaImage, label: &str, ink: Rgba<u8>) -> Option<()> {
    let mut glyphs = image::load_from_memory(include_bytes!("picker-glyphs.png"))
        .ok()?
        .into_rgba8();
    for pixel in glyphs.pixels_mut() {
        let alpha = pixel[3];
        *pixel = ink;
        pixel[3] = alpha;
    }

    let mut x = (canvas.width() - label.len() as u32 * GLYPH_WIDTH) / 2;
    let y = (canvas.height() - glyphs.height()) / 2;
    for byte in label.bytes() {
        let offset = u32::from(byte - b' ') * GLYPH_WIDTH;
        let glyph = glyphs.view(offset, 0, GLYPH_WIDTH, glyphs.height());
        imageops::overlay(canvas, &*glyph, x.into(), y.into());
        x += GLYPH_WIDTH;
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
            assert!(raster(label, menu.as_size()).is_some());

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
    fn text_terminal_keeps_a_border_and_single_cell_padding() {
        let area = Rect::new(0, 0, 24, 10);
        let label = "Ask AI chat";
        let menu = position(area, Position::ORIGIN, label, false);
        let backend = ratatui::backend::TestBackend::new(area.width, area.height);
        let mut terminal = ratatui::Terminal::new(backend).unwrap();
        let frame = terminal
            .draw(|frame| draw_text(frame, menu, label))
            .unwrap();

        let row: String = (menu.x..menu.right())
            .map(|column| frame.buffer[(column, 1)].symbol())
            .collect();
        assert_eq!(row, "│ Ask AI chat │");
        assert_eq!(option(menu).height, 1);
        assert!(position(Rect::new(0, 0, 12, 3), Position::ORIGIN, label, false).is_empty());
    }
}
