use std::io::{self, Write};
use std::num::NonZeroU32;

use crossterm::event::KeyCode;
use ratatui::{
    Frame,
    layout::{Position, Rect},
    style::Color,
    text::{Line, Span},
    widgets::Paragraph,
};

use super::{
    Destination, Workspace,
    choice_picker::{Choice, Picker},
    text::wrapped_excerpt,
};
use crate::{
    page_graphics::{IconDimming, Thumbnail, ThumbnailRenderer},
    paper::PaperId,
    theme,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Icon {
    Saved,
    Queue,
    Notes,
    Browse,
    Inbox,
    Projects,
}

impl Icon {
    fn bytes(self) -> &'static [u8] {
        match self {
            Self::Saved => include_bytes!("../../assets/empty/saved.png"),
            Self::Queue => include_bytes!("../../assets/empty/queue.png"),
            Self::Notes => include_bytes!("../../assets/empty/notes.png"),
            Self::Browse => include_bytes!("../../assets/empty/browse.png"),
            Self::Inbox => include_bytes!("../../assets/empty/inbox.png"),
            Self::Projects => include_bytes!("../../assets/empty/projects.png"),
        }
    }

    fn blocks(self) -> &'static str {
        match self {
            Self::Saved => concat!(
                " ▄▄▄▄      ▐▌▄▄\n",
                " ██████  ██▐▌██\n",
                " ██████  ██████\n",
                " ██████  ██████\n",
                " ▀▀▀███  ███▀▀▀\n",
                " ▀▀▀▄▄████▄▄▀▀▀"
            ),
            Self::Queue => concat!(
                " ▛▀▀▀▀▀▀▀▀▀\n",
                " █ ▛▀▀▀▀▀▀▀▀▀\n",
                " █ █ ▛▀▀▀▀▀▀▀▀▜\n",
                " █ █ █ ▀▀▀▀▀▀ █\n",
                "   █ █ ▀▀▀▀   █\n",
                "     ▙▄▄▄▄▄▄▄▄▟"
            ),
            Self::Notes => concat!(
                "         ▄▄████\n",
                "      ▄███▀▄██▀\n",
                "    ▄██▀▄██▀\n",
                "   ▐█▀▄██▀\n",
                "  ▄▀▀▀     ▄\n",
                " ▀         ▀"
            ),
            Self::Browse => concat!(
                "   ▀▄▖     ▀▄▖\n",
                "     ██▖     ██▖\n",
                "  ▄▟████  ▄▟████\n",
                "▗███▀▀▀▘▗███████\n",
                "██▀   ●    ▀████\n",
                "▝▛    ▟█ ▟█████▛\n",
                "      ██  ▀███▀"
            ),
            Self::Inbox => concat!(
                "    ▄  ▄▄  ▄\n",
                "  ▄▀ ▄████▄ ▀▄\n",
                "    ▐██████▌\n",
                "    ████████\n",
                "  ▀▀▀▀▀▀▀▀▀▀▀▀\n",
                "       ▀▀"
            ),
            Self::Projects => concat!(
                " ▄▄▄▄▄\n",
                " ██████▄▄▄▄▄▄▄\n",
                " █▀▀▀▀▀▀▀▀▀▀▀▀\n",
                " ▌▐██████▀▀▀███\n",
                " ▄████████████▌\n",
                " █████████████"
            ),
        }
    }
}

#[derive(Default)]
pub(super) struct Artwork {
    pub(super) renderer: ThumbnailRenderer,
    picture: Option<(Icon, Thumbnail)>,
    retired: Vec<NonZeroU32>,
    upload: Option<String>,
    dimmed: bool,
    visible: bool,
}

impl Artwork {
    pub(super) fn begin_frame(&mut self, dimmed: bool) {
        self.dimmed = dimmed;
        self.visible = false;
    }

    fn retire(&mut self) {
        if let Some((_, picture)) = self.picture.take() {
            self.retired.extend(picture.uploaded_ids());
        }
    }

