use crossterm::event::{KeyCode, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{
    Frame,
    layout::{Position, Rect},
    style::Style,
    text::{Line, Span},
    widgets::Block,
};
use time::OffsetDateTime;

use crate::{
    scrollbar::{ListRows, Scroll, is_wheel},
    theme,
    workspace::{
        Focus, Workspace,
        keybindings::EXPORT_KEY,
        library::{paper_list_body, paper_list_heading, row},
        sidebar::Destination,
        terminal_icons::ghostty_icons_available,
        text::{project_label, truncate},
        view::{PaneFooter, StatusCommand, below_header, draw_empty_state, draw_footer_rule},
    },
};

use super::{AllNotes, Entry, Kind, Mode, Picker, Sort, Source, TITLE, catalog::local};

const FULL_FILTER_COLUMNS: u16 = 82;
const DATE_HEADING_ROWS: u16 = 2;
const ENTRY_ROWS: u16 = 4;
const MIN_LIST_ROWS: u16 = 3;
const DATE_GAP: usize = 2;
const HEADER_GAP: u16 = 2;
const MIN_TITLE_COLUMNS: u16 = 12;
const MIN_SPLIT_COLUMNS: u16 = 25;

impl Workspace {
    pub(in crate::workspace) fn note_controls(&self, footer: &mut PaneFooter) {
        let notes = &self.all_notes;
        let mut add = |key, hint, label| {
            let command = StatusCommand::Key(key);
            if key == KeyCode::Enter {
                footer.open_shortcut(label);
            } else {
                footer.push(theme::shortcuts(&[(hint, label)]), Some(command));
            }
        };

        match &notes.mode {
            Mode::Edit { .. } => {
                add(
                    KeyCode::Esc,
                    "Esc",
                    notes.editor.vim_escape_label().unwrap_or("Back"),
                );
                if let Some((key, hint, label)) = notes.editor.save_action() {
                    footer.shortcut(
                        StatusCommand::Prefix(key),
                        &self.editor_settings.prefix_key.expand(hint),
                        label,
                    );
                }
                if let Some(status) = notes.editor.save_status() {
                    footer.push(Line::styled(status, theme::muted()), None);
                }
                if notes.editor.link_paper().is_some() {
                    footer.push(
                        theme::shortcuts(&[(
                            &self.editor_settings.prefix_key.expand("prefix+i"),
                            "Insert source",
                        )]),
                        Some(StatusCommand::Prefix('i')),
                    );
                    footer.push(
                        theme::shortcuts(&[(
                            &self.editor_settings.prefix_key.expand("prefix+g"),
                            "Sources",
                        )]),
                        Some(StatusCommand::Prefix('g')),
                    );
                }
                return;
            }
            Mode::Search(_) => {
                add(KeyCode::Enter, "Enter", "Apply");
                add(KeyCode::Esc, "Esc", "Cancel");
                return;
            }
            _ => {}
        }

        if let Some(entry) = notes.selected().filter(|_| notes.pending.is_none()) {
            let edit_key = self.note_edit_key(entry);
            if matches!(notes.mode, Mode::List) && edit_key != Some(KeyCode::Enter) {
                add(KeyCode::Enter, "Enter", "Preview");
            }

            if matches!(entry.source, Source::Draft(..)) {
                add(KeyCode::Char(EXPORT_KEY), "e", "Export copy");
            }
            if let Some(key) = edit_key {
                let hint = if key == KeyCode::Enter { "Enter" } else { "e" };
                add(key, hint, "Edit");

                match entry.source {
                    Source::Draft(..) => {}
                    Source::Paper(_) => add(KeyCode::Char('p'), "p", "Paper"),
                    Source::Notebook(_) => add(KeyCode::Char('o'), "o", "Notebook"),
                }
            }
        }

        if notes.catalog.warning.is_some() && matches!(notes.mode, Mode::List) {
            add(KeyCode::Char('r'), "r", "Retry");
        }
        if matches!(notes.mode, Mode::Preview) || notes.behind.is_some() {
            add(KeyCode::Esc, "Esc", "Back");
        }
    }

    pub(in crate::workspace) fn draw_notes(&self, frame: &mut Frame, area: Rect, focused: bool) {
        let notes = &self.all_notes;
        notes.hits.borrow_mut().clear();
        notes.header_hits.borrow_mut().clear();
        notes.preview_area.set(Rect::ZERO);

        if notes.editing() && !notes.mode.editing_from_list() {
            notes.scroll.borrow_mut().clear_geometry();
            notes.draw_preview(frame, area, PreviewLayout::Standalone, focused, self);
            return;
        }

        let header = paper_list_heading(area);
        let total_words: usize = notes
            .results
            .iter()
            .map(|&i| notes.catalog.notes[i].words)
            .sum();
        let mut title_width = notes.draw_search(frame, header, focused, total_words);
        if header.width < FULL_FILTER_COLUMNS {
            title_width = notes.draw_sort(
                frame,
                Rect {
                    width: title_width,
                    ..header
                },
                true,
            );
        }
        notes.draw_title(
            frame,
            Rect {
                width: title_width,
                ..header
            },
            focused,
            total_words,
        );

        let mut body = paper_list_body(area, 1);
        if body.height > 2 && notes.pending.is_none() {
            let filters = paper_list_heading(body);
            notes.draw_filters(frame, filters);
            body = paper_list_body(body, 1);

            // Use the existing gap so short terminals keep their first note visible.
            let rule_y = filters.y + 1;
            if notes.behind.is_none() && rule_y < body.y {
                let rule = Rect::new(filters.x, rule_y, filters.width, 1);
                draw_footer_rule(frame, rule);
            }
        }

        if !self.overlay_open() && !notes.typing() {
            let controls = notes.header_hits.borrow();
            self.hover
                .borrow()
                .paint_all(frame, controls.iter().map(|(area, _)| *area));
        }

        if notes.pristine() && body.height >= 7 && body.width >= 28 {
            notes.scroll.borrow_mut().clear_geometry();
            notes.preview.borrow_mut().hide();
            self.draw_invitation(frame, body);
            return;
        }

        let preview_active = matches!(notes.mode, Mode::Preview | Mode::Edit { .. });
        let preview_focused = focused && preview_active;

        if let Some((list, divider, preview)) = split_notes(body) {
            let border = if preview_focused {
                theme::FOCUS
            } else {
                theme::DIVIDER
            };
            let rule = Line::styled("│", Style::new().fg(border));
            for row in divider.rows() {
                frame.render_widget(&rule, row);
            }

            let preview_inset = notes.draw_list(frame, list, focused && !preview_focused, self);
            let inset = if notes.editing() { 0 } else { preview_inset };
            notes.draw_preview(
                frame,
                preview,
                PreviewLayout::Split { inset },
                preview_focused,
                self,
            );
        } else if preview_active {
            notes.scroll.borrow_mut().clear_geometry();
            notes.draw_preview(
                frame,
                body,
                PreviewLayout::Standalone,
                preview_focused,
                self,
            );
        } else {
            notes.preview.borrow_mut().hide();
            notes.draw_list(frame, body, focused, self);
        }
    }

    pub(in crate::workspace) fn notes_mouse(&mut self, mouse: MouseEvent, pane: Rect) -> bool {
        if pane.is_empty() {
            return false;
        }

        let point = Position::new(mouse.column, mouse.row);
        let mode = self.editor_input_mode();
        let notes = &mut self.all_notes;
        if notes.preview.get_mut().scrollbar_mouse(mouse) {
            return true;
        }
        match notes.scroll.get_mut().mouse(mouse) {
            Some(Scroll::To(_)) => {
                notes.scroll.get_mut().keep_viewport();
                return true;
            }
            Some(Scroll::Consumed) => return true,
            None => {}
        }

        if !pane.contains(point) {
            return false;
        }

        let preview_hit = notes.preview_area.get().contains(point);
        if is_wheel(mouse) {
            if !preview_hit {
                return notes.scroll.get_mut().wheel(mouse);
            }

            if notes.editing() {
                let mode = self.editor_input_mode();
                return self.all_notes.editor.scroll(mouse, mode);
            }

            notes.preview.get_mut().mouse(mouse);
            return true;
        }

        if mouse.kind != MouseEventKind::Down(MouseButton::Left) {
            return false;
        }
        self.focus_pane(Focus::Content);

        let notes = &mut self.all_notes;
        if preview_hit && !matches!(notes.mode, Mode::Search(_)) {
            let link = if notes.editing() {
                notes.editor.page_link_at(point)
            } else if notes.pending.is_none() {
                notes
                    .preview
                    .get_mut()
                    .link_at(point)
                    .and_then(super::SourceLink::parse_destination)
            } else {
                None
            };
            if let Some(link) = link {
                self.follow_note_link(link);
                return true;
            }
        }

        if preview_hit && notes.editing() {
            if let Some(mut body) = notes.editor.body() {
                body.mouse(mouse, mode);
            }
            return true;
        }
        if notes.typing() {
            return true;
        }
        let action = notes
            .header_hits
            .get_mut()
            .iter()
            .find(|(area, _)| area.contains(point))
            .map(|(_, key)| *key);
        if let Some(key) = action {
            self.notes_key(key.into());
            return true;
        }

        if let Some(&(_, index)) = notes
            .hits
            .get_mut()
            .iter()
            .find(|(area, _)| area.contains(point))
        {
            notes.preview.get_mut().clear_selection();
            notes.mode = Mode::List;
            notes.select(index);
        } else if preview_hit && notes.selected().is_some() {
            notes.mode = Mode::Preview;
            notes.preview.get_mut().select_mouse(mouse);
        }

        true
    }
}

fn split_notes(area: Rect) -> Option<(Rect, Rect, Rect)> {
    if area.width < MIN_SPLIT_COLUMNS || area.is_empty() {
        return None;
    }

    let list_width = area.width / 2;
    let list = Rect {
        width: list_width,
        ..area
    };
    let divider = Rect::new(list.right(), area.y, 1, area.height);
    let preview = Rect::new(
        divider.right(),
        area.y,
        area.right() - divider.right(),
        area.height,
    );

    Some((list, divider, preview))
}

impl AllNotes {
    pub(in crate::workspace) fn cancel_drag(&mut self) {
        self.scroll.get_mut().cancel_drag();
        self.preview.get_mut().cancel_drag();
    }

    fn draw_title(&self, frame: &mut Frame, header: Rect, focused: bool, sum: usize) {
        let mut title = Destination::AllNotes.heading(
            Line::styled(TITLE, theme::page_title(focused)),
            header.width,
        );
        if self.pending.is_none() {
            let count = self.results.len();
            let noun = if count == 1 { "note" } else { "notes" };
            let total = format!("  {count} {noun}");
            if title.width() + total.len() <= usize::from(header.width) {
                title.push_span(Span::styled(total, theme::muted()));
                let available = usize::from(header.width) - title.width();
                let totals = [format!("  {}", words(sum)), format!("  {sum}w")];
                if let Some(total) = totals.into_iter().find(|text| text.len() <= available) {
                    title.push_span(Span::styled(total, theme::muted()));
                }
            }
        }

        frame.render_widget(
            title,
            Rect {
                height: header.height.min(1),
                ..header
            },
        );
    }

    fn draw_header_control(&self, frame: &mut Frame, bounds: Rect, key: char, line: Line<'static>) {
        if self.pristine() {
            frame.render_widget(theme::disabled_control(line), bounds);
            return;
        }

        frame.render_widget(line, bounds);
        self.header_hits
            .borrow_mut()
            .push((bounds, KeyCode::Char(key)));
    }

    fn draw_search(&self, frame: &mut Frame, header: Rect, focused: bool, sum: usize) -> u16 {
        let space = header.width.saturating_sub(MIN_TITLE_COLUMNS + HEADER_GAP);
        let row = Rect {
            height: header.height.min(1),
            ..header
        };
        if let Mode::Search(field) = &self.mode {
            if space == 0 {
                field.draw(frame, row, focused);
                return 0;
            }

            let width = space.min(header.width / 2);
            let bounds = Rect::new(row.right() - width, row.y, width, row.height);
            frame.render_widget(
                Block::new().style(theme::text().bg(theme::ELEVATED)),
                bounds,
            );
            field.draw(frame, bounds, focused);
            return header.width - width - HEADER_GAP;
        }

        let label = if self.query.is_empty() {
            "Search".into()
        } else {
            format!("“{}”", self.query)
        };
        let key_width = theme::keycap("/").width();
        if usize::from(space) < key_width {
            return header.width;
        }
        // Keep the sort hit target and compact totals ahead of the applied query.
        let mut search_width = space.min(header.width / 2);
        if header.width < FULL_FILTER_COLUMNS {
            let totals = format!("  {} notes  {sum}w", self.results.len());
            let sort = theme::shortcuts(&[("r", "Edited ↓")]);
            let reserved =
                MIN_TITLE_COLUMNS + (totals.len() + sort.width()) as u16 + 2 * HEADER_GAP;
            search_width = search_width.min(header.width.saturating_sub(reserved));
        }
        let label_width = usize::from(search_width).saturating_sub(key_width + 1);
        let control = if label_width == 0 || (self.query.is_empty() && label_width < label.len()) {
            Line::from(theme::keycap("/"))
        } else {
            theme::shortcuts(&[("/", &truncate(&label, label_width))])
        };
        let width = control.width() as u16;
        let bounds = Rect::new(row.right() - width, row.y, width, row.height);
        self.draw_header_control(frame, bounds, '/', control);

        header.width - width - HEADER_GAP
    }

    fn draw_sort(&self, frame: &mut Frame, area: Rect, compact: bool) -> u16 {
        if self.typing()
            || self.behind.is_some()
            || self.pending.is_some()
            || self.catalog.warning.is_some()
        {
            return area.width;
        }

        let label = match (self.sort, compact) {
            (Sort::Edited, false) => "Recently edited ↓",
            (Sort::Added, false) => "Recently added ↓",
            (Sort::Edited, true) => "Edited ↓",
            (Sort::Added, true) => "Added ↓",
        };
        let control = theme::shortcuts(&[("r", label)]);
        let width = control.width() as u16;
        if area.width < MIN_TITLE_COLUMNS + HEADER_GAP + width {
            return area.width;
        }

        let hit = Rect::new(area.right() - width, area.y, width, 1);
        self.draw_header_control(frame, hit, 'r', control);
        area.width - width - HEADER_GAP
    }

    fn draw_filters(&self, frame: &mut Frame, area: Rect) {
        let kind = self.kind.label();
        let project_name = self
            .project
            .and_then(|id| self.catalog.projects.get(id))
            .map(super::project_filter_name);
        let project = match (self.project, project_name.as_deref()) {
            (None, _) => "All projects",
            (Some(_), None) => super::UNAVAILABLE_PROJECT,
            (_, Some(name)) => name,
        };
        let mut row = Rect {
            height: area.height.min(1),
            ..area
        };

        if self.behind.is_some() {
            let scope = format!("{kind}  |  {project}");
            frame.render_widget(
                Line::styled(
                    project_label(&scope, usize::from(row.width)),
                    theme::muted(),
                ),
                row,
            );
            return;
        }

        if row.width >= FULL_FILTER_COLUMNS {
            row.width = self.draw_sort(frame, row, false);
        }

        // Keep space for both filter values, especially when one hides every note.
        let narrow = row.width < 52;
        let gap = if narrow { 1 } else { HEADER_GAP };
        let filter = |key: &'static str, label: &str| {
            if self.typing() {
                Line::styled(label.to_owned(), theme::muted())
            } else if narrow {
                Line::from(vec![
                    Span::styled(key, theme::text().bg(theme::KEYCAP)),
                    Span::styled(format!(" {label}▾"), theme::active_tab(true)),
                ])
            } else {
                theme::subject_picker(key, label)
            }
        };
        let kind = match self.kind {
            Kind::All if row.width < 36 => "Types",
            Kind::Paper if row.width < 38 => "Papers",
            _ => kind,
        };
        let type_control = filter("t", kind);
        let type_width = row.width.min(type_control.width() as u16);
        let type_area = Rect {
            width: type_width,
            ..row
        };
        self.draw_header_control(frame, type_area, 't', type_control);

        let remaining = row.width.saturating_sub(type_width + 2 * gap);
        // Shorten the unfiltered subject label before truncating a chosen project's name.
        let compact = remaining < 38
            || (self.project.is_some()
                && filter("f", project).width() + filter("s", "All subjects").width()
                    > usize::from(remaining));
        let subject = Picker::subject_label(self.subjects.as_ref(), compact);
        let project = if compact && self.project.is_none() {
            "Projects"
        } else {
            project
        };
        let desired = filter("s", &subject).width() as u16;
        let project_control = filter("f", project);
        let project_reserve = (project_control.width() as u16).min(remaining / 2);
        let subject_width = desired.min(remaining - project_reserve);
        let project_width = (remaining - subject_width).min(project_control.width() as u16);
        let project_x = type_area.right() + gap;
        let project_area = Rect::new(project_x, row.y, project_width, row.height);

        if !self.can_choose_project() && !self.pristine() {
            frame.render_widget(Line::styled(project, theme::muted()), project_area);
        } else {
            let label_width = usize::from(project_width).saturating_sub(filter("f", "").width());
            let control = filter("f", &project_label(project, label_width));
            let hit = Rect {
                width: project_width.min(control.width() as u16),
                ..project_area
            };
            self.draw_header_control(frame, hit, 'f', control);
        }

        let subject_area = Rect::new(project_area.right() + gap, row.y, subject_width, row.height);
        let label_width = usize::from(subject_width).saturating_sub(filter("s", "").width());
        let control = filter("s", &truncate(&subject, label_width));
        self.draw_header_control(frame, subject_area, 's', control);
    }

    fn draw_preview(
        &self,
        frame: &mut Frame,
        area: Rect,
        layout: PreviewLayout,
        focused: bool,
        workspace: &Workspace,
    ) {
        self.preview_area.set(area);
        let mut preview = self.preview.borrow_mut();

        if let Mode::Edit { title, .. } = &self.mode {
            preview.hide();
            let body = layout.body(frame, area, title, focused);
            let from_list = self.mode.editing_from_list() && self.behind.is_none();
            self.editor.draw(
                frame,
                body,
                focused,
                None,
                workspace.editor_input_mode(),
                from_list,
            );
            self.editor
                .hover_page_links(frame, &workspace.hover.borrow());
        } else if let Some(entry) = self.selected().filter(|_| self.pending.is_none()) {
            let body = layout.body(frame, area, &entry.title, focused);
            preview.draw(frame, body, focused);
            if !matches!(self.mode, Mode::Search(_)) {
                preview.hover_links(frame, &workspace.hover.borrow());
            }
        } else {
            preview.hide();
        }
    }

    fn draw_list(
        &self,
        frame: &mut Frame,
        mut area: Rect,
        focused: bool,
        workspace: &Workspace,
    ) -> u16 {
        if self.pending.is_some() {
            self.scroll.borrow_mut().clear_geometry();
            draw_empty_state(frame, paper_list_heading(area), "Loading notes…");
            return 0;
        }

        let list_top = area.y;
        if let Some(warning) = &self.catalog.warning {
            frame.render_widget(
                Line::styled(warning.as_str(), theme::attention(true)),
                paper_list_heading(area),
            );
            area = below_header(area, 1);
        }

        if self.results.is_empty() {
            self.scroll.borrow_mut().clear_geometry();
            let message = if self.catalog.notes.is_empty() {
                "No notes yet"
            } else {
                "No matching notes"
            };
            draw_empty_state(frame, paper_list_heading(area), message);
            return 0;
        }

        if area.is_empty() {
            self.scroll.borrow_mut().clear_geometry();
            return 0;
        }
        let now = local(OffsetDateTime::now_utc());
        let timestamp = |index: usize| {
            self.sort
                .timestamp(&self.catalog.notes[self.results[index]])
        };
        let gap = u16::from(area.height > ENTRY_ROWS * 2);
        let heading = |index: usize| {
            let label = section(timestamp(index), now);
            let first = index == 0 || section(timestamp(index - 1), now) != label;
            if area.height < ENTRY_ROWS * 2 || !first {
                return None;
            }

            // Reuse the previous note's gap when it already separates Today from the list above.
            let before = u16::from(label == "TODAY" && (index == 0 || gap == 0));
            Some((label, before))
        };

        let heading_rows =
            |index| heading(index).map_or(0, |(_, before)| before + DATE_HEADING_ROWS);
        let row_height = MIN_LIST_ROWS.min(area.height);
        let heights = (0..self.results.len())
            .map(|index| usize::from(heading_rows(index) + row_height + gap));
        let rows = ListRows::with_trailing_gap(heights, area.height, usize::from(gap));
        let body = rows.body(area);
        let mut scroll = self.scroll.borrow_mut();
        let window = scroll.visible(&rows, Some(self.selected));

        let left = paper_list_heading(body).x;
        let query = self.query.to_lowercase();
        let mut y = body.y;
        for index in window.clone() {
            if let Some((label, before)) = heading(index) {
                y += before;
                let header = Rect::new(left, y, body.right() - left, 1);
                let mut line = Line::styled(format!("{label}  "), theme::muted());
                let rule = "─".repeat(usize::from(header.width).saturating_sub(line.width()));
                line.push_span(Span::styled(rule, theme::DIVIDER));
                frame.render_widget(line, header);
                y += DATE_HEADING_ROWS;
            }

            let bounds = Rect::new(left, y, body.right() - left, row_height);
            self.hits.borrow_mut().push((bounds, index));

            let selection = row::Selection::new(index == self.selected, focused);
            selection.draw(frame, bounds);

            let entry = &self.catalog.notes[self.results[index]];
            let content = Rect::new(body.x, y, body.width, row_height);
            let date = date_label(timestamp(index), now);
            entry.draw(frame, content, selection, &query, &date);
            y += row_height + gap;

            if !workspace.overlay_open() {
                workspace.hover.borrow().paint_row(frame, bounds);
            }
        }
        scroll.draw(frame, area, rows, window.start, focused);

        // Anchor the preview to the list's initial alignment while the notes scroll.
        area.y - list_top + heading_rows(0)
    }
}

