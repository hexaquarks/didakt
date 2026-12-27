use std::{
    cell::{Cell, RefCell},
    collections::BTreeSet,
};

use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::{
    Frame,
    layout::{Constraint, Position, Rect},
    style::Style,
    text::{Line, Span},
    widgets::{Block, Borders, Padding, Paragraph},
};
use ratatui_textarea::TextArea;
use time::Date;

use crate::workspace::terminal_icons;
use crate::workspace::text::{draw_single_line, edit_text};
use crate::workspace::view::{
    CHECKLIST_WIDTH, dialog_content, draw_checklist_actions, draw_dialog_actions, draw_footer_rule,
    shortcut_rows,
};
use crate::{
    scrollbar::{ListRows, ListScroll, Scroll, clamp_selection},
    taxonomy::{BrowseTree, Taxonomy, subscription_details},
    theme,
    workspace::input::move_list_selection,
};

use super::feed;

// Leave room for a double-width character and an ellipsis.
const MIN_SAVED_NAME_COLUMNS: u16 = 3;
const COLUMN_GAP: usize = 2;
const COMPACT_COLUMN_GAP: usize = 1;
const DATE_WIDTH: u16 = 61;
const MAX_ROWS: u16 = 15;
const CHROME_ROWS: u16 = 9;
const SEARCH_BOX_HEIGHT: u16 = 3;
const MIN_ROWS_BELOW_SEARCH: u16 = 4;
const MIN_QUERY_COLUMNS: u16 = 2; // One character and the caret.

#[derive(PartialEq)]
enum Choice {
    Subject(Option<String>),
    Date(Date),
}

struct Entry {
    choice: Choice,
    code: String,
    label: String,
    searchable: String,
}

impl Entry {
    fn new(choice: Choice, code: String, label: String) -> Self {
        let searchable = format!("{code} {label}").to_lowercase();
        Self {
            choice,
            code,
            label,
            searchable,
        }
    }

    fn subject(key: &str, shown: &[&str]) -> Self {
        let (code, label) = subscription_details(key, shown);
        let mut entry = Self::new(Choice::Subject(Some(key.into())), code, label);

        // A shared row can have a different name in each provider. Readers
        // should still find both subscriptions by the code and name in Browse.
        if let Some(node) = BrowseTree::bundled().lookup(key) {
            let native_name = Taxonomy::bundled().subject_label(key);
            let aliases = format!(" {key} {native_name} {}", node.name);
            entry.searchable.push_str(&aliases.to_lowercase());

            // Don't give math.MP the normalized label of its sibling math-ph.
            // Keep native shared codes and their existing aliases searchable.
            let secondary_category = node.arxiv.contains(&key) && entry.code != node.code;
            if !secondary_category || node.arxiv.contains(&node.code) {
                for alias in node.display_codes() {
                    entry.searchable.push(' ');
                    entry.searchable.push_str(&alias.to_lowercase());
                }
            }
        }

        entry
    }

    fn saved_subject(key: &str) -> Self {
        let label = Taxonomy::bundled().subject_label(key);
        let tag = BrowseTree::bundled().paper_tag(key);
        let choice = Choice::Subject(Some(key.into()));

        // Unknown categories can be plain text. Only put a standalone code in
        // the code column when it looks like an unlisted arXiv category.
        if label == key && tag.is_none() && key.contains('.') && !key.contains([' ', ':']) {
            return Self::new(choice, key.into(), String::new());
        }

        let mut entry = Self::new(choice, tag.unwrap_or_default().into(), label.into_owned());
        entry.searchable.push(' ');
        entry.searchable.push_str(&key.to_lowercase());
        entry
    }

    fn line(&self, widest_code: usize, narrow: bool, saved_width: Option<u16>) -> Line<'_> {
        if self.label.is_empty() {
            return Line::styled(&self.code, theme::ACCENT);
        }

        if self.code.is_empty()
            && (saved_width.is_none() || matches!(self.choice, Choice::Subject(None)))
        {
            return Line::raw(&self.label);
        }

        let (color, gap) = match self.choice {
            Choice::Subject(_) if widest_code == 0 => (theme::ACCENT, 0),
            Choice::Subject(_) if narrow => (theme::ACCENT, COMPACT_COLUMN_GAP),
            Choice::Subject(_) => (theme::ACCENT, COLUMN_GAP),
            Choice::Date(_) => (theme::METADATA, COLUMN_GAP),
        };

        let code = Span::styled(&self.code, color);
        let padding = " ".repeat(widest_code - code.width() + gap);

        let label = if let Some(width) = saved_width {
            let available = usize::from(width.saturating_sub(terminal_icons::CHECKBOX_WIDTH));
            let columns = available.saturating_sub(widest_code + gap);
            if self.code.is_empty() && columns < usize::from(MIN_SAVED_NAME_COLUMNS) {
                return Line::raw(crate::workspace::text::truncate(&self.label, available));
            }

            Span::raw(crate::workspace::text::truncate(&self.label, columns))
        } else {
            Span::raw(&self.label)
        };

        Line::from(vec![code, Span::raw(padding), label])
    }
}

