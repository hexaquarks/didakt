use std::cell::{Cell, RefCell};
use std::io;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, mpsc};

use crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::{
    Frame,
    layout::{Constraint, Position, Rect},
    style::Style,
    text::Line,
    widgets::{Block, Clear, Paragraph, Wrap},
};
use ratatui_textarea::TextArea;

use super::{Job, Notices, Operation, Outcome, Plan, Progress, Report};
use crate::scrollbar::{ListRows, ListScroll, Scroll};
use crate::theme;
use crate::workspace::{
    Workspace,
    library::Dashboard,
    library_worker::Request,
    projects::dialog::{edit_field, field, place_caret, value},
    text::align_caret,
    view,
};

pub(in crate::workspace) struct Dialog {
    path: TextArea<'static>,
    step: Step,
    error: Option<String>,
    targets: Cell<Targets>,
    scroll: Cell<usize>,
    limit: Cell<usize>,
    page: Cell<usize>,
    scrollbar: RefCell<ListScroll>,
}

#[derive(Default, Clone, Copy)]
struct Targets {
    path: Rect,
    first_column: usize,
    submit: Rect,
    back: Rect,
}

enum Step {
    Path,
    Running {
        importing: bool,
        progress: Arc<Progress>,
        result: mpsc::Receiver<io::Result<Outcome>>,
        completed: usize,
    },
    Review(Plan),
    Finished(Report),
}

impl Drop for Dialog {
    fn drop(&mut self) {
        if let Step::Running { progress, .. } = &self.step {
            progress.stopped.store(true, Ordering::Relaxed);
        }
    }
}

impl Workspace {
    pub(in crate::workspace) fn poll_zotero(&mut self) -> bool {
        let Some(dialog) = self.zotero.as_deref_mut() else {
            return false;
        };
        let Step::Running {
            progress,
            importing,
            result,
            completed,
        } = &mut dialog.step
        else {
            return false;
        };
        let importing = *importing;
        let outcome = match result.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => {
                let count = progress.completed.load(Ordering::Relaxed);
                return std::mem::replace(completed, count) != count;
            }
            Err(mpsc::TryRecvError::Disconnected) => Err(io::Error::other(
                "Library unavailable. Reopen Didakt and retry",
            )),
        };

        dialog.reset_view();
        dialog.step = match outcome {
            Ok(Outcome::Reviewed(plan)) => Step::Review(plan),
            Ok(Outcome::Finished(report)) => Step::Finished(report),
            Err(error) => {
                dialog.error = Some(error.to_string());
                Step::Path
            }
        };
        if importing {
            self.dashboard.refresh();
            self.dashboard.refresh_note_summaries();
            self.refresh_projects();
        }
        true
    }
}

impl Dialog {
    pub(in crate::workspace) fn new() -> Self {
        Self {
            path: field(""),
            step: Step::Path,
            error: None,
            targets: Cell::default(),
            scroll: Cell::default(),
            limit: Cell::default(),
            page: Cell::default(),
            scrollbar: RefCell::default(),
        }
    }

    fn reset_view(&mut self) {
        self.targets.set(Targets::default());
        self.scroll.set(0);
        self.limit.set(0);
        self.scrollbar.get_mut().cancel_drag();
        self.error = None;
    }

    fn back(&mut self) -> bool {
        match &self.step {
            Step::Path | Step::Finished(_) => return true,
            Step::Review(_) => {
                self.step = Step::Path;
                self.reset_view();
            }
            Step::Running { progress, .. } => progress.stopped.store(true, Ordering::Relaxed),
        }
        false
    }

    fn submit(&mut self, dashboard: &Dashboard) -> bool {
        if self.targets.get().submit.is_empty() {
            return false;
        }
        let operation = match std::mem::replace(&mut self.step, Step::Path) {
            Step::Finished(_) => return true,
            Step::Review(plan) => Operation::Import(plan),
            Step::Path => {
                let mut path = PathBuf::from(value(&self.path));
                if path.as_os_str().is_empty() {
                    self.error = Some("Enter a Zotero RDF file path".into());
                    return false;
                }
                if let Ok(relative) = path.strip_prefix("~")
                    && let Some(home) = std::env::home_dir()
                {
                    path = home.join(relative);
                }
                Operation::Review(path)
            }
            running @ Step::Running { .. } => {
                self.step = running;
                return false;
            }
        };

        self.reset_view();
        let (reply, result) = mpsc::channel();
        let progress = Arc::new(Progress::default());
        self.step = Step::Running {
            importing: matches!(operation, Operation::Import(_)),
            progress: progress.clone(),
            result,
            completed: 0,
        };
        dashboard.send(Request::Zotero(Box::new(Job {
            operation,
            progress,
            reply,
        })));
        false
    }

