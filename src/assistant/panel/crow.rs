use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{HashMap, hash_map::Entry};
use std::io::{self, Write};
use std::num::NonZeroU32;
use std::time::{Duration, Instant};

use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Modifier, Style},
};

use crate::page_graphics::{Thumbnail, ThumbnailRenderer};
use crate::theme::{self, ThemeName};

// Keep the silhouette and the open beak on text-only terminals.
const LARGE: &[&str] = &[
    "   ▀▄▖     ▀▄▖",
    "     ██▖     ██▖",
    "  ▄▟████  ▄▟████",
    "▗███▀▀▀▘▗███████",
    "██▀   ●    ▀████",
    "▝▛    ▟█ ▟█████▛",
    "      ██  ▀███▀",
];
const SMALL: &[&str] = &[
    "  ▀▄▖   ▀▄▖",
    " ▄▄▟██ ▄▄▟██",
    "▟█▀▀▀▘▟█████",
    "▜▘  ●   ▀███",
    "    ▟█ ▀██▛",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Pose {
    Still,
    Blink,
    Glance,
}

// Each pose is held for the given number of milliseconds.
const SEQUENCE: &[(Pose, u64)] = &[
    (Pose::Still, 2600),
    (Pose::Blink, 140),
    (Pose::Still, 4300),
    (Pose::Glance, 650),
    (Pose::Still, 3600),
    (Pose::Blink, 140),
];

#[derive(Default)]
pub(crate) struct Crow {
    start: OnceCell<Instant>,
    next: Cell<Option<Instant>>,
    artwork: RefCell<Artwork>,
}

#[derive(Default)]
struct Artwork {
    renderer: ThumbnailRenderer,
    theme: ThemeName,
    dimmed: bool,
    rows: u16,
    frames: HashMap<Pose, Thumbnail>,
    retired: Vec<NonZeroU32>,
    upload: Option<String>,
}

impl Artwork {
    fn retire(&mut self) {
        for (_, frame) in self.frames.drain() {
            self.retired.extend(frame.uploaded_ids());
        }
    }

    fn draw(&mut self, frame: &mut Frame, area: Rect, rows: u16, pose: Pose) -> bool {
        if self.rows != rows {
            self.retire();
            self.rows = rows;
        }

        // Keep the same padding across cached poses, even after a one-column resize.
        let columns = area.width - area.width % 2;
        let picture = match self.frames.entry(pose) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                let icon = self
                    .renderer
                    .square_icon(rows, columns, |edge| pose.image(self.theme, edge));
                let Some(icon) = icon else {
                    return false;
                };
                entry.insert(icon)
            }
        };

        if !picture.fits(area.as_size()) {
            return false;
        }

        self.upload = picture.draw_rows(frame, area, 0..area.height, self.dimmed);
        true
    }
}

// The two quotation marks leave the crow in negative space. A dot is transparent.
const SPRITE: [&[u8; 50]; 50] = [
    b"..................................................",
    b"..................................................",
    b"..................................................",
    b"..................................................",
    b"..................................................",
    b"........#####..................#####..............",
    b"............###....................###............",
    b".............####...................####..........",
    b"..............#####..................#####........",
    b"...............#####..................#####.......",
    b"................#####..................#####......",
    b"................######.................######.....",
    b".................######.................######....",
    b".................######.................######....",
    b"..................######.................######...",
    b"..................######.................######...",
    b"..................#######................#######..",
    b"..................#######................#######..",
    b"..................#######................#######..",
    b"............####...######..........####...######..",
    b".........################........################.",
    b"........#################......##################.",
    b"......###################.....###################.",
    b".....####################....####################.",
    b"....#####################...#####################.",
    b"....##############....###...#####################.",
    b"...############.........#..######################.",
    b"...##########........ooo...######################.",
    b"..##########.........ooo.......##################.",
    b"..#########..........ooo...........##############.",
    b"..########.............................##########.",
    b"..#######........................################.",
    b"..#########................######################.",
    b"..########..............#..######################.",
    b"..#######..............##..######################.",
    b"..######..............###..#####################..",
    b"...#####.............####..#####################..",
    b"...####.............#####..#####################..",
    b"...####.............#####..#####################..",
    b"....##..............#####...###################...",
    b".....#.............######...##################....",
    b"...................######....#################....",
    b"...................######.....###############.....",
    b"...................######......#############......",
    b"...................######........#########........",
    b"...................................####...........",
    b"..................................................",
    b"..................................................",
    b"..................................................",
    b"..................................................",
];