pub(super) enum Result {
    Keep,
    Close,
    Apply(Option<BTreeSet<String>>),
    Jump(Date),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Focus {
    List,
    Search,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DraftOrigin {
    Untouched,
    All,
    Explicit,
    // Saved always applies the displayed set, with no checks meaning All.
    Saved,
}

pub(in crate::workspace) struct Picker {
    title: &'static str,
    draft: Option<BTreeSet<String>>,
    origin: DraftOrigin,
    actions: Cell<[Rect; 3]>,
    focus: Focus,
    entries: Vec<Entry>,
    widest_code: usize,
    search: TextArea<'static>,
    matches: Vec<usize>,
    selected: usize,
    scroll: RefCell<ListScroll>,
    hit_area: Cell<(Rect, usize)>,
    search_area: Cell<Rect>,
    list_hidden: Cell<bool>,
}

impl Picker {
    pub fn subject_label(active: Option<&BTreeSet<String>>, compact: bool) -> String {
        let Some(keys) = active else {
            return if compact { "Subjects" } else { "All subjects" }.into();
        };

        if let Some(key) = keys.first().filter(|_| keys.len() == 1) {
            crate::taxonomy::subscription_label(key)
        } else {
            format!("{} subjects", keys.len())
        }
    }

    pub fn subjects(subjects: Vec<&str>, active: Option<&BTreeSet<String>>) -> Self {
        let mut entries = vec![Entry::new(
            Choice::Subject(None),
            String::new(),
            "All subjects".into(),
        )];

        let mut selected = 0;
        for &key in &subjects {
            if active.is_some_and(|keys| keys.len() == 1 && keys.contains(key)) {
                selected = entries.len();
            }

            entries.push(Entry::subject(key, &subjects));
        }

        let mut picker = Self::new(
            "Starred subjects",
            "Search by name or code",
            entries,
            selected,
        );

        picker.restore_subjects(active);
        picker
    }

    pub fn saved_subjects<'a>(subjects: &[String], active: impl Iterator<Item = &'a str>) -> Self {
        let active: BTreeSet<_> = active.collect();
        let checked: BTreeSet<_> = subjects
            .iter()
            .filter(|key| active.contains(key.as_str()))
            .cloned()
            .collect();
        let selected = subjects
            .iter()
            .position(|key| checked.contains(key))
            .map_or(0, |index| index + 1);

        let mut entries = vec![Entry::new(
            Choice::Subject(None),
            String::new(),
            "All subjects".into(),
        )];
        entries.extend(subjects.iter().map(|key| Entry::saved_subject(key)));

        let mut picker = Self::new(
            "Filter saved papers",
            "Search by name or code",
            entries,
            selected,
        );
        picker.origin = DraftOrigin::Saved;
        picker.draft = (!checked.is_empty()).then_some(checked);
        picker
    }

    pub fn refresh_saved_subjects(&mut self, subjects: &[String]) {
        let focused = self
            .matches
            .get(self.selected)
            .map(|&index| &self.entries[index].choice);
        let active = self.draft.iter().flatten().map(String::as_str);
        let mut refreshed = Self::saved_subjects(subjects, active);
        refreshed.search = std::mem::take(&mut self.search);
        refreshed.focus = self.focus;
        refreshed.refilter();

        if let Some(choice) = focused {
            refreshed.selected = refreshed
                .matches
                .iter()
                .position(|&index| refreshed.entries[index].choice == *choice)
                .unwrap_or_default();
        }

        *self = refreshed;
    }

    pub(super) fn restore_subjects(&mut self, saved: Option<&BTreeSet<String>>) {
        // Startup can finish while the user is already searching.
        if self.is_checklist() && self.origin == DraftOrigin::Untouched {
            self.draft = saved.cloned();
        }
    }

    pub fn dates(dates: impl Iterator<Item = Date>) -> Self {
        let entries = dates
            .map(|date| {
                Entry::new(
                    Choice::Date(date),
                    date.to_string(),
                    feed::date_label(date, date.year()),
                )
            })
            .collect();

        Self::new("Jump to date", "Search by date", entries, 0)
    }

    fn new(
        title: &'static str,
        prompt: &'static str,
        entries: Vec<Entry>,
        selected: usize,
    ) -> Self {
        // Filtering and scrolling must not move the names when the widest code disappears.
        let widest_code = entries
            .iter()
            .filter(|entry| !entry.label.is_empty())
            .map(|entry| Span::raw(&entry.code).width())
            .max()
            .unwrap_or_default();

        let mut search = TextArea::default();
        search.set_style(theme::dialog().bg(theme::SELECTION));
        search.set_cursor_line_style(theme::dialog().bg(theme::SELECTION));
        search.set_cursor_style(Style::default());
        search.set_selection_style(theme::field_selection());
        search.set_placeholder_text(prompt);
        search.set_placeholder_style(theme::muted());

        Self {
            title,
            draft: None,
            origin: DraftOrigin::Untouched,
            actions: Cell::default(),
            focus: Focus::List,
            widest_code,
            search,
            selected,
            matches: (0..entries.len()).collect(),
            entries,
            scroll: RefCell::default(),
            hit_area: Cell::default(),
            search_area: Cell::default(),
            list_hidden: Cell::default(),
        }
    }

    pub(super) fn handle(&mut self, event: Event) -> Result {
        match event {
            Event::Key(key) => return self.key(key),
            Event::Mouse(mouse) => return self.mouse(mouse),
            Event::Paste(text) => {
                self.set_focus(Focus::Search);

                self.search
                    .insert_str(text.lines().collect::<Vec<_>>().join(" "));
                self.refilter();
            }
            _ => {}
        }

        Result::Keep
    }

    fn key(&mut self, key: KeyEvent) -> Result {
        match key.code {
            KeyCode::Esc => return Result::Close,
            KeyCode::Enter | KeyCode::Char(' ') if self.list_hidden.get() => return Result::Keep,
            KeyCode::Enter => return self.apply(),
            KeyCode::Char(' ') if self.is_checklist() && key.modifiers.is_empty() => {
                self.toggle();
            }
            KeyCode::PageUp | KeyCode::PageDown => {
                let forward = key.code == KeyCode::PageDown;
                if let Some(next) = self.scroll.get_mut().page(self.selected, forward) {
                    self.selected = next;
                }
            }
            KeyCode::Up | KeyCode::Down | KeyCode::Home | KeyCode::End => {
                self.move_selection(key.code);
            }
            KeyCode::Tab | KeyCode::BackTab => {
                let focus = if self.focus == Focus::List {
                    Focus::Search
                } else {
                    Focus::List
                };
                self.set_focus(focus);
            }
            KeyCode::Char('/') if self.list_shortcut(key) => {
                self.set_focus(Focus::Search);
            }
            KeyCode::Char('j' | 'k') if self.list_shortcut(key) => {
                self.move_selection(key.code);
            }
            _ => self.edit_search(key),
        }

        Result::Keep
    }

    fn list_shortcut(&self, key: KeyEvent) -> bool {
        self.focus == Focus::List && key.modifiers.is_empty()
    }

    fn move_selection(&mut self, code: KeyCode) {
        self.selected = move_list_selection(code, self.selected, self.matches.len(), 0);
        self.scroll.get_mut().reveal_selection();
    }

    fn edit_search(&mut self, key: KeyEvent) {
        if key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::SUPER)
        {
            return;
        }

        let changed = match key.code {
            KeyCode::Char(character) if !character.is_control() => {
                self.set_focus(Focus::Search);
                self.search.insert_char(character);
                true
            }
            KeyCode::Backspace | KeyCode::Delete | KeyCode::Left | KeyCode::Right
                if self.focus == Focus::Search =>
            {
                edit_text(&mut self.search, key)
            }
            _ => false,
        };
        if changed {
            self.refilter();
        }
    }

    fn set_focus(&mut self, focus: Focus) {
        self.focus = focus;
        let caret = match focus {
            Focus::Search => Style::new().fg(theme::CANVAS).bg(theme::FOCUS),
            Focus::List => {
                self.scroll.get_mut().reveal_selection();
                Style::default()
            }
        };
        self.search.set_cursor_style(caret);
    }

