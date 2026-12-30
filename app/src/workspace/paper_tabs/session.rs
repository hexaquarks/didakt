mod store;

use std::io;

use serde::{Deserialize, Serialize};

use crate::paper::{Paper, PaperId};
use crate::projects::ProjectId;
use crate::workspace::{
    Destination, Focus, Workspace, activity::VisitCursor, paper_side::PaperSideMode,
    reader_citations::Panel, sidebar,
};

use super::{Parked, Reader, ReadingPosition, Tab};
pub(in crate::workspace) use store::Session;

#[derive(Deserialize, Serialize)]
struct Checkpoint {
    tabs: Vec<OpenTab>,
    active: Option<PaperId>,
    view: View,
    focus: Focus,
    last_work_pane: Focus,
    zoom: Option<Focus>,
    tree_visible: bool,
    note: Option<PaperId>,
}

#[derive(Deserialize, Serialize)]
enum View {
    Saved,
    AllNotes,
    Activity,
    ReadingQueue,
    Browse {
        subject: Option<String>,
        papers: bool,
    },
    Inbox,
    ManageProjects,
    ProjectPapers(ProjectId),
    ProjectNotebook(ProjectId),
}

impl Workspace {
    fn session_view(&self) -> View {
        match self.destination {
            Destination::Saved => View::Saved,
            Destination::AllNotes => View::AllNotes,
            Destination::Activity => View::Activity,
            Destination::ReadingQueue => View::ReadingQueue,
            Destination::Inbox => View::Inbox,
            Destination::ManageProjects => View::ManageProjects,
            Destination::ProjectPapers(id) => View::ProjectPapers(id),
            Destination::ProjectNotebook(id) => View::ProjectNotebook(id),
            Destination::Browse => View::Browse {
                subject: None,
                papers: self.discovery.paper_has_focus(),
            },
            Destination::Followed(code) => View::Browse {
                subject: Some(code.to_owned()),
                papers: self.discovery.paper_has_focus(),
            },
        }
    }
}

#[derive(Deserialize, Serialize)]
struct OpenTab {
    source: Source,
    #[serde(skip_serializing_if = "Option::is_none")]
    activity_visit: Option<uuid::Uuid>,
    position: ReadingPosition,
    original_page: bool,
    pinned: bool,
    side: PaperSideMode,
    incoming: bool,
    focus: Focus,
    zoom: Option<Focus>,
}

#[derive(Deserialize, Serialize)]
enum Source {
    Saved { id: PaperId, save_id: uuid::Uuid },
    Browse(Box<Paper>),
}

impl Source {
    fn resolve(self, workspace: &Workspace) -> Option<(Paper, Option<uuid::Uuid>)> {
        let saved = workspace.dashboard.saved();
        match self {
            Self::Saved { id, save_id } => {
                let record = saved.record(&id)?;
                (record.save_id == save_id).then(|| (record.paper.clone(), Some(save_id)))
            }
            Self::Browse(mut paper) => {
                if let Some(record) = saved.record(&paper.id) {
                    return Some((record.paper.clone(), Some(record.save_id)));
                }
                paper.pdf_url.clear();
                Some((paper.with_exact_pdf_url(), None))
            }
        }
    }
}