    pub(super) fn flush(&mut self, writer: &mut impl Write) -> io::Result<()> {
        if !self.visible {
            self.retire();
        }
        if let Some(upload) = self.upload.take() {
            writer.write_all(upload.as_bytes())?;
        }
        for id in self.retired.drain(..) {
            self.renderer.delete(writer, id)?;
        }
        Ok(())
    }

    // Return the text column even when the illustration has to give way to controls.
    pub(super) fn place(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        icon: Icon,
        width: u16,
        height: u16,
    ) -> Rect {
        const ROWS: u16 = 8;
        const COLUMNS: u16 = 20;
        const GAP: u16 = 6;

        let width = width.min(area.width);
        let height = height.min(area.height);
        let y = area.y + (area.height - height) / 2;
        if area.width < width + COLUMNS + GAP || area.height < ROWS + 1 {
            return Rect::new(area.x + (area.width - width) / 2, y, width, height);
        }

        let left = area.x + (area.width - width - COLUMNS - GAP) / 2;
        let top = area.y + (area.height - ROWS) / 2;
        let bounds = Rect::new(left, top, COLUMNS, ROWS);
        self.visible = true;
        if self.picture.as_ref().map(|(kind, _)| *kind) != Some(icon) {
            self.retire();
            let picture = self
                .renderer
                .square_icon(ROWS, COLUMNS, IconDimming::Darken, |edge| {
                    let art = image::load_from_memory(icon.bytes()).ok()?;
                    Some(art.resize(edge, edge, image::imageops::FilterType::Triangle))
                });
            self.picture = picture.map(|image| (icon, image));
        }

        if let Some((_, picture)) = &mut self.picture {
            self.upload = picture.draw_rows(frame, bounds, 0..ROWS, self.dimmed);
        } else {
            let lines = icon.blocks();
            let offset = (ROWS - lines.lines().count() as u16) / 2;
            let style = theme::muted().bg(Color::Reset);
            let fallback = Paragraph::new(lines).style(style);
            frame.render_widget(
                fallback,
                Rect::new(left + 2, top + offset, 16, ROWS - offset),
            );
        }

        Rect::new(left + COLUMNS + GAP, y, width, height)
    }
}

// Use only the gap already reserved below the controls, including wrapped toolbars.
pub(super) fn draw_header_rule(frame: &mut Frame, header: Rect, rows: u16, body: Rect) {
    let y = header.y + rows;
    if y < body.y {
        theme::draw_footer_rule(frame, Rect::new(header.x, y, header.width, 1));
    }
}

#[derive(Default)]
pub(super) struct Invitations {
    destination: Option<Destination>,
    chosen: Option<PaperId>,
    paper: Option<PaperId>,
    buttons: Vec<(Rect, KeyCode)>,
}

impl Invitations {
    pub(super) fn clear(&mut self, destination: Destination) {
        if self.destination != Some(destination) {
            self.chosen = None;
        }
        self.destination = None;
        self.paper = None;
        self.buttons.clear();
    }

    pub(super) fn at(&self, point: Position) -> Option<KeyCode> {
        self.buttons
            .iter()
            .find(|(area, _)| area.contains(point))
            .map(|(_, key)| *key)
    }

    fn button(&mut self, frame: &mut Frame, area: Rect, key: KeyCode, hint: &str, label: &str) {
        let control = if self.buttons.is_empty() {
            theme::keycap_action(hint, label, theme::primary_action())
        } else {
            theme::shortcuts(&[(hint, label)])
        };
        let width = area.width.min(control.width() as u16);
        let bounds = Rect::new(area.x, area.y, width, 1);
        frame.render_widget(control, bounds);
        self.buttons.push((bounds, key));
    }
}

impl Workspace {
    pub(super) fn can_find_recent_paper(&self) -> bool {
        self.discovery.can_search_title() && self.activity.recent_papers().next().is_some()
    }

    pub(super) fn pick_recent_paper(&mut self) {
        if !self.can_find_recent_paper() {
            return;
        }

        const RECENT_PAPER_LIMIT: usize = 12;
        let options = self
            .activity
            .recent_papers()
            .take(RECENT_PAPER_LIMIT)
            .map(|(id, title)| (Choice::RecentPaper(id), title.to_owned()));
        self.choice_picker = Picker::papers("Recent papers", options);
    }