    fn mouse(&mut self, mouse: MouseEvent) -> Result {
        let scroll = self.scroll.get_mut();
        if scroll.wheel(mouse) {
            let window = scroll.start()..scroll.visible_end(self.matches.len());
            scroll.reveal_selection();
            self.selected = clamp_selection(self.selected, &window);
            return Result::Keep;
        }
        if let Some(scroll) = scroll.mouse(mouse) {
            if let Scroll::To(window) = scroll {
                self.scroll.get_mut().reveal_selection();
                self.selected = clamp_selection(self.selected, &window);
            }
            return Result::Keep;
        }

        let (body, start) = *self.hit_area.get_mut();
        let point = Position::new(mouse.column, mouse.row);
        if mouse.kind != MouseEventKind::Down(MouseButton::Left) {
            return Result::Keep;
        }

        let [apply, cancel, toggle] = self.actions.get();
        if apply.contains(point) && !self.list_hidden.get() {
            return self.apply();
        }
        if cancel.contains(point) {
            return Result::Close;
        }

        if toggle.contains(point) {
            self.toggle();
        } else if self.search_area.get().contains(point) {
            self.set_focus(Focus::Search);
        } else if body.contains(point) {
            self.selected = start + usize::from(point.y - body.y);
            if !self.is_checklist() {
                return self.apply();
            }
            self.set_focus(Focus::List);
            self.toggle();
        }

        Result::Keep
    }

    fn is_checklist(&self) -> bool {
        matches!(
            self.entries.first().map(|entry| &entry.choice),
            Some(Choice::Subject(None))
        )
    }

    fn apply(&self) -> Result {
        let Some(&index) = self.matches.get(self.selected) else {
            return Result::Keep;
        };

        match &self.entries[index].choice {
            Choice::Subject(_) if self.origin == DraftOrigin::Untouched => Result::Close,
            Choice::Subject(_) => Result::Apply(self.draft.clone()),
            Choice::Date(date) => Result::Jump(*date),
        }
    }

    fn toggle(&mut self) {
        let Some(&index) = self.matches.get(self.selected) else {
            return;
        };
        self.scroll.get_mut().reveal_selection();

        match &self.entries[index].choice {
            Choice::Subject(None) if self.origin == DraftOrigin::Saved => {
                self.draft = None;
            }
            Choice::Subject(None) => {
                if self.entries.len() > 1 && self.draft.is_none() {
                    self.draft = Some(BTreeSet::new());
                    self.origin = DraftOrigin::Explicit;
                } else {
                    self.draft = None;
                    self.origin = DraftOrigin::All;
                }
            }
            Choice::Subject(Some(key)) => {
                if self.origin == DraftOrigin::Untouched {
                    self.origin = if self.draft.is_none() {
                        DraftOrigin::All
                    } else {
                        DraftOrigin::Explicit
                    };
                }

                let checked = self.draft.get_or_insert_default();
                if !checked.remove(key) {
                    checked.insert(key.clone());
                } else if checked.is_empty()
                    && matches!(self.origin, DraftOrigin::All | DraftOrigin::Saved)
                {
                    // Undoing the last choice restores All unless it was explicitly cleared.
                    self.draft = None;
                }
            }
            Choice::Date(_) => {}
        }
    }

    fn is_checked(&self, key: Option<&str>) -> bool {
        match (&self.draft, key) {
            (None, None) => true,
            (Some(keys), Some(key)) => keys.contains(key),
            _ => false,
        }
    }

