use std::cell::{Cell, OnceCell};
use std::time::{Duration, Instant};

use ratatui::{Frame, layout::Rect, style::Color};

use crate::theme;

// Sampled from the citation mark in assets/didakt-dark.svg. Keep a full column
// between the quotes so the beak stays open even at the smaller size.
const LARGE: &[&str] = &[
    "     ▝▀▄▄▖           ▝▀▄▄▖",
    "        ▀██▄▖           ▀██▄",
    "         ▝▜██▙           ▝▜██▙",
    "          ▝████▖          ▝████▖",
    "           ▐████           ▐████",
    "    ▗▄▄▟█▙▄▟████    ▗▄▄▟█▙▄▟████",
    "  ▗█████████████  ▗▟████████████",
    " ▟██████▛▀▀   ▀▀ ▗██████████████",
    "▐█████▀       ●      ▀▀▜████████",
    "▐███▛▘         ▗ ▄▄▄▄▟██████████",
    "▐███▛        ▗▟█ ███████████████",
    " ▜█▛        ▗███ ▜█████████████▘",
    "  ▀         ████  ▀███████████▘",
    "            ████    ▀▀█████▀▘",
];
const SMALL: &[&str] = &[
    "    ▝▀▄▖        ▝▀▄▖",
    "      ▝▜█▄        ▝▜█▄",
    "        ▜██▖        ▜██▖",
    "        ▐███        ▐███",
    "  ▗▟████████  ▗▟████████",
    " ▟████▛▀▀▀▀▀ ▟██████████",
    "▐███▀     ●     ▀▀▜█████",
    "▜██▙▘     ▗▄ ▄▟█████████",
    "▝█▛      ▗██ ██████████▌",
    " ▝       ███ ▝▜███████▀",
    "         ▀▀▀    ▀▀▀▀▘",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
}

impl Crow {
    pub(crate) fn begin_frame(&self) {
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
        // Keep a cell of breathing room on each edge. Never crop the mark.
        let Some((width, rows)) = [(32, LARGE), (24, SMALL)]
            .into_iter()
            .find(|(width, rows)| area.width >= width + 2 && area.height >= rows.len() as u16 + 2)
        else {
            return;
        };

        let left = area.x + (area.width - width) / 2;
        let top = area.y + (area.height - rows.len() as u16) / 2;
        let pose = self.pose(Instant::now());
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
                    buffer[(x, y)]
                        .set_char(glyph)
                        .set_fg(theme::TEXT)
                        .set_bg(Color::Reset);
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

        crow.begin_frame();
        assert!(!crow.needs_redraw(at(20000)));
    }

    #[test]
    fn sizes_keep_the_eye_and_beak_inside_the_history_or_leave_it_blank() {
        for (width, height, art_width) in [(34, 16, 32), (26, 13, 24), (25, 16, 0), (34, 12, 0)] {
            let crow = Crow::default();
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

            let eye = ink.filter(|cell| cell.symbol() == "●").collect::<Vec<_>>();
            assert_eq!(eye.len(), 1);
            assert_eq!(eye[0].fg, theme::TEAL);
            for y in 0..height {
                for x in [0, 1 + art_width / 2, width - 1] {
                    assert_eq!(buffer[(x, y)].symbol(), " ");
                }
            }
        }
    }
}
