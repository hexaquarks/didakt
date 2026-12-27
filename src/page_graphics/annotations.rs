use std::{collections::BTreeMap, fs, io, path::Path, sync::Arc};

use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;

use crate::{library::Library, paper::PaperId, paper_files, pdf::search::Region};

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) enum Ink {
    #[default]
    Yellow,
    Green,
    Pink,
    Purple,
}

impl Ink {
    pub(crate) const ALL: [Self; 4] = [Self::Yellow, Self::Green, Self::Pink, Self::Purple];

    pub(crate) fn choices() -> impl Iterator<Item = (char, Self)> {
        ('1'..='9').zip(Self::ALL)
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Yellow => "Yellow",
            Self::Green => "Green",
            Self::Pink => "Pink",
            Self::Purple => "Purple",
        }
    }

    pub(crate) fn rgb(self) -> [u8; 3] {
        match self {
            Self::Yellow => [255, 245, 101],
            Self::Green => [139, 238, 149],
            Self::Pink => [255, 154, 192],
            Self::Purple => [207, 160, 255],
        }
    }
}

// One passage can span several physical pages. Coordinates are fractions of
// the uncropped page, independent of the terminal and current zoom.
pub(super) type Passage = BTreeMap<usize, Vec<Region>>;

#[derive(Clone, Deserialize, PartialEq, Serialize)]
pub(super) struct Highlight {
    color: Ink,
    pages: Passage,
}

pub(super) enum HighlightEdit {
    Paint {
        pages: Passage,
        previous: Option<Ink>,
        color: Ink,
    },
    Remove {
        selected: Passage,
        target: Option<Highlight>,
    },
}

// Extraction can finish after earlier writes refresh the reader. Keep the marks
// the reader saw when requesting this edit until its exact passage is available.
pub(super) struct HighlightRequest {
    visible: Arc<[Highlight]>,
    pub(super) color: Option<Ink>,
}

impl HighlightRequest {
    pub(super) fn prepare(&self, pages: Passage) -> HighlightEdit {
        match self.color {
            Some(color) => HighlightEdit::Paint {
                previous: color_at(&self.visible, &pages),
                pages,
                color,
            },
            None => {
                let target = Annotations::removal_target(&self.visible, &pages);
                HighlightEdit::Remove {
                    selected: pages,
                    target: target.cloned(),
                }
            }
        }
    }
}

impl HighlightEdit {
    pub(super) fn matches(&self, passage: &Passage, ink: Option<Ink>) -> bool {
        match self {
            Self::Paint { pages, color, .. } => pages == passage && Some(*color) == ink,
            Self::Remove { selected, .. } => selected == passage && ink.is_none(),
        }
    }
}

#[derive(Default)]
pub(super) struct Annotations {
    store: Option<(Library, PaperId)>,
    marks: Arc<[Highlight]>,
    // Keep paint order intact when navigating in document order.
    order: Vec<usize>,
    pub(super) focused: Option<Arc<Passage>>,
    revision: u64,
    pub(super) unreadable: bool,
}

impl super::PageGraphics {
    pub(crate) fn matches_highlights(&self, snapshot: &[super::SavedHighlight]) -> bool {
        self.highlight_count() == snapshot.len()
            && snapshot.iter().enumerate().all(|(index, mark)| {
                self.annotations.destination(index) == Some((mark.id.0.as_ref(), mark.color))
            })
    }
}

impl Annotations {
    pub(super) fn open(directory: &Path, id: &PaperId) -> Self {
        let library = Library::new(directory.to_owned());
        let result = read(&library, id);

        let mut annotations = Self {
            store: Some((library, id.clone())),
            unreadable: result.is_err(),
            marks: result.unwrap_or_default().into(),
            revision: 1,
            ..Self::default()
        };
        annotations.reindex();
        annotations
    }

