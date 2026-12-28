use std::path::{Path, PathBuf};

use crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::{
    Frame,
    layout::{Position, Rect},
    text::Line,
    widgets::{Paragraph, Wrap},
};
use ratatui_textarea::{CursorMove, TextArea};

use super::{
    ExportDialog, Targets,
    completion::{self, Action, Completion},
    edit_field, field, value,
};
use crate::{theme, workspace::text::project_label};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Focus {
    Folder,
    Filename,
    Cancel,
    Save,
}

pub(super) struct SaveAs {
    pub(super) folder: TextArea<'static>,
    pub(super) filename: TextArea<'static>,
    pub(super) focus: Focus,
    completion: Completion,
}

impl SaveAs {
    pub(super) fn new(name: &str) -> Self {
        let folder = if completion::resolve("~").is_some() {
            "~/"
        } else {
            "./"
        };

        let mut completion = Completion::default();
        // The scope and format screens have no destination yet.
        if !name.is_empty() {
            completion.refresh(folder);
        }

        Self {
            folder: field(folder),
            filename: field(name),
            focus: Focus::Folder,
            completion,
        }
    }

    pub(super) fn destination(&self) -> Result<PathBuf, &'static str> {
        let name = value(&self.filename);
        if name.trim().is_empty() {
            return Err("Enter a file name");
        }
        if !Path::new(name).file_name().is_some_and(|part| part == name) {
            return Err("Filename must not contain a folder path");
        }

        let folder = value(&self.folder);
        if folder.trim().is_empty() {
            return Err("Enter a destination folder");
        }
        let directory = completion::resolve(folder).ok_or("Could not locate folder")?;
        Ok(directory.join(name))
    }

    fn pasted_folder(&self, text: &str) -> bool {
        let Some(path) = completion::resolve(text) else {
            return true;
        };
        if text.ends_with('/') || path.is_dir() {
            return true;
        }

        // A file or explicit suffix wins over a similarly named folder.
        // Keep ambiguous prefixes such as "Rep" available for Tab.
        !path.is_file() && path.extension().is_none() && self.menu_rows() > 0
    }

    fn focus(&mut self, focus: Focus) {
        if focus == self.focus {
            return;
        }
        self.focus = focus;
        self.completion = Completion::default();
        if let Some(input) = self.active() {
            input.cancel_selection();
            input.move_cursor(CursorMove::End);
        }
        if focus == Focus::Folder {
            self.completion.refresh(value(&self.folder));
        }
    }

    fn cycle(&mut self, backwards: bool) {
        let controls = [Focus::Folder, Focus::Filename, Focus::Cancel, Focus::Save];
        let current = controls
            .iter()
            .position(|focus| *focus == self.focus)
            .unwrap();
        let offset = if backwards { controls.len() - 1 } else { 1 };
        self.focus(controls[(current + offset) % controls.len()]);
    }

    fn active(&mut self) -> Option<&mut TextArea<'static>> {
        match self.focus {
            Focus::Folder => Some(&mut self.folder),
            Focus::Filename => Some(&mut self.filename),
            _ => None,
        }
    }

    pub(super) fn choosing(&self) -> bool {
        self.completion.selected()
    }

    pub(super) fn menu_rows(&self) -> u16 {
        self.completion.rows()
    }
}

impl ExportDialog {
    pub(super) fn paste_field(&mut self, text: &str) -> bool {
        let form = &mut self.form;
        let absolute = Path::new(text).is_absolute() || text.starts_with("~/");
        if absolute
            && matches!(form.focus, Focus::Folder | Focus::Filename)
            && let Some(slash) = text.rfind('/')
        {
            self.targets.get_mut().menu = Rect::default();
            if form.focus == Focus::Folder {
                form.folder = field(text);
                form.completion.refresh(text);
                if form.pasted_folder(text) {
                    return true;
                }
            }

            let (directory, name) = text.split_at(slash + 1);
            form.folder = field(directory);
            form.filename = field(name);
            form.focus(Focus::Filename);
            return true;
        }

        let Some(input) = form.active() else {
            return false;
        };
        let changed = input.insert_str(text);
        if changed && form.focus == Focus::Folder {
            form.completion.refresh(value(&form.folder));
            self.targets.get_mut().menu = Rect::default();
        }
        changed
    }

    fn apply_completion(&mut self, action: Action) -> bool {
        match action {
            Action::Pass => return false,
            Action::Handled => {}
            Action::Choose(folder) => {
                self.form.folder = field(&folder);
                self.error = None;
                self.targets.get_mut().menu = Rect::default();
            }
        }
        true
    }

