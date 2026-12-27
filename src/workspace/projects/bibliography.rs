mod completion;
mod destination;
mod file;
mod save_as;
mod selection;

use save_as::{Focus, SaveAs};
use selection::Selection;

use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
};

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{
    Frame,
    layout::{Constraint, Position, Rect},
    text::Line,
    widgets::{Paragraph, Wrap},
};

use crate::{
    citation::{CitationStyle, format_ris, format_set},
    paper::Paper,
    projects::ProjectId,
    theme,
    workspace::{
        Workspace,
        activity::{Action, Event, Recorder, Target},
        notes::NoteExport,
        view,
    },
};

use super::{
    dialog::{edit_field, field, value},
    list::Cursor,
};

const WIDTH: u16 = 68;
const HEIGHT: u16 = 12;
const FORM_HEIGHT: u16 = 18;

enum Step {
    Papers,
    Format,
    Path,
    Replace(file::ExistingFile),
    Saved,
}

#[derive(Clone, Copy, Default)]
struct Targets {
    list_hidden: bool,
    toggle: Rect,
    back: Rect,
    submit: Rect,
    folder: Rect,
    filename: Rect,
    menu: Rect,
    menu_hidden: bool,
    path_hidden: bool,
}

pub(in crate::workspace) struct ExportDialog {
    papers: Vec<Paper>,
    unresolved: usize,
    name: String,
    markdown: Option<NoteExport>,
    step: Step,
    selection: Option<Selection>,
    formats: Cursor<ExportFormat>,
    recorder: Recorder,
    storage: destination::Storage,
    form: SaveAs,
    error: Option<String>,
    targets: Cell<Targets>,
}

impl Workspace {
    pub(super) fn export_project(&mut self, id: ProjectId) {
        let Some(project) = self
            .project_ui
            .projects()
            .get(id)
            .filter(|project| !project.is_archived())
        else {
            return;
        };

        let mut saved: HashMap<_, _> = self
            .dashboard
            .saved()
            .entries()
            .iter()
            .map(|record| (&record.paper.id, &record.paper))
            .collect();

        let mut papers = Vec::new();
        let mut unresolved = 0;
        for member in project.papers() {
            if let Some(paper) = saved.remove(member) {
                papers.push(paper.clone());
            } else {
                unresolved += 1;
            }
        }

        let name = project.name().to_owned();
        self.open_bibliography(papers, unresolved, &name);
        if let Some(dialog) = &mut self.export_dialog {
            dialog.select_project_papers();
        }
    }

    pub(in crate::workspace) fn export_note(&mut self) {
        let note = if self.notebook_screen() {
            self.notebook.export_text()
        } else if self.notes_screen() {
            self.library_directory
                .as_deref()
                .and_then(|library| self.all_notes.export_text(library))
        } else {
            self.notes.export_text()
        };

        if let Some(note) = note {
            self.graphics.get_mut().set_occluded(true);
            self.open_export(ExportDialog::note(note));
        }
    }

    pub(in crate::workspace) fn open_bibliography(
        &mut self,
        papers: Vec<Paper>,
        unresolved: usize,
        name: &str,
    ) {
        self.open_export(ExportDialog::new(papers, unresolved, name));
    }