impl Pose {
    fn image(self, theme: ThemeName, edge: u32) -> Option<image::DynamicImage> {
        let palette = theme.palette();
        let (Color::Rgb(red, green, blue), Color::Rgb(eye_r, eye_g, eye_b)) =
            (palette.foreground, palette.tertiary)
        else {
            return None;
        };

        // Let the pane show through the silhouette while keeping the small eye readable.
        let ink = image::Rgba([red, green, blue, 135]);
        let eye = image::Rgba([eye_r, eye_g, eye_b, 190]);
        let mut rows = SPRITE;
        match self {
            Self::Still => {}
            Self::Blink => {
                rows[27] = b"...##########..............######################.";
                rows[29] = b"..#########........................##############.";
            }
            Self::Glance => {
                // Look toward the tip and part the beak by one pixel.
                rows[27] = b"...##########.........ooo..######################.";
                rows[28] = b"..##########..........ooo......##################.";
                rows[29] = b"..#########...........ooo............############.";
                rows[30] = b"..########....................###################.";
                rows[31] = b"..#######...........................#############.";
                rows[32] = b"..#########.....................#################.";
            }
        }

        let mut sprite = image::RgbaImage::new(50, 50);
        for (y, row) in rows.iter().enumerate() {
            for (x, pixel) in row.iter().enumerate() {
                let color = match pixel {
                    b'#' => ink,
                    b'o' => eye,
                    _ => continue,
                };
                sprite.put_pixel(x as u32, y as u32, color);
            }
        }

        let icon = image::DynamicImage::from(sprite);
        Some(icon.resize_exact(edge, edge, image::imageops::FilterType::Nearest))
    }
}

impl Crow {
    pub(crate) fn set_renderer(&mut self, renderer: ThumbnailRenderer) {
        self.artwork.get_mut().renderer = renderer;
    }

    pub(crate) fn flush(&mut self, writer: &mut impl Write) -> io::Result<()> {
        let artwork = self.artwork.get_mut();
        if self.next.get().is_none() {
            artwork.retire();
        }

        if let Some(upload) = artwork.upload.take() {
            writer.write_all(upload.as_bytes())?;
        }

        for id in artwork.retired.drain(..) {
            artwork.renderer.delete(writer, id)?;
        }

        Ok(())
    }

    pub(crate) fn shutdown(&mut self, writer: &mut impl Write) -> io::Result<()> {
        self.next.set(None);
        self.flush(writer)
    }

    pub(crate) fn begin_frame(&self, theme: ThemeName, dimmed: bool) {
        let mut artwork = self.artwork.borrow_mut();
        if artwork.theme != theme {
            artwork.retire();
            artwork.theme = theme;
        }
        artwork.dimmed = dimmed;

        // Only a painted crow can request another frame.
        self.next.set(None);
    }

    pub(crate) fn needs_redraw(&self, now: Instant) -> bool {
        self.next.get().is_some_and(|deadline| now >= deadline)
    }

    fn pose(&self, now: Instant) -> Pose {
        let start = *self.start.get_or_init(|| now);
        let cycle: u64 = SEQUENCE.iter().map(|(_, ms)| ms).sum();
        let mut elapsed = now.duration_since(start).as_millis() as u64 % cycle;
        for &(pose, duration) in SEQUENCE {
            if elapsed < duration {
                self.next
                    .set(Some(now + Duration::from_millis(duration - elapsed)));
                return pose;
            }
            elapsed -= duration;
        }
        unreachable!("elapsed time is within one cycle")
    }

