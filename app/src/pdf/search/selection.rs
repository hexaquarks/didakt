//! Keep the source text and its geometry together. Search offsets refer to
//! lowercase text and cannot safely index a selection in the original PDF.
use std::{io, ops::Range, path::Path};

use unicode_segmentation::UnicodeSegmentation;

use super::{Region, text, worker};

pub(crate) type Extraction = worker::Batch<Page>;

pub(crate) fn extract(path: &Path, page: usize) -> io::Result<Extraction> {
    Extraction::read(path.to_owned(), vec![page], Page::parse)
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) struct Span {
    pub first: usize,
    pub last: usize,
}

#[derive(Default)]
pub(crate) struct Page {
    value: String,
    glyphs: Vec<Glyph>,
    paragraphs: Vec<Span>,
}

struct Glyph {
    bytes: Range<usize>,
    line_start: usize,
    region: Region,
}

#[derive(Default)]
struct Block {
    lines: Vec<Line>,
}

#[derive(Default)]
struct Line {
    value: String,
    bounds: Vec<Region>,
    font_size: Option<f32>,
}

impl text::TextBlock for Block {
    fn line_break(&mut self, line: roxmltree::Node<'_, '_>) {
        // Use the longest run so a short superscript does not split a paragraph.
        let font_size = line
            .children()
            .filter(|node| node.has_tag_name("font"))
            .max_by_key(|font| font.children().count())
            .and_then(|font| font.attribute("size")?.parse::<f32>().ok());

        self.lines.push(Line {
            font_size,
            ..Line::default()
        });
    }

    fn push(&mut self, value: &str, _: usize, region: Region) {
        let line = self.lines.last_mut().expect("line before glyph");
        line.value.push_str(value);
        line.bounds.extend(value.chars().map(|_| region));
    }
}

fn line_region(line: &[Glyph]) -> Region {
    let mut region = line[0].region;
    for glyph in &line[1..] {
        region.include(glyph.region.left, glyph.region.top);
        region.include(glyph.region.right, glyph.region.bottom);
    }
    region
}

// A heading can share a text block with the first few lines of body text.
struct LineStyle {
    font_size: Option<f32>,
    uppercase_title: bool,
}

impl LineStyle {
    fn from_line(line: &Line) -> Self {
        // A lone acronym or number can be part of a wrapped sentence.
        let mut words = line
            .value
            .split_whitespace()
            .filter(|word| word.chars().any(char::is_uppercase));
        let uppercase_title = !line.value.chars().any(char::is_lowercase) && words.nth(1).is_some();

        Self {
            font_size: line.font_size,
            uppercase_title,
        }
    }

    fn similar_to(&self, other: &Self) -> bool {
        const MAX_SIZE_RATIO: f32 = 1.15;

        if self.uppercase_title != other.uppercase_title {
            return false;
        }

        match (self.font_size, other.font_size) {
            (Some(a), Some(b)) => a.max(b) <= a.min(b) * MAX_SIZE_RATIO,
            _ => true,
        }
    }
}

// MuPDF can group separate columns or indented paragraphs in one block.
// Compare offsets in the same axis as the glyphs since coordinates are normalized.
fn continues_paragraph(previous: Region, next: Region, glyph_count: usize) -> bool {
    const MAX_LINE_STEP: f32 = 2.0;
    const INDENT_GLYPHS: f32 = 2.0;

    let height = previous.bottom - previous.top;
    let step = next.top - previous.top;
    let indent = next.left - previous.left;
    let width = (next.right - next.left) / glyph_count as f32;

    step > 0.0
        && step <= height * MAX_LINE_STEP
        && previous.left < next.right
        && next.left < previous.right
        && indent <= width * INDENT_GLYPHS
}

impl Page {
    pub(crate) fn parse(xml: &str) -> io::Result<Self> {
        let mut page = Self::default();
        text::visit_blocks(xml, |block: Block| {
            let mut previous: Option<(Region, LineStyle)> = None;
            for line in block.lines {
                let style = LineStyle::from_line(&line);
                let start = page.len();
                page.append_line(&line.value, line.bounds);
                if page.len() == start {
                    previous = None;
                    continue;
                }

                let span = page.trim_line(start);
                let glyphs = &page.glyphs[span.first..=span.last];
                let region = line_region(glyphs);

                let continues = previous.is_some_and(|(prior, prior_style)| {
                    style.similar_to(&prior_style)
                        && continues_paragraph(prior, region, glyphs.len())
                });

                if continues {
                    page.paragraphs.last_mut().unwrap().last = span.last;
                } else {
                    page.paragraphs.push(span);
                }
                previous = Some((region, style));
            }
        })?;

        Ok(page)
    }