    pub(in crate::workspace) fn paste(&mut self, text: &str) -> bool {
        if !matches!(self.step, Step::Path) {
            return false;
        }
        if text.contains(char::is_control) {
            self.error = Some("Use a single path without control characters".into());
            return true;
        }

        self.error = None;
        let inserted = self.path.insert_str(text);
        align_caret(&mut self.path);
        inserted
    }

    fn edit_path(&mut self, key: KeyEvent) {
        edit_field(&mut self.path, key);
        // Removing a separator can join the characters on either side into one glyph.
        align_caret(&mut self.path);
    }

    pub(in crate::workspace) fn key(&mut self, key: KeyEvent, dashboard: &Dashboard) -> bool {
        if key.kind == KeyEventKind::Press && key.modifiers.is_empty() {
            match (&self.step, key.code) {
                (_, KeyCode::Esc) => return self.back(),
                (Step::Review(_), KeyCode::Char('y'))
                | (Step::Path | Step::Finished(_), KeyCode::Enter) => {
                    return self.submit(dashboard);
                }
                _ => {}
            }
        }
        if matches!(self.step, Step::Path) {
            self.error = None;
            if key.code == KeyCode::Char('a') && key.modifiers == KeyModifiers::CONTROL {
                self.path.select_all();
            } else {
                self.edit_path(key);
            }
            return false;
        }

        self.scrollbar.get_mut().cancel_drag();
        let start = self.scroll.get();
        let next = match key.code {
            KeyCode::Up | KeyCode::Char('k') => start.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => start + 1,
            KeyCode::PageUp => start.saturating_sub(self.page.get()),
            KeyCode::PageDown => start + self.page.get(),
            KeyCode::Home => 0,
            KeyCode::End => self.limit.get(),
            _ => return false,
        };
        self.scroll.set(next.min(self.limit.get()));
        false
    }