    fn reindex(&mut self) {
        self.order = (0..self.marks.len()).collect();
        self.order.sort_by(|&a, &b| {
            let (page_a, lines_a) = self.marks[a].pages.first_key_value().unwrap();
            let (page_b, lines_b) = self.marks[b].pages.first_key_value().unwrap();
            let first = lines_a[0];
            let second = lines_b[0];

            page_a
                .cmp(page_b)
                .then_with(|| first.top.total_cmp(&second.top))
                .then_with(|| first.left.total_cmp(&second.left))
                .then_with(|| first.bottom.total_cmp(&second.bottom))
                .then_with(|| first.right.total_cmp(&second.right))
        });

        if self.focused.is_some() && self.focused_index().is_none() {
            self.focused = None;
        }
    }

    pub(super) fn destination(&self, index: usize) -> Option<(&Passage, Ink)> {
        let mark = &self.marks[*self.order.get(index)?];
        Some((&mark.pages, mark.color))
    }

    pub(super) fn contains(&self, passage: &Passage) -> bool {
        self.marks.iter().any(|mark| mark.pages == *passage)
    }

    pub(super) fn focused_index(&self) -> Option<usize> {
        let focused = self.focused.as_deref()?;
        self.order
            .iter()
            .position(|&index| self.marks[index].pages == *focused)
    }

    pub(super) fn focus(&mut self, passage: Option<Arc<Passage>>) {
        let passage = passage.filter(|pages| self.contains(pages));
        if passage != self.focused {
            self.focused = passage;
            self.revision += 1;
        }
    }

    pub(super) fn revision(&self, page: usize) -> Option<u64> {
        if self.marks.iter().any(|mark| mark.pages.contains_key(&page)) {
            Some(self.revision)
        } else {
            None
        }
    }

    pub(super) fn lines(&self, page: usize) -> Vec<(Region, Ink)> {
        let mut lines = Vec::new();
        for mark in self.marks.iter() {
            if let Some(regions) = mark.pages.get(&page) {
                lines.extend(regions.iter().map(|line| (*line, mark.color)));
            }
        }
        lines
    }

    pub(super) fn count(&self) -> usize {
        self.marks.len()
    }

    pub(super) fn passage_at(&self, page: usize, cell: Region) -> Option<&Passage> {
        let mark = self.marks.iter().rev().find(|mark| {
            mark.pages
                .get(&page)
                .is_some_and(|lines| lines.iter().any(|line| line.intersects(cell)))
        })?;

        Some(&mark.pages)
    }

    pub(super) fn clear(&mut self) -> io::Result<bool> {
        self.edit(|marks, visible| {
            // Other sessions may have added or recolored marks since confirmation.
            marks.retain(|mark| !visible.contains(mark));
            true
        })
    }

