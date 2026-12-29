mod catalog;
mod excerpt;
mod view;

use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    collections::BTreeSet,
    path::Path,
    sync::mpsc::{self, Receiver, TryRecvError},
};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;

use crate::{
    paper::{Paper, PaperId},
    paper_source::PaperSource,
    projects::{Project, ProjectId},
    scrollbar::{ListPosition, ListScroll},
};

use super::{
    Focus, Workspace,
    choice_picker::{Choice, Picker as ChoicePicker},
    inbox::picker::Picker,
    input::move_list_selection,
    keybindings::ACTIONS_KEY,
    library::search::Search,
    navigation::ReaderOrigin,
    notebook_sources::{self, SourceLink},
    notes::{NoteExport, Notes, Preview, SuspendedDraft},
    sidebar::Destination,
};
pub(super) use catalog::{Catalog, Kind};
use catalog::{Entry, ProjectFilter, Source};

pub(super) const TITLE: &str = "All notes";
pub(super) const NOTE_KEY: char = 'n';
const UNAVAILABLE_PROJECT: &str = "Unavailable project";

fn project_filter_name(project: &Project) -> Cow<'_, str> {
    if project.is_archived() {
        format!("{} (archived)", project.name()).into()
    } else {
        project.name().into()
    }
}

#[derive(Default)]
pub(super) struct AllNotes {
    pub(super) editor: Notes,
    pending: Option<Receiver<Catalog>>,
    catalog: Catalog,
    results: Vec<usize>,
    selected: usize,
    sort: Sort,
    last_minute: Option<i64>,
    query: String,
    project: Option<ProjectId>,
    kind: Kind,
    subjects: Option<BTreeSet<String>>,
    pub(super) subject_picker: Option<Box<Picker>>,
    behind: Option<NotebookVisit>,
    mode: Mode,
    scroll: RefCell<ListScroll>,
    preview: RefCell<Preview>,
    preview_area: Cell<Rect>,
    header_hits: RefCell<Vec<(Rect, KeyCode)>>,
    hits: RefCell<Vec<(Rect, usize)>>,
}

#[derive(Clone, Copy, Default, Eq, PartialEq)]
pub(super) enum Sort {
    #[default]
    Edited,
    Added,
}

impl Sort {
    fn timestamp(self, entry: &Entry) -> Option<time::OffsetDateTime> {
        match self {
            Self::Edited => Some(entry.modified),
            Self::Added => entry.added,
        }
    }
}

struct NotebookVisit {
    notebook: Box<super::navigation::NotebookSourceOrigin>,
    previous: Box<AllNotes>,
}

#[derive(Default)]
struct SearchOrigin {
    query: String,
    selected: Option<Source>,
    scroll: ListPosition,
    preview_focused: bool,
    preview_offset: usize,
}

pub(super) struct SuspendedNote {
    mode: Mode,
    editor: Notes,
}

#[derive(Default)]
enum Mode {
    #[default]
    List,
    Search(Box<Search<SearchOrigin>>),
    Preview,
    Edit {
        title: String,
        origin: Destination,
        reader: Option<PaperId>,
        draft: SuspendedDraft,
    },
}

impl Mode {
    pub(super) fn editing_from_list(&self) -> bool {
        matches!(
            self,
            Self::Edit {
                origin: Destination::AllNotes,
                reader: None,
                ..
            }
        )
    }
}

impl SuspendedNote {
    pub(super) fn draft_for(&self, id: &PaperId) -> Option<&SuspendedDraft> {
        match &self.mode {
            Mode::Edit { draft, .. } if draft.matches(id) => Some(draft),
            _ => None,
        }
    }
}

impl AllNotes {
    pub(super) fn pristine(&self) -> bool {
        self.pending.is_none()
            && self.catalog.notes.is_empty()
            && self.catalog.warning.is_none()
            && self.behind.is_none()
            && matches!(self.mode, Mode::List)
            && self.kind == Kind::All
            && self.query.is_empty()
            && self.project.is_none()
            && self.subjects.is_none()
    }

    pub(super) fn with_profile(library: &Path, pdf: &Path) -> Self {
        Self {
            editor: Notes::with_profile(library, pdf),
            ..Self::default()
        }
    }

