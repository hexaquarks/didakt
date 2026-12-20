use super::{Action, Activity, Destination, Event, Focus, Workspace};
use crate::{
    scrollbar::{ListRows, clamp_selection},
    theme,
    workspace::{
        input::move_list_selection,
        library::{paper_list_body, paper_list_heading},
        text::truncate,
    },
};
use crossterm::event::{KeyCode, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{
    Frame,
    layout::{Position, Rect},
    text::{Line, Span},
    widgets::Block,
};

impl Action {
    fn presentation(self) -> (&'static str, &'static str) {
        use Action::*;
        let icon = |ghostty, portable| {
            if crate::workspace::terminal_icons::ghostty_icons_available() {
                ghostty
            } else {
                portable
            }
        };

        match self {
            Opened => (icon("", "↗"), "Opened"),
            Saved => (icon("", "◆"), "Saved"),
            Removed => (icon("", "×"), "Removed"),
            CreatedNote => (icon("", "✎"), "Wrote note"),
            EditedNote => (icon("", "✐"), "Edited note"),
            ClearedNote => (icon("", "⌫"), "Cleared note"),
            Queued => (icon("", "+"), "Queued"),
            Dequeued => (icon("", "−"), "Dequeued"),
            Finished => (icon("", "✓"), "Finished"),
            RestoredQueue => (icon("", "↶"), "Restored to queue"),
            CreatedProject => (icon("", "◇"), "Created project"),
            RenamedProject => (icon("", "✎"), "Renamed project"),
            ArchivedProject => (icon("", "▣"), "Archived project"),
            RestoredProject => (icon("", "↥"), "Restored project"),
            AddedToProject => (icon("", "→"), "Added to"),
            RemovedFromProject => (icon("", "←"), "Removed from"),
            CreatedNotebook => (icon("", "▤"), "Wrote notebook"),
            EditedNotebook => (icon("", "✎"), "Edited notebook"),
            ClearedNotebook => (icon("", "⌫"), "Cleared notebook"),
            Starred => (icon("", "★"), "Favorited"),
            Unstarred => (icon("", "☆"), "Unfavorited"),
        }
    }
}

const ACTION_WIDTH: usize = "Restored to queue".len();
const COLUMN_GAP: usize = 2;
const FULL_TIMESTAMP_WIDTH: usize = 56;
const SHORT_DATE_WIDTH: usize = 32;
const CLOCK_WIDTH: usize = 16;

impl Event {
    fn line(&self, width: usize) -> Line<'static> {
        let (icon, verb) = self.action.presentation();
        let date = self.at.date();
        let clock = format!("{:02}:{:02}", self.at.hour(), self.at.minute());
        let timestamp = match width {
            FULL_TIMESTAMP_WIDTH.. => format!("{date} {clock}"),
            SHORT_DATE_WIDTH.. => {
                format!("{:02}-{:02} {clock}", u8::from(date.month()), date.day())
            }
            CLOCK_WIDTH.. => clock,
            _ => String::new(),
        };

        let mut line = Line::from(Span::styled(format!("{icon}  "), theme::ACCENT));
        let available = width.saturating_sub(timestamp.len() + 1);
        let text_width = available.saturating_sub(line.width() + COLUMN_GAP);

        // Reserve at least a third of the remaining cells for titles in narrow panes.
        let action_width = ACTION_WIDTH.min(text_width * 2 / 3);
        let action = truncate(verb, action_width);
        line.push_span(Span::styled(
            format!("{action:<action_width$}"),
            theme::muted(),
        ));
        line.push_span(Span::raw(" ".repeat(COLUMN_GAP)));

        let label = truncate(&self.label, available.saturating_sub(line.width()));
        line.push_span(Span::styled(label, theme::TEXT));
        let space = width.saturating_sub(timestamp.len() + line.width());
        line.push_span(Span::raw(" ".repeat(space)));
        line.push_span(Span::styled(timestamp, theme::muted()));
        line
    }
}