    pub(super) fn path_key(&mut self, key: KeyEvent) -> bool {
        let plain = key.modifiers.is_empty();
        if key.kind != KeyEventKind::Press
            && matches!(
                key.code,
                KeyCode::Enter | KeyCode::Esc | KeyCode::Tab | KeyCode::BackTab
            )
        {
            return false;
        }
        if self.form.focus == Focus::Folder && self.folder_key(key) {
            return false;
        }

        let on_button = matches!(self.form.focus, Focus::Cancel | Focus::Save);
        let activate = key.code == KeyCode::Enter || (on_button && key.code == KeyCode::Char(' '));
        if plain && activate && key.kind == KeyEventKind::Press {
            if self.form.focus == Focus::Cancel {
                return !self.targets.get().back.is_empty() && self.back();
            }
            if !self.targets.get().submit.is_empty() {
                return self.submit();
            }
            return false;
        }

        match key.code {
            KeyCode::Up if plain && self.form.focus == Focus::Filename => {
                self.form.focus(Focus::Folder)
            }
            KeyCode::Down if plain && self.form.focus == Focus::Filename => {
                self.form.focus(Focus::Save)
            }
            KeyCode::Esc => return self.back(),
            KeyCode::Tab | KeyCode::BackTab => self.form.cycle(key.code == KeyCode::BackTab),
            KeyCode::Left | KeyCode::Char('h') if on_button => self.form.focus(Focus::Cancel),
            KeyCode::Right | KeyCode::Char('l') if on_button => self.form.focus(Focus::Save),
            KeyCode::Up | KeyCode::Char('k') if on_button => self.form.focus(Focus::Filename),
            _ => self.edit_path(key),
        }
        false
    }

    fn folder_key(&mut self, key: KeyEvent) -> bool {
        let code = match (key.modifiers, key.code) {
            (KeyModifiers::NONE, code) => code,
            (KeyModifiers::CONTROL, KeyCode::Char('n')) => KeyCode::Down,
            (KeyModifiers::CONTROL, KeyCode::Char('p')) => KeyCode::Up,
            _ => return false,
        };

        let form = &mut self.form;
        let typed = value(&form.folder);
        let at_end = !form.folder.is_selecting() && form.folder.cursor().1 == typed.chars().count();
        let visible = !self.targets.get().menu_hidden;
        let menu = &mut form.completion;

        if matches!(code, KeyCode::Up | KeyCode::Down) && menu.rows() == 0 {
            menu.refresh(typed);
        }
        if code == KeyCode::Left && at_end && (menu.selected() || typed.ends_with('/')) {
            let action = menu.parent(typed);
            return self.apply_completion(action);
        }
        if code == KeyCode::Right && at_end && !menu.selected() && !typed.is_empty() {
            if !typed.ends_with('/') && completion::resolve(typed).is_some_and(|path| path.is_dir())
            {
                let folder = format!("{typed}/");
                menu.refresh(&folder);
                return self.apply_completion(Action::Choose(folder));
            }
            let action = menu.key(typed, KeyCode::Down, visible);
            return self.apply_completion(action);
        }

        let action = menu.key(typed, code, visible);
        self.apply_completion(action)
    }

    fn edit_path(&mut self, key: KeyEvent) {
        let folder = self.form.focus == Focus::Folder;
        self.form.completion.clear_selection();
        let Some(input) = self.form.active() else {
            return;
        };
        if key.code == KeyCode::Char('a') && key.modifiers == KeyModifiers::CONTROL {
            input.select_all();
            return;
        }

        let before = value(input).to_owned();
        let at_end = !input.is_selecting() && input.cursor().1 == before.chars().count();
        match (key.modifiers, key.code) {
            (KeyModifiers::CONTROL, KeyCode::Char('u')) => {
                input.delete_line_by_head();
            }
            (KeyModifiers::CONTROL, KeyCode::Char('w')) if folder && at_end => {
                let path = before.trim_end_matches('/');
                let end = path.rfind('/').map_or(0, |i| i + 1);
                *input = field(&before[..end]);
            }
            (KeyModifiers::CONTROL, KeyCode::Char('b' | 'd' | 'e' | 'f' | 'k' | 'w')) => {
                input.input(key);
            }
            (KeyModifiers::NONE, KeyCode::Char('/' | '~'))
                if folder && at_end && before == "~/" =>
            {
                input.select_all();
                edit_field(input, key);
            }
            _ => edit_field(input, key),
        }
        if before != value(input) {
            self.error = None;
            if self.form.focus == Focus::Folder {
                self.form.completion.refresh(value(&self.form.folder));
                self.targets.get_mut().menu = Rect::default();
            }
        }
    }