    pub(super) fn suspend_note(&mut self) -> Option<SuspendedNote> {
        self.editor.flush().ok()?;
        self.editor.take_nonempty_write();

        let mut editor = self.editor.suspend();
        if let Mode::Edit { draft, .. } = &self.mode {
            draft.swap(&mut editor);
        }

        Some(SuspendedNote {
            mode: std::mem::take(&mut self.mode),
            editor,
        })
    }

    pub(super) fn resume_note(&mut self, mut note: SuspendedNote) {
        if let Mode::Edit { draft, .. } = &note.mode {
            draft.swap(&mut note.editor);
        }

        self.mode = note.mode;
        self.editor = note.editor;
    }

    pub(super) fn body(&mut self) -> Option<super::notes::Body<'_>> {
        match self.mode {
            Mode::Edit { .. } => self.editor.body(),
            Mode::Preview if self.pending.is_none() => {
                Some(super::notes::Body::Preview(self.preview.get_mut()))
            }
            _ => None,
        }
    }

    pub(super) fn editing(&self) -> bool {
        matches!(self.mode, Mode::Edit { .. })
    }

    pub(super) fn typing(&self) -> bool {
        self.editing() || matches!(self.mode, Mode::Search(_))
    }

    pub(super) fn export_text(&self, library: &Path) -> Option<NoteExport> {
        if self.editing() {
            return self.editor.export_text();
        }
        if self.pending.is_some() || self.typing() {
            return None;
        }

        let entry = self.selected()?;
        let source = match &entry.source {
            Source::Draft(_, path) => path.clone(),
            Source::Paper(paper) => crate::paper_notes::PaperNotes::new(library)
                .path(&paper.id)
                .ok()?,
            Source::Notebook(project) => super::notebook_store::path(library, *project),
        };

        Some(NoteExport {
            title: entry.title.clone(),
            text: entry.text.clone(),
            source,
        })
    }

    fn selected(&self) -> Option<&Entry> {
        self.catalog.notes.get(*self.results.get(self.selected)?)
    }

    pub(super) fn poll(&mut self, saved: &crate::library::SavedPapers, visible: bool) -> bool {
        let Some(pending) = &self.pending else {
            if !visible || self.results.is_empty() || self.typing() {
                return false;
            }

            let minute = time::OffsetDateTime::now_utc().unix_timestamp() / 60;
            return self.last_minute.replace(minute) != Some(minute);
        };

        let mut catalog = match pending.try_recv() {
            Ok(catalog) => catalog,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => Catalog {
                warning: Some("Could not load notes".into()),
                ..Catalog::default()
            },
        };

        self.pending = None;
        catalog.resolve_papers(saved);
        let old = std::mem::replace(&mut self.catalog, catalog);
        let previous = self
            .results
            .get(self.selected)
            .and_then(|index| old.notes.get(*index));
        self.filter(previous.map(|entry| &entry.source));

        // A restored editor can load before its catalog. A newer recovery copy
        // belongs to the same paper but is never the document being edited.
        if self.editing()
            && let Some(id) = self.editor.draft_id()
            && let Some(index) = self.results.iter().position(|&index| {
                matches!(&self.catalog.notes[index].source, Source::Paper(paper) if paper.id == id)
            })
        {
            self.select(index);
        }
        true
    }

    fn filter(&mut self, retained: Option<&Source>) {
        self.results.clear();

        let project = self
            .project
            .and_then(|id| self.catalog.projects.get(id))
            .map(ProjectFilter::new);

        if self.project.is_none() || project.is_some() {
            let query = self.query.to_lowercase();
            for (index, entry) in self.catalog.notes.iter().enumerate() {
                if entry.matches(&query, self.kind, project.as_ref(), self.subjects.as_ref()) {
                    self.results.push(index);
                }
            }
        }

        self.sort_results();
        self.selected = retained
            .and_then(|source| {
                self.results
                    .iter()
                    .position(|&index| self.catalog.notes[index].source == *source)
            })
            .unwrap_or_default();
        if self.results.is_empty() && matches!(self.mode, Mode::Preview) {
            self.mode = Mode::List;
        }
        self.scroll.get_mut().reveal_selection();
        self.update_preview();
    }

    fn sort_results(&mut self) {
        let notes = &self.catalog.notes;
        self.results
            .sort_by_key(|&index| (std::cmp::Reverse(self.sort.timestamp(&notes[index])), index));
    }

    pub(super) fn apply_sort(&mut self, sort: Sort) {
        if self.sort == sort {
            return;
        }

        let selected = self.results.get(self.selected).copied();
        self.sort = sort;
        self.sort_results();

        if let Some(selected) = selected {
            self.selected = self
                .results
                .iter()
                .position(|&index| index == selected)
                .unwrap_or_default();
        }
        self.scroll.get_mut().reveal_selection();
    }

    fn select(&mut self, index: usize) {
        self.scroll.get_mut().reveal_selection();
        if index != self.selected {
            self.selected = index;
            self.update_preview();
        }
    }

    fn update_preview(&mut self) {
        let mut preview = Preview::default();
        if let Some(entry) = self.selected() {
            preview = match &entry.source {
                Source::Draft(..) => Preview::default(),
                Source::Paper(paper) => Preview::for_paper(paper),
                Source::Notebook(_) => Preview::with_links(|destination| {
                    SourceLink::parse_destination(destination).is_some()
                }),
            };
            preview.replace_source(entry.text.clone());
        }

        *self.preview.get_mut() = preview;
    }

    pub(super) fn apply_subjects(&mut self, subjects: Option<BTreeSet<String>>) {
        self.subjects = subjects;
        self.mode = Mode::List;
        self.filter(None);
    }

    pub(super) fn retain_followed(&mut self, followed: &[&str]) {
        let Some(selected) = &mut self.subjects else {
            return;
        };

        let previous = selected.len();
        selected.retain(|key| followed.contains(&key.as_str()));
        if selected.len() == previous && !followed.is_empty() {
            return;
        }

        if selected.is_empty() {
            self.subjects = None;
        }
        self.filter(None);
    }

    fn can_choose_project(&self) -> bool {
        // Even if a reload lost the catalog, the reader can still clear an active filter.
        self.project.is_some() || !self.catalog.projects.records().is_empty()
    }

    fn project_picker(&self) -> Option<ChoicePicker> {
        if !self.can_choose_project() {
            return None;
        }

        let all = (Choice::Project(None), "All projects".to_owned());
        let unavailable = self
            .project
            .filter(|&id| self.catalog.projects.get(id).is_none())
            .map(|id| (Choice::Project(Some(id)), UNAVAILABLE_PROJECT.to_owned()));
        let options = self.catalog.projects.records().iter().map(|project| {
            let choice = Choice::Project(Some(project.id()));
            (choice, project_filter_name(project).into_owned())
        });

        Some(ChoicePicker::new(
            "Filter by project",
            Choice::Project(self.project),
            std::iter::once(all).chain(unavailable).chain(options),
        ))
    }

    pub(super) fn apply_project(&mut self, project: Option<ProjectId>) {
        if self.project == project
            || project.is_some_and(|id| self.catalog.projects.get(id).is_none())
        {
            return;
        }

        self.project = project;
        self.mode = Mode::List;
        self.filter(None);
    }

    pub(super) fn apply_kind(&mut self, kind: Kind) {
        if self.kind != kind {
            self.kind = kind;
            self.mode = Mode::List;
            self.filter(None);
        }
    }

    fn start_search(&mut self) {
        let origin = SearchOrigin {
            query: self.query.clone(),
            selected: self.selected().map(|entry| entry.source.clone()),
            scroll: self.scroll.get_mut().position(),
            preview_focused: matches!(self.mode, Mode::Preview),
            preview_offset: self.preview.get_mut().offset,
        };

        let field = Search::new(self.query.clone(), origin);
        self.mode = Mode::Search(Box::new(field));
    }

    fn cancel_search(&mut self, origin: SearchOrigin) {
        self.query = origin.query;
        self.mode = Mode::List;
        self.filter(origin.selected.as_ref());

        // A refreshed catalog may no longer contain the note that owned the preview.
        let Some(selected) = self.selected() else {
            return;
        };
        if Some(&selected.source) != origin.selected.as_ref() {
            return;
        }

        *self.scroll.get_mut() = ListScroll::at(origin.scroll);
        self.preview.get_mut().offset = origin.preview_offset;
        if origin.preview_focused {
            self.mode = Mode::Preview;
        }
    }

    fn search_key(&mut self, key: KeyEvent) {
        let Mode::Search(field) = &mut self.mode else {
            return;
        };

        match key.code {
            KeyCode::Esc => {
                let origin = std::mem::take(&mut field.previous);
                self.cancel_search(origin);
            }
            KeyCode::Enter => self.mode = Mode::List,
            _ if field.edit(key) => {
                self.query = field.query();
                self.filter(None);
            }
            _ => {}
        }
    }

    pub(super) fn paste(&mut self, text: &str, mode: super::EditorInputMode) -> bool {
        match &mut self.mode {
            Mode::Search(field) => {
                field.paste(text);
                self.query = field.query();
                self.filter(None);
                true
            }
            Mode::Edit { .. } => self.editor.handle_paste(text, mode),
            _ => false,
        }
    }
}