impl Activity {
    pub(in crate::workspace) fn draw(&self, frame: &mut Frame, area: Rect, focused: bool) {
        let heading = paper_list_heading(area);
        let status = self.open_error.or(self.error);
        let mut title = Line::styled("Activity", theme::page_title(focused));
        if let Some(message) = status {
            title.push_span(Span::styled(
                format!("  {message}"),
                theme::text().fg(theme::ATTENTION),
            ));
        } else {
            title.push_span(Span::styled("  UTC", theme::muted()));
        }
        frame.render_widget(Destination::Activity.heading(title, heading.width), heading);

        let area = paper_list_body(area, 1);
        let rows = ListRows::single_lines(self.events.len(), area.height);
        let body = rows.body(area);
        self.body.set(body);
        let mut scroll = self.scroll.borrow_mut();
        let visible = scroll.visible(&rows, Some(self.selected));
        let start = visible.start;
        if self.events.is_empty() && self.error.is_none() {
            frame.render_widget(
                Line::styled("No activity yet", theme::muted()),
                paper_list_heading(body),
            );
        }
        for (y, index) in (body.top()..body.bottom()).zip(visible) {
            let row = Rect::new(body.x, y, body.width, 1);
            let selected = self.selected == index;
            if selected {
                let background = if focused {
                    theme::SELECTION
                } else {
                    theme::HOVER_ROW
                };
                frame.render_widget(Block::default().style(theme::text().bg(background)), row);
            }
            let content = paper_list_heading(row);
            let line = self.events[index].line(usize::from(content.width));
            frame.render_widget(line, content);
        }
        scroll.draw(frame, area, rows, start, focused);
    }
}

impl Workspace {
    pub(in crate::workspace) fn activity_key(&mut self, key: KeyCode) {
        if key == KeyCode::Enter {
            self.open_activity();
            return;
        }
        let activity = &mut self.activity;
        activity.cancel_open();
        activity.selected = move_list_selection(
            key,
            activity.selected,
            activity.events.len(),
            usize::from(activity.body.get().height),
        );
        activity.scroll.get_mut().reveal_selection();
    }

    pub(in crate::workspace) fn activity_mouse(&mut self, mouse: MouseEvent, pane: Rect) -> bool {
        let point = Position::new(mouse.column, mouse.row);
        let activity = &mut self.activity;
        let scroll = activity.scroll.get_mut();
        if scroll.mouse(mouse).is_some() || scroll.wheel(mouse) {
            let visible = scroll.start()..scroll.visible_end(activity.events.len());
            activity.selected = clamp_selection(activity.selected, &visible);
            // The selection follows the viewport, so keep it visible on later resizes.
            scroll.reveal_selection();
            activity.cancel_open();
            return true;
        }

        if !pane.contains(point) {
            return false;
        }
        if mouse.kind == MouseEventKind::Down(MouseButton::Left) {
            let body = activity.body.get();
            if body.contains(point) {
                let index = scroll.start() + usize::from(mouse.row - body.y);
                if index < activity.events.len() {
                    activity.selected = index;
                    activity.cancel_open();
                    self.focus_pane(Focus::Content);
                }
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_and_long_actions_keep_titles_aligned() {
        let paper = super::super::tests::paper();
        let mut event = Event::paper(Action::Saved, &paper);
        event.label = "Atlas".into();

        for width in [28, 48, 96] {
            event.action = Action::Saved;
            let saved = event.line(width);
            event.action = Action::RestoredQueue;
            let restored = event.line(width);

            assert_eq!(saved.width(), width);
            assert_eq!(restored.width(), width);
            let title_column = |line: Line| {
                let text = line.to_string();
                let (prefix, _) = text.split_once("Atlas").unwrap();
                Span::raw(prefix).width()
            };
            assert_eq!(title_column(saved), title_column(restored));
        }
    }
}
