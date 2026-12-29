use std::{cell::RefCell, collections::HashSet, num::NonZeroUsize};

use crossterm::event::{KeyCode, KeyEvent, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{
    Frame,
    layout::{Constraint, Position, Rect},
    text::Line,
};

use crate::{
    paper::{Paper, PaperId},
    scrollbar::{ListRows, ListScroll},
    theme,
};

use super::{
    Workspace,
    input::{is_list_navigation, move_list_selection},
    notebook::{Navigation, Sources},
    notebook_sources::SourceLink,
    pdf_loads::LoadMode,
    sidebar::Destination,
    view,
};

pub(super) enum Dialog {
    Insert(Picker),
    Sources(Sources),
}

pub(super) struct Picker {
    papers: Vec<Paper>,
    selected: usize,
    location: Option<Location>,
    layout: RefCell<Rows>,
}

#[derive(Default)]
struct Location {
    page: bool,
    digits: String,
    error: Option<String>,
    pending: Option<NonZeroUsize>,
}

#[derive(Default)]
struct Rows {
    scroll: ListScroll,
    hits: Vec<(Rect, usize)>,
    back: Rect,
    enter: Rect,
}

impl Workspace {
    fn citing_note(&self) -> &super::notes::Notes {
        if self.notes_screen() {
            &self.all_notes.editor
        } else {
            &self.notes
        }
    }

    pub(super) fn begin_insert_source(&mut self) {
        let mut papers = Vec::new();
        if self.notebook_screen() {
            if !self.notebook.can_insert_source() {
                return;
            }
            if let Destination::ProjectNotebook(id) = self.destination
                && let Some(project) = self.project_ui.projects().get(id)
            {
                papers.extend(
                    project
                        .papers()
                        .iter()
                        .filter_map(|id| self.notebook_paper(id))
                        .cloned(),
                );
            }
        } else if let Some(paper) = self.citing_note().link_paper() {
            papers.push(paper.clone());
        } else {
            return;
        }

        papers.extend(
            self.dashboard
                .saved()
                .entries()
                .iter()
                .map(|entry| entry.paper.clone()),
        );
        let mut seen = HashSet::new();
        papers.retain(|paper| {
            seen.insert(paper.id.clone()) && SourceLink::new(paper.id.clone(), None).is_some()
        });
        self.graphics.get_mut().set_occluded(true);
        self.source_dialog = Some(Box::new(Dialog::Insert(Picker {
            papers,
            selected: 0,
            location: None,
            layout: RefCell::default(),
        })));
    }

    pub(super) fn open_note_sources(&mut self) {
        if let Some(citations) = self.citing_note().citations() {
            self.graphics.get_mut().set_occluded(true);
            let sources = self.notebook.paper_sources(citations);
            self.source_dialog = Some(Box::new(Dialog::Sources(sources)));
        }
    }

    fn cited_paper(&self, id: &PaperId) -> Option<&Paper> {
        self.citing_note()
            .link_paper()
            .filter(|paper| &paper.id == id && !self.notebook_screen())
            .or_else(|| self.notebook_paper(id))
    }

    pub(super) fn poll_sources(&mut self) -> bool {
        let sources = match self.source_dialog.as_deref_mut() {
            Some(Dialog::Sources(sources)) => Some(sources),
            _ => self.notebook.sources_mut(),
        };
        sources.is_some_and(|sources| sources.poll_cache_checks(&self.dashboard))
    }

    pub(super) fn export_cited_papers(&mut self) {
        let (sources, name) = match self.source_dialog.as_deref() {
            Some(Dialog::Sources(sources)) => {
                let Some(paper) = self.citing_note().link_paper() else {
                    return;
                };
                (sources, paper.title.clone())
            }
            _ => {
                let Destination::ProjectNotebook(id) = self.destination else {
                    return;
                };
                let Some(target) = self.notebook_target(id) else {
                    return;
                };
                let Some(sources) = self.notebook.sources() else {
                    return;
                };
                (sources, target.name)
            }
        };

        let papers: Vec<_> = sources
            .citations
            .ids()
            .filter_map(|id| self.cited_paper(id))
            .cloned()
            .collect();
        let unresolved = sources.broken_count(|id| self.cited_paper(id).is_some());
        self.open_bibliography(papers, unresolved, &name);
    }

    pub(super) fn source_key(&mut self, key: KeyEvent) -> bool {
        let outcome = match self.source_dialog.as_deref_mut() {
            Some(Dialog::Insert(picker)) => picker.key(key),
            Some(Dialog::Sources(sources)) => sources.key(key),
            None => return false,
        };
        self.apply_source_action(outcome);
        true
    }

    pub(super) fn source_mouse(&mut self, mouse: MouseEvent) -> bool {
        let outcome = match self.source_dialog.as_deref_mut() {
            Some(Dialog::Insert(picker)) => picker.mouse(mouse),
            Some(Dialog::Sources(sources)) => {
                if sources.scrollbar_mouse(mouse) {
                    return true;
                }
                sources.mouse(mouse)
            }
            None => return false,
        };
        self.apply_source_action(outcome);
        true
    }

    fn apply_source_action(&mut self, outcome: Navigation) {
        match outcome {
            Navigation::CloseSources => self.source_dialog = None,
            Navigation::Export => self.export_cited_papers(),
            Navigation::OpenSource(link) => {
                self.source_dialog = None;
                self.visit_note_source(link);
            }
            Navigation::Insert => self.confirm_source(),
            _ => {}
        }
    }

    fn confirm_source(&mut self) {
        let Some(Dialog::Insert(picker)) = self.source_dialog.as_deref_mut() else {
            return;
        };
        let paper = &picker.papers[picker.selected];
        let location = picker.location.as_mut().expect("location selected");
        if !location.page {
            self.insert_citation(None);
            return;
        }
        let Ok(page) = location.digits.parse::<NonZeroUsize>() else {
            location.error = Some("Enter a page number starting at 1".into());
            return;
        };
        location.pending = Some(page);
        if let Some(document) = self
            .reader
            .as_ref()
            .filter(|reader| reader.paper.id == paper.id)
            .and_then(|reader| reader.document())
        {
            self.validate_page(Some(document.page_count()));
        } else if let Some(loads) = &mut self.pdf_loads {
            loads.request(&paper.clone().with_exact_pdf_url(), LoadMode::Open);
        } else {
            self.validate_page(None);
        }
    }

    // The reader drains unused results, so give an explicit page check first access.
    pub(super) fn poll_source_page(&mut self) -> Option<bool> {
        let Dialog::Insert(picker) = self.source_dialog.as_deref()? else {
            return None;
        };
        picker.location.as_ref()?.pending?;
        let id = &picker.papers[picker.selected].id;
        let Some(result) = self.pdf_loads.as_mut()?.poll(Some(id)) else {
            return Some(false);
        };
        let count = result.ok().map(|pdf| pdf.page_count());
        self.notebook.record_page_count(id, count);

        self.validate_page(count);
        Some(true)
    }

    fn validate_page(&mut self, count: Option<usize>) {
        let Some(Dialog::Insert(picker)) = self.source_dialog.as_deref_mut() else {
            return;
        };
        let Some(location) = &mut picker.location else {
            return;
        };
        let Some(page) = location.pending.take() else {
            return;
        };
        match count {
            Some(total) if page.get() <= total => self.insert_citation(Some(page)),
            Some(total) => {
                location.error = Some(format!("Page {page} unavailable. Choose 1–{total}"))
            }
            None => location.error = Some("PDF unavailable. Could not verify page".into()),
        }
    }

    fn insert_citation(&mut self, page: Option<NonZeroUsize>) {
        let dialog = self.source_dialog.take();
        let Some(Dialog::Insert(picker)) = dialog.as_deref() else {
            return;
        };
        let paper = &picker.papers[picker.selected];
        let Some(source) = SourceLink::new(paper.id.clone(), page) else {
            return;
        };
        let link = source.citation(paper);
        let mode = self.editor_input_mode();
        if self.notebook_screen() {
            self.notebook.insert_source(link);
        } else if self.notes_screen() {
            self.all_notes.editor.insert_source(link, mode);
        } else {
            self.notes.insert_source(link, mode);
            self.ensure_noted_paper();
        }
    }

    pub(super) fn draw_source_dialog(&self, frame: &mut Frame, dialog: &Dialog) {
        let height = match dialog {
            Dialog::Insert(picker) if picker.location.is_some() => 10,
            Dialog::Insert(picker) => picker.papers.len().clamp(2, 12) as u16 + 6,
            Dialog::Sources(_) => 16,
        };
        let area = frame
            .area()
            .centered(Constraint::Length(76), Constraint::Length(height));
        let title = match dialog {
            Dialog::Insert(_) => " Insert source ",
            Dialog::Sources(_) => " Paper notes ",
        };
        theme::draw_dialog(frame, area, title);
        let content = view::dialog_content(area);
        match dialog {
            Dialog::Insert(picker) => picker.draw(frame, content),
            Dialog::Sources(sources) => sources.draw(
                frame,
                content,
                true,
                |id| self.cited_paper(id).map(|paper| paper.title.clone()),
                |_, _| {},
            ),
        }
    }
}

impl Dialog {
    pub(super) fn paste(&mut self, text: &str) -> bool {
        let Self::Insert(picker) = self else {
            return false;
        };
        let Some(location) = &mut picker.location else {
            return false;
        };
        if !location.page || location.pending.is_some() {
            return false;
        }

        let digits = text.trim();
        if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
            location.error = Some("Enter a page number starting at 1".into());
        } else {
            location.digits.push_str(digits);
            location.error = None;
        }
        true
    }

    pub(super) fn hover(&self, frame: &mut Frame, hover: &theme::Hover) {
        match self {
            Self::Sources(sources) => sources.hover(frame, hover),
            Self::Insert(picker) => {
                let rows = picker.layout.borrow();
                hover.paint_all(frame, [rows.enter, rows.back]);
                hover.paint_rows(frame, rows.hits.iter().map(|&(area, _)| area));
            }
        }
    }
}