impl Workspace {
    fn capture_tab(&self, tab: &Tab) -> Option<OpenTab> {
        let parked = self.tabs.parked.get(&tab.id);
        let reader = match parked {
            Some(tab) => &tab.reader,
            None => self
                .reader
                .as_ref()
                .filter(|reader| reader.paper.id == tab.id)?,
        };

        // Activity and restored tabs already carry their position while the PDF loads.
        let awaiting_bookmark = !reader.restoring && reader.activity_visit.is_none();
        let position = if awaiting_bookmark && reader.document().is_none() {
            self.dashboard.position(&tab.id)
        } else if let Some(parked) = parked {
            parked.resume
        } else {
            self.graphics
                .borrow()
                .displayed_resume_position()
                .unwrap_or(reader.position)
        };

        let source = if let Some(save_id) = tab.save_id {
            Source::Saved {
                id: tab.id.clone(),
                save_id,
            }
        } else {
            let mut paper = reader.paper.clone();
            // Download URLs can contain temporary credentials. Reconstruct from the edition.
            paper.pdf_url.clear();
            Source::Browse(Box::new(paper))
        };

        let activity_visit = reader.activity_visit.filter(|_| tab.save_id.is_none());
        if let Some(visit) = activity_visit
            && reader.document().is_some()
        {
            self.activity.recorder.checkpoint(visit, position);
        }
        let activity_visit = activity_visit.map(|visit| visit.id);

        if let Some(parked) = parked {
            return Some(OpenTab {
                activity_visit,
                source,
                position,
                original_page: reader.original_page,
                pinned: tab.pinned,
                side: PaperSideMode::from_visibility(
                    parked.notes.visible,
                    parked.citations.visible,
                ),
                incoming: parked.citations.incoming(),
                focus: parked.focus,
                zoom: parked.zoom,
            });
        }

        let original_page = if reader.document().is_some() {
            self.graphics.borrow().prefers_original()
        } else {
            reader.original_page
        };
        let panes = self.pane_origin();
        Some(OpenTab {
            activity_visit,
            source,
            position,
            original_page,
            pinned: tab.pinned,
            side: self.paper_side_mode(),
            incoming: self.citations.incoming(),
            focus: if panes.focus == Focus::Navigation {
                panes.last_work_pane
            } else {
                panes.focus
            },
            zoom: panes.zoom,
        })
    }

    fn restore_tab(&mut self, tab: OpenTab) {
        let Some((paper, save_id)) = tab.source.resolve(self) else {
            return;
        };
        let id = paper.id.clone();
        if !id.has_pdf()
            || crate::paper_files::file_stem(&id).is_err()
            || self.tabs.parked.contains_key(&id)
            || self
                .reader
                .as_ref()
                .is_some_and(|reader| reader.paper.id == id)
        {
            return;
        }

        let mut reader = Reader::new(paper);
        if save_id.is_none() {
            reader.activity_visit = tab.activity_visit.map(|id| VisitCursor {
                id,
                position: tab.position,
            });
        }
        reader.position = tab.position;
        reader.original_page = tab.original_page;
        reader.restoring = true;

        let mut notes = self.notes.for_tab();
        notes.visible = tab.side == PaperSideMode::Notes;
        let citations = if tab.side == PaperSideMode::Citations {
            Panel::restored(self.editor_settings.sources, tab.incoming)
        } else {
            Panel::default()
        };

        self.tabs.order.push(Tab {
            title: crate::math::render_prose(&reader.paper.title).into_owned(),
            id: id.clone(),
            pinned: tab.pinned,
            save_id,
        });

        self.tabs.parked.insert(
            id.clone(),
            Parked {
                reader,
                viewport: None,
                resume: tab.position,
                saved_position: self.dashboard.position(&id),
                notes,
                draft_owner: None,
                citations,
                reset_input_mode: false,
                origin: None,
                return_to: None,
                destination: Destination::Saved,
                focus: tab.focus,
                zoom: tab.zoom,
            },
        );
    }

    pub(in crate::workspace) fn session_pending(&self) -> bool {
        self.session
            .as_ref()
            .is_some_and(|session| session.pending.is_some())
    }

    pub(in crate::workspace) fn session_input(&mut self) {
        self.discovery.preview.get_mut().local_only = false;
        if let Some(session) = &mut self.session {
            session.interacted = true;
        }
    }

    pub(in crate::workspace) fn reader_writes_pending(&self) -> bool {
        // A new bookmark's identity is only known after its worker reply.
        self.dashboard.has_positions_waiting_for_membership()
            || self
                .tabs
                .order
                .iter()
                .any(|tab| self.dashboard.saving(&tab.id))
    }

    pub(in crate::workspace) fn remember_tab_memberships(&mut self) {
        let created = std::mem::take(&mut self.dashboard.new_bookmarks);
        for tab in &mut self.tabs.order {
            // Only a local save can replace the original membership of a removed paper.
            if tab.save_id.is_none() || created.contains(&tab.id) {
                tab.save_id = self
                    .dashboard
                    .saved()
                    .record(&tab.id)
                    .map(|record| record.save_id);
            }
        }
    }