    pub(super) fn find_recent_paper(&mut self, id: uuid::Uuid) {
        if !self.discovery.can_search_title() {
            return;
        }
        let Some(title) = self
            .activity
            .recent_papers()
            .find(|(event, _)| *event == id)
            .map(|(_, title)| title.to_owned())
        else {
            return;
        };

        self.show_discovery();
        if self.browse.is_some() {
            self.discovery.prefill_title(title);
        }
    }

    pub(super) fn choose_open_paper(&mut self, id: PaperId) {
        let hits = self.invitations.get_mut();
        if hits.destination == Some(self.destination)
            && self.tabs.open_readers().any(|r| r.paper.id == id)
        {
            hits.chosen = Some(id);
        }
    }

    pub(super) fn draw_invitation(&self, frame: &mut Frame, area: Rect) {
        let (icon, heading) = match self.destination {
            Destination::Saved => (Icon::Saved, "No saved papers"),
            Destination::ReadingQueue => (Icon::Queue, "No papers in the queue"),
            Destination::AllNotes => (Icon::Notes, "No notes yet"),
            _ => return,
        };

        let mut hits = self.invitations.borrow_mut();
        hits.destination = Some(self.destination);

        let count = self.tabs.open_readers().count();
        let multiple = count > 1;
        if !multiple {
            hits.chosen = None;
        }

        let paper = self
            .tabs
            .open_readers()
            .map(|reader| &reader.paper)
            .find(|paper| !multiple || Some(&paper.id) == hits.chosen.as_ref());
        let recent = count == 0 && icon != Icon::Notes && self.can_find_recent_paper();
        let explain_bookmark = icon == Icon::Saved
            && count == 0
            && self.activity.confirmed_empty()
            && area.width >= 40;
        let width = if count > 0 || explain_bookmark {
            40
        } else if recent {
            28
        } else {
            24
        };
        let mut lines = vec![Line::styled(heading, theme::title(true))];
        let mut primary = None;
        if let Some(paper) = paper {
            lines.push(Line::default());
            hits.paper = Some(paper.id.clone());
            let notice = match icon {
                Icon::Saved => self
                    .dashboard
                    .membership_error(&paper.id)
                    .or_else(|| self.dashboard.save_status(&paper.id)),
                Icon::Queue => self.dashboard.queue.add_notice(&paper.id),
                _ => None,
            };
            let title = wrapped_excerpt(
                notice.unwrap_or(&paper.title),
                usize::from(area.width.min(width)),
                usize::from(
                    area.height
                        .saturating_sub(if multiple { 8 } else { 6 })
                        .clamp(1, 3),
                ),
            );
            lines.extend(
                title
                    .into_iter()
                    .map(|text| Line::styled(text, theme::muted())),
            );
            primary = match icon {
                Icon::Notes => Some(('n', "Write a note")),
                Icon::Queue if self.dashboard.saved().record(&paper.id).is_some() => {
                    Some(('s', "Add to queue"))
                }
                Icon::Queue => Some(('s', "Bookmark & queue")),
                _ => Some(('s', "Bookmark paper")),
            };
        } else if multiple {
            lines.push(Line::default());
            lines.push(Line::styled(format!("{count} papers open"), theme::muted()));
            primary = Some(match icon {
                Icon::Saved => ('s', "Choose a paper to bookmark…"),
                Icon::Queue => ('s', "Choose a paper to queue…"),
                _ => ('n', "Choose a paper for a note…"),
            });
        }

        if explain_bookmark {
            lines.push(Line::default());
            lines.push(Line::from(vec![
                Span::styled("Open a paper and press ", theme::muted()),
                theme::keycap("s"),
                Span::styled(" to save it.", theme::muted()),
            ]));
        }

        let new_project = icon == Icon::Notes && count == 0 && self.project_ui.can_add_to_project();
        let first_action = lines.len() as u16 + 1;
        let choose_another = multiple && paper.is_some() && area.height >= first_action + 5;
        let extra_action = new_project || recent || choose_another;
        let action_rows = 1 + 2 * u16::from(primary.is_some()) + 2 * u16::from(extra_action);
        let mut text =
            self.artwork
                .borrow_mut()
                .place(frame, area, icon, width, first_action + action_rows);
        frame.render_widget(Paragraph::new(lines), text);
        text.y += first_action;

        if let Some((key, label)) = primary {
            hits.button(frame, text, KeyCode::Char(key), &key.to_string(), label);
            text.y += 2;
        }

        let browse = if icon == Icon::Queue && !self.dashboard.empty() {
            "Browse saved papers"
        } else {
            "Browse papers"
        };
        if icon == Icon::Notes {
            hits.button(frame, text, KeyCode::Char('b'), "b", browse);
        } else {
            hits.button(frame, text, KeyCode::Enter, "Enter", browse);
        }

        if extra_action {
            text.y += 2;
            let (key, label) = if recent {
                ('r', "Find a recent paper…")
            } else if choose_another {
                ('t', "Choose another paper…")
            } else {
                ('n', "New project")
            };
            hits.button(frame, text, KeyCode::Char(key), &key.to_string(), label);
        }

        if !self.overlay_open() {
            self.hover
                .borrow()
                .paint_all(frame, hits.buttons.iter().map(|(area, _)| *area));
        }
    }