    pub(in crate::workspace) fn mouse(&mut self, mouse: MouseEvent, dashboard: &Dashboard) -> bool {
        if let Some(scroll) = self.scrollbar.get_mut().mouse(mouse) {
            if let Scroll::To(window) = scroll {
                self.scroll.set(window.start);
            }
            return false;
        }
        let point = Position::new(mouse.column, mouse.row);
        let targets = self.targets.get();
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                if targets.back.contains(point) {
                    return self.back();
                }
                if targets.submit.contains(point) {
                    return self.submit(dashboard);
                }
                if targets.path.contains(point) {
                    place_caret(&mut self.path, targets.path, point, targets.first_column);
                }
            }
            MouseEventKind::ScrollUp => self.scroll.set(self.scroll.get().saturating_sub(3)),
            MouseEventKind::ScrollDown => self
                .scroll
                .set((self.scroll.get() + 3).min(self.limit.get())),
            _ => {}
        }
        false
    }

    pub(in crate::workspace) fn hover(&self, frame: &mut Frame, hover: &theme::Hover) {
        let targets = self.targets.get();
        hover.paint_all(frame, [targets.submit, targets.back]);
    }

    pub(in crate::workspace) fn draw(&self, frame: &mut Frame) {
        let (title, height) = match &self.step {
            Step::Path => (" Import from Zotero ", 10),
            Step::Running {
                importing: false, ..
            } => (" Reviewing Zotero export ", 7),
            Step::Running { .. } => (" Importing from Zotero ", 7),
            Step::Review(_) => (" Review Zotero import ", 21),
            Step::Finished(report) if report.stopped => (" Import stopped ", 14),
            Step::Finished(report) if report.failed > 0 => (" Partial import ", 16),
            Step::Finished(_) => (" Import complete ", 14),
        };
        let area = frame
            .area()
            .centered(Constraint::Length(72), Constraint::Length(height));
        let block = Block::bordered()
            .border_style(theme::focus_rail(true))
            .style(theme::dialog())
            .title(Line::styled(title, theme::dialog_title()));
        frame.render_widget(Clear, area);
        frame.render_widget(block, area);

        let [body, rule, footer] = view::shortcut_rows(view::dialog_content(area), 1, 3);
        let mut targets = Targets::default();
        if body.width < 24 || body.height < 3 {
            frame.render_widget("Enlarge window", body);
            self.targets.set(targets);
            return;
        }

        view::draw_footer_rule(frame, rule);
        let mut x = footer.x;
        let mut button = |frame: &mut Frame, key: &str, label: &str| {
            let line = if matches!(self.step, Step::Review(_)) && key == "y" {
                theme::keycap_action(key, label, theme::primary_action())
            } else {
                theme::shortcuts(&[(key, label)])
            };
            let width = line.width() as u16;
            if width > footer.right().saturating_sub(x) {
                return Rect::default();
            }
            let area = Rect::new(x, footer.y, width, footer.height);
            frame.render_widget(line, area);
            x = area.right().saturating_add(2);
            area
        };
        match &self.step {
            Step::Path => {
                frame.render_widget(Line::styled("Zotero RDF file", theme::title(true)), body);
                let gap = if body.height >= 5 { 2 } else { 1 };
                targets.path = body.rows().nth(gap).unwrap_or_default();
                targets.first_column =
                    crate::workspace::text::draw_single_line(frame, targets.path, &self.path);
                let feedback = view::below_header(body, gap as u16 + 1);
                let message = match &self.error {
                    Some(error) => Line::styled(error, theme::attention(true)),
                    None => Line::styled(
                        "Include Export Notes for notes and Export Files for PDFs. Keep files/ beside the RDF.",
                        theme::muted(),
                    ),
                };
                frame.render_widget(Paragraph::new(message).wrap(Wrap { trim: false }), feedback);
                targets.submit = button(frame, "Enter", "Review");
                targets.back = button(frame, "Esc", "Cancel");
            }
            Step::Running {
                progress,
                completed,
                importing,
                ..
            } => {
                let status = if progress.stopped.load(Ordering::Relaxed) {
                    "Stopping…".to_owned()
                } else if *importing {
                    format!("Processed {completed} papers and Projects")
                } else {
                    format!("Checked {completed} Zotero items")
                };
                frame.render_widget(Line::styled(status, theme::title(true)), body);
                targets.back = button(frame, "Esc", "Stop");
            }
            Step::Review(plan) => {
                self.draw_summary(frame, body, plan.summary(body.width), &plan.notices);
                targets.back = button(frame, "Esc", "Back");
                targets.submit = button(frame, "y", "Import");
            }
            Step::Finished(report) => {
                self.draw_summary(frame, body, report.summary(body.width), &report.notices);
                targets.submit = button(frame, "Enter", "Close");
            }
        }
        self.targets.set(targets);
    }

    fn draw_summary(&self, frame: &mut Frame, area: Rect, summary: Summary, notices: &Notices) {
        let mut text = summary;
        if !notices.lines.is_empty() {
            text.push((String::new(), theme::dialog()));
            let total = notices.lines.len() + notices.omitted;
            text.push((format!("Notices  {total}"), theme::attention(true).bold()));
            text.push((String::new(), theme::dialog()));
            text.extend(
                notices
                    .lines
                    .iter()
                    .map(|line| (line.clone(), theme::dialog())),
            );
        }
        if notices.omitted > 0 {
            text.push((
                format!(
                    "{} more notices. Review a smaller export for details.",
                    notices.omitted
                ),
                theme::muted(),
            ));
        }
        let wrap = |width: u16| {
            let mut lines = Vec::new();
            for (message, style) in &text {
                for line in textwrap::wrap(message, usize::from(width.max(1))) {
                    lines.push(Line::styled(line, *style));
                }
            }
            lines
        };
        let mut lines = wrap(area.width);
        let body = ListRows::single_lines(lines.len(), area.height).body(area);
        if body.width != area.width {
            lines = wrap(body.width);
        }

        let rows = ListRows::single_lines(lines.len(), area.height);
        let page = usize::from(area.height);
        self.page.set(page);
        self.limit.set(lines.len().saturating_sub(page));
        let start = self.scroll.get().min(self.limit.get());
        self.scroll.set(start);
        let visible: Vec<_> = lines.into_iter().skip(start).take(page).collect();
        frame.render_widget(Paragraph::new(visible), body);
        self.scrollbar
            .borrow_mut()
            .draw(frame, area, rows, start, true);
    }
}

type Summary = Vec<(String, Style)>;

fn counts(width: u16, added: &str, papers: (usize, usize), projects: (usize, usize)) -> Summary {
    let rows = [("Saved papers", papers), ("Projects", projects)];
    let mut summary = Vec::new();
    if width >= 40 {
        summary.push((
            format!("{:14}{added:>9}{:>13}", "In Didakt", "Unchanged"),
            theme::dialog_title().bold(),
        ));
        for (label, (new, kept)) in rows {
            summary.push((format!("{label:14}{new:>9}{kept:>13}"), theme::title(true)));
        }
    } else {
        for (label, (new, kept)) in rows {
            summary.push((label.to_owned(), theme::dialog_title().bold()));
            summary.push((format!("{added}  {new}"), theme::dialog()));
            summary.push((format!("Unchanged  {kept}"), theme::dialog()));
        }
    }
    summary
}