impl Picker {
    fn key(&mut self, key: KeyEvent) -> Navigation {
        if !key.modifiers.is_empty() {
            return Navigation::Stay;
        }
        if key.code == KeyCode::Esc {
            return self.back();
        }
        if key.code == KeyCode::Enter {
            let selected = self
                .location
                .as_ref()
                .map_or(self.selected, |location| usize::from(location.page));
            if !self
                .layout
                .get_mut()
                .hits
                .iter()
                .any(|(area, index)| *index == selected && area.width > 2)
            {
                return Navigation::Stay;
            }
        }
        if let Some(location) = &mut self.location {
            if location.pending.is_some() {
                return Navigation::Stay;
            }
            match key.code {
                KeyCode::Enter => return Navigation::Insert,
                KeyCode::Up => location.page = false,
                KeyCode::Down => location.page = true,
                KeyCode::Backspace => {
                    location.digits.pop();
                }
                KeyCode::Char(digit) if digit.is_ascii_digit() => {
                    location.page = true;
                    location.digits.push(digit);
                }
                _ => return Navigation::Stay,
            }
            location.error = None;
        } else if key.code == KeyCode::Enter && !self.papers.is_empty() {
            self.layout.get_mut().hits.clear();
            self.location = Some(Location::default());
        } else if is_list_navigation(key.code) {
            let rows = self.layout.get_mut();
            rows.scroll.reveal_selection();
            self.selected =
                move_list_selection(key.code, self.selected, self.papers.len(), rows.hits.len());
        }
        Navigation::Stay
    }