    pub(super) fn invitation_key(&mut self, key: KeyCode) -> bool {
        let hits = self.invitations.get_mut();
        if self.browse.is_some()
            || self.reader.is_some()
            || hits.destination != Some(self.destination)
            || !hits.buttons.iter().any(|(_, code)| *code == key)
        {
            return false;
        }

        let reader = self
            .tabs
            .open_readers()
            .find(|reader| Some(&reader.paper.id) == hits.paper.as_ref());
        if hits.paper.is_some() && reader.is_none() {
            return false;
        }
        if hits.paper.is_none()
            && key == KeyCode::Char('n')
            && self.tabs.open_readers().count() == 1
        {
            return false;
        }

        let queue = &self.dashboard.queue;
        let available = match self.destination {
            Destination::Saved => self.dashboard.empty() && !self.dashboard.editing_filter(),
            Destination::ReadingQueue => {
                queue.can_browse() && !queue.searching() && !queue.has_undo()
            }
            Destination::AllNotes => self.all_notes.pristine(),
            _ => false,
        };
        if !available {
            return false;
        }

        match (key, reader) {
            (KeyCode::Char('r'), _) => self.pick_recent_paper(),
            (KeyCode::Char('t'), _) | (KeyCode::Char('s' | 'n'), None)
                if self.tabs.open_readers().count() > 1 =>
            {
                let options = self.tabs.open_readers().map(|reader| {
                    (
                        Choice::OpenPaper(reader.paper.id.clone()),
                        reader.paper.title.clone(),
                    )
                });
                self.choice_picker = Picker::papers("Open papers", options);
            }
            (KeyCode::Enter, _) if self.destination == Destination::ReadingQueue => {
                self.apply_queue_action(Some(super::queue::Action::Browse));
            }
            (KeyCode::Enter | KeyCode::Char('b'), _) => self.show_discovery(),
            (KeyCode::Char('n'), Some(reader)) => self.edit_paper_note(reader.paper.clone()),
            (KeyCode::Char('n'), None) if self.project_ui.can_add_to_project() => {
                self.show_project_destination(Destination::ManageProjects);
                self.handle_project_key(KeyCode::Char('n').into());
            }
            (KeyCode::Char('s'), Some(reader)) if self.destination == Destination::ReadingQueue => {
                self.queue_with_current_reader(super::queue_worker::QueueJob::SaveAndAdd {
                    paper: Box::new(reader.paper.clone()),
                    opened_at: reader.opened_at,
                    initial_position: Some(reader.position),
                });
            }
            (KeyCode::Char('s'), Some(reader)) => {
                self.dashboard
                    .ensure_saved(reader.paper.clone(), Some(reader.position));
            }
            _ => return false,
        }
        true
    }
}