    fn refilter(&mut self) {
        let query = self.search.lines()[0].to_lowercase();
        let words: Vec<_> = query.split_whitespace().collect();
        let exact = query.trim();
        let native =
            exact.starts_with("doaj:") && crate::taxonomy::subscription_route(exact).is_some();
        self.matches = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                if native {
                    return matches!(&entry.choice, Choice::Subject(Some(key)) if key == exact);
                }
                words.iter().all(|word| entry.searchable.contains(word))
            })
            .map(|(index, _)| index)
            .collect();

        // Keep column widths stable, but qualify a route only while its
        // other saved scope is also in the filtered list.
        if self.origin != DraftOrigin::Saved {
            let shown: Vec<_> = self
                .matches
                .iter()
                .filter_map(|&index| match &self.entries[index].choice {
                    Choice::Subject(Some(key)) => Some(key.as_str()),
                    _ => None,
                })
                .collect();
            let codes: Vec<_> = self
                .matches
                .iter()
                .filter_map(|&index| {
                    let Choice::Subject(Some(key)) = &self.entries[index].choice else {
                        return None;
                    };
                    (key.starts_with("doaj:") || key.starts_with("epmc:"))
                        .then(|| (index, subscription_details(key, &shown).0))
                })
                .collect();
            for (index, code) in codes {
                self.entries[index].code = code;
            }
        }

        self.selected = 0;
        *self.scroll.get_mut() = ListScroll::default();
    }

    pub fn hover_actions(&self, frame: &mut Frame, hover: &theme::Hover) {
        let (list, _) = self.hit_area.get();
        hover.paint_rows(frame, list.rows());
        hover.paint_all(frame, self.actions.get());
    }

    pub fn draw(&self, frame: &mut Frame) {
        let height = u16::try_from(self.entries.len())
            .unwrap_or(u16::MAX)
            .clamp(1, MAX_ROWS)
            + CHROME_ROWS;
        let width = if self.is_checklist() {
            CHECKLIST_WIDTH
        } else {
            DATE_WIDTH
        };
        let area = frame
            .area()
            .centered(Constraint::Length(width), Constraint::Length(height));
        self.list_hidden.set(true);
        self.actions.set([Rect::default(); 3]);
        self.search_area.set(Rect::default());
        self.hit_area.set((Rect::default(), 0));
        if area.is_empty() {
            self.clear_scroll_geometry();
            return;
        }

        theme::draw_dialog(frame, area, self.title);

        let mut body = dialog_content(area);
        if body.is_empty() {
            self.clear_scroll_geometry();
            return;
        }

        let boxed = body.height >= SEARCH_BOX_HEIGHT + MIN_ROWS_BELOW_SEARCH;
        let search_height = if boxed { SEARCH_BOX_HEIGHT } else { 1 };
        let search = Rect {
            height: search_height,
            ..body
        };
        self.draw_search(frame, search);

        body.y += search_height;
        body.height -= search_height;
        if body.height > 1 && (boxed || !self.is_checklist()) {
            body.y += 1;
            body.height -= 1;
        }

        // The checklist needs a mouse target for applying even with a scrolling list.
        if self.is_checklist() && body.height > 1 {
            let min_rows = if boxed { 1 } else { body.height };
            let [list, rule, footer] = shortcut_rows(body, 1, min_rows);
            body = list;
            draw_footer_rule(frame, rule);
            self.actions.set(draw_checklist_actions(
                frame,
                footer,
                !self.matches.is_empty(),
            ));
        } else if !self.is_checklist() && body.height > 1 {
            let [list, rule, footer] = shortcut_rows(body, 1, 1);
            body = list;
            draw_footer_rule(frame, rule);

            let close = ("Esc", "Close");
            let actions = if self.matches.is_empty() {
                let [close] = draw_dialog_actions(frame, footer, [close], false);
                [Rect::default(), close, Rect::default()]
            } else {
                let keys = [("Enter", "Select"), close, ("↑/↓", "Move")];
                let [select, close, _] = draw_dialog_actions(frame, footer, keys, true);
                [select, close, Rect::default()]
            };
            self.actions.set(actions);
        }

        self.draw_matches(frame, body, area.width < width);
    }

    fn draw_search(&self, frame: &mut Frame, area: Rect) {
        self.search_area.set(area);

        // Keep the field edges even when the list needs the top and bottom rows.
        let borders = if area.height == SEARCH_BOX_HEIGHT {
            Borders::ALL
        } else {
            Borders::LEFT | Borders::RIGHT
        };
        let field = Block::new()
            .borders(borders)
            .border_style(theme::focus_rail(self.focus == Focus::Search))
            .padding(Padding::horizontal(1));
        let input = field.inner(area);

        if input.width < MIN_QUERY_COLUMNS {
            draw_single_line(frame, Rect { height: 1, ..area }, &self.search);
            return;
        }

        frame.render_widget(field, area);
        draw_single_line(frame, input, &self.search);
    }

    fn draw_matches(&self, frame: &mut Frame, area: Rect, narrow: bool) {
        if area.is_empty() || self.matches.is_empty() {
            self.clear_scroll_geometry();
            if !area.is_empty() {
                frame.render_widget(
                    Line::styled("No matches", theme::muted()),
                    Rect { height: 1, ..area },
                );
            }
            return;
        }

        let mut scroll = self.scroll.borrow_mut();
        let rows = ListRows::single_lines(self.matches.len(), area.height);
        let window = scroll.visible(&rows, Some(self.selected));

        // Borrow the right inset only when a visible subject would otherwise be cut off.
        let saved = self.origin == DraftOrigin::Saved;
        let mut area = area;
        if self.is_checklist() && narrow {
            let longest = window
                .clone()
                .map(|index| {
                    let entry = &self.entries[self.matches[index]];
                    entry
                        .line(self.widest_code, narrow, saved.then_some(u16::MAX))
                        .width()
                        + usize::from(terminal_icons::CHECKBOX_WIDTH)
                })
                .max()
                .unwrap_or_default();
            let extra = longest.saturating_sub(usize::from(rows.body(area).width));
            let inset = area.x.saturating_sub(frame.area().x + 1);
            area.width += inset.min(extra as u16);
        }
        let body = rows.body(area);
        let hit = Rect {
            height: window.len() as u16,
            ..body
        };
        let min_width = if saved {
            terminal_icons::CHECKBOX_WIDTH + MIN_SAVED_NAME_COLUMNS
        } else {
            3
        };
        self.list_hidden
            .set(hit.width < min_width || hit.is_empty());
        if !self.list_hidden.get() {
            self.hit_area.set((hit, window.start));
        }

        let saved_width = saved.then_some(body.width);
        for (row, index) in window.clone().enumerate() {
            let bounds = Rect::new(body.x, body.y + row as u16, body.width, 1);
            let entry = &self.entries[self.matches[index]];
            let style = if index == self.selected {
                theme::title(self.focus == Focus::List).bg(theme::PICKER_SELECTION)
            } else {
                theme::dialog()
            };

            let mut line = entry.line(self.widest_code, narrow, saved_width);
            if let Choice::Subject(key) = &entry.choice {
                let checked = self.is_checked(key.as_deref());
                line.spans.insert(0, terminal_icons::checkbox(checked));
            }
            frame.render_widget(Paragraph::new(line).style(style), bounds);
        }

        scroll.draw(frame, area, rows, window.start, true);
    }

    fn clear_scroll_geometry(&self) {
        let mut scroll = self.scroll.borrow_mut();
        scroll.clear_geometry();
        scroll.cancel_drag();
    }
}

#[test]
fn dialog_frame_and_keys() {
    use crate::workspace::dialog_tests::assert_dialog;
    let picker = Picker::subjects(vec!["cs.AI", "cs.LG"], None);
    assert_dialog("Starred subjects", "Enter", |frame| picker.draw(frame));
    let dates = Picker::dates([Date::MIN].into_iter());
    assert_dialog(dates.title.trim(), "Enter", |frame| dates.draw(frame));
    crate::workspace::dialog_tests::assert_compact_footer(26, 8, "Enter  Select", |frame| {
        dates.draw(frame)
    });
    let mut empty = Picker::subjects(vec!["cs.AI"], None);
    empty.edit_search(KeyCode::Char('z').into());
    empty.edit_search(KeyCode::Char('z').into());
    assert_dialog("Starred subjects", "Esc", |frame| empty.draw(frame));
}