impl Workspace {
    pub(super) fn notes_screen(&self) -> bool {
        self.destination == Destination::AllNotes && self.reader.is_none() && self.browse.is_none()
    }

    pub(super) fn notes_focused(&self) -> bool {
        self.notes_screen() && self.focus.get() == Focus::Content
    }

    pub(super) fn reload_notes(&mut self) {
        // Dropping the previous receiver discards late results from an earlier visit.
        let (sender, receiver) = mpsc::channel();
        self.all_notes.pending = Some(receiver);
        self.dashboard.request_notes(sender);
    }

    pub(super) fn show_all_notes(&mut self) {
        if !self.show_saved_papers() {
            return;
        }

        self.destination = Destination::AllNotes;
        let editor = std::mem::take(&mut self.all_notes.editor);
        self.all_notes = AllNotes {
            editor,
            ..AllNotes::default()
        };
        self.reload_notes();
    }

    /// Show only the paper notes belonging to the current notebook's project.
    pub(super) fn open_project_paper_notes(&mut self, project_id: ProjectId) {
        if !self.notebook_screen()
            || self.destination != Destination::ProjectNotebook(project_id)
            || !self.notebook.ready_to_leave()
        {
            return;
        }

        // The notebook can itself have been opened from a filtered All notes list.
        let notebook = self.suspend_notebook(project_id);
        let mut previous = Box::new(std::mem::take(&mut self.all_notes));

        self.all_notes.editor = std::mem::take(&mut previous.editor);
        self.all_notes.behind = Some(NotebookVisit { notebook, previous });
        self.all_notes.project = Some(project_id);
        self.all_notes.kind = Kind::Paper;

        self.destination = Destination::AllNotes;
        self.focus_pane(Focus::Content);
        self.reload_notes();
    }