impl Plan {
    fn summary(&self, width: u16) -> Summary {
        let copies = self.editions.iter().filter(|e| e.id.has_pdf()).count();
        let records = self.editions.len() - copies;
        let notes = self.editions.iter().filter(|e| !e.notes.is_empty()).count();
        let new = self.editions.len() - self.existing;
        let projects = self.collections.len() - self.matching_projects - self.conflicts;
        let items = if self.items == 1 { "item" } else { "items" };

        let mut text = vec![(
            format!("{}    {} Zotero {items}", self.source, self.items),
            theme::title(true),
        )];
        text.extend(counts(
            width,
            "New",
            (new, self.existing),
            (projects, self.matching_projects),
        ));
        if self.conflicts > 0 {
            text.push((
                format!("Project conflicts  {}", self.conflicts),
                theme::attention(true),
            ));
        }

        text.push((String::new(), theme::dialog()));
        let details = [
            format!("{copies} with PDF"),
            format!("{records} metadata only"),
            format!("{notes} with notes/tags"),
        ];
        let row = details.join("   ");
        let available = usize::from(width.saturating_sub(2));
        if row.len() <= available {
            text.push((row, theme::dialog()));
        } else {
            text.extend(details.map(|detail| (detail, theme::dialog())));
        }
        text.push((String::new(), theme::dialog()));
        text.push(("Collections     → Projects".into(), theme::dialog()));
        text.push(("Notes and tags  → Plain text".into(), theme::dialog()));
        text.push((
            "Paper details   → Citation fields and abstracts".into(),
            theme::dialog(),
        ));
        text.push((
            "Excluded          Annotations and sync".into(),
            theme::dialog(),
        ));
        text
    }
}

impl Report {
    fn summary(&self, width: u16) -> Summary {
        let mut text = counts(
            width,
            "Added",
            (self.saved, self.existing),
            (self.projects, self.kept_projects),
        );
        let notes = if width >= 40 {
            format!("{:14}{:>9}", "Notes", self.notes)
        } else {
            format!("Notes added  {}", self.notes)
        };
        text.push((notes, theme::title(true)));
        if self.failed > 0 {
            text.push((format!("{} failed", self.failed), theme::attention(true)));
        }
        if self.stopped || self.failed > 0 {
            text.push((
                "Saved changes kept. Import again to retry.".into(),
                theme::attention(true),
            ));
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deleting_a_separator_keeps_the_caret_after_the_joined_glyph() {
        for (path, glyph) in [("🇨X🇦.rdf", "🇨🇦"), ("👩‍X🔬.rdf", "👩‍🔬")] {
            let mut dialog = Dialog::new();
            assert!(dialog.paste(path));
            for key in [KeyCode::Home, KeyCode::Right, KeyCode::Delete] {
                dialog.edit_path(key.into());
            }

            assert_eq!(value(&dialog.path), format!("{glyph}.rdf"));
            assert_eq!(dialog.path.cursor().1, glyph.chars().count());
            dialog.edit_path(KeyCode::Backspace.into());
            assert_eq!(value(&dialog.path), ".rdf");
        }
    }

    #[test]
    fn click_position_follows_a_scrolled_unicode_export_path_after_resize() {
        use ratatui::{Terminal, backend::TestBackend};

        let mut dialog = Dialog::new();
        let path = format!("/{}光/e\u{301}tude.rdf", "文献".repeat(12));
        assert!(dialog.paste(&path));
        for width in [38, 100] {
            let mut terminal = Terminal::new(TestBackend::new(width, 22)).unwrap();
            terminal.draw(|frame| dialog.draw(frame)).unwrap();
            let targets = dialog.targets.get();
            assert_eq!(targets.first_column > 0, width == 38);

            let offset = Line::raw(path.strip_suffix(".rdf").unwrap()).width();
            let x = targets.path.x + (offset - targets.first_column) as u16;
            let point = Position::new(x, targets.path.y);
            place_caret(&mut dialog.path, targets.path, point, targets.first_column);
            assert_eq!(dialog.path.cursor().1, path.chars().count() - 4);
        }
    }

    #[test]
    fn receipt_keeps_counts_under_their_headings_and_stacks_on_narrow_screens() {
        let report = Report {
            saved: 12,
            existing: 2345,
            projects: 3,
            kept_projects: 42,
            notes: 9,
            ..Report::default()
        };
        let table = report.summary(52);
        let added = table[0].0.find("Added").unwrap() + "Added".len();
        for (row, count) in table[1..].iter().zip(["12", "3", "9"]) {
            assert!(row.0[..added].ends_with(count));
        }
        assert!(table[1].0.ends_with("2345"));
        assert!(table[2].0.ends_with("42"));

        let compact = report.summary(32);
        assert_eq!(compact[1].0, "Added  12");
        assert_eq!(compact[2].0, "Unchanged  2345");
        assert_eq!(compact[4].0, "Added  3");
        assert_eq!(compact[5].0, "Unchanged  42");
        assert_eq!(compact[6].0, "Notes added  9");
    }
}

#[cfg(test)]
mod interaction;