enum PreviewLayout {
    Split { inset: u16 },
    Standalone,
}

impl PreviewLayout {
    fn body(self, frame: &mut Frame, area: Rect, title: &str, focused: bool) -> Rect {
        if let Self::Split { inset } = self {
            return paper_list_heading(below_header(area, inset));
        }
        if area.height <= 1 {
            return paper_list_heading(area);
        }

        let title_area = paper_list_heading(area);
        let title = truncate(title, usize::from(title_area.width));
        frame.render_widget(
            Line::styled(title, theme::page_title(focused)),
            Rect {
                height: 1,
                ..title_area
            },
        );

        paper_list_heading(paper_list_body(area, 1))
    }
}

fn section(at: Option<OffsetDateTime>, now: OffsetDateTime) -> &'static str {
    let Some(at) = at else {
        return "DATE UNKNOWN";
    };

    if at.date() == now.date() {
        "TODAY"
    } else if at.date() > now.date() {
        "UPCOMING"
    } else if (now.date() - at.date()).whole_days()
        <= i64::from(now.weekday().number_days_from_monday())
    {
        "THIS WEEK"
    } else {
        "OLDER"
    }
}

fn date_label(at: Option<OffsetDateTime>, now: OffsetDateTime) -> String {
    let Some(at) = at else {
        return "Unknown".into();
    };

    if at.date() == now.date() && at <= now {
        let elapsed = now - at;
        return match elapsed.whole_minutes() {
            0 => "now".into(),
            minutes @ 1..60 => format!("{minutes}m ago"),
            _ => format!("{}h ago", elapsed.whole_hours()),
        };
    }

    let month = at.month().to_string();
    let date = format!("{} {}", &month[..3], at.day());
    if now.year() == at.year() {
        date
    } else {
        format!("{date}, {}", at.year())
    }
}