    fn back(&mut self) -> Navigation {
        if self.location.take().is_some() {
            self.layout.get_mut().hits.clear();
            Navigation::Stay
        } else {
            Navigation::CloseSources
        }
    }

    fn mouse(&mut self, mouse: MouseEvent) -> Navigation {
        let rows = self.layout.get_mut();
        if self.location.is_none() && rows.scroll.scroll_list(mouse, &mut self.selected) {
            let window = rows.scroll.start()..rows.scroll.visible_end(self.papers.len());
            self.selected = crate::scrollbar::clamp_selection(self.selected, &window);
            rows.scroll.reveal_selection();
            return Navigation::Stay;
        }
        if mouse.kind != MouseEventKind::Down(MouseButton::Left) {
            return Navigation::Stay;
        }
        let point = Position::new(mouse.column, mouse.row);
        if rows.back.contains(point) {
            return self.back();
        }
        if rows.enter.contains(point) {
            return self.key(KeyCode::Enter.into());
        }
        if let Some(&(_, index)) = rows
            .hits
            .iter()
            .find(|(rect, _)| rect.width > 2 && rect.contains(point))
        {
            if let Some(location) = &mut self.location {
                if location.pending.is_none() {
                    location.page = index == 1;
                    location.error = None;
                }
            } else {
                self.selected = index;
                rows.scroll.reveal_selection();
            }
        }
        Navigation::Stay
    }