    pub(super) fn draw(&self, frame: &mut Frame, area: Rect) {
        // Use about a quarter of the pane width, capped even when chat is zoomed.
        const MIN_ROWS: u16 = 4;
        const MAX_ROWS: u16 = 7;
        const MIN_COLUMNS: u16 = 24;
        const COLUMNS_PER_ROW: u16 = 8;
        if area.width < MIN_COLUMNS {
            return;
        }

        let icon_rows = (area.width / COLUMNS_PER_ROW)
            .clamp(MIN_ROWS, MAX_ROWS)
            .min(area.height.saturating_sub(2));
        if icon_rows < MIN_ROWS {
            return;
        }

        let pose = self.pose(Instant::now());
        if self.artwork.borrow_mut().draw(frame, area, icon_rows, pose) {
            return;
        }

        let (width, rows) = if icon_rows >= 6 && area.height >= LARGE.len() as u16 + 2 {
            (16, LARGE)
        } else {
            (12, SMALL)
        };
        if area.height < rows.len() as u16 + 2 {
            self.next.set(None);
            return;
        }

        // The Terminal theme maps both normal and muted ink to the default foreground.
        let mut body = Style::default().fg(theme::MUTED).bg(Color::Reset);
        if self.artwork.borrow().theme == ThemeName::Terminal {
            body = body.add_modifier(Modifier::DIM);
        }

        let left = area.x + (area.width - width) / 2;
        let top = area.y + (area.height - rows.len() as u16) / 2;
        let buffer = frame.buffer_mut();
        for (row, line) in rows.iter().enumerate() {
            let y = top + row as u16;
            for (column, glyph) in line.chars().enumerate() {
                if glyph == ' ' {
                    continue;
                }

                let x = left + column as u16;
                if glyph == '●' {
                    let eye_x = x + u16::from(pose == Pose::Glance);
                    let eye = if pose == Pose::Blink { '━' } else { glyph };
                    buffer[(eye_x, y)].set_char(eye).set_fg(theme::TEAL);
                } else {
                    // A reset background lets theme painting distinguish half blocks from PDF pixels.
                    buffer[(x, y)].set_char(glyph).set_style(body);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend};

    #[test]
    fn redraws_follow_pose_boundaries_even_after_late_frames() {
        let crow = Crow::default();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);

        assert_eq!(crow.pose(start), Pose::Still);
        assert!(!crow.needs_redraw(at(2599)));
        assert!(crow.needs_redraw(at(2600)));
        assert_eq!(crow.pose(at(2640)), Pose::Blink);
        assert!(!crow.needs_redraw(at(2739)));
        assert_eq!(crow.pose(at(2740)), Pose::Still);
        assert_eq!(crow.pose(at(7040)), Pose::Glance);
        assert_eq!(crow.pose(at(7690)), Pose::Still);
        assert_eq!(crow.pose(at(11430)), Pose::Still);
        assert!(!crow.needs_redraw(at(14029)));
        assert!(crow.needs_redraw(at(14030)));

        crow.begin_frame(ThemeName::Texo, false);
        assert!(!crow.needs_redraw(at(20000)));
    }

    #[test]
    fn pixel_art_keeps_sharp_edges_and_limits_motion_to_the_face() {
        let render = |pose: Pose| pose.image(ThemeName::Texo, 100).unwrap().into_rgba8();
        let still = render(Pose::Still);
        let blink = render(Pose::Blink);
        let glance = render(Pose::Glance);

        let body = still.get_pixel(12, 54);
        let eye = still.get_pixel(42, 54);
        assert!(body[3] > 0 && body[3] < eye[3]);
        assert!(eye[3] < 255);
        assert_eq!(blink.get_pixel(42, 54)[3], 0);
        assert_eq!(blink.get_pixel(64, 60), still.get_pixel(64, 60));
        assert_ne!(glance.get_pixel(64, 60), still.get_pixel(64, 60));

        for frame in [&blink, &glance] {
            for (x, y, pixel) in frame.enumerate_pixels() {
                // At 100px each sprite pixel should be a solid 2x2 square.
                assert_eq!(pixel, frame.get_pixel(x - x % 2, y - y % 2));
                if pixel != still.get_pixel(x, y) {
                    assert!((21..39).contains(&(x / 2)));
                    assert!((27..33).contains(&(y / 2)));
                }
            }
        }
    }

    #[test]
    fn native_crow_scales_with_the_pane_and_retires_hidden_images() {
        let mut crow = Crow::default();
        crow.set_renderer(crate::page_graphics::PageGraphics::for_test().thumbnail_renderer());
        let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();

        for (width, height, expected_rows) in [(48, 24, 6), (28, 24, 4), (90, 24, 7), (90, 7, 5)] {
            let area = Rect::new(3, 2, width, height);
            crow.begin_frame(ThemeName::Texo, false);
            terminal.draw(|frame| crow.draw(frame, area)).unwrap();

            let buffer = terminal.backend().buffer();
            let cells = area
                .positions()
                .filter(|&position| {
                    buffer[position]
                        .symbol()
                        .contains(crate::page_graphics::KITTY_PLACEHOLDER)
                })
                .collect::<Vec<_>>();
            let first = cells.first().unwrap();
            assert_eq!(first.y, area.y + (height - expected_rows) / 2);
            assert_eq!(first.x, area.x + width / 2 - expected_rows);
            assert_eq!(cells.len(), usize::from(2 * expected_rows * expected_rows));

            crow.flush(&mut Vec::new()).unwrap();
            assert_eq!(crow.artwork.borrow().frames.len(), 1);
        }

        crow.begin_frame(ThemeName::Texo, false);
        let mut cleanup = Vec::new();
        crow.flush(&mut cleanup).unwrap();
        assert!(!cleanup.is_empty());
        assert!(crow.artwork.borrow().frames.is_empty());
    }

    #[test]
    fn fallback_keeps_the_eye_and_side_margins_or_leaves_the_history_blank() {
        for (width, height, art_width) in [(48, 16, 16), (32, 13, 12), (23, 16, 0), (48, 5, 0)] {
            let crow = Crow::default();
            crow.begin_frame(ThemeName::Terminal, false);
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            terminal
                .draw(|frame| crow.draw(frame, frame.area()))
                .unwrap();

            let buffer = terminal.backend().buffer();
            let ink = buffer.content().iter().filter(|cell| cell.symbol() != " ");
            assert_eq!(
                crow.needs_redraw(Instant::now() + Duration::from_secs(5)),
                art_width > 0
            );
            if art_width == 0 {
                assert_eq!(ink.count(), 0);
                continue;
            }

            let body = ink.clone().find(|cell| cell.symbol() == "█").unwrap();
            assert!(body.modifier.contains(Modifier::DIM));

            let eye = ink.filter(|cell| cell.symbol() == "●").collect::<Vec<_>>();
            assert_eq!(eye.len(), 1);
            assert_eq!(eye[0].fg, theme::TEAL);
            for y in 0..height {
                for x in [0, (width - art_width) / 2 - 1, width - 1] {
                    assert_eq!(buffer[(x, y)].symbol(), " ");
                }
            }
        }
    }
}