    pub(super) fn path_mouse(&mut self, mouse: MouseEvent) {
        let targets = self.targets.get();
        if self.form.focus == Focus::Folder {
            let action = self
                .form
                .completion
                .mouse(value(&self.form.folder), mouse, targets.menu);
            if self.apply_completion(action) {
                return;
            }
        }
        if mouse.kind != MouseEventKind::Down(MouseButton::Left) {
            return;
        }

        let point = Position::new(mouse.column, mouse.row);
        if targets.folder.contains(point) {
            self.form.focus(Focus::Folder);
            self.form.completion.clear_selection();
        } else if targets.filename.contains(point) {
            self.form.focus(Focus::Filename);
        }
    }

    pub(super) fn draw_path(&self, frame: &mut Frame, content: Rect, targets: &mut Targets) {
        const MIN_FIELD_WIDTH: u16 = 10;
        const FIELD_ROWS: u16 = 4;
        let path_rows = self.form.destination().map_or(1, |path| {
            Paragraph::new(path.display().to_string())
                .wrap(Wrap { trim: false })
                .line_count(content.width)
                .min(usize::from(content.height)) as u16
        });
        let preview_rows = if self.error.is_some() {
            path_rows.saturating_add(2)
        } else {
            path_rows
        };

        targets.path_hidden = content.width < MIN_FIELD_WIDTH || content.height < FIELD_ROWS + 1;
        let available = content.height.saturating_sub(FIELD_ROWS);
        // Keep one choice reachable while giving the destination as many rows as it needs.
        let reserved = preview_rows.min(available.saturating_sub(1)).max(1);
        let capacity = available.saturating_sub(reserved);
        targets.menu_hidden = targets.path_hidden || capacity == 0;
        let choices = if targets.menu_hidden {
            0
        } else {
            self.form.menu_rows().min(capacity)
        };
        let mut rows = content.rows();

        targets.folder = draw_input(
            frame,
            &mut rows,
            "Folder",
            &self.form.folder,
            self.form.focus == Focus::Folder,
        );
        if choices > 0 {
            let bindings = theme::shortcuts(&[self.form.completion.binding(), ("Esc", "Hide")]);
            if content.width >= bindings.width() as u16 + 7 {
                let row = content.rows().next().unwrap();
                frame.render_widget(bindings.right_aligned(), row);
            }
            targets.menu = Rect {
                height: choices,
                y: content.y + 2,
                ..content
            };
        }
        self.form.completion.draw(frame, targets.menu);
        let mut rows = content.rows().skip(usize::from(2 + choices));
        targets.filename = draw_input(
            frame,
            &mut rows,
            "Filename",
            &self.form.filename,
            self.form.focus == Focus::Filename,
        );

        let Some(start) = rows.next() else {
            return;
        };
        let mut preview = Rect {
            height: content.bottom() - start.y,
            ..start
        };
        if let Some(error) = &self.error {
            let message = Paragraph::new(error.as_str())
                .style(theme::attention(true))
                .wrap(Wrap { trim: false });
            let height = (message.line_count(content.width) as u16).min(preview.height);
            preview.height -= height;
            frame.render_widget(
                message,
                Rect {
                    y: preview.bottom(),
                    height,
                    ..start
                },
            );
        }
        if preview.height > path_rows {
            if preview.height > path_rows + 1 {
                preview.y += 1;
                preview.height -= 1;
            }
            frame.render_widget(
                Line::styled("Destination", theme::focus_rail(false)),
                preview,
            );
            preview.y += 1;
            preview.height -= 1;
        }
        if !preview.is_empty() {
            self.draw_destination(frame, preview);
        }
    }
}

fn draw_input(
    frame: &mut Frame,
    rows: &mut impl Iterator<Item = Rect>,
    label: &str,
    input: &TextArea<'_>,
    focused: bool,
) -> Rect {
    let Some(title) = rows.next() else {
        return Rect::default();
    };
    frame.render_widget(Line::styled(label, theme::focus_rail(focused)), title);
    let Some(area) = rows.next() else {
        return Rect::default();
    };
    if focused {
        // A TextArea retains horizontal scrolling across edits. Render from the
        // start each time so shrinking the value never leaves only the caret.
        frame.render_widget(&input.clone(), area);
    } else {
        let text = project_label(value(input), usize::from(area.width));
        frame.render_widget(Paragraph::new(text).style(theme::text()), area);
    }
    title.union(area)
}