    fn removal_target<'a>(visible: &'a [Highlight], selected: &Passage) -> Option<&'a Highlight> {
        if let Some(exact) = visible.iter().find(|mark| mark.pages == *selected) {
            return Some(exact);
        }

        visible
            .iter()
            .rev()
            .find(|mark| overlaps(selected, &mark.pages))
    }

    pub(super) fn update(&mut self, pages: Passage, color: Option<Ink>) -> io::Result<bool> {
        let edit = self.request(color).prepare(pages);
        self.apply(&edit)
    }

    pub(super) fn request(&self, color: Option<Ink>) -> HighlightRequest {
        HighlightRequest {
            visible: Arc::clone(&self.marks),
            color,
        }
    }

    pub(super) fn apply(&mut self, edit: &HighlightEdit) -> io::Result<bool> {
        match edit {
            HighlightEdit::Paint {
                pages,
                previous,
                color,
            } => {
                validate(pages)?;
                self.edit(|marks, _| {
                    let current = color_at(marks, pages);
                    if current == Some(*color) {
                        return true;
                    }
                    if current != *previous {
                        return false;
                    }

                    marks.retain(|mark| mark.pages != *pages);
                    marks.push(Highlight {
                        pages: pages.clone(),
                        color: *color,
                    });
                    true
                })
            }
            HighlightEdit::Remove { selected, target } => {
                validate(selected)?;
                let Some(target) = target else {
                    return Ok(false);
                };

                self.edit(|marks, _| {
                    let Some(index) = marks.iter().position(|mark| mark == target) else {
                        return false;
                    };

                    marks.remove(index);
                    true
                })
            }
        }
    }

    fn edit(
        &mut self,
        apply: impl FnOnce(&mut Vec<Highlight>, &[Highlight]) -> bool,
    ) -> io::Result<bool> {
        let Some((library, id)) = &self.store else {
            return Err(io::Error::other("No library"));
        };

        // Merge with other sessions under the existing library lock. A failed
        // read must never turn a damaged file into an empty collection.
        let _lock = library.try_lock_writes()?;
        let mut marks = read(library, id)?;

        let changed = apply(&mut marks, &self.marks);
        if changed {
            let directory = library.directory().join("highlights");
            fs::create_dir_all(&directory)?;

            let mut file = NamedTempFile::new_in(&directory)?;
            serde_json::to_writer(&mut file, &marks)?;
            file.as_file().sync_all()?;
            file.persist(directory.join(filename(id)?))?;
        }

        // Even a skipped removal can reveal another reader's recolor.
        self.marks = marks.into();
        self.reindex();
        self.unreadable = false;
        self.revision += 1;
        Ok(changed)
    }
}

fn color_at(marks: &[Highlight], pages: &Passage) -> Option<Ink> {
    marks
        .iter()
        .find(|mark| mark.pages == *pages)
        .map(|mark| mark.color)
}

fn filename(id: &PaperId) -> io::Result<String> {
    Ok(format!("{}.json", paper_files::file_stem(id)?))
}

fn read(library: &Library, id: &PaperId) -> io::Result<Vec<Highlight>> {
    let path = library.directory().join("highlights").join(filename(id)?);
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };

    let marks: Vec<Highlight> = serde_json::from_slice(&bytes)?;
    for mark in &marks {
        validate(&mark.pages)?;
    }

    Ok(marks)
}

fn validate(pages: &Passage) -> io::Result<()> {
    if pages.is_empty()
        || pages
            .iter()
            .any(|(&page, lines)| page == 0 || lines.is_empty() || !lines.iter().all(valid_region))
    {
        return Err(io::Error::other("Invalid highlight geometry"));
    }

    Ok(())
}

fn valid_region(line: &Region) -> bool {
    0.0 <= line.left
        && line.left < line.right
        && line.right <= 1.0
        && 0.0 <= line.top
        && line.top < line.bottom
        && line.bottom <= 1.0
}

fn overlaps(selected: &Passage, saved: &Passage) -> bool {
    selected.iter().any(|(page, lines)| {
        saved.get(page).is_some_and(|regions| {
            lines
                .iter()
                .any(|line| regions.iter().any(|region| shares_text(line, region)))
        })
    })
}

