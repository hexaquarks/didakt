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

use crate::page_graphics::{IconDimming, Thumbnail, ThumbnailRenderer};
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
                let dimming = if self.theme == ThemeName::Terminal {
                    IconDimming::Fade
                } else {
                    IconDimming::Darken
                };
                let icon = self.renderer.square_icon(rows, columns, dimming, |edge| {
                    let sprite = pose.image(self.theme, edge)?;
                    if !self.renderer.uses_sixel() {
                        return Some(sprite);
                    }

                    // Sixel only has binary transparency. Blend the faint dots before encoding.
                    let Color::Rgb(r, g, b) = self.theme.palette().background else {
                        return Some(sprite);
                    };
                    let mut canvas =
                        image::RgbaImage::from_pixel(edge, edge, image::Rgba([r, g, b, 255]));
                    image::imageops::overlay(&mut canvas, &sprite, 0, 0);
                    Some(canvas.into())
                });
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

        // Bitmap pixels cannot inherit ANSI colors. Use midtones that stay visible
        // on both light and dark hosts without probing the terminal background.
        let (body, shadow, eye) = if theme == ThemeName::Terminal {
            (
                Color::Rgb(110, 148, 204),
                Color::Rgb(96, 108, 178),
                Color::Rgb(0, 170, 140),
            )
        } else {
            (palette.foreground, palette.primary, palette.tertiary)
        };

        let Color::Rgb(red, green, blue) = body else {
            return None;
        };
        let Color::Rgb(shadow_r, shadow_g, shadow_b) = shadow else {
            return None;
        };
        let Color::Rgb(eye_r, eye_g, eye_b) = eye else {
            return None;
        };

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

        // Align the dots to physical pixels so their spacing stays even at every pane size.
        let pitch = (edge as f32 / 40.0).round().max(2.0);
        let center = (pitch / 2.0).floor();
        let scale = 50.0 / edge as f32;
        let eye_x = if self == Self::Glance { 23.5 } else { 22.5 };
        let sprite = image::RgbaImage::from_fn(edge, edge, |x, y| {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let column = (px * scale) as usize;
            let row = (py * scale) as usize;
            match rows[row][column] {
                b'o' => {
                    let distance = (px - eye_x / scale).hypot(py - 28.5 / scale);
                    let coverage = (1.5 / scale + 0.5 - distance).clamp(0.0, 1.0);
                    image::Rgba([eye_r, eye_g, eye_b, (168.0 * coverage) as u8])
                }
                b'#' => {
                    let dx = x as f32 % pitch - center;
                    let dy = y as f32 % pitch - center;
                    let coverage = (pitch * 0.3 + 0.5 - dx.hypot(dy)).clamp(0.0, 1.0);

                    // Shade the lower right of each quotation mark in the theme's accent.
                    let depth = (row + column % 25) as f32 / 70.0;
                    let mix = |light: u8, dark: u8| {
                        (light as f32 * (1.0 - depth) + dark as f32 * depth) as u8
                    };
                    let opacity = if theme == ThemeName::Terminal {
                        240.0
                    } else {
                        200.0 - 100.0 * depth
                    };

                    image::Rgba([
                        mix(red, shadow_r),
                        mix(green, shadow_g),
                        mix(blue, shadow_b),
                        (opacity * coverage) as u8,
                    ])
                }
                _ => image::Rgba([0; 4]),
            }
        });

        Some(sprite.into())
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
        // Grow by one row per eight columns, capped even when chat is zoomed.
        const MIN_ROWS: u16 = 4;
        const MAX_ROWS: u16 = 8;
        const MIN_COLUMNS: u16 = 24;
        const COLUMNS_PER_ROW: u16 = 8;
        if area.width < MIN_COLUMNS {
            return;
        }

        let icon_rows = (1 + area.width / COLUMNS_PER_ROW)
            .clamp(MIN_ROWS, MAX_ROWS)
            .min(area.height.saturating_sub(2));
        if icon_rows < MIN_ROWS {
            return;
        }

        let pose = self.pose(Instant::now());
        if self.artwork.borrow_mut().draw(frame, area, icon_rows, pose) {
            return;
        }

        let (width, rows) = if area.width >= 48 && area.height >= LARGE.len() as u16 + 2 {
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
    fn shaded_dots_keep_the_eye_and_limit_motion_to_the_face() {
        let render = |pose: Pose| pose.image(ThemeName::Texo, 120).unwrap().into_rgba8();
        let still = render(Pose::Still);
        let blink = render(Pose::Blink);
        let glance = render(Pose::Glance);

        let body = still.get_pixel(16, 67);
        let eye = still.get_pixel(53, 66);
        assert!(body[3] > 0 && body[3] < eye[3]);
        assert!(eye[3] < 255);
        assert_eq!(still.get_pixel(15, 66)[3], 0);
        assert_ne!(body[0], still.get_pixel(106, 88)[0]);
        assert_eq!(blink.get_pixel(53, 66)[3], 0);
        assert_eq!(blink.get_pixel(79, 73), still.get_pixel(79, 73));
        assert_ne!(glance.get_pixel(79, 73), still.get_pixel(79, 73));

        for frame in [&blink, &glance] {
            for (x, y, pixel) in frame.enumerate_pixels() {
                if pixel != still.get_pixel(x, y) {
                    assert!((50..94).contains(&x));
                    assert!((65..79).contains(&y));
                }
            }
        }
    }

    #[test]
    fn terminal_uses_the_same_animated_silhouette_as_rgb_themes() {
        for pose in [Pose::Still, Pose::Blink, Pose::Glance] {
            let terminal = pose.image(ThemeName::Terminal, 120).unwrap().into_rgba8();
            let original = pose.image(ThemeName::Texo, 120).unwrap().into_rgba8();

            for (pixel, reference) in terminal.pixels().zip(original.pixels()) {
                assert_eq!(pixel[3] > 0, reference[3] > 0);
            }
        }
    }

    #[test]
    fn native_crow_scales_with_the_pane_and_retires_hidden_images() {
        let mut crow = Crow::default();
        crow.set_renderer(crate::page_graphics::PageGraphics::for_test().thumbnail_renderer());
        let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();

        for (width, height, expected_rows) in [(48, 24, 7), (28, 24, 4), (90, 24, 8), (90, 7, 5)] {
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
    fn shutdown_releases_the_visible_crow_once_and_stops_redraws() {
        let mut crow = Crow::default();
        crow.set_renderer(crate::page_graphics::PageGraphics::for_test().thumbnail_renderer());
        let mut terminal = Terminal::new(TestBackend::new(48, 16)).unwrap();

        crow.begin_frame(ThemeName::Texo, false);
        terminal
            .draw(|frame| crow.draw(frame, frame.area()))
            .unwrap();
        crow.flush(&mut Vec::new()).unwrap();

        let later = Instant::now() + Duration::from_secs(5);
        assert!(crow.needs_redraw(later));

        let mut cleanup = Vec::new();
        crow.shutdown(&mut cleanup).unwrap();
        assert!(!cleanup.is_empty());
        assert!(!crow.needs_redraw(later));

        cleanup.clear();
        crow.shutdown(&mut cleanup).unwrap();
        assert!(cleanup.is_empty());
    }

    #[test]
    fn fallback_keeps_the_eye_and_side_margins_or_leaves_the_history_blank() {
        for (width, height, art_width) in [
            (48, 16, 16),
            (32, 13, 12),
            (23, 16, 0),
            (48, 6, 0),
            (48, 5, 0),
        ] {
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