fn words(count: usize) -> String {
    let mut digits = count.to_string();
    let mut index = digits.len();
    while index > 3 {
        index -= 3;
        digits.insert(index, ',');
    }

    let noun = if count == 1 { "word" } else { "words" };
    format!("{digits} {noun}")
}

impl Entry {
    fn draw(
        &self,
        frame: &mut Frame,
        area: Rect,
        selection: row::Selection,
        query: &str,
        date: &str,
    ) {
        let inset = row::CONTENT_INSET.min(area.width.saturating_sub(1));
        let width = usize::from((area.width - inset).saturating_sub(theme::PANEL_PADDING));
        let (icon, portable, color) = match self.source {
            Source::Paper(_) | Source::Draft(..) => ("", "▤", theme::LAVENDER),
            Source::Notebook(_) => ("", "◫", theme::TEAL),
        };
        let glyph = if ghostty_icons_available() {
            icon
        } else {
            portable
        };
        let mut content = Rect::new(area.x + inset, area.y, width as u16, area.height);
        if width >= 16 {
            frame.render_widget(Span::styled(glyph, color), content);
            content.x += 2;
            content.width -= 2;
        }

        let width = usize::from(content.width);
        let mut lines = content.rows();
        if let Some(title) = lines.next() {
            let minimum_title = if date.len() > 8 { 14 } else { 10 };
            let show_date = width >= date.len() + DATE_GAP + minimum_title;
            let title_width = if show_date {
                width - date.len() - DATE_GAP
            } else {
                width
            };
            let text = match self.source {
                Source::Notebook(_) => project_label(&self.title, title_width),
                Source::Paper(_) | Source::Draft(..) => truncate(&self.title, title_width),
            };
            frame.render_widget(Line::styled(text, selection.title()), title);
            if show_date {
                frame.render_widget(
                    Line::from(Span::styled(date, theme::METADATA)).right_aligned(),
                    title,
                );
            }
        }

        if let Some(excerpt) = lines.next() {
            frame.render_widget(self.excerpt(query, width), excerpt);
        }

        if let Some(metadata) = lines.next() {
            frame.render_widget(self.metadata_line(width, color), metadata);
        }
    }