fn shares_text(line: &Region, other: &Region) -> bool {
    if !line.intersects(*other) {
        return false;
    }

    // MuPDF font boxes can extend into adjacent lines. Require the overlap
    // to reach the middle of the shorter box, allowing mixed font sizes.
    let overlap = line.bottom.min(other.bottom) - line.top.max(other.top);
    let shorter = (line.bottom - line.top).min(other.bottom - other.top);
    overlap >= shorter / 2.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::num::NonZeroU32;

    fn passage(page: usize) -> Passage {
        let line = Region {
            left: 0.1,
            top: 0.3,
            right: 0.5,
            bottom: 0.4,
        };
        BTreeMap::from([(page, vec![line])])
    }

    #[test]
    fn highlights_merge_sessions_reopen_and_isolate_editions() {
        let directory = tempfile::tempdir().unwrap();
        let id = PaperId::new("2401.12345", NonZeroU32::MIN);
        let mut first = Annotations::open(directory.path(), &id);
        let mut second = Annotations::open(directory.path(), &id);

        let mut across_pages = passage(1);
        across_pages.extend(passage(2));
        first
            .update(across_pages.clone(), Some(Ink::Green))
            .unwrap();
        second.update(passage(3), Some(Ink::Pink)).unwrap();

        let mut reopened = Annotations::open(directory.path(), &id);
        assert_eq!(reopened.lines(1), vec![(across_pages[&1][0], Ink::Green)]);
        assert_eq!(reopened.lines(2), reopened.lines(1));
        assert_eq!(reopened.lines(3)[0].1, Ink::Pink);

        reopened.update(across_pages, Some(Ink::Purple)).unwrap();
        assert_eq!(reopened.lines(1).len(), 1);
        assert_eq!(reopened.lines(2)[0].1, Ink::Purple);

        assert!(reopened.update(passage(2), None).unwrap());
        assert!(reopened.lines(1).is_empty());
        assert_eq!(reopened.lines(3)[0].1, Ink::Pink);

        let other = PaperId::new(id.work_id(), NonZeroU32::new(2).unwrap());
        assert!(Annotations::open(directory.path(), &other).marks.is_empty());
    }

    #[test]
    fn retrying_a_failed_recolor_preserves_a_concurrent_color_or_removal() {
        for competing_color in [Some(Ink::Pink), None] {
            let profile = tempfile::tempdir().unwrap();
            let id = PaperId::new("2401.12345", NonZeroU32::MIN);
            let mut reader = Annotations::open(profile.path(), &id);
            reader.update(passage(1), Some(Ink::Yellow)).unwrap();

            let edit = reader.request(Some(Ink::Green)).prepare(passage(1));
            let library = Library::new(profile.path().to_owned());
            let lock = library.lock_writes().unwrap();
            assert_eq!(
                reader.apply(&edit).unwrap_err().kind(),
                io::ErrorKind::WouldBlock
            );
            drop(lock);

            let mut peer = Annotations::open(profile.path(), &id);
            peer.update(passage(1), competing_color).unwrap();
            peer.update(passage(2), Some(Ink::Purple)).unwrap();
            let path = profile
                .path()
                .join("highlights")
                .join(filename(&id).unwrap());
            let newer = fs::read(&path).unwrap();

            assert!(!reader.apply(&edit).unwrap());
            assert_eq!(fs::read(&path).unwrap(), newer);
            assert_eq!(reader.lines(1), peer.lines(1));
            assert_eq!(reader.lines(2), peer.lines(2));

            assert!(reader.update(passage(1), Some(Ink::Green)).unwrap());
            let reopened = Annotations::open(profile.path(), &id);
            assert_eq!(reopened.lines(1)[0].1, Ink::Green);
            assert_eq!(reopened.lines(2), peer.lines(2));
        }
    }

    #[test]
    fn clear_highlights_is_atomic_and_limited_to_the_visible_paper_and_marks() {
        let directory = tempfile::tempdir().unwrap();
        let id = PaperId::new("2401.12345", NonZeroU32::MIN);
        let other = PaperId::new("2401.12346", NonZeroU32::MIN);
        let mut session = Annotations::open(directory.path(), &id);
        let mut second = Annotations::open(directory.path(), &other);
        second.update(passage(1), Some(Ink::Pink)).unwrap();

        let mut across_pages = passage(1);
        across_pages.extend(passage(2));
        session.update(across_pages, Some(Ink::Green)).unwrap();
        session.update(passage(3), Some(Ink::Yellow)).unwrap();
        assert_eq!(session.count(), 2);

        let library = Library::new(directory.path().to_owned());
        let lock = library.try_lock_writes().unwrap();
        assert_eq!(
            session.clear().unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        assert_eq!(session.count(), 2);
        assert_eq!(Annotations::open(directory.path(), &id).count(), 2);
        drop(lock);

        let mut concurrent = Annotations::open(directory.path(), &id);
        concurrent.update(passage(4), Some(Ink::Purple)).unwrap();
        session.clear().unwrap();

        let reopened = Annotations::open(directory.path(), &id);
        assert_eq!(reopened.count(), 1);
        assert_eq!(reopened.lines(4)[0].1, Ink::Purple);
        assert_eq!(Annotations::open(directory.path(), &other).count(), 1);
    }

    #[test]
    fn highlight_removal_ignores_adjacent_font_margins() {
        let directory = tempfile::tempdir().unwrap();
        let id = PaperId::new("2401.12345", NonZeroU32::MIN);
        let mut session = Annotations::open(directory.path(), &id);

        let title = passage(1);
        let caption = Region {
            top: 0.39,
            bottom: 0.49,
            ..title[&1][0]
        };
        let below = BTreeMap::from([(1, vec![caption])]);
        session.update(title.clone(), Some(Ink::Yellow)).unwrap();
        session.update(below, Some(Ink::Green)).unwrap();

        assert!(session.update(title.clone(), None).unwrap());
        let mut reopened = Annotations::open(directory.path(), &id);
        assert_eq!(reopened.lines(1), vec![(caption, Ink::Green)]);

        assert!(!reopened.update(title, None).unwrap());
        assert_eq!(reopened.lines(1), vec![(caption, Ink::Green)]);
    }

    #[test]
    fn highlight_removal_prefers_an_exact_match_before_partial_overlap() {
        let directory = tempfile::tempdir().unwrap();
        let id = PaperId::new("2401.12345", NonZeroU32::MIN);
        let mut session = Annotations::open(directory.path(), &id);

        let mut shorter = passage(1);
        shorter.get_mut(&1).unwrap()[0].right = 0.3;
        session.update(passage(1), Some(Ink::Yellow)).unwrap();
        session.update(shorter.clone(), Some(Ink::Pink)).unwrap();

        assert!(session.update(passage(1), None).unwrap());
        assert_eq!(session.lines(1), vec![(shorter[&1][0], Ink::Pink)]);

        assert!(session.update(passage(1), None).unwrap());
        assert!(session.lines(1).is_empty());
    }

    #[test]
    fn highlight_removal_preserves_an_unseen_overlap() {
        let directory = tempfile::tempdir().unwrap();
        let id = PaperId::new("2401.12345", NonZeroU32::MIN);
        let mut first = Annotations::open(directory.path(), &id);
        first.update(passage(1), Some(Ink::Green)).unwrap();

        let mut second = Annotations::open(directory.path(), &id);
        let mut shorter = passage(1);
        shorter.get_mut(&1).unwrap()[0].right = 0.3;
        second.update(shorter.clone(), Some(Ink::Pink)).unwrap();

        assert!(first.update(passage(1), None).unwrap());
        let reopened = Annotations::open(directory.path(), &id);
        assert_eq!(reopened.lines(1), vec![(shorter[&1][0], Ink::Pink)]);
    }

    #[test]
    fn highlights_preserve_damaged_files_and_can_retry_a_busy_library() {
        let directory = tempfile::tempdir().unwrap();
        let id = PaperId::new("2401.12345", NonZeroU32::MIN);
        let library = Library::new(directory.path().to_owned());
        let mut session = Annotations::open(directory.path(), &id);

        let lock = library.try_lock_writes().unwrap();
        let error = session.update(passage(1), Some(Ink::Pink)).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        assert!(session.marks.is_empty());

        drop(lock);

        session.update(passage(1), Some(Ink::Green)).unwrap();
        let path = directory
            .path()
            .join("highlights")
            .join(filename(&id).unwrap());
        fs::write(&path, "damaged").unwrap();

        assert!(Annotations::open(directory.path(), &id).unreadable);
        assert!(session.update(passage(1), None).is_err());
        assert_eq!(session.lines(1)[0].1, Ink::Green);
        assert_eq!(fs::read_to_string(path).unwrap(), "damaged");
    }
}
