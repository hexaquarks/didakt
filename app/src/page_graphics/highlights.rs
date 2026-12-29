use image::{DynamicImage, GenericImageView, Pixel, Rgb, RgbImage};
use std::sync::Arc;

use crate::pdf::search::{PageMatches, Region};

const PIXELS_PER_PADDING_PIXEL: u32 = 800;
pub(super) const SELECTION: Rgb<u8> = Rgb([154, 201, 255]);
const AMBER: Rgb<u8> = Rgb([255, 206, 72]);
const CYAN: Rgb<u8> = Rgb([89, 225, 244]);
const OUTLINE: Rgb<u8> = Rgb([0, 117, 151]);

pub(super) struct Marks {
    pub link: Option<Region>,
    pub outline: Vec<Region>,
    pub saved: Vec<(Region, super::Ink)>,
    pub matches: Option<Arc<PageMatches>>,
    pub selection: Vec<Region>,
}

impl Marks {
    pub(super) fn paint(
        &self,
        source: &Arc<DynamicImage>,
        current: Option<usize>,
    ) -> Arc<DynamicImage> {
        if self.link.is_none()
            && self.saved.is_empty()
            && self.matches.is_none()
            && self.selection.is_empty()
        {
            return Arc::clone(source);
        }

        let mut image = source.to_rgb8();

        // Each layer samples clean pixels so overlapping highlights keep the
        // newest color and temporary selections never darken saved passages.
        for (line, color) in &self.saved {
            mark(&mut image, source, *line, Rgb(color.rgb()), false);
        }

        if let Some(matches) = &self.matches {
            mark_matches(&mut image, source, matches, current);
        }

        if let Some(link) = self.link {
            mark(&mut image, source, link, CYAN, true);
        }

        for line in &self.selection {
            mark(&mut image, source, *line, SELECTION, false);
        }

        for line in &self.outline {
            let (left, top, right, bottom) = bounds(&image, *line);
            for x in left..right {
                image[(x, top)] = OUTLINE;
                image[(x, bottom - 1)] = OUTLINE;
            }
            for y in top..bottom {
                image[(left, y)] = OUTLINE;
                image[(right - 1, y)] = OUTLINE;
            }
        }

        Arc::new(DynamicImage::ImageRgb8(image))
    }
}

fn mark_matches(
    image: &mut RgbImage,
    source: &DynamicImage,
    matches: &PageMatches,
    current: Option<usize>,
) {
    for (index, hit) in matches.hits.iter().enumerate() {
        if Some(index) != current {
            for line in &hit.lines {
                mark(image, source, *line, AMBER, false);
            }
        }
    }

    if let Some(hit) = current.and_then(|index| matches.hits.get(index)) {
        for line in &hit.lines {
            mark(image, source, *line, CYAN, true);
        }
    }
}

fn mark(image: &mut RgbImage, source: &DynamicImage, region: Region, tint: Rgb<u8>, current: bool) {
    let (left, top, right, bottom) = bounds(image, region);

    for y in top..bottom {
        for x in left..right {
            let pixel = image.get_pixel_mut(x, y);
            let border = x == left || y == top || x + 1 == right || y + 1 == bottom;
            if current && border {
                *pixel = OUTLINE;
            } else {
                // Multiply by the highlight color to preserve the printed ink.
                *pixel = tinted(source.get_pixel(x, y).to_rgb(), tint);
            }
        }
    }
}

pub(super) fn tinted(mut pixel: Rgb<u8>, tint: Rgb<u8>) -> Rgb<u8> {
    for (channel, color) in pixel.0.iter_mut().zip(tint.0) {
        *channel = (u16::from(*channel) * u16::from(color) / u16::from(u8::MAX)) as u8;
    }
    pixel
}

fn bounds(image: &RgbImage, region: Region) -> (u32, u32, u32, u32) {
    pixel_bounds(image.width(), image.height(), region)
}

pub(super) fn pixel_bounds(width: u32, height: u32, region: Region) -> (u32, u32, u32, u32) {
    let padding = (width / PIXELS_PER_PADDING_PIXEL).max(1);
    let left = ((region.left * width as f32) as u32).saturating_sub(padding);
    let top = ((region.top * height as f32) as u32).saturating_sub(padding);
    let right = ((region.right * width as f32).ceil() as u32 + padding).min(width);
    let bottom = ((region.bottom * height as f32).ceil() as u32 + padding).min(height);

    (left, top, right, bottom)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::search::Hit;

    #[test]
    fn overlapping_highlights_reveal_the_original_color_after_selection() {
        use crate::page_graphics::Ink;

        let paper = RgbImage::from_pixel(100, 100, Rgb([255; 3]));
        let source = Arc::new(DynamicImage::ImageRgb8(paper));
        let first = Region {
            left: 0.1,
            top: 0.2,
            right: 0.6,
            bottom: 0.4,
        };
        let second = Region {
            left: 0.4,
            right: 0.8,
            ..first
        };
        let mut marks = Marks {
            link: None,
            outline: Vec::new(),
            saved: vec![(first, Ink::Pink), (second, Ink::Green)],
            matches: None,
            selection: vec![second],
        };

        let selected = marks.paint(&source, None);
        assert_eq!(selected.get_pixel(50, 30).to_rgb(), SELECTION);

        marks.selection.clear();
        let saved = marks.paint(&source, None);
        assert_eq!(saved.get_pixel(20, 30).to_rgb(), Rgb(Ink::Pink.rgb()));
        assert_eq!(saved.get_pixel(50, 30).to_rgb(), Rgb(Ink::Green.rgb()));
        assert_eq!(source.get_pixel(50, 30).to_rgb(), Rgb([255; 3]));
    }

    #[test]
    fn pdf_search_keeps_clean_pixels_and_marks_current_and_other_hits_differently() {
        let paper = Rgb([255; 3]);
        let ink = Rgb([0; 3]);
        let mut source = RgbImage::from_pixel(100, 100, paper);
        source.put_pixel(25, 25, ink);
        let source = DynamicImage::ImageRgb8(source);

        let mut matches = PageMatches::default();
        for left in [0.2, 0.6] {
            let region = Region {
                left,
                top: 0.2,
                right: left + 0.1,
                bottom: 0.3,
            };
            matches.hits.push(Hit {
                lines: vec![region],
            });
        }

        let mut marked = source.to_rgb8();
        mark_matches(&mut marked, &source, &matches, Some(0));
        assert_eq!(marked[(25, 25)], ink);
        assert_eq!(marked[(26, 25)], CYAN);
        assert_eq!(marked[(19, 25)], OUTLINE);
        assert_eq!(marked[(65, 25)], AMBER);
        assert_eq!(marked[(50, 25)], paper);
        assert_eq!(source.as_rgb8().unwrap()[(26, 25)], paper);
    }
}