    pub(super) fn paper_row_note(&self) -> Option<&Paper> {
        if self.reader.is_some() || self.browse.is_some() {
            return None;
        }

        let paper = match self.destination {
            Destination::Saved if !self.dashboard.editing_filter() => {
                self.dashboard.openable_paper()
            }
            Destination::ProjectPapers(_) => self.selected_project_paper(),
            _ => None,
        }?;
        (!paper.id.has_pdf() || self.dashboard.note_summaries.contains_key(&paper.id))
            .then_some(paper)
    }

    pub(super) fn edit_paper_note(&mut self, paper: Paper) {
        self.edit_note_from(paper, None);
    }

    pub(super) fn edit_note_from(&mut self, paper: Paper, reader: Option<PaperId>) {
        if self.all_notes.editing() && !self.finish_note_edit() {
            return;
        }

        self.tabs.invalidate_note(&paper.id);
        self.all_notes.editor.visible = true;
        let draft = self
            .tabs
            .borrow_suspended_note(&paper.id, &mut self.all_notes.editor, None)
            .unwrap_or_default();
        self.all_notes.editor.attach(&paper, None);

        self.all_notes.mode = Mode::Edit {
            title: paper.title,
            origin: self.destination,
            reader,
            draft,
        };
        self.destination = Destination::AllNotes;
        self.focus_pane(Focus::Content);
    }

    pub(super) fn finish_note_edit(&mut self) -> bool {
        let Mode::Edit {
            origin, ref draft, ..
        } = self.all_notes.mode
        else {
            return true;
        };

        if self.all_notes.editor.flush().is_err() {
            self.focus_pane(Focus::Content);
            return false;
        }

        draft.swap(&mut self.all_notes.editor);
        self.all_notes.mode = Mode::List;
        self.destination = origin;
        self.dashboard.refresh_note_summaries();
        if origin == Destination::AllNotes {
            self.reload_notes();
        }
        true
    }