#[test]
fn saved_dialog_frame_and_keys() {
    use crate::workspace::dialog_tests::assert_dialog;

    let subjects = ["cs.AI".into(), "math.KT".into()];
    let mut picker = Picker::saved_subjects(&subjects, ["math.KT"].into_iter());
    assert_dialog("Filter saved papers", "Enter", |frame| picker.draw(frame));

    picker.edit_search(KeyCode::Char('z').into());
    picker.edit_search(KeyCode::Char('z').into());
    assert_dialog("Filter saved papers", "Esc", |frame| picker.draw(frame));
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend, buffer::Buffer};

    #[test]
    fn saved_names_without_codes_stay_visible_beside_coded_subjects() {
        let subjects = ["Uncategorized".into(), "cs.AI".into()];
        let mut picker = Picker::saved_subjects(&subjects, std::iter::empty());
        press(&mut picker, KeyCode::Down);

        draw(&picker, 6, 16);
        press(&mut picker, KeyCode::Char(' '));
        assert!(picker.draft.is_none());
        assert!(picker.hit_area.get().0.is_empty());

        for width in 7..=16 {
            let view = draw(&picker, width, 16);
            let (list, _) = picker.hit_area.get();
            let row = |y| -> String {
                (list.x..list.right())
                    .map(|x| view[(x, y)].symbol())
                    .collect()
            };
            assert!(row(list.y + 1).contains("Un"), "width {width}");
            assert!(row(list.y + 2).contains("cs"), "width {width}");

            press(&mut picker, KeyCode::Char(' '));
            assert_eq!(picker.draft, Some(BTreeSet::from([subjects[0].clone()])));
            let click = mouse(MouseEventKind::Down(MouseButton::Left), list.x, list.y + 1);
            picker.handle(click);
            assert!(picker.draft.is_none());
        }

        let view = draw(&picker, 54, 16);
        let (list, _) = picker.hit_area.get();
        let name: String = (list.x..list.right())
            .map(|x| view[(x, list.y + 1)].symbol())
            .collect();
        assert!(name.contains("Uncategorized"));
    }

    #[test]
    fn long_saved_names_show_truncation_before_the_scrollbar() {
        let subjects = [
            "astro-ph.CO".into(),
            "cs.CE".into(),
            "cs.LG".into(),
            "stat.ML".into(),
        ];
        let picker = Picker::saved_subjects(&subjects, std::iter::empty());
        let view = draw(&picker, 36, 12);
        let (list, _) = picker.hit_area.get();
        assert_eq!(view[(list.right() - 1, list.y + 2)].symbol(), "…");
    }

    #[test]
    fn saved_subject_refresh_applies_the_visible_filter_even_without_a_toggle() {
        let mut picker = Picker::saved_subjects(&["cs.AI".into()], ["cs.AI"].into_iter());
        picker.refresh_saved_subjects(&["cs.CC".into()]);

        assert!(picker.is_checked(None));
        assert!(matches!(picker.apply(), Result::Apply(None)));
        assert!(matches!(
            picker.handle(Event::Key(KeyCode::Esc.into())),
            Result::Close
        ));
    }

    #[test]
    fn clearing_the_last_saved_subject_restores_all() {
        let mut picker = Picker::saved_subjects(&["cs.AI".into()], ["cs.AI"].into_iter());
        picker.toggle();
        assert!(picker.is_checked(None));

        press(&mut picker, KeyCode::Home);
        picker.toggle();
        assert!(matches!(picker.apply(), Result::Apply(None)));
    }

    #[test]
    fn saved_subject_refresh_preserves_search_and_surviving_draft_keys() {
        let subjects = ["cs.AI".into(), "cs.CC".into(), "cs.LG".into()];
        let mut picker = Picker::saved_subjects(&subjects, ["cs.AI"].into_iter());
        picker.handle(Event::Paste("cs.".into()));
        press(&mut picker, KeyCode::End);
        press(&mut picker, KeyCode::Char(' '));

        picker.refresh_saved_subjects(&["cs.CC".into(), "cs.LG".into(), "math.AG".into()]);
        let view = draw(&picker, 58, 18);
        let (list, _) = picker.hit_area.get();
        assert_eq!(list.height, 2);
        assert_eq!(picker.selected, 1);
        assert_row(&view, list, 1, "☑ cs.LG");
        assert_eq!(picker.draft, Some(BTreeSet::from(["cs.LG".into()])));
    }

    #[test]
    fn subject_names_stay_aligned_when_the_longest_code_is_hidden() {
        let subjects = vec![
            "astro-ph.CO",
            "hep-ex",
            "subfield:1704",
            "subfield:1800",
            "cs.AI",
        ];
        let mut picker = Picker::subjects(subjects, None);

        let wide = draw(&picker, 141, 35);
        let (list, _) = picker.hit_area.get();
        assert_row(&wide, list, 0, "☑ All subjects");
        assert_eq!(wide[(list.x, list.y)].fg, theme::ACCENT);
        assert_eq!(wide[(list.x, list.y)].bg, theme::PICKER_SELECTION);

        assert_row(&wide, list, 1, "☐ astro.CO  Cosmology");
        assert_row(&wide, list, 2, "☐ hep.EX    High Energy");
        assert_row(
            &wide,
            list,
            3,
            "☐ cs.CGCA   Computer Graphics and Computer-Aided Design",
        );
        assert_row(&wide, list, 4, "☐ dec.GDS   General Decision Sciences");
        assert_row(&wide, list, 5, "☐ cs.AI     Artificial Intelligence");
        assert_eq!(
            wide[(list.x + terminal_icons::CHECKBOX_WIDTH, list.y + 1)].fg,
            theme::ACCENT
        );

        let compact = draw(&picker, 58, 18);
        let (list, _) = picker.hit_area.get();
        assert_row(&compact, list, 1, "☐ astro.CO Cosmology");
        assert_row(
            &compact,
            list,
            3,
            "☐ cs.CGCA  Computer Graphics and Computer-Aided Design",
        );

        press(&mut picker, KeyCode::End);
        let scrolled = draw(&picker, 40, 8);
        let (list, start) = picker.hit_area.get();
        assert!(start > 1);
        assert_row(&scrolled, list, list.height - 1, "☐ cs.AI    Artificial");

        picker.handle(Event::Paste("cs.AI".into()));
        let filtered = draw(&picker, 40, 8);
        let (list, _) = picker.hit_area.get();
        assert_row(&filtered, list, 0, "☐ cs.AI    Artificial Intelligence");
    }

    fn assert_row(screen: &Buffer, list: Rect, row: u16, expected: &str) {
        let text: String = (list.x..list.right())
            .map(|x| screen[(x, list.y + row)].symbol())
            .collect();

        assert!(
            text.replace('', "☑")
                .replace('', "☐")
                .starts_with(expected),
            "expected {expected:?} in {text:?}"
        );
    }

    #[test]
    fn toggling_a_star_twice_restores_all_including_future_stars() {
        let mut picker = Picker::subjects(vec!["cs.AI", "hep-ex"], None);
        assert!(picker.is_checked(None));
        assert!(!picker.is_checked(Some("cs.AI")));

        press(&mut picker, KeyCode::Down);
        press(&mut picker, KeyCode::Char(' '));
        assert!(!picker.is_checked(None));
        assert!(picker.is_checked(Some("cs.AI")));

        press(&mut picker, KeyCode::Char(' '));
        assert!(picker.is_checked(None));
        assert!(matches!(picker.apply(), Result::Apply(None)));
    }

    #[test]
    fn choosing_all_replaces_individual_checks_and_allows_a_fresh_selection() {
        let saved = BTreeSet::from(["cs.AI".into(), "hep-ex".into()]);
        let mut picker = Picker::subjects(vec!["cs.AI", "hep-ex"], Some(&saved));
        assert!(!picker.is_checked(None));

        picker.toggle();
        assert!(picker.is_checked(None));
        assert!(!picker.is_checked(Some("cs.AI")));
        assert!(!picker.is_checked(Some("hep-ex")));

        picker.handle(Event::Paste("hep-ex".into()));
        picker.toggle();
        assert!(!picker.is_checked(None));
        assert!(matches!(
            picker.apply(),
            Result::Apply(Some(keys)) if keys == BTreeSet::from(["hep-ex".into()])
        ));
    }

    #[test]
    fn a_saved_subset_stays_explicit_when_the_other_stars_are_removed() {
        let saved = BTreeSet::from(["cs.AI".into()]);
        let mut picker = Picker::subjects(vec!["cs.AI"], Some(&saved));
        assert!(!picker.is_checked(None));
        assert!(matches!(picker.apply(), Result::Close));

        press(&mut picker, KeyCode::Home);
        press(&mut picker, KeyCode::Char(' '));
        assert!(matches!(picker.apply(), Result::Apply(None)));
    }

    #[test]
    fn mixed_picker_displays_names_and_returns_the_exact_subscription() {
        let subjects = vec!["cs.AI", "field:17", "subfield:1702"];
        let mut picker =
            Picker::subjects(subjects, Some(&BTreeSet::from(["subfield:1702".into()])));

        let entry = &picker.entries[picker.selected];
        assert_eq!(entry.code, "cs.AI OpenAlex");
        assert_eq!(entry.label, "Artificial Intelligence");
        assert!(picker.is_checked(Some("subfield:1702")));

        picker.toggle();
        picker.handle(Event::Paste("Computer Science".into()));
        assert_eq!(picker.matches.len(), 1);
        picker.toggle();
        assert!(matches!(
            picker.apply(),
            Result::Apply(Some(keys)) if keys == BTreeSet::from(["field:17".into()])
        ));
    }

    #[test]
    fn doaj_exact_key_does_not_match_a_longer_native_key_or_keep_a_duplicate_label() {
        let subscriptions = vec![
            "doaj:linguistics",
            "doaj:linguistics-and-language-social-sciences",
            "subfield:1203",
        ];
        let mut picker = Picker::subjects(subscriptions, None);
        picker.handle(Event::Paste("doaj:linguistics".into()));
        assert_eq!(picker.matches.len(), 1);
        let entry = &picker.entries[picker.matches[0]];
        assert!(!entry.code.contains("DOAJ"));
        picker.toggle();
        assert!(matches!(
            picker.apply(),
            Result::Apply(Some(keys)) if keys == BTreeSet::from(["doaj:linguistics".into()])
        ));
    }

    #[test]
    fn mixed_picker_finds_both_native_scopes_by_their_shared_browse_name_and_code() {
        for term in ["eng.SY", "Systems and Control"] {
            let mut picker = Picker::subjects(vec!["eess.SY", "subfield:2207"], None);
            picker.handle(Event::Paste(term.into()));
            assert_eq!(picker.matches.len(), 2);

            press(&mut picker, KeyCode::Down);
            picker.toggle();
            assert!(matches!(
                picker.apply(),
                Result::Apply(Some(keys)) if keys == BTreeSet::from(["subfield:2207".into()])
            ));
        }
    }

    #[test]
    fn subscription_codes_distinguish_providers_and_cross_listed_categories() {
        for (key, code) in [
            ("eess.SP", "cs.SP"),
            ("q-bio.MN", "mol.MN"),
            ("physics.bio-ph", "mol.BP"),
            ("subfield:1304", "mol.BP OpenAlex"),
            ("physics.geo-ph", "geo.GPH"),
            ("subfield:1908", "geo.GPH OpenAlex"),
            ("physics.chem-ph", "chem.CP"),
            ("cs.LG", "cs.LG"),
            ("stat.ML", "stat.ML"),
        ] {
            let entry = Entry::subject(key, &[key]);
            assert_eq!(entry.code, code);
            assert!(matches!(entry.choice, Choice::Subject(Some(native)) if native == key));
        }
    }

    #[test]
    fn mathematical_physics_search_keeps_the_two_arxiv_subscriptions_distinct() {
        for (query, expected) in [
            ("math-ph", "math-ph"),
            ("math.PH", "math-ph"),
            ("math.MP", "math.MP"),
        ] {
            let mut picker = Picker::subjects(vec!["math.MP", "math-ph"], None);
            picker.handle(Event::Paste(query.into()));
            assert_eq!(picker.matches.len(), 1, "{query}");

            picker.toggle();
            assert!(matches!(
                picker.apply(),
                Result::Apply(Some(keys)) if keys == BTreeSet::from([expected.into()])
            ));
        }
    }

    #[test]
    fn earlier_display_codes_find_followed_subjects_without_merging_native_scopes() {
        let subscriptions = vec![
            "physics.bio-ph",
            "subfield:1304",
            "physics.geo-ph",
            "physics.chem-ph",
        ];

        for (query, expected) in [
            ("Biological Physics", 1),
            ("phys.BIO", 2),
            ("mol.BP", 2),
            ("phys.GEO", 1),
            ("phys.CHM", 1),
            ("physics.bio-ph", 1),
        ] {
            let mut picker = Picker::subjects(subscriptions.clone(), None);
            picker.handle(Event::Paste(query.into()));
            assert_eq!(picker.matches.len(), expected, "{query}");
        }
    }

    #[test]
    fn apply_uses_a_green_enter_keycap_and_clickable_label() {
        for width in [120, 54, 36] {
            let starred = Picker::subjects(vec!["cs.AI", "hep-ex"], None);
            let saved =
                Picker::saved_subjects(&["cs.AI".into(), "hep-ex".into()], std::iter::empty());

            for mut picker in [starred, saved] {
                let buffer = draw(&picker, width, 16);
                let [apply, _, toggle] = picker.actions.get();
                let text: String = (apply.x..apply.right())
                    .map(|x| buffer[(x, apply.y)].symbol())
                    .collect();
                assert!(text.contains("Enter") && text.contains("Apply"), "{text}");
                let key = apply.x + text.find("Enter").unwrap() as u16;
                for x in key..key + 5 {
                    assert_eq!(buffer[(x, apply.y)].bg, theme::PRIMARY_ACTION);
                }

                let click = |area: Rect| {
                    mouse(
                        MouseEventKind::Down(MouseButton::Left),
                        area.right() - 1,
                        area.y,
                    )
                };
                assert!(matches!(picker.handle(click(toggle)), Result::Keep));
                assert!(matches!(picker.handle(click(apply)), Result::Apply(_)));
            }
        }
    }

    #[test]
    fn no_search_matches_prevent_applying_a_hidden_toggle() {
        let mut picker = Picker::subjects(vec!["cs.AI", "hep-ex"], None);
        press(&mut picker, KeyCode::Char('/'));
        for character in "high energy".chars() {
            press(&mut picker, KeyCode::Char(character));
        }

        assert!(picker.matches.is_empty());
        assert!(matches!(press(&mut picker, KeyCode::Enter), Result::Keep));

        let empty = draw(&picker, 58, 18);
        let [apply, cancel, toggle] = picker.actions.get();
        assert!(apply.is_empty() && toggle.is_empty());
        assert!(!cancel.is_empty());
        assert!(
            !empty
                .content
                .iter()
                .any(|cell| cell.bg == theme::PRIMARY_ACTION)
        );

        for _ in "energy".chars() {
            press(&mut picker, KeyCode::Backspace);
        }
        assert_eq!(picker.search.lines()[0], "high");
        draw(&picker, 58, 18);
        assert!(matches!(
            press(&mut picker, KeyCode::Enter),
            Result::Apply(Some(keys)) if keys == BTreeSet::from(["hep-ex".into()])
        ));
    }

    #[test]
    fn subject_focus_switches_between_navigation_and_literal_search() {
        let mut picker = Picker::subjects(vec!["cs.LG", "math.KT", "cs.NI"], None);
        assert_eq!(picker.focus, Focus::List);

        assert!(matches!(
            press(&mut picker, KeyCode::Char('j')),
            Result::Keep
        ));
        assert_eq!(picker.selected, 1);
        press(&mut picker, KeyCode::Char('k'));
        assert_eq!(picker.selected, 0);
        assert!(picker.search.lines()[0].is_empty());

        press(&mut picker, KeyCode::Char('/'));
        press(&mut picker, KeyCode::Char('j'));
        press(&mut picker, KeyCode::Char('k'));
        assert_eq!(picker.search.lines()[0], "jk");
        assert!(picker.matches.is_empty());
        assert!(matches!(press(&mut picker, KeyCode::Enter), Result::Keep));

        let mut picker = Picker::subjects(vec!["cs.LG", "math.KT", "cs.NI"], None);
        press(&mut picker, KeyCode::Tab);
        for character in "k-theory".chars() {
            press(&mut picker, KeyCode::Char(character));
        }
        assert_eq!(picker.focus, Focus::Search);
        assert_eq!(picker.search.lines()[0], "k-theory");
        press(&mut picker, KeyCode::Char(' '));
        assert!(matches!(
            press(&mut picker, KeyCode::Enter),
            Result::Apply(Some(keys)) if keys == BTreeSet::from(["math.KT".into()])
        ));
    }

    #[test]
    fn navigation_works_with_search_focused_or_with_focus_returned_to_the_list() {
        let mut picker = Picker::subjects(vec!["cs.LG", "cs.NI"], None);
        for character in "ing".chars() {
            press(&mut picker, KeyCode::Char(character));
        }
        assert_eq!(picker.focus, Focus::Search);

        press(&mut picker, KeyCode::Down);
        assert_eq!(picker.selected, 1);
        assert_eq!(picker.focus, Focus::Search);

        press(&mut picker, KeyCode::BackTab);
        press(&mut picker, KeyCode::Char('k'));
        assert_eq!(picker.selected, 0);
        assert_eq!(picker.search.lines()[0], "ing");
        assert!(matches!(press(&mut picker, KeyCode::Esc), Result::Close));
    }

    #[test]
    fn compact_scrollbar_tracks_keyboard_wheel_and_drag_before_mouse_selection() {
        let subjects = [
            "cs.AI", "cs.AR", "cs.CC", "cs.CE", "cs.CG", "cs.CL", "cs.CV", "cs.CY",
        ];
        let mut picker = Picker::subjects(subjects.to_vec(), None);
        let initial = draw(&picker, 40, 8);
        let (list, start) = picker.hit_area.get();
        let track_x = list.right();
        assert_eq!(start, 0);
        assert_eq!(list.height, 3);
        assert_eq!(initial[(track_x, list.y)].symbol(), "▐");

        press(&mut picker, KeyCode::PageDown);
        let page = draw(&picker, 40, 8);
        assert_eq!(picker.hit_area.get().1, usize::from(list.height));
        assert_eq!(page[(track_x, list.y)].symbol(), "▕");

        press(&mut picker, KeyCode::Home);
        draw(&picker, 40, 8);
        let wheel = mouse(MouseEventKind::ScrollDown, list.x, list.y);
        assert!(matches!(picker.handle(wheel), Result::Keep));
        let wheeled = draw(&picker, 40, 8);
        assert_eq!(picker.hit_area.get().1, 1);
        assert_eq!(picker.selected, 1);

        let thumb_y = (list.y..list.bottom())
            .find(|&row| wheeled[(track_x, row)].symbol() == "▐")
            .unwrap();
        let grab = mouse(MouseEventKind::Down(MouseButton::Left), track_x, thumb_y);
        let drag = mouse(
            MouseEventKind::Drag(MouseButton::Left),
            track_x,
            list.bottom(),
        );
        let release = mouse(
            MouseEventKind::Up(MouseButton::Left),
            track_x,
            list.bottom(),
        );
        assert!(matches!(picker.handle(grab), Result::Keep));
        assert!(matches!(picker.handle(drag), Result::Keep));
        assert!(matches!(picker.handle(release), Result::Keep));

        let bottom = draw(&picker, 40, 8);
        assert_eq!(
            picker.hit_area.get().1,
            subjects.len() + 1 - usize::from(list.height)
        );
        assert_eq!(bottom[(track_x, list.bottom() - 1)].symbol(), "▐");

        let click = mouse(
            MouseEventKind::Down(MouseButton::Left),
            list.x,
            list.bottom() - 1,
        );
        assert!(matches!(picker.handle(click), Result::Keep));
        assert!(matches!(
            picker.apply(),
            Result::Apply(Some(keys)) if keys == BTreeSet::from(["cs.CY".into()])
        ));
    }

    #[test]
    fn search_border_tracks_focus_without_moving_the_results() {
        for (width, height) in [(141, 35), (58, 18), (40, 8)] {
            let mut picker = Picker::subjects(vec!["cs.AI", "hep-ex"], None);
            let initial = draw(&picker, width, height);
            let search = picker.search_area.get();
            let row = search.y + search.height / 2;
            let (list, _) = picker.hit_area.get();

            assert_eq!(initial[(search.x, row)].symbol(), "│");
            assert_eq!(initial[(search.x, row)].fg, theme::MUTED);
            if height >= 18 {
                assert_eq!(initial[(search.x, search.y)].symbol(), "┌");
                assert_eq!(
                    initial[(search.right() - 1, search.bottom() - 1)].symbol(),
                    "┘"
                );
            }

            let click = mouse(MouseEventKind::Down(MouseButton::Left), search.x, search.y);
            picker.handle(click);
            press(&mut picker, KeyCode::Char('c'));
            let editing = draw(&picker, width, height);
            assert_eq!(editing[(search.x, row)].fg, theme::FOCUS);
            assert_eq!(editing[(search.x + 2, row)].symbol(), "c");
            assert_eq!(picker.hit_area.get().0.y, list.y);

            press(&mut picker, KeyCode::Tab);
            let idle = draw(&picker, width, height);
            assert_eq!(idle[(search.x, row)].fg, theme::MUTED);
            assert_eq!(idle[(search.x + 2, row)].symbol(), "c");
        }
    }

    #[test]
    fn narrow_search_keeps_the_query_visible_instead_of_the_border() {
        let mut picker = Picker::subjects(vec!["cs.AI"], None);
        press(&mut picker, KeyCode::Char('c'));

        let screen = draw(&picker, 6, 8);
        let search = picker.search_area.get();
        assert_row(&screen, search, 0, "c");
        assert_eq!(screen[(search.x + 1, search.y)].bg, theme::FOCUS);
    }

    #[test]
    fn subject_search_reveals_the_full_query_after_widening() {
        let mut picker = Picker::subjects(vec!["cs.AI"], None);
        picker.handle(Event::Paste("machine learning".into()));
        draw(&picker, 10, 8);

        let wide = draw(&picker, 58, 18);
        let text: String = wide.content().iter().map(|cell| cell.symbol()).collect();
        assert!(text.contains("machine learning"), "{text}");
    }

    #[test]
    fn clicking_search_focuses_input_and_a_single_match_hides_the_scrollbar() {
        let mut picker = Picker::subjects(vec!["cs.LG", "math.KT", "cs.NI", "cs.AI"], None);
        let overflowing = draw(&picker, 40, 8);
        assert!(
            overflowing
                .content()
                .iter()
                .any(|cell| cell.symbol() == "▐")
        );

        let search = picker.search_area.get();
        let click = mouse(MouseEventKind::Down(MouseButton::Left), search.x, search.y);
        assert!(matches!(picker.handle(click), Result::Keep));
        assert_eq!(picker.focus, Focus::Search);
        press(&mut picker, KeyCode::Char('k'));
        press(&mut picker, KeyCode::Char('-'));

        let filtered = draw(&picker, 40, 8);
        assert!(
            filtered
                .content()
                .iter()
                .all(|cell| cell.symbol() != "▐" && cell.symbol() != "▕")
        );
        assert_eq!(picker.search.lines()[0], "k-");
        press(&mut picker, KeyCode::Char(' '));
        assert!(matches!(
            press(&mut picker, KeyCode::Enter),
            Result::Apply(Some(keys)) if keys == BTreeSet::from(["math.KT".into()])
        ));
    }

    #[test]
    fn solarized_picker_highlight_follows_the_selected_date() {
        let first = Date::from_calendar_date(2025, time::Month::January, 1).unwrap();
        for name in [
            theme::ThemeName::SolarizedDark,
            theme::ThemeName::SolarizedLight,
        ] {
            let mut picker = Picker::dates([first, first.next_day().unwrap()].into_iter());
            let mut initial = draw(&picker, 58, 17);
            let (list, _) = picker.hit_area.get();
            name.palette().paint(&mut initial, true);

            let selected = initial[(list.x, list.y)].bg;
            let idle = initial[(list.x, list.y + 1)].bg;
            assert_ne!(selected, idle);

            press(&mut picker, KeyCode::Down);
            let mut moved = draw(&picker, 58, 17);
            name.palette().paint(&mut moved, true);
            assert_eq!(moved[(list.x, list.y)].bg, idle);
            assert_eq!(moved[(list.x, list.y + 1)].bg, selected);
        }
    }

    #[test]
    fn date_picker_highlights_with_jk_and_scrolls_until_search_narrows_the_list() {
        let first_date = Date::from_calendar_date(2025, time::Month::January, 1).unwrap();
        let dates: Vec<_> = (0..8)
            .rev()
            .map(|offset| first_date + time::Duration::days(offset))
            .collect();

        let mut picker = Picker::dates(dates.iter().copied());
        let initial = draw(&picker, 40, 8);
        let (list, _) = picker.hit_area.get();
        let track_x = list.right();
        assert_eq!(initial[(track_x, list.y)].symbol(), "▐");
        assert_eq!(initial[(list.x, list.y)].fg, theme::METADATA);
        assert_eq!(initial[(list.x, list.y)].bg, theme::PICKER_SELECTION);

        for _ in 0..list.height {
            assert!(matches!(
                press(&mut picker, KeyCode::Char('j')),
                Result::Keep
            ));
        }
        draw(&picker, 40, 8);
        assert_eq!(picker.hit_area.get().1, 1);

        press(&mut picker, KeyCode::Char('k'));
        let highlighted = dates[usize::from(list.height) - 1];
        assert!(matches!(
            press(&mut picker, KeyCode::Enter),
            Result::Jump(date) if date == highlighted
        ));

        press(&mut picker, KeyCode::Char('/'));
        press(&mut picker, KeyCode::Char('j'));
        press(&mut picker, KeyCode::Char('k'));
        assert_eq!(picker.search.lines()[0], "jk");
        assert!(matches!(press(&mut picker, KeyCode::Enter), Result::Keep));

        press(&mut picker, KeyCode::Backspace);
        press(&mut picker, KeyCode::Backspace);
        for character in first_date.to_string().chars() {
            press(&mut picker, KeyCode::Char(character));
        }

        let filtered = draw(&picker, 40, 8);
        assert!(
            filtered
                .content()
                .iter()
                .all(|cell| cell.symbol() != "▐" && cell.symbol() != "▕")
        );
        assert!(matches!(
            press(&mut picker, KeyCode::Enter),
            Result::Jump(date) if date == first_date
        ));
    }

    #[test]
    fn resizing_until_the_list_is_hidden_clears_previous_mouse_targets() {
        let mut picker = Picker::subjects(vec!["cs.LG", "math.KT", "cs.NI", "cs.AI"], None);
        draw(&picker, 40, 8);
        let (list, _) = picker.hit_area.get();

        draw(&picker, 4, 2);
        assert!(matches!(press(&mut picker, KeyCode::Enter), Result::Keep));
        press(&mut picker, KeyCode::Char(' '));
        assert!(picker.origin == DraftOrigin::Untouched);
        let click = mouse(MouseEventKind::Down(MouseButton::Left), list.x, list.y);
        assert!(matches!(picker.handle(click), Result::Keep));
        assert_eq!(picker.hit_area.get(), (Rect::default(), 0));
        assert!(picker.scroll.get_mut().page(0, true).is_none());
    }

    #[test]
    fn dialog_marker_only_rows_have_no_pointer_or_keyboard_action() {
        for mut picker in [
            Picker::subjects(vec!["cs.AI"], None),
            Picker::dates([Date::MIN].into_iter()),
        ] {
            draw(&picker, 4, 8);
            assert!(picker.list_hidden.get());
            assert!(matches!(press(&mut picker, KeyCode::Enter), Result::Keep));
            for y in 1..7 {
                let click = mouse(MouseEventKind::Down(MouseButton::Left), 1, y);
                assert!(matches!(picker.handle(click), Result::Keep));
            }
            assert!(picker.origin == DraftOrigin::Untouched);
            draw(&picker, 54, 16);
            assert!(!picker.hit_area.get().0.is_empty());
        }
    }

    fn draw(picker: &Picker, width: u16, height: u16) -> Buffer {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| picker.draw(frame)).unwrap();
        terminal.backend().buffer().clone()
    }

    fn press(picker: &mut Picker, code: KeyCode) -> Result {
        let key = KeyEvent::new(code, KeyModifiers::NONE);
        picker.handle(Event::Key(key))
    }

    fn mouse(kind: MouseEventKind, column: u16, row: u16) -> Event {
        Event::Mouse(MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        })
    }
}