    pub(in crate::workspace) fn restore_session(&mut self) {
        if !self.dashboard.initialized() || !self.project_ui.initialized() {
            return;
        }

        let Some(session) = &mut self.session else {
            return;
        };
        let Some(checkpoint) = session.pending.take() else {
            return;
        };

        let keep_current_view = session.interacted;
        self.dashboard.take_initial_empty();
        for tab in checkpoint.tabs {
            self.restore_tab(tab);
        }
        self.tabs.order.sort_by_key(|tab| !tab.pinned);

        // A slow catalog must not take focus away from work already in progress.
        if keep_current_view {
            return;
        }

        if let Some(id) = checkpoint.active {
            if !self.tabs.contains_parked(&id) {
                if let Some(first) = self.tabs.order.first().map(|tab| tab.id.clone()) {
                    self.resume_parked_reader(&first);
                }
                return;
            }
            self.resume_parked_reader(&id);
        } else {
            self.discovery.preview.get_mut().local_only =
                matches!(checkpoint.view, View::Browse { .. } | View::Inbox);
            self.restore_view(checkpoint.view);
            if let Some(id) = checkpoint.note
                && self.dashboard.note_summaries.contains_key(&id)
                && let Some(record) = self.dashboard.saved().record(&id)
            {
                self.edit_paper_note(record.paper.clone());
            }
        }

        self.wide_tree_visible = checkpoint.tree_visible || checkpoint.focus == Focus::Navigation;
        if self.reader.is_none() && checkpoint.focus == Focus::Assistant {
            self.focus_pane(Focus::Content);
            return;
        }

        self.focus.set(checkpoint.focus);
        self.last_work_pane = checkpoint.last_work_pane;
        self.zoom = checkpoint
            .zoom
            .filter(|pane| *pane != Focus::Assistant || self.reader.is_some());
        self.reconcile_reader_sidebar();
    }

    fn restore_view(&mut self, view: View) {
        let destination = match view {
            View::Saved => Destination::Saved,
            View::AllNotes => Destination::AllNotes,
            View::Activity => Destination::Activity,
            View::ReadingQueue => Destination::ReadingQueue,
            View::Inbox => Destination::Inbox,
            View::ManageProjects => Destination::ManageProjects,
            View::ProjectPapers(id) => Destination::ProjectPapers(id),
            View::ProjectNotebook(id) => Destination::ProjectNotebook(id),
            View::Browse { subject, papers } => {
                let followed = self.discovery.followed_subjects();
                let code = followed
                    .into_iter()
                    .find(|code| Some(*code) == subject.as_deref());
                self.restore_browse_view(code, papers);
                self.sidebar.select_destination(self.destination);
                return;
            }
        };

        if let Destination::ProjectNotebook(id) | Destination::ProjectPapers(id) = destination
            && self
                .project_ui
                .projects()
                .get(id)
                .is_none_or(|project| project.is_archived())
        {
            return;
        }

        self.sidebar.select_destination(destination);
        match destination {
            Destination::Saved => {}
            Destination::Inbox => self.open_local_inbox(),
            _ => self.apply_sidebar_action(sidebar::Action::Navigate(destination)),
        }
    }

    /// Called only after a successful exit, while the presented PDF position is still available.
    pub fn save_session(&self) -> io::Result<()> {
        let (Some(session), Some(library)) = (&self.session, &self.library_directory) else {
            return Ok(());
        };
        if session.pending.is_some() {
            return Ok(());
        }

        let checkpoint = Checkpoint {
            tabs: self
                .tabs
                .order
                .iter()
                .filter_map(|tab| self.capture_tab(tab))
                .collect(),
            active: self
                .active_tab()
                .map(|index| self.tabs.order[index].id.clone()),
            view: self.session_view(),
            focus: self.focus.get(),
            last_work_pane: self.last_work_pane,
            zoom: self.zoom,
            tree_visible: self.wide_tree_visible,
            note: session.note.clone(),
        };
        session.commit(library, &checkpoint)
    }
}

#[cfg(test)]
mod tests;