    fn open_notebook_note(&mut self, edit: bool) {
        let Some(Source::Notebook(project)) = self.all_notes.selected().map(|entry| &entry.source)
        else {
            return;
        };

        self.show_project_notebook(*project, true);
        if edit && self.notebook_screen() {
            self.notebook.edit_from_list();
        }
    }

    fn note_edit_key(&self, entry: &Entry) -> Option<KeyCode> {
        if matches!(entry.source, Source::Draft(..)) {
            return None;
        }
        if let Source::Notebook(id) = entry.source {
            self.notebook_target(id)?;
        }

        let notes = &self.all_notes;
        if notes.behind.is_none() && matches!(notes.mode, Mode::List) {
            Some(KeyCode::Enter)
        } else {
            Some(KeyCode::Char('e'))
        }
    }

    fn open_selected_note(&mut self) {
        match self.all_notes.selected().map(|entry| &entry.source) {
            Some(Source::Draft(..)) => self.export_note(),
            Some(Source::Notebook(_)) => self.open_notebook_note(true),
            Some(Source::Paper(paper)) => self.edit_paper_note(paper.as_ref().clone()),
            None => {}
        }
    }

    fn note_page_actions(&mut self) {
        let notes = &self.all_notes;
        if notes.editing() {
            let Some(paper) = notes.editor.link_paper() else {
                return;
            };

            let link = notes.editor.link_at_cursor();
            self.open_page_actions(paper.clone(), link);
        } else if notes.pending.is_none()
            && let Some(entry) = notes.selected()
            && let Source::Paper(paper) = &entry.source
        {
            let links = notebook_sources::extract(&entry.text);
            self.open_page_actions(paper.as_ref().clone(), links);
        }
    }

    pub(super) fn follow_note_link(&mut self, link: SourceLink) {
        let notes = &self.all_notes;
        // Keep the in-place editor open on return, just as the Sources picker does.
        if notes.mode.editing_from_list() {
            self.visit_note_source(link);
            return;
        }

        let editing = notes.editing();
        let paper = if editing {
            notes.editor.link_paper().cloned()
        } else {
            match notes.selected().map(|entry| &entry.source) {
                Some(Source::Paper(paper)) if &paper.id == link.paper_id() => {
                    Some(paper.as_ref().clone())
                }
                Some(_) => Some(self.paper_for_source(&link)),
                None => None,
            }
        };
        if editing
            && paper
                .as_ref()
                .is_some_and(|paper| &paper.id != link.paper_id() || link.page().is_none())
        {
            self.visit_note_source(link);
            return;
        }
        let Some(paper) = paper.filter(|paper| &paper.id == link.paper_id()) else {
            return;
        };

        let Some(page) = link.page() else {
            if !editing && self.prepare_paper_change() {
                self.start_reader(paper.with_exact_pdf_url(), ReaderOrigin::AllNotes);
            }
            return;
        };

        if !self.prepare_note_reader() {
            return;
        }

        // Finishing the standalone editor restores the list it was opened from.
        let origin = match self.destination {
            Destination::Saved => ReaderOrigin::Saved(self.dashboard.origin()),
            Destination::ReadingQueue => ReaderOrigin::ReadingQueue(paper.id.clone()),
            Destination::ProjectPapers(id) => ReaderOrigin::ProjectPapers(id),
            _ => ReaderOrigin::AllNotes,
        };
        let source = PaperSource::new(paper, page);
        self.start_reader_instance(super::reader::Reader::for_source(source), origin);
    }

    fn prepare_note_reader(&mut self) -> bool {
        if !self.all_notes.editing() {
            if !self.prepare_paper_change() {
                return false;
            }
            self.notes.visible = true;
            return true;
        }

        // Keep the same text area and undo history. Detached edits never bookmark a paper.
        if self.all_notes.editor.flush().is_err() {
            return false;
        }

        self.all_notes.editor.take_nonempty_write();
        let editor = self.all_notes.editor.suspend();
        if !self.prepare_paper_change() {
            self.all_notes.editor = editor;
            return false;
        }

        self.notes = editor;
        true
    }

    fn open_note_paper(&mut self) {
        let Some(Source::Paper(paper)) = self.all_notes.selected().map(|entry| &entry.source)
        else {
            return;
        };
        let paper = paper.as_ref().clone().with_exact_pdf_url();

        self.notes.visible = true;
        self.start_reader(paper, ReaderOrigin::AllNotes);
    }