    fn metadata_line(&self, width: usize, color: ratatui::style::Color) -> Line<'static> {
        let (label, short, tiny) = match self.source {
            Source::Draft(..) => ("Recovered draft", "Draft", "Draft"),
            Source::Paper(_) => ("Paper", "Paper", "Paper"),
            Source::Notebook(_) => ("Project notebook", "Notebook", "Proj"),
        };
        let full = format!("  {}", words(self.words));
        let brief = format!(" {}w", self.words);
        let options = [
            (label, &full),
            (short, &full),
            (short, &brief),
            (tiny, &brief),
        ];

        for (name, stats) in options {
            if name.len() + stats.len() <= width {
                return Line::from(vec![
                    Span::styled(name, color),
                    Span::styled(stats.to_owned(), theme::METADATA),
                ]);
            }
        }

        Line::styled(truncate(short, width), color)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::{Duration, UtcOffset};

    #[test]
    fn all_notes_uses_local_midnight_and_monday_even_across_years() {
        let west = UtcOffset::from_hms(-5, 0, 0).unwrap();
        let thursday = OffsetDateTime::UNIX_EPOCH.replace_offset(west);
        let now = thursday + Duration::hours(4);
        let yesterday = thursday - Duration::minutes(1);

        assert_eq!(section(Some(thursday), now), "TODAY");
        assert_eq!(section(Some(yesterday), now), "THIS WEEK");
        assert_eq!(date_label(Some(yesterday), now), "Dec 31, 1969");
        let monday = thursday - Duration::days(3);
        assert_eq!(section(Some(monday), now), "THIS WEEK");
        assert_eq!(section(Some(monday - Duration::seconds(1)), now), "OLDER");
        assert_eq!(
            date_label(Some(now - Duration::minutes(14)), now),
            "14m ago"
        );
        assert_eq!(date_label(Some(now - Duration::hours(3)), now), "3h ago");
        assert_eq!(words(1_234_567), "1,234,567 words");
    }
}