    fn open_export(&mut self, mut dialog: ExportDialog) {
        dialog.recorder = self.activity.recorder.clone();
        dialog.storage.library = self.library_directory.clone();
        dialog.storage.pdf_cache = self
            .pdf_loads
            .as_ref()
            .map(|loads| loads.cache().directory().to_owned());
        self.export_dialog = Some(Box::new(dialog));
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ExportFormat {
    Citation(CitationStyle),
    Ris,
}

impl ExportFormat {
    fn extension(self) -> &'static str {
        match self {
            Self::Citation(CitationStyle::Bibtex) => "bib",
            Self::Citation(_) => "txt",
            Self::Ris => "ris",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Citation(style) => style.label(),
            Self::Ris => "RIS",
        }
    }

    fn render(self, papers: &[&Paper]) -> String {
        match self {
            Self::Citation(style) => format_set(papers, style),
            Self::Ris => format_ris(papers),
        }
    }
}

fn formats() -> Vec<(ExportFormat, Line<'static>)> {
    let mut options = CitationStyle::ALL.map(ExportFormat::Citation);
    options.sort_by_key(|option| *option != ExportFormat::Citation(CitationStyle::Bibtex));

    options
        .into_iter()
        .chain([ExportFormat::Ris])
        .map(|option| {
            let label = format!("{}  .{}", option.label(), option.extension());
            (option, Line::raw(label))
        })
        .collect()
}

fn filename(name: &str, fallback: &str, extension: &str) -> String {
    let stem = name
        .split(|character: char| !character.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join("-")
        .to_lowercase();
    let stem = if stem.is_empty() { fallback } else { &stem };
    format!("{stem}.{extension}")
}

impl ExportDialog {
    fn new(mut papers: Vec<Paper>, unresolved: usize, name: &str) -> Self {
        let mut seen = HashSet::new();
        papers.retain(|paper| seen.insert(paper.id.clone()));

        Self {
            papers,
            unresolved,
            name: name.to_owned(),
            markdown: None,
            step: Step::Format,
            selection: None,
            formats: Cursor::default(),
            recorder: Recorder::default(),
            storage: destination::Storage::default(),
            form: SaveAs::new(""),
            error: None,
            targets: Cell::default(),
        }
    }

    fn note(note: NoteExport) -> Self {
        let name = &note.title;
        let mut dialog = Self::new(Vec::new(), 0, name);
        dialog.form = SaveAs::new(&filename(name, "notes", "md"));
        dialog.markdown = Some(note);
        dialog.step = Step::Path;
        dialog
    }

    fn empty(&self) -> bool {
        match &self.markdown {
            Some(note) => note.text.trim().is_empty(),
            None => self.papers.is_empty(),
        }
    }

    fn select_project_papers(&mut self) {
        self.selection = Some(Selection::default());
        self.step = Step::Papers;
    }

    fn format(&self) -> ExportFormat {
        self.formats
            .selected(&formats())
            .copied()
            .unwrap_or(ExportFormat::Citation(CitationStyle::Bibtex))
    }

    fn back(&mut self) -> bool {
        self.targets.set(Targets::default());
        self.error = None;
        self.step = match self.step {
            Step::Format if self.selection.is_some() => Step::Papers,
            Step::Papers | Step::Format | Step::Saved => return true,
            Step::Path if self.markdown.is_some() => return true,
            Step::Path => Step::Format,
            Step::Replace(_) => Step::Path,
        };
        false
    }

    fn submit(&mut self) -> bool {
        self.targets.set(Targets::default());
        if self.empty() {
            return true;
        }

        match &self.step {
            Step::Papers => self.step = Step::Format,
            Step::Format => {
                let extension = self.format().extension();
                self.form = SaveAs::new(&filename(&self.name, "bibliography", extension));
                self.step = Step::Path;
            }
            Step::Path | Step::Replace(_) => self.save(),
            Step::Saved => return true,
        }
        false
    }

    fn save(&mut self) {
        let path = match self.form.destination() {
            Ok(path) => path,
            Err(message) => {
                self.error = Some(message.into());
                return;
            }
        };

        let confirmed = match &self.step {
            Step::Replace(existing) => Some(existing),
            _ => None,
        };

        let result = if let Some(markdown) = &self.markdown {
            let extension = path.extension().and_then(|ext| ext.to_str());
            if !extension.is_some_and(|ext| ext.eq_ignore_ascii_case("md")) {
                self.error = Some("Choose a .md file".into());
                return;
            }

            if file::is_source(&path, &markdown.source) {
                self.error = Some("Choose a different file".into());
                self.step = Step::Path;
                return;
            }

            file::save(&self.storage, &path, &markdown.text, confirmed)
        } else {
            file::save(&self.storage, &path, &self.bibliography_text(), confirmed)
        };

        self.error = None;
        self.step = match result {
            Ok(file::SaveOutcome::Replace(existing)) => Step::Replace(existing),
            Ok(file::SaveOutcome::Saved(destination)) => {
                self.recorder.record(Event::new(
                    Action::Exported,
                    Target::ExportFile,
                    &destination.to_string_lossy(),
                ));
                Step::Saved
            }
            Err(error) => {
                self.error = Some(format!("Could not save: {error}"));
                Step::Path
            }
        };
    }

    fn bibliography_text(&self) -> String {
        let papers = self
            .papers
            .iter()
            .filter(|paper| {
                self.selection
                    .as_ref()
                    .is_none_or(|selection| selection.includes(paper))
            })
            .collect::<Vec<_>>();
        format!("{}\n", self.format().render(&papers).trim_end())
    }

    fn draw_destination(&self, frame: &mut Frame, area: Rect) -> bool {
        let Ok(path) = self.form.destination() else {
            return false;
        };
        if area.is_empty() {
            return false;
        }

        let rows = usize::from(area.height);
        let wrap = Wrap { trim: false };
        let destination = Paragraph::new(path.display().to_string()).wrap(wrap);
        if destination.line_count(area.width) <= rows {
            frame.render_widget(destination, area);
            return true;
        }

        // Scrolling the wrapped path can leave just the last character of the filename.
        let name = value(&self.form.filename);
        if let Some(folder) = path.parent().and_then(|parent| parent.file_name()) {
            let preview = format!("…/{}/{name}", folder.to_string_lossy());
            let with_folder = Paragraph::new(preview).wrap(wrap);
            if with_folder.line_count(area.width) <= rows {
                frame.render_widget(with_folder, area);
                return true;
            }
        }

        let shortened = Paragraph::new(format!("…/{name}")).wrap(wrap);
        if shortened.line_count(area.width) <= rows {
            frame.render_widget(shortened, area);
            return true;
        }

        let filename = Paragraph::new(name).wrap(wrap);
        let fits = filename.line_count(area.width) <= rows;
        frame.render_widget(filename, area);
        fits
    }

    pub(in crate::workspace) fn paste(&mut self, text: &str) -> bool {
        if self.empty() || !matches!(self.step, Step::Path) {
            return false;
        }
        if text.chars().any(char::is_control) {
            self.error = Some("Enter a single file path".into());
            return true;
        }

        self.error = None;
        self.paste_field(text)
    }

    pub(in crate::workspace) fn key(&mut self, key: KeyEvent) -> bool {
        if matches!(self.step, Step::Path) && !self.empty() {
            return self.path_key(key);
        }
        if key.code == KeyCode::Esc {
            return self.back();
        }
        if self.targets.get().list_hidden && matches!(key.code, KeyCode::Enter | KeyCode::Char(' '))
        {
            return false;
        }
        if key.kind == KeyEventKind::Press && key.modifiers.is_empty() {
            match (&self.step, key.code) {
                (Step::Replace(_), KeyCode::Char('y')) => {
                    return !self.targets.get().submit.is_empty() && self.submit();
                }
                (Step::Replace(_), KeyCode::Enter | KeyCode::Char('n')) => return self.back(),
                (_, KeyCode::Enter) => return self.submit(),
                _ => {}
            }
        }

        match self.step {
            Step::Papers => {
                if let Some(selection) = &mut self.selection {
                    selection.key(key.code, &self.papers);
                }
            }
            Step::Format => self.formats.select_key(key.code, &formats()),
            _ => {}
        }
        false
    }

    pub(in crate::workspace) fn mouse(&mut self, mouse: MouseEvent) -> bool {
        let point = Position::new(mouse.column, mouse.row);
        let targets = self.targets.get();
        if mouse.kind == MouseEventKind::Down(MouseButton::Left) {
            if targets.back.contains(point) {
                return self.back();
            }
            if targets.submit.contains(point) {
                return self.submit();
            }
        }
        if targets.list_hidden {
            return false;
        }

        if matches!(self.step, Step::Path) && !self.empty() {
            self.path_mouse(mouse);
        } else if matches!(self.step, Step::Papers) {
            if let Some(selection) = &mut self.selection {
                if targets.toggle.contains(point)
                    && mouse.kind == MouseEventKind::Down(MouseButton::Left)
                {
                    selection.key(KeyCode::Char(' '), &self.papers);
                } else {
                    selection.mouse(mouse, &self.papers);
                }
            }
        } else if matches!(self.step, Step::Format) {
            self.formats.dialog_mouse(mouse, &formats());
        }
        false
    }

    pub(in crate::workspace) fn hover(&self, frame: &mut Frame, hover: &theme::Hover) {
        let targets = self.targets.get();
        hover.paint_all(
            frame,
            [
                targets.submit,
                targets.back,
                targets.toggle,
                targets.folder,
                targets.filename,
            ],
        );
        hover.paint_rows(frame, targets.menu.rows());
        if targets.list_hidden {
            return;
        }

        if matches!(self.step, Step::Papers)
            && let Some(selection) = &self.selection
        {
            selection.hover(frame, hover);
        }
        if matches!(self.step, Step::Format) {
            self.formats.hover_rows(frame, hover);
        }
    }

    fn summary(&self) -> String {
        if self.markdown.is_some() {
            return self.name.clone();
        }

        let mut summary = match &self.selection {
            Some(selection) => selection.summary(self.papers.len()),
            None => crate::workspace::sidebar::paper_count(self.papers.len()),
        };
        if self.unresolved > 0 {
            summary.push_str(&format!("   {} unresolved", self.unresolved));
        }
        summary
    }

    pub(in crate::workspace) fn draw(&self, frame: &mut Frame) {
        let editing = matches!(self.step, Step::Path) && !self.empty();
        let height = if editing {
            FORM_HEIGHT
        } else if matches!(self.step, Step::Papers) {
            HEIGHT + self.papers.len().saturating_sub(4).min(12) as u16
        } else {
            HEIGHT
        };
        let area = frame
            .area()
            .centered(Constraint::Length(WIDTH), Constraint::Length(height));
        let title = match self.step {
            Step::Papers => " Export bibliography ",
            Step::Format => " Bibliography format ",
            Step::Path if self.markdown.is_some() => " Export note as Markdown ",
            Step::Saved if self.markdown.is_some() => " Markdown saved ",
            Step::Path => " Save bibliography as ",
            Step::Replace(_) => " Replace existing file? ",
            Step::Saved => " Bibliography saved ",
        };
        theme::draw_dialog(frame, area, title);

        let [body, rule, footer] = view::shortcut_rows(view::dialog_content(area), 1, 5);
        let mut targets = Targets::default();
        // Reserve four rows for folder choices before spending space on the summary.
        let compact = editing && body.height < 12;
        if !compact && let Some(row) = body.rows().next() {
            frame.render_widget(Line::styled(self.summary(), theme::title(true)), row);
        }

        let content = if compact {
            body
        } else {
            view::below_header(body, if body.height >= 6 { 2 } else { 1 })
        };
        let (key, action) = self.draw_content(frame, content, &mut targets);
        view::draw_footer_rule(frame, rule);

        // The three scope actions need 42 columns with padded keycaps, 36 without.
        let compact_scope = matches!(self.step, Step::Papers) && footer.width < 42;
        let mut x = footer.x;
        let mut button = |key: &str, label: &str| {
            let mut line = if key.is_empty() {
                Line::from(theme::keycap(&format!("  {label}  ")))
            } else {
                theme::dialog_keys(&[(key, label)], key == "Enter" && label != "Close")
            };
            if compact_scope {
                line.spans[0].content = key.to_owned().into();
            }
            let width = line.width() as u16;
            if width > footer.right().saturating_sub(x) {
                return Rect::default();
            }
            let area = Rect::new(x, footer.y, width, footer.height);
            frame.render_widget(line, area);
            x = area.right().saturating_add(2);
            area
        };

        if targets.list_hidden {
            targets.back = button("Esc", "Back");
        } else if editing {
            let browsing = !targets.menu.is_empty();
            let cancel_key = if browsing { "" } else { "Esc" };
            targets.back = button(cancel_key, "Cancel");
            // Keep Save reachable only when its full shortcut fits beside Cancel.
            let save_width = theme::shortcuts(&[(key, action)]).width() as u16;
            targets.path_hidden |=
                footer.is_empty() || footer.width < targets.back.width + 2 + save_width;
            if !targets.path_hidden {
                let choosing = browsing && self.form.choosing();
                let save_key = if choosing || self.form.focus == Focus::Cancel {
                    ""
                } else {
                    key
                };
                targets.submit = button(save_key, action);
            }
            let focused = match self.form.focus {
                Focus::Cancel => targets.back,
                Focus::Save => targets.submit,
                _ => Rect::default(),
            };
            frame
                .buffer_mut()
                .set_style(focused, theme::primary_action());
        } else if matches!(self.step, Step::Replace(_)) {
            // Keep Replace away from Save so a double click cannot confirm an overwrite.
            let replace_width = theme::shortcuts(&[(key, action)]).width() as u16;
            targets.path_hidden |= footer.width < replace_width;
            if !targets.path_hidden {
                targets.submit = button(key, action);
            }
            let back = if footer.width >= 32 {
                "Esc/n/Enter"
            } else {
                "Esc"
            };
            targets.back = button(back, "Back");
        } else if self.empty() || matches!(self.step, Step::Saved) {
            let close = if footer.width >= 17 {
                "Enter/Esc"
            } else {
                "Esc"
            };
            targets.submit = button(close, "Close");
        } else {
            if !content.is_empty() {
                targets.submit = button(key, action);
            }
            if matches!(self.step, Step::Papers) && !self.empty() {
                targets.toggle = button("Space", "Select");
            }
            targets.back = button("Esc", "Back");
            if matches!(self.step, Step::Papers | Step::Format) && !self.empty() {
                button("↑/↓", "Move");
            }
        }
        self.targets.set(targets);
    }

    fn draw_content(
        &self,
        frame: &mut Frame,
        content: Rect,
        targets: &mut Targets,
    ) -> (&'static str, &'static str) {
        if self.empty() {
            let message = if self.markdown.is_some() {
                "No text to export"
            } else {
                "No papers to export"
            };
            frame.render_widget(message, content);
            ("Enter", "Close")
        } else {
            match self.step {
                Step::Papers => {
                    if let Some(selection) = &self.selection {
                        selection.draw(frame, content, &self.papers);
                        targets.list_hidden = !selection.labels_fit(content);
                    }
                    ("Enter", "Format")
                }
                Step::Format => {
                    self.formats.draw(frame, content, &formats(), true);
                    targets.list_hidden = !self.formats.labels_fit(content, 0);
                    ("Enter", "Save as…")
                }
                Step::Path => {
                    self.draw_path(frame, content, targets);
                    ("Enter", "Save")
                }
                Step::Replace(_) | Step::Saved => {
                    targets.path_hidden = !self.draw_destination(frame, content);
                    if matches!(self.step, Step::Saved) {
                        ("Enter", "Close")
                    } else {
                        ("y", "Replace")
                    }
                }
            }
        }
    }
}

#[test]
fn dialog_frame_and_keys() {
    use crate::workspace::dialog_tests::assert_dialog;
    let mut export = ExportDialog::new(
        vec![crate::workspace::dialog_tests::paper()],
        0,
        "Language study",
    );
    let empty = ExportDialog::new(Vec::new(), 0, "Empty");
    assert_dialog("Bibliography format", "Close", |frame| empty.draw(frame));
    let mut note = ExportDialog::note(NoteExport {
        title: "Study".into(),
        text: "Notes".into(),
        source: "study.md".into(),
    });
    note.error = Some("Permission denied".into());
    assert_dialog("Export note as Markdown", "Save", |frame| note.draw(frame));
    let mut compact = ratatui::Terminal::new(ratatui::backend::TestBackend::new(54, 16)).unwrap();
    compact.draw(|frame| note.draw(frame)).unwrap();
    let screen = compact.backend().to_string();
    assert!(screen.contains("study.md"), "{screen}");
    assert!(screen.contains("Permission denied"), "{screen}");

    note.error = None;
    note.step = Step::Saved;
    assert_dialog("Markdown saved", "Close", |frame| note.draw(frame));
    export.select_project_papers();
    assert_dialog("Export bibliography", "Esc", |frame| export.draw(frame));
    crate::workspace::dialog_tests::assert_compact_footer(
        42,
        12,
        "Enter Format  Space Select  Esc Back",
        |frame| export.draw(frame),
    );
    assert!(!export.targets.get().back.is_empty());
    assert!(!export.submit());
    assert_dialog("Bibliography format", "Enter", |frame| export.draw(frame));
    assert!(!export.submit());
    assert!(!value(&export.form.filename).is_empty());
    assert_dialog("Save bibliography as", "Enter", |frame| export.draw(frame));
    export.step = Step::Saved;
    assert_dialog("Bibliography saved", "Close", |frame| export.draw(frame));
}

#[cfg(test)]
mod tests {
    mod interaction;
    use super::super::tests::{click, paper};
    use super::*;
    use crossterm::event::KeyModifiers;
    use std::num::NonZeroU32;

    fn press(dialog: &mut ExportDialog, code: KeyCode) -> bool {
        dialog.key(KeyEvent::from(code))
    }

    fn save_visible(dialog: &mut ExportDialog) -> bool {
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();
        terminal.draw(|frame| dialog.draw(frame)).unwrap();
        assert!(!dialog.targets.get().submit.is_empty());
        press(dialog, KeyCode::Enter)
    }

    fn focus_filename(dialog: &mut ExportDialog) {
        if dialog.form.menu_rows() > 0 {
            press(dialog, KeyCode::Esc);
        }
        press(dialog, KeyCode::Tab);
        assert_eq!(dialog.form.focus, Focus::Filename);
    }

    #[test]
    fn dialog_export_needs_visible_buttons_after_resize() {
        use ratatui::{Terminal, backend::TestBackend};

        let root = tempfile::tempdir().unwrap();
        let mut bibliography = ExportDialog::new(vec![paper("Ice", NonZeroU32::MIN)], 0, "Study");
        press(&mut bibliography, KeyCode::Enter);
        let note = ExportDialog::note(NoteExport {
            title: "Study".into(),
            text: "Field notes".into(),
            source: "study.md".into(),
        });

        for (mut dialog, name) in [(bibliography, "study.bib"), (note, "notes.md")] {
            let path = root.path().join(name);
            assert!(dialog.paste(path.to_str().unwrap()));
            assert!(!press(&mut dialog, KeyCode::Enter));
            assert!(!path.exists());

            let mut tiny = Terminal::new(TestBackend::new(12, 5)).unwrap();
            tiny.draw(|frame| dialog.draw(frame)).unwrap();
            assert!(dialog.targets.get().path_hidden);
            assert!(dialog.targets.get().submit.is_empty());
            assert!(!dialog.key(KeyEvent::from(KeyCode::Enter)));
            assert!(!path.exists());
            assert!(matches!(dialog.step, Step::Path));

            let mut compact = Terminal::new(TestBackend::new(54, 16)).unwrap();
            compact.draw(|frame| dialog.draw(frame)).unwrap();
            assert!(compact.backend().to_string().contains("Save"));
            press(&mut dialog, KeyCode::Tab);
            assert_eq!(dialog.form.focus, Focus::Cancel);
            tiny.draw(|frame| dialog.draw(frame)).unwrap();
            assert!(dialog.targets.get().back.is_empty());
            for key in [KeyCode::Enter, KeyCode::Char(' ')] {
                assert!(!press(&mut dialog, key));
                assert!(matches!(dialog.step, Step::Path));
                assert_eq!(dialog.form.destination().unwrap(), path);
            }

            press(&mut dialog, KeyCode::BackTab);
            compact.draw(|frame| dialog.draw(frame)).unwrap();
            press(&mut dialog, KeyCode::Enter);
            assert!(matches!(dialog.step, Step::Saved));
            assert!(path.is_file());
        }
    }

    #[test]
    fn dialog_format_click_needs_a_visible_label() {
        use ratatui::{Terminal, backend::TestBackend};

        let mut dialog = ExportDialog::new(vec![paper("Ice", NonZeroU32::MIN)], 0, "Study");
        let original = dialog.format();
        for width in [4, 54] {
            let mut terminal = Terminal::new(TestBackend::new(width, 16)).unwrap();
            terminal.draw(|frame| dialog.draw(frame)).unwrap();

            let mut second = click(&terminal.backend().to_string(), crate::theme::LIST_POINTER);
            second.row += 1;
            dialog.mouse(second);
            assert_eq!(dialog.format() == original, width == 4);
        }
    }

    #[test]
    fn dialog_export_requires_paper_labels_for_click_and_space() {
        use ratatui::{Terminal, backend::TestBackend};

        let papers = (1..=16)
            .map(|version| paper("Ice", NonZeroU32::new(version).unwrap()))
            .collect();
        let mut dialog = ExportDialog::new(papers, 0, "Study");
        dialog.select_project_papers();

        for width in [4, 6, 7, 54] {
            let mut terminal = Terminal::new(TestBackend::new(width, 16)).unwrap();
            terminal.draw(|frame| dialog.draw(frame)).unwrap();
            let marker = click(&terminal.backend().to_string(), crate::theme::LIST_POINTER);

            dialog.mouse(marker);
            assert_eq!(dialog.summary().contains("Selection"), width == 54);
            dialog.key(KeyCode::Char(' ').into());
            assert!(dialog.summary().contains("Entire project"));
        }
    }

    #[test]
    fn project_export_preserves_provider_names_and_links_without_pdfs() {
        use crate::paper::PaperId;

        let mut article = paper("Coastal ice", NonZeroU32::MIN);
        article.id = PaperId::record("MED42").unwrap();
        article.pdf_url.clear();
        article.authors = vec![
            "Ivanov II".into(),
            "de Silva IV".into(),
            "Smith JA III".into(),
        ];

        let mut untitled = paper("OpenAlex W71", NonZeroU32::MIN);
        untitled.id = PaperId::record("W71").unwrap();
        untitled.pdf_url.clear();
        untitled.authors = vec!["René Smith Jr.".into()];

        let mut dialog = ExportDialog::new(vec![article, untitled], 0, "Survey");
        dialog.select_project_papers();
        press(&mut dialog, KeyCode::Enter);
        press(&mut dialog, KeyCode::Enter);

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("survey.bib");
        assert!(dialog.paste(path.to_str().unwrap()));
        save_visible(&mut dialog);

        let output = std::fs::read_to_string(path).unwrap();
        assert!(output.contains("Ivanov, I. I. and de Silva, I. V. and Smith, III, J. A."));
        assert!(output.contains("Smith, Jr., René"));
        assert!(output.contains("https://europepmc.org/article/MED/42"));
        assert!(output.contains("https://openalex.org/W71"));
        assert!(!output.contains("OpenAlex W71"));
    }

    #[test]
    fn project_subset_exports_in_membership_order_after_backtracking() {
        let first = paper("Study", NonZeroU32::MIN);
        let second = paper("Study", NonZeroU32::new(2).unwrap());
        let third = paper("Study", NonZeroU32::new(3).unwrap());
        let mut dialog = ExportDialog::new(vec![first.clone(), second, third.clone()], 1, "Test");
        dialog.select_project_papers();
        assert_eq!(dialog.summary(), "Entire project   3 papers   1 unresolved");

        for key in [
            KeyCode::End,
            KeyCode::Char(' '),
            KeyCode::Home,
            KeyCode::Char(' '),
            KeyCode::Enter,
            KeyCode::Esc,
        ] {
            assert!(!press(&mut dialog, key));
        }
        assert_eq!(dialog.summary(), "Selection   2 of 3 papers   1 unresolved");

        press(&mut dialog, KeyCode::Enter);
        press(&mut dialog, KeyCode::Down);
        press(&mut dialog, KeyCode::Enter);
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("export.txt");
        dialog.paste(path.to_str().unwrap());
        save_visible(&mut dialog);
        let expected = format_set(&[&first, &third], CitationStyle::Apa7);
        assert_eq!(
            std::fs::read_to_string(path).unwrap().trim_end(),
            expected.trim_end()
        );
    }

    #[test]
    fn notebook_order_and_exact_editions_are_preserved_for_every_format() {
        let first = paper("Study", NonZeroU32::MIN);
        let second = paper("Study", NonZeroU32::new(2).unwrap());
        let input = vec![second.clone(), first.clone(), second.clone()];
        let mut dialog = ExportDialog::new(input, 1, "Alpine / Hydrology");
        assert_eq!(dialog.summary(), "2 papers   1 unresolved");
        assert_eq!(
            dialog.format(),
            ExportFormat::Citation(CitationStyle::Bibtex)
        );

        let directory = tempfile::tempdir().unwrap();
        for (style, _) in formats() {
            assert_eq!(dialog.format(), style);
            assert!(!press(&mut dialog, KeyCode::Enter));

            let name = value(&dialog.form.filename);
            let extension = match style {
                ExportFormat::Citation(CitationStyle::Bibtex) => "bib",
                ExportFormat::Citation(_) => "txt",
                ExportFormat::Ris => "ris",
            };
            assert_eq!(name, format!("alpine-hydrology.{extension}"));

            let path = directory.path().join(style.label());
            assert!(dialog.paste(path.to_str().unwrap()));
            assert!(!save_visible(&mut dialog));
            assert!(matches!(dialog.step, Step::Saved), "{:?}", dialog.error);

            let expected = style.render(&[&second, &first]);
            assert_eq!(
                std::fs::read_to_string(path).unwrap().trim_end(),
                expected.trim_end()
            );
            assert!(press(&mut dialog, KeyCode::Esc));
            dialog.step = Step::Format;
            press(&mut dialog, KeyCode::Down);
        }
    }

    #[test]
    fn ris_selection_survives_cancel_and_replaces_only_on_confirmation() {
        let papers = vec![
            paper("First", NonZeroU32::MIN),
            paper("Second", NonZeroU32::new(2).unwrap()),
        ];
        let mut dialog = ExportDialog::new(papers, 0, "Survey");
        dialog.select_project_papers();
        press(&mut dialog, KeyCode::End);
        press(&mut dialog, KeyCode::Char(' '));
        press(&mut dialog, KeyCode::Enter);
        press(&mut dialog, KeyCode::End);

        for (width, height) in [(120, 28), (58, 18)] {
            let backend = ratatui::backend::TestBackend::new(width, height);
            let mut terminal = ratatui::Terminal::new(backend).unwrap();
            terminal.draw(|frame| dialog.draw(frame)).unwrap();
            let screen = terminal.backend().to_string();
            assert!(screen.contains("RIS  .ris"), "{screen}");
            assert!(screen.contains("BibTeX  .bib"), "{screen}");
        }

        press(&mut dialog, KeyCode::Enter);
        assert_eq!(value(&dialog.form.filename), "survey.ris");
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("survey.ris");
        std::fs::write(&path, "original").unwrap();
        assert!(dialog.paste(path.to_str().unwrap()));
        save_visible(&mut dialog);
        assert!(matches!(dialog.step, Step::Replace(_)));
        press(&mut dialog, KeyCode::Esc);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "original");

        save_visible(&mut dialog);
        crate::workspace::dialog_tests::assert_dialog(
            "Replace existing file?",
            "Replace",
            |frame| dialog.draw(frame),
        );
        press(&mut dialog, KeyCode::Char('y'));
        assert!(matches!(dialog.step, Step::Saved));
        let output = std::fs::read_to_string(path).unwrap();
        assert_eq!(output.matches("TY  - ").count(), 1);
        assert!(output.contains("TI  - Second\n"));
        assert!(output.contains("UR  - https://arxiv.org/abs/2611.34934v2\n"));
        assert!(output.ends_with("ER  -\n"));
    }

    #[test]
    fn long_destination_shows_the_filename_on_confirmation_and_receipt() {
        let directory = tempfile::tempdir().unwrap();
        let parent = directory.path().join("directory/".repeat(50));
        std::fs::create_dir_all(&parent).unwrap();
        let path = parent.join("exact.bib");
        std::fs::write(&path, "original").unwrap();

        let mut dialog = ExportDialog::new(vec![paper("Study", NonZeroU32::MIN)], 0, "Test");
        press(&mut dialog, KeyCode::Enter);
        dialog.paste(path.to_str().unwrap());
        let backend = ratatui::backend::TestBackend::new(76, 22);
        let mut terminal = ratatui::Terminal::new(backend).unwrap();

        terminal.draw(|frame| dialog.draw(frame)).unwrap();
        for key in [KeyCode::Enter, KeyCode::Char('y')] {
            press(&mut dialog, key);
            terminal.draw(|frame| dialog.draw(frame)).unwrap();
            let screen = terminal.backend().to_string();
            assert!(screen.contains('…'));
            let text: String = terminal
                .backend()
                .buffer()
                .content()
                .iter()
                .map(|cell| cell.symbol())
                .collect();
            assert!(text.replace([' ', '│'], "").contains("exact.bib"));
        }
        assert!(matches!(dialog.step, Step::Saved));
    }

    #[test]
    fn failure_keeps_the_path_and_overwrite_requires_an_explicit_press() {
        let directory = tempfile::tempdir().unwrap();
        let mut dialog = ExportDialog::new(vec![paper("Study", NonZeroU32::MIN)], 0, "Test");
        press(&mut dialog, KeyCode::Enter);
        focus_filename(&mut dialog);
        let invalid = directory.path().to_str().unwrap();
        dialog.paste(invalid);
        save_visible(&mut dialog);
        assert!(dialog.error.is_some());
        assert_eq!(dialog.form.destination().unwrap(), directory.path());

        let path = directory.path().join("my papers.bib");
        std::fs::write(&path, "original").unwrap();
        dialog.key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL));
        dialog.paste(path.to_str().unwrap());
        save_visible(&mut dialog);
        assert!(matches!(dialog.step, Step::Replace(_)));
        assert!(!dialog.paste("y"));
        dialog.key(KeyEvent::new_with_kind(
            KeyCode::Char('y'),
            KeyModifiers::NONE,
            KeyEventKind::Repeat,
        ));
        press(&mut dialog, KeyCode::Esc);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "original");

        save_visible(&mut dialog);
        let mut tiny = ratatui::Terminal::new(ratatui::backend::TestBackend::new(18, 4)).unwrap();
        tiny.draw(|frame| dialog.draw(frame)).unwrap();
        press(&mut dialog, KeyCode::Char('y'));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "original");

        crate::workspace::dialog_tests::assert_dialog(
            "Replace existing file?",
            "Replace",
            |frame| dialog.draw(frame),
        );
        press(&mut dialog, KeyCode::Char('y'));
        assert!(matches!(dialog.step, Step::Saved));
        assert_ne!(std::fs::read_to_string(path).unwrap(), "original");
    }

    #[test]
    fn managed_files_are_rejected_before_replace_and_the_path_can_be_corrected() {
        let root = tempfile::tempdir().unwrap();
        let library = root.path().join("library");
        let workspace = library.join("workspace");
        std::fs::create_dir_all(&workspace).unwrap();
        let state = workspace.join("research.json");
        std::fs::write(&state, "project data").unwrap();

        let mut app = Workspace {
            library_directory: Some(library.clone()),
            ..Workspace::default()
        };
        app.open_bibliography(vec![paper("Study", NonZeroU32::MIN)], 0, "Survey");
        let dialog = app.export_dialog.as_mut().unwrap();
        press(dialog, KeyCode::Enter);

        focus_filename(dialog);
        for target in [
            state.clone(),
            workspace.join("new.bib"),
            library.join("paper.json"),
            library.join(".lock"),
        ] {
            assert!(dialog.paste(target.to_str().unwrap()));
            save_visible(dialog);
            assert!(matches!(dialog.step, Step::Path));
            assert!(dialog.error.as_ref().unwrap().contains("Didakt storage"));
            assert_eq!(dialog.form.destination().unwrap(), target);
        }
        assert_eq!(std::fs::read_to_string(state).unwrap(), "project data");
        assert_eq!(std::fs::read_dir(workspace).unwrap().count(), 1);

        let export = library.join("survey.bib");
        assert!(dialog.paste(export.to_str().unwrap()));
        save_visible(dialog);
        assert!(matches!(dialog.step, Step::Saved));
        assert!(std::fs::read_to_string(export).unwrap().contains("Study"));
    }

    #[test]
    fn empty_bibliography_cannot_enter_save_as() {
        let mut dialog = ExportDialog::new(Vec::new(), 2, "Missing");
        assert_eq!(dialog.summary(), "0 papers   2 unresolved");
        assert!(press(&mut dialog, KeyCode::Enter));
        assert!(matches!(dialog.step, Step::Format));
    }
}