    pub(super) fn note_editor_command(&mut self, command: char) {
        if command == ACTIONS_KEY {
            self.note_page_actions();
        } else {
            self.all_notes.editor.editor_command(command);
        }
    }

    pub(super) fn notes_key(&mut self, key: KeyEvent) {
        let mode = self.editor_input_mode();
        let notes = &mut self.all_notes;

        match &mut notes.mode {
            Mode::Edit { reader, .. } => {
                if !notes.editor.handle_key(key, mode) && key.code == KeyCode::Esc {
                    let origin = reader.clone();
                    if self.finish_note_edit()
                        && let Some(id) = origin
                    {
                        self.activate_edition(&id);
                    }
                }
                return;
            }
            Mode::Preview if notes.preview.get_mut().selection_key(key) => return,
            Mode::Search(_) => {
                notes.search_key(key);
                return;
            }
            _ => {}
        }

        if key.modifiers != KeyModifiers::NONE {
            return;
        }

        match key.code {
            KeyCode::Esc | KeyCode::Left if matches!(notes.mode, Mode::Preview) => {
                notes.preview.get_mut().clear_selection();
                notes.mode = Mode::List;
            }
            KeyCode::Esc => {
                if let Some(mut visit) = notes.behind.take() {
                    visit.previous.editor = std::mem::take(&mut notes.editor);
                    self.all_notes = *visit.previous;
                    self.restore_notebook_source(*visit.notebook);
                } else {
                    self.focus_pane(Focus::Navigation);
                }
            }
            KeyCode::Char('/' | 's' | 't' | 'f' | 'r') if notes.pristine() => {}
            KeyCode::Char('/') => notes.start_search(),
            KeyCode::Char('s') if notes.behind.is_none() => {
                let subjects = self.discovery.followed_in(crate::discovery::Sources::ALL);
                let picker = Picker::subjects(subjects, notes.subjects.as_ref());
                notes.subject_picker = Some(Box::new(picker));
            }
            KeyCode::Char('t') if notes.behind.is_none() && notes.pending.is_none() => {
                let options = [Kind::All, Kind::Paper, Kind::Notebook]
                    .map(|kind| (Choice::NoteType(kind), kind.label().to_owned()));
                self.choice_picker = Some(ChoicePicker::new(
                    "Note type",
                    Choice::NoteType(notes.kind),
                    options,
                ));
            }
            KeyCode::Char('f') if notes.behind.is_none() && notes.pending.is_none() => {
                self.choice_picker = notes.project_picker();
            }
            KeyCode::Char('r') if notes.catalog.warning.is_some() || notes.behind.is_some() => {
                self.reload_notes()
            }
            KeyCode::Char('r') if notes.pending.is_none() => {
                self.choice_picker = Some(ChoicePicker::new(
                    "Sort notes",
                    Choice::NoteOrder(notes.sort),
                    [
                        (
                            Choice::NoteOrder(Sort::Edited),
                            "Recently edited".to_owned(),
                        ),
                        (Choice::NoteOrder(Sort::Added), "Recently added".to_owned()),
                    ],
                ));
            }
            _ if notes.pending.is_some() => {}
            KeyCode::Enter | KeyCode::Right => {
                let Some(entry) = self.all_notes.selected() else {
                    return;
                };

                if self.note_edit_key(entry) == Some(key.code) {
                    self.open_selected_note();
                } else {
                    self.all_notes.mode = Mode::Preview;
                }
            }
            KeyCode::Char('e') => self.open_selected_note(),
            KeyCode::Char('o') => self.open_notebook_note(false),
            KeyCode::Char(ACTIONS_KEY) => self.note_page_actions(),
            KeyCode::Char('p') => self.open_note_paper(),
            _ if matches!(notes.mode, Mode::Preview) => notes.preview.get_mut().handle_key(key),
            code => {
                let page = notes.hits.borrow().len();
                let next = move_list_selection(code, notes.selected, notes.results.len(), page);
                notes.select(next);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_notes_returns_to_all_when_the_last_selected_follow_is_removed() {
        let mut notes = AllNotes::default();
        notes.apply_subjects(Some(BTreeSet::from(["cs.AI".into(), "hep-ex".into()])));

        notes.retain_followed(&["cs.AI", "cs.LG"]);
        assert_eq!(notes.subjects, Some(BTreeSet::from(["cs.AI".into()])));

        notes.retain_followed(&[]);
        assert_eq!(notes.subjects, None);
    }
}