    fn draw(&self, frame: &mut Frame, area: Rect) {
        let [body, rule, footer] = view::shortcut_rows(area, u16::from(area.height > 1), 1);
        let mut rows = self.layout.borrow_mut();
        rows.hits.clear();
        rows.scroll.clear_geometry();
        let repeated = Paper::repeated_titles(self.papers.iter());
        if let Some(location) = &self.location {
            let paper = &self.papers[self.selected];
            let label = format!(
                "{}{}",
                paper.identifier_prefix(repeated.contains(&paper.title)),
                paper.title
            );
            frame.render_widget(Line::styled(label, theme::title(true)), body);
            let choices = [
                "Whole paper".to_owned(),
                format!("Page  {}", location.digits),
            ];
            for (index, choice) in choices.into_iter().enumerate() {
                rows.option(
                    frame,
                    view::below_header(body, index as u16 + 1),
                    index,
                    choice,
                    location.page == (index == 1),
                );
            }
            let message = if location.pending.is_some() {
                "Checking PDF…"
            } else {
                location.error.as_deref().unwrap_or_default()
            };
            frame.render_widget(
                Line::styled(message, theme::title(true)),
                view::below_header(body, 3),
            );
        } else if self.papers.is_empty() {
            frame.render_widget(Line::styled("No readable PDFs", theme::muted()), body);
        } else {
            let list = ListRows::single_lines(self.papers.len(), body.height);
            let content = list.body(body);
            let window = rows.scroll.visible(&list, Some(self.selected));
            rows.scroll.draw(frame, body, list, window.start, true);
            for (offset, index) in window.enumerate() {
                let paper = &self.papers[index];
                let label = format!(
                    "{}{}",
                    paper.identifier_prefix(repeated.contains(&paper.title)),
                    paper.title
                );
                rows.option(
                    frame,
                    view::below_header(content, offset as u16),
                    index,
                    label,
                    self.selected == index,
                );
            }
        }

        view::draw_footer_rule(frame, rule);
        let action = if self.location.is_some() {
            "Insert"
        } else {
            "Choose"
        };
        let enter = theme::dialog_keys(&[("Enter", action)], true);
        let back = theme::shortcuts(&[("Esc", "Back")]);
        let selected = self
            .location
            .as_ref()
            .map_or(self.selected, |location| usize::from(location.page));
        let visible = rows
            .hits
            .iter()
            .any(|(area, index)| *index == selected && area.width > 2);
        let width = if enter.width() > usize::from(footer.width)
            || !visible
            || self
                .location
                .as_ref()
                .is_some_and(|location| location.pending.is_some())
        {
            0
        } else {
            enter.width() as u16
        };
        rows.enter = Rect {
            width: width.min(footer.width),
            ..footer
        };
        rows.back = Rect::new(
            footer.x + width + 2,
            footer.y,
            back.width() as u16,
            footer.height,
        )
        .intersection(footer);
        if usize::from(rows.back.width) < back.width() {
            rows.back.width = 0;
        }
        frame.render_widget(enter, rows.enter);
        frame.render_widget(back, rows.back);
        if visible
            && self
                .location
                .as_ref()
                .is_none_or(|location| location.pending.is_none())
        {
            let navigation = Rect::new(
                rows.back.right() + 2,
                footer.y,
                footer.right().saturating_sub(rows.back.right() + 2),
                footer.height,
            );
            theme::draw_keys(frame, navigation, &[("↑/↓", "Move")], false);
        }
    }
}

impl Rows {
    fn option(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        index: usize,
        label: String,
        selected: bool,
    ) {
        if area.is_empty() {
            return;
        }
        let row = Rect { height: 1, ..area };
        let style = if selected {
            theme::title(true).bg(theme::SELECTION)
        } else {
            theme::title(false)
        };
        let marker = if selected { theme::LIST_POINTER } else { " " };
        frame.render_widget(Line::styled(format!("{marker} {label}"), style), row);
        self.hits.push((row, index));
    }
}

#[test]
fn dialog_frame_and_keys() {
    use crate::workspace::dialog_tests::assert_dialog;
    let workspace = Workspace::default();
    for text in ["", "[Source](didakt://arxiv/2611.34934/v1?p=12)"] {
        let citations = super::notebook_sources::Citations::collect(text);
        let dialog = Dialog::Sources(workspace.notebook.paper_sources(citations));
        assert_dialog("Paper notes", "Esc", |frame| {
            workspace.draw_source_dialog(frame, &dialog)
        });
    }
    for papers in [vec![], vec![crate::workspace::dialog_tests::paper()]] {
        let picker = Picker {
            papers,
            selected: 0,
            location: None,
            layout: RefCell::default(),
        };
        if !picker.papers.is_empty() {
            for location in [
                Location::default(),
                Location {
                    page: true,
                    digits: "37".into(),
                    error: Some("Page unavailable".into()),
                    pending: None,
                },
                Location {
                    pending: Some(NonZeroUsize::MIN),
                    ..Location::default()
                },
            ] {
                let positioned = Dialog::Insert(Picker {
                    papers: picker.papers.clone(),
                    selected: 0,
                    location: Some(location),
                    layout: RefCell::default(),
                });
                assert_dialog("Insert source", "Esc", |frame| {
                    workspace.draw_source_dialog(frame, &positioned)
                });
            }
        }
        let dialog = Dialog::Insert(picker);
        assert_dialog("Insert source", "Esc", |frame| {
            workspace.draw_source_dialog(frame, &dialog)
        });
    }
}
