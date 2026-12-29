use std::io;

use roxmltree::{Document, Node};

use super::{Hit, PageMatches, Region};

pub(super) fn normalize(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .flat_map(char::to_lowercase)
        .collect()
}

pub(super) struct PageText {
    blocks: Vec<Block>,
}

impl PageText {
    pub fn parse(xml: &str) -> io::Result<Self> {
        let mut blocks = Vec::new();
        visit_blocks(xml, |text: Block| {
            if !text.value.is_empty() {
                blocks.push(text);
            }
        })?;

        Ok(Self { blocks })
    }

    pub fn matches(&self, query: &str) -> PageMatches {
        let mut hits = Vec::new();
        if !query.is_empty() {
            for block in &self.blocks {
                block.find(query, &mut hits);
            }
        }

        PageMatches {
            has_text: !self.blocks.is_empty(),
            hits,
        }
    }
}

fn invalid_geometry() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "Invalid PDF text geometry")
}

fn dimension(page: Node<'_, '_>, name: &str) -> io::Result<f32> {
    page.attribute(name)
        .and_then(|value| value.parse::<f32>().ok())
        .filter(|value| value.is_finite() && *value > 0.0)
        .ok_or_else(invalid_geometry)
}

// The structured text and the raster both use MuPDF's rotated CropBox.
// Take all four corners because a vertical line can run in either direction.
fn glyph_region(glyph: Node<'_, '_>, width: f32, height: f32) -> io::Result<Region> {
    let quad = glyph.attribute("quad").ok_or_else(invalid_geometry)?;
    let mut coordinates = quad.split_whitespace();
    let mut coordinate = || {
        coordinates
            .next()
            .and_then(|value| value.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .ok_or_else(invalid_geometry)
    };

    let mut region = Region {
        left: 1.0,
        top: 1.0,
        right: 0.0,
        bottom: 0.0,
    };
    for _ in 0..4 {
        let x = coordinate()? / width;
        let y = coordinate()? / height;
        region.include(x.clamp(0.0, 1.0), y.clamp(0.0, 1.0));
    }
    Ok(region)
}

#[derive(Default)]
struct Block {
    value: String,
    glyphs: Vec<Glyph>,
    pending_space: bool,
}

struct Glyph {
    offset: usize,
    line: usize,
    region: Region,
}

impl TextBlock for Block {
    fn line_break(&mut self, _: Node<'_, '_>) {
        self.space();
    }

    fn push(&mut self, value: &str, line: usize, region: Region) {
        for character in value.chars() {
            if character.is_whitespace() {
                self.space();
                continue;
            }

            if self.pending_space {
                self.value.push(' ');
                self.pending_space = false;
            }

            // A lowercase mapping can expand. Index normalized UTF-8 offsets,
            // never use them as indexes into the original PDF characters.
            for lower in character.to_lowercase() {
                self.glyphs.push(Glyph {
                    offset: self.value.len(),
                    line,
                    region,
                });
                self.value.push(lower);
            }
        }
    }
}

impl Block {
    fn space(&mut self) {
        self.pending_space = !self.value.is_empty();
    }

    fn find(&self, query: &str, hits: &mut Vec<Hit>) {
        for (start, _) in self.value.match_indices(query) {
            let first = self.glyphs.partition_point(|glyph| glyph.offset < start);
            let end = self
                .glyphs
                .partition_point(|glyph| glyph.offset < start + query.len());
            let mut lines = Vec::new();

            for group in self.glyphs[first..end].chunk_by(|a, b| a.line == b.line) {
                let mut region = group[0].region;
                for glyph in &group[1..] {
                    region.include(glyph.region.left, glyph.region.top);
                    region.include(glyph.region.right, glyph.region.bottom);
                }

                if region.left < region.right && region.top < region.bottom {
                    lines.push(region);
                }
            }

            if !lines.is_empty() {
                hits.push(Hit { lines });
            }
        }
    }
}

pub(super) trait TextBlock: Default {
    fn line_break(&mut self, line: Node<'_, '_>);
    fn push(&mut self, value: &str, line: usize, region: Region);
}

pub(super) fn visit_blocks<B: TextBlock>(xml: &str, mut visit: impl FnMut(B)) -> io::Result<()> {
    let document = Document::parse(xml).map_err(io::Error::other)?;
    let page = document
        .descendants()
        .find(|node| node.has_tag_name("page"))
        .ok_or_else(invalid_geometry)?;
    let width = dimension(page, "width")?;
    let height = dimension(page, "height")?;

    for block in page.descendants().filter(|node| node.has_tag_name("block")) {
        let mut text = B::default();

        for (index, line) in block
            .children()
            .filter(|node| node.has_tag_name("line"))
            .enumerate()
        {
            text.line_break(line);

            for glyph in line.descendants().filter(|node| node.has_tag_name("char")) {
                let value = glyph.attribute("c").ok_or_else(invalid_geometry)?;
                let region = glyph_region(glyph, width, height)?;
                text.push(value, index, region);
            }
        }

        visit(text);
    }

    Ok(())
}
