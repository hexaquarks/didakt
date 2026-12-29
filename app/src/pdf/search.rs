//! Search owns its extraction jobs and geometry independently of chat text and page rasters.
use std::{
    collections::{HashMap, VecDeque},
    num::NonZeroUsize,
    path::PathBuf,
    sync::Arc,
};

use lru::LruCache;
use uuid::Uuid;

use super::PdfDocument;
use crate::library::ReadingPosition;

pub(crate) mod selection;
#[cfg(test)]
mod tests;
mod text;
mod worker;

const BATCH_PAGES: usize = 4;
const GEOMETRY_PAGES: usize = 12;

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Region {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Region {
    pub(crate) fn intersects(self, other: Self) -> bool {
        self.right > other.left
            && self.bottom > other.top
            && self.left < other.right
            && self.top < other.bottom
    }

    fn include(&mut self, x: f32, y: f32) {
        self.left = self.left.min(x);
        self.top = self.top.min(y);
        self.right = self.right.max(x);
        self.bottom = self.bottom.max(y);
    }
}

pub(crate) struct Hit {
    pub lines: Vec<Region>,
}

#[derive(Default)]
pub(crate) struct PageMatches {
    has_text: bool,
    pub hits: Vec<Hit>,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) struct HighlightKey {
    pub query: Uuid,
    pub current: Option<usize>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Occurrence {
    page: usize,
    index: usize,
}

#[derive(Clone, Copy)]
enum Request {
    FromTop(ReadingPosition),
    Step {
        page: usize,
        // None starts on the adjacent page, bypassing an unreadable target.
        index: Option<usize>,
        forward: bool,
    },
    Reveal(Occurrence),
}

#[derive(Clone, Copy)]
enum Count {
    Unknown,
    Failed,
    Known(usize),
}

pub(crate) struct Search {
    pub query: String,
    pub presented: Option<ReadingPosition>,
    generation: Uuid,
    path: PathBuf,
    counts: Vec<Count>,
    next_page: usize,
    remaining: usize,
    failed: usize,
    total: usize,
    has_text: bool,
    pages: LruCache<usize, Arc<PageMatches>>,
    visible: Vec<usize>,
    retry_singly: VecDeque<usize>,
    batch: Option<worker::Batch<worker::Output>>,
    // During editing only visible pages have text. Their extraction survives query edits.
    preview: Option<HashMap<usize, text::PageText>>,
    request: Option<Request>,
    queued_steps: isize,
    current: Option<Occurrence>,
    anchored: bool,
    failed_target: Option<Occurrence>,
}

impl Search {
    pub fn new(document: &PdfDocument, query: String, start: ReadingPosition) -> Self {
        let count = document.page_count();
        Self {
            query,
            presented: None,
            generation: Uuid::new_v4(),
            path: document.path().to_owned(),
            counts: vec![Count::Unknown; count],
            next_page: start.page,
            remaining: count,
            failed: 0,
            total: 0,
            has_text: false,
            pages: LruCache::new(NonZeroUsize::new(GEOMETRY_PAGES).unwrap()),
            visible: vec![start.page],
            retry_singly: VecDeque::new(),
            batch: None,
            preview: None,
            request: Some(Request::FromTop(start)),
            queued_steps: 0,
            current: None,
            anchored: false,
            failed_target: None,
        }
    }

    pub fn preview(document: &PdfDocument, query: String, start: ReadingPosition) -> Self {
        let mut search = Self::new(document, query, start);
        search.request = None;
        search.preview = Some(HashMap::new());
        search
    }

    pub fn edit(&mut self, query: &str) {
        let query = query.trim();
        if self.query == query {
            return;
        }

        let Some(preview) = self.preview.take() else {
            return;
        };

        self.query = query.to_owned();
        self.generation = Uuid::new_v4();
        let normalized = text::normalize(query);
        for (page, text) in &preview {
            self.record(*page, Some(text.matches(&normalized)));
        }
        self.preview = Some(preview);
    }

    pub fn submit(&mut self, start: ReadingPosition) {
        // Keep visible matches and any in-flight extraction for the first reveal.
        self.preview = None;
        self.next_page = start.page;
        self.request = Some(Request::FromTop(start));
        self.resolve();
    }

    pub fn pending(&self) -> bool {
        if self.batch.is_some() {
            return true;
        }

        if self.preview.is_some() {
            return self.needed_page().is_some();
        }
        self.remaining > 0
    }

    pub fn poll(&mut self) -> bool {
        if let Some(batch) = &self.batch {
            let Some(result) = batch.poll() else {
                return false;
            };
            let batch = self.batch.take().unwrap();

            match result {
                Ok(results) => {
                    for (page, result) in batch.pages.iter().copied().zip(results) {
                        self.receive(page, result);
                    }
                }
                // A damaged page must not hide valid neighbors in the same batch.
                Err(_) if batch.pages.len() > 1 => self.retry_singly.extend(&batch.pages),
                Err(_) => self.record(batch.pages[0], None),
            }
        } else if !self.pending() && self.needed_page().is_none() {
            return false;
        }

        self.resolve();
        let pages = self.schedule();
        if !pages.is_empty() {
            let query = self.preview.is_none().then(|| text::normalize(&self.query));
            match worker::Batch::start(self.path.clone(), pages.clone(), query) {
                Ok(batch) => self.batch = Some(batch),
                Err(_) => {
                    for page in pages {
                        self.record(page, None);
                    }
                    self.resolve();
                }
            }
        }
        true
    }

    fn receive(&mut self, page: usize, output: worker::Output) {
        let matches = match output {
            worker::Output::Matches(matches) => matches,
            worker::Output::Text(text) => {
                if self.preview.is_some() && !self.visible.contains(&page) {
                    return;
                }

                let matches = text.matches(&text::normalize(&self.query));
                if let Some(preview) = &mut self.preview {
                    preview.insert(page, text);
                }
                matches
            }
        };
        self.record(page, Some(matches));
    }

    fn schedule(&mut self) -> Vec<usize> {
        if self.preview.is_some() {
            return self.needed_page().into_iter().collect();
        }

        if let Some(page) = self.retry_singly.pop_front() {
            return vec![page];
        }
        // Return the first visible page quickly. Continue long runs of
        // unmatched pages in batches instead of spawning once per page.
        if let Some(page) = self.needed_page() {
            if !matches!(self.counts[page - 1], Count::Unknown)
                || matches!(self.request, Some(Request::FromTop(_)))
            {
                return vec![page];
            }
            self.next_page = page;
        }

        let mut pages = Vec::new();
        while pages.len() < self.remaining.min(BATCH_PAGES) {
            let page = self.next_page;
            self.next_page = page % self.counts.len() + 1;
            if matches!(self.counts[page - 1], Count::Unknown) {
                pages.push(page);
            }
        }
        pages
    }

    fn needed_page(&self) -> Option<usize> {
        let requested = match self.request {
            Some(Request::Reveal(hit)) => Some(hit.page),
            Some(Request::FromTop(start)) => Some(start.page),
            Some(Request::Step {
                page,
                index,
                forward,
            }) => self.next_hit(page, index, forward).err(),
            None => None,
        };

        requested
            .into_iter()
            .chain(self.visible.iter().copied())
            .find(|page| {
                !self.pages.contains(page)
                    && !matches!(self.counts[*page - 1], Count::Known(0) | Count::Failed)
            })
    }

    fn forget(&mut self, page: usize) {
        self.pages.pop(&page);
        let count = &mut self.counts[page - 1];
        match *count {
            Count::Unknown => return,
            Count::Known(previous) => self.total -= previous,
            Count::Failed => self.failed -= 1,
        }
        *count = Count::Unknown;
        self.remaining += 1;
    }

    fn record(&mut self, page: usize, result: Option<PageMatches>) {
        self.forget(page);
        self.remaining -= 1;
        let count = &mut self.counts[page - 1];

        if let Some(matches) = result {
            self.has_text |= matches.has_text;
            let number = matches.hits.len();
            *count = Count::Known(number);
            self.total += number;
            if number > 0 {
                self.pages.put(page, Arc::new(matches));
            }
        } else {
            *count = Count::Failed;
            self.failed += 1;
        }
    }

    pub fn has_request(&self) -> bool {
        self.request.is_some()
    }

    pub fn navigate(&mut self, forward: bool) {
        // Until extraction locates the pending hit, count keypresses relative
        // to that hit. Opposite directions cancel without growing a queue.
        if matches!(
            self.request,
            Some(Request::FromTop(_) | Request::Step { .. })
        ) {
            self.queued_steps += if forward { 1 } else { -1 };
            return;
        }

        // A failed jump leaves the ordinal untouched. A subsequent step can
        // still pass the unreadable page, even if it was the very first hit.
        let origin = match self.request {
            Some(Request::Reveal(hit)) => Some(hit),
            _ => self.failed_target.or(self.current),
        };
        let fallback = if forward { self.counts.len() } else { 1 };
        let page = origin.map_or(fallback, |hit| hit.page);
        let index = origin
            .filter(|_| self.failed_target.is_none())
            .map(|hit| hit.index);
        self.request = Some(Request::Step {
            page,
            index,
            forward,
        });
        self.failed_target = None;
        self.resolve();
    }

    // Return the first unsearched page instead of jumping past a possible match.
    fn next_hit(
        &self,
        mut page: usize,
        origin: Option<usize>,
        forward: bool,
    ) -> Result<Option<Occurrence>, usize> {
        for distance in 0..=self.counts.len() {
            match self.counts[page - 1] {
                _ if distance == 0 && origin.is_none() => {}
                Count::Unknown => return Err(page),
                Count::Known(count) if count > 0 => {
                    let index = match (distance, forward) {
                        (0, true) => origin.and_then(|index| index.checked_add(1)),
                        (0, false) => origin.and_then(|index| index.checked_sub(1)),
                        (_, true) => Some(0),
                        (_, false) => Some(count - 1),
                    };
                    if let Some(index) = index.filter(|index| *index < count) {
                        return Ok(Some(Occurrence { page, index }));
                    }
                }
                _ => {}
            }
            page = if forward {
                page % self.counts.len() + 1
            } else if page == 1 {
                self.counts.len()
            } else {
                page - 1
            };
        }
        Ok(None)
    }

    fn resolve(&mut self) {
        if let Some(Request::FromTop(start)) = self.request {
            if matches!(self.counts[start.page - 1], Count::Unknown) {
                return;
            }

            let top = start.pdf_scroll_row as f32 / start.pdf_scroll_page_rows.max(1) as f32;
            let first = self.pages.peek(&start.page).and_then(|matches| {
                matches
                    .hits
                    .iter()
                    .position(|hit| hit.lines[0].bottom > top)
            });
            let page = start.page;
            self.request = Some(match first {
                Some(index) => Request::Reveal(Occurrence { page, index }),
                None => Request::Step {
                    page,
                    index: None,
                    forward: true,
                },
            });
        }

        self.resolve_steps();

        if let Some(Request::Reveal(hit)) = self.request
            && !matches!(self.counts[hit.page - 1], Count::Known(count) if hit.index < count)
        {
            self.finish_reveal(false);
        }
    }

    fn resolve_steps(&mut self) {
        loop {
            match self.request {
                Some(Request::Step {
                    page,
                    index,
                    forward,
                }) => {
                    let Ok(next) = self.next_hit(page, index, forward) else {
                        return;
                    };
                    self.request = next.map(Request::Reveal);
                }
                Some(Request::Reveal(hit)) if self.queued_steps != 0 => {
                    let forward = self.queued_steps > 0;
                    self.queued_steps -= self.queued_steps.signum();
                    self.request = Some(Request::Step {
                        page: hit.page,
                        index: Some(hit.index),
                        forward,
                    });
                }
                _ => {
                    self.queued_steps = 0;
                    return;
                }
            }
        }
    }

    pub fn manual_move(&mut self) {
        self.presented = None;
        self.anchored = false;
        self.request = None;
        self.queued_steps = 0;
        self.failed_target = None;
    }

    fn target(&self) -> Option<Occurrence> {
        if let Some(Request::Reveal(hit)) = self.request
            && self.pages.contains(&hit.page)
        {
            return Some(hit);
        }
        self.current
    }

    pub fn reveal(&self) -> Option<(usize, Region)> {
        // Keep the old highlight while geometry loads, without scrolling back to it.
        let hit = match self.request {
            Some(Request::Reveal(hit)) => hit,
            _ if self.anchored => self.current?,
            _ => return None,
        };
        let matches = self.pages.peek(&hit.page)?;
        Some((hit.page, matches.hits.get(hit.index)?.lines[0]))
    }

    pub fn finish_reveal(&mut self, success: bool) {
        let Some(Request::Reveal(hit)) = self.request else {
            return;
        };
        if success && !self.pages.contains(&hit.page) {
            return;
        }

        self.request = None;
        self.failed_target = (!success).then_some(hit);
        if success {
            self.current = Some(hit);
            self.anchored = true;
        }
    }

    pub fn visible_pages(&mut self, pages: impl Iterator<Item = usize>) {
        if let Some(preview) = &mut self.preview {
            let previous = std::mem::take(&mut self.visible);
            self.visible.extend(pages);
            preview.retain(|page, _| self.visible.contains(page));

            // A later edit can no longer update these counts. Scan them on submit.
            for page in previous {
                if !self.visible.contains(&page) {
                    self.forget(page);
                }
            }
        } else {
            self.visible.clear();
            self.visible.extend(pages);
        }

        // A tall viewport can contain more pages than the offscreen cache.
        // Promote its pages before shrinking the cache on resize.
        for page in &self.visible {
            self.pages.get(page);
        }
        if let Some(hit) = self.current {
            self.pages.get(&hit.page);
        }

        let capacity = self.visible.len() + GEOMETRY_PAGES;
        self.pages.resize(NonZeroUsize::new(capacity).unwrap());
    }

    pub fn highlight(&self, page: usize) -> Option<(HighlightKey, Arc<PageMatches>)> {
        let matches = self.pages.peek(&page)?;
        let current = self
            .target()
            .filter(|hit| hit.page == page)
            .map(|hit| hit.index);
        Some((
            HighlightKey {
                query: self.generation,
                current,
            },
            Arc::clone(matches),
        ))
    }

    pub fn status(&self) -> String {
        let mut status = if self.remaining > 0 {
            let scanned = self.counts.len() - self.remaining;
            format!("Searching {scanned}/{} pages", self.counts.len())
        } else if self.total == 0 && self.failed > 0 {
            "Search failed".to_owned()
        } else if !self.has_text {
            "No searchable text".to_owned()
        } else if self.total == 0 {
            "No matches".to_owned()
        } else if let Some(hit) = self.current {
            let preceding: usize = self.counts[..hit.page - 1]
                .iter()
                .filter_map(|count| match count {
                    Count::Known(n) => Some(*n),
                    _ => None,
                })
                .sum();
            format!("{}/{}", preceding + hit.index + 1, self.total)
        } else {
            format!("{} found", self.total)
        };

        if self.failed > 0 && self.failed < self.counts.len() {
            status.push_str(" (incomplete)");
        }
        if self.failed_target.is_some() {
            status.push_str("  Reveal failed");
        }
        status
    }
}