    fn append_line(&mut self, line: &str, bounds: Vec<Region>) {
        if line.trim().is_empty() {
            return;
        }

        let line_start = self.glyphs.len();
        if !self.value.is_empty() {
            self.value.push('\n');
        }

        let mut bounds = bounds.into_iter();
        for cluster in line.graphemes(true) {
            let mut region = bounds.next().expect("one box per character");
            for _ in cluster.chars().skip(1) {
                let extra = bounds.next().expect("combining character box");
                region.include(extra.left, extra.top);
                region.include(extra.right, extra.bottom);
            }

            let start = self.value.len();
            self.value.push_str(cluster);
            self.glyphs.push(Glyph {
                bytes: start..self.value.len(),
                line_start,
                region,
            });
        }
    }

    pub fn len(&self) -> usize {
        self.glyphs.len()
    }

    pub fn region(&self, index: usize) -> Region {
        self.glyphs[index].region
    }

    pub fn nearest(&self, cell: Region) -> Option<usize> {
        let x = (cell.left + cell.right) / 2.0;
        let y = (cell.top + cell.bottom) / 2.0;

        // Measure distance to the box, not just its baseline. A line at the
        // same height in another column should lose to the one under the mouse.
        let distance = |glyph: &Glyph| {
            let r = glyph.region;
            let dx = x - x.clamp(r.left, r.right);
            let dy = y - y.clamp(r.top, r.bottom);
            let center =
                (x - (r.left + r.right) / 2.0).abs() + (y - (r.top + r.bottom) / 2.0).abs();
            (dx * dx + dy * dy, center)
        };

        self.glyphs
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| {
                // An adjacent line can be closer to the center without touching the cell.
                let inside_a = cell.intersects(a.region);
                let inside_b = cell.intersects(b.region);
                if inside_a != inside_b {
                    return inside_b.cmp(&inside_a);
                }

                let (left, left_center) = distance(a);
                let (right, right_center) = distance(b);
                left.total_cmp(&right)
                    .then_with(|| left_center.total_cmp(&right_center))
            })
            .map(|(index, _)| index)
    }

    fn is_space(&self, index: usize) -> bool {
        self.value[self.glyphs[index].bytes.clone()]
            .trim()
            .is_empty()
    }

    fn trim_line(&self, mut first: usize) -> Span {
        let mut last = self.len() - 1;
        while self.is_space(first) {
            first += 1;
        }
        while self.is_space(last) {
            last -= 1;
        }

        Span { first, last }
    }

    pub fn paragraph(&self, index: usize) -> Option<Span> {
        if self.is_space(index) {
            return None;
        }

        let paragraph = self.paragraphs.partition_point(|span| span.last < index);
        self.paragraphs.get(paragraph).copied()
    }

    pub fn word(&self, index: usize) -> Span {
        let offset = self.glyphs[index].bytes.start;
        let (start, word) = self
            .value
            .split_word_bound_indices()
            .find(|(start, word)| start + word.len() > offset)
            .expect("glyph in text");

        Span {
            first: self
                .glyphs
                .partition_point(|glyph| glyph.bytes.end <= start),
            last: self
                .glyphs
                .partition_point(|glyph| glyph.bytes.start < start + word.len())
                - 1,
        }
    }

    pub fn text(&self, span: Span) -> &str {
        &self.value[self.glyphs[span.first].bytes.start..self.glyphs[span.last].bytes.end]
    }

    pub fn highlights(&self, span: Span) -> Vec<Region> {
        self.glyphs[span.first..=span.last]
            .chunk_by(|a, b| a.line_start == b.line_start)
            .map(line_region)
            .collect()
    }

    pub fn visible_start(&self, bounds: Region) -> Option<usize> {
        self.glyphs
            .iter()
            .position(|glyph| glyph.region.intersects(bounds))
    }

    pub fn line_end(&self, index: usize) -> usize {
        let line = self.glyphs[index].line_start;
        self.glyphs
            .partition_point(|glyph| glyph.line_start <= line)
            - 1
    }

    pub fn step(&self, index: usize, key: crossterm::event::KeyCode) -> Option<usize> {
        use crossterm::event::KeyCode;

        let blank = |glyph: usize| {
            self.value[self.glyphs[glyph].bytes.clone()]
                .trim()
                .is_empty()
        };
        let next = match key {
            KeyCode::Home => return Some(self.glyphs[index].line_start),
            KeyCode::End => return Some(self.line_end(index)),
            KeyCode::Char('w') => {
                let after = self.word(index).last + 1;
                return (after..self.len()).find(|&glyph| !blank(glyph));
            }
            KeyCode::Char('e') => {
                let next = (index + 1..self.len()).find(|&glyph| !blank(glyph))?;
                return Some(self.word(next).last);
            }
            KeyCode::Char('b') => {
                let previous = (0..index).rev().find(|&glyph| !blank(glyph))?;
                return Some(self.word(previous).first);
            }
            KeyCode::Left => index.checked_sub(1)?,
            KeyCode::Right => index + 1,
            KeyCode::Down => self.line_end(index) + 1,
            KeyCode::Up => self.glyphs[index].line_start.checked_sub(1)?,
            _ => return None,
        };
        let line = self.glyphs.get(next)?.line_start;
        if matches!(key, KeyCode::Left | KeyCode::Right) {
            return Some(next);
        }

        let x = self.region(index).left;
        (line..=self.line_end(next)).min_by(|&a, &b| {
            let distance = |i| (self.region(i).left - x).abs();
            distance(a).total_cmp(&distance(b))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::KeyCode;

    #[test]
    fn paragraph_excludes_a_larger_heading_inside_the_same_block() {
        let page = Page::parse(
            r#"<page width="200" height="100">
                <block>
                    <line><font size="16"><char quad="30 28 96 28 30 43 96 43" c="Findings"/></font></line>
                    <line><font size="12"><char quad="30 48 180 48 30 59 180 59" c="First line"/></font></line>
                    <line><font size="12"><char quad="30 62 180 62 30 71 180 71" c="Next line"/></font></line>
                </block>
            </page>"#,
        )
        .unwrap();

        assert_eq!(page.text(page.paragraph(0).unwrap()), "Findings");
        assert_eq!(
            page.text(page.paragraph(8).unwrap()),
            "First line\nNext line"
        );
    }

    #[test]
    fn paragraph_separates_all_caps_headings_from_same_size_prose() {
        let page = Page::parse(
            r#"<page width="240" height="120">
                <block>
                    <line><char quad="30 0 215 0 30 10 215 10" c="Previous text."/></line>
                    <line><char quad="40 14 223 14 40 24 223 24" c="MOUNTAINS AND WATERWAYS"/></line>
                    <line><char quad="30 28 223 28 30 38 223 38" c="The sample was obtained last week."/></line>
                    <line><char quad="30 42 165 42 30 52 165 52" c="The counter briefly failed."/></line>
                </block>
            </page>"#,
        )
        .unwrap();

        let selected = |index| page.text(page.paragraph(index).unwrap());
        assert_eq!(selected(0), "Previous text.");
        assert_eq!(selected(14), "MOUNTAINS AND WATERWAYS");
        assert_eq!(
            selected(37),
            "The sample was obtained last week.\nThe counter briefly failed."
        );
    }

    #[test]
    fn paragraph_stops_at_blank_lines_gaps_indents_columns_and_blocks() {
        let page = Page::parse(
            r#"<page width="100" height="160">
                <block>
                    <line><char quad="0 0 40 0 0 10 40 10" c=" First "/></line>
                    <line><char quad="0 12 40 12 0 22 40 22" c="second "/></line>
                    <line><char quad="18 24 40 24 18 34 40 34" c="indent"/></line>
                    <line><char quad="0 36 40 36 0 46 40 46" c="wrap"/></line>
                    <line><char quad="0 48 40 48 0 58 40 58" c=" "/></line>
                    <line><char quad="0 54 40 54 0 64 40 64" c="after"/></line>
                    <line><char quad="0 90 40 90 0 100 40 100" c="gap"/></line>
                    <line><char quad="60 90 95 90 60 100 95 100" c="right"/></line>
                    <line><char quad="0 102 40 102 0 112 40 112" c="left"/></line>
                </block>
                <block>
                    <line><char quad="0 114 40 114 0 124 40 124" c="end"/></line>
                </block>
            </page>"#,
        )
        .unwrap();

        assert_eq!(page.paragraph(0), None);
        assert_eq!(page.paragraph(13), None);
        let selected = |index| page.text(page.paragraph(index).unwrap());
        assert_eq!(selected(1), "First \nsecond");
        assert_eq!(selected(12), selected(1));
        assert_eq!(selected(14), "indent\nwrap");
        assert_eq!(selected(24), "after");
        assert_eq!(selected(29), "gap");
        assert_eq!(selected(32), "right");
        assert_eq!(selected(37), "left");
        assert_eq!(selected(41), "end");
    }

    #[test]
    fn selection_preserves_combining_marks_case_and_separate_columns() {
        let page = Page::parse(
            r#"<page width="100" height="100">
                <block>
                    <line>
                        <char quad="0 0 10 0 0 10 10 10" c="É"/>
                        <char quad="10 0 20 0 10 10 20 10" c="e"/>
                        <char quad="10 0 20 0 10 10 20 10" c="&#x301;"/>
                    </line>
                    <line><char quad="0 20 10 20 0 30 10 30" c="界"/></line>
                </block>
                <block>
                    <line><char quad="80 0 90 0 80 10 90 10" c="Ω"/></line>
                </block>
            </page>"#,
        )
        .unwrap();

        assert_eq!(page.len(), 4);
        assert_eq!(page.text(page.word(1)), "Ée\u{301}");
        assert_eq!(page.nearest(page.region(3)), Some(3));
        assert_eq!(page.step(1, KeyCode::Down), Some(2));
        assert_eq!(page.step(2, KeyCode::Up), Some(0));
        assert_eq!(page.step(0, KeyCode::Left), None);

        let range = Span { first: 1, last: 3 };
        assert_eq!(page.text(range), "e\u{301}\n界\nΩ");
        let marks = page.highlights(range);
        assert_eq!(marks.len(), 3);
        assert!(marks[0].right < marks[2].left);
    }
}
