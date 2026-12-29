use std::cell::Cell;

use crossterm::event::{Event, KeyCode, KeyEventKind, MouseButton, MouseEventKind};
use ratatui::{
    Frame,
    layout::{Alignment, Margin, Position, Rect},
    style::{Modifier, Style},
    text::Line,
    widgets::{Paragraph, Wrap},
};

use super::research::{RemovalConsent, SavedMemberships};
use crate::library::SavedPaper;
use crate::math::render_prose;
use crate::page_graphics::HighlightId;
use crate::paper::PaperId;
use crate::theme;

const FORM_WIDTH: u16 = 76;
const FORM_MARGIN: Margin = Margin::new(theme::PANEL_PADDING + 1, 1);
const FOOTER_HEIGHT: u16 = 4;
const BUTTON_RULE_AND_HELP_ROWS: u16 = 3;
const BUTTON_GAP: u16 = 2;
const CANCEL_WIDTH: u16 = 12;
const BUTTON_PADDING: u16 = 4;
const BODY_SPACING_ROWS: u16 = 2;
const CANCEL_LABEL: &str = "Cancel";

pub(super) enum ConfirmedAction {
    Quit,
    ClearHighlights(PaperId, usize),
    RemoveHighlight(PaperId, HighlightId),
    Remove(PaperId, RemovalConsent),
}

pub(super) struct Confirmation {
    action: ConfirmedAction,
    message: String,
    submit_focused: Cell<bool>,
    scroll: u16,
}

pub(super) enum DialogAction {
    Cancel,
    Submit,
}

struct FormLayout {
    area: Rect,
    body: Rect,
    buttons: [Rect; 2],
    rule: Rect,
    help: Rect,
    max_scroll: u16,
}

impl FormLayout {
    fn new(screen: Rect, message: &str, submit_label: &str) -> Self {
        let width = screen.width.min(FORM_WIDTH);
        let content_width = width.saturating_sub(2 * FORM_MARGIN.horizontal).max(1);
        let lines = Paragraph::new(message).wrap(Wrap { trim: false });
        let rows = u16::try_from(lines.line_count(content_width)).unwrap_or(u16::MAX);
        let form_chrome = FOOTER_HEIGHT + 2 * FORM_MARGIN.vertical + BODY_SPACING_ROWS;
        let height = screen.height.min(rows.saturating_add(form_chrome));

        let area = Rect::new(
            screen.x + (screen.width - width) / 2,
            screen.y + (screen.height - height) / 2,
            width,
            height,
        );
        let inner = area.inner(FORM_MARGIN);
        // Give up the gap, then the shortcuts, before scrolling the message.
        let available = inner.height.saturating_sub(rows);
        let compact_footer = available < BUTTON_RULE_AND_HELP_ROWS
            || usize::from(area.width.saturating_sub(2)) < confirmation_shortcuts("Select").width();
        let footer = if compact_footer {
            1
        } else {
            available.min(FOOTER_HEIGHT)
        };

        let body_height = inner.height.saturating_sub(footer);
        let top_gap = u16::from(body_height > rows);
        let body = Rect {
            y: inner.y + top_gap,
            height: body_height - top_gap,
            ..inner
        };

        let button_height = inner.height.min(1);
        let action_width = (submit_label.len() as u16 + BUTTON_PADDING).min(inner.width / 2);
        let cancel_width = CANCEL_WIDTH.min(inner.width.saturating_sub(action_width + BUTTON_GAP));
        let submit_x = inner.right().saturating_sub(action_width);
        let buttons = [
            Rect::new(
                submit_x.saturating_sub(cancel_width + BUTTON_GAP),
                body.bottom(),
                cancel_width,
                button_height,
            ),
            Rect::new(submit_x, body.bottom(), action_width, button_height),
        ];

        let help_rows = u16::from(!compact_footer);
        let mut shortcuts = super::view::dialog_content(area);

        // Compact confirmations need the full message width for all three bindings.
        if usize::from(shortcuts.width) < confirmation_shortcuts("Select").width() {
            let full_width = area.inner(Margin::new(1, 1));
            let required = confirmation_shortcuts("Select").width() as u16;
            let inset = (full_width.width.saturating_sub(required)) / 2;
            shortcuts = full_width.inner(Margin::new(inset, 0));
        }

        let [_, rule, help] = super::view::shortcut_rows(shortcuts, help_rows, 1);

        Self {
            area,
            body,
            buttons,
            rule,
            help,
            max_scroll: rows.saturating_sub(body.height),
        }
    }
}

impl Confirmation {
    pub(super) fn quit(has_unsaved_chat: bool, has_edited_excerpt: bool) -> Option<Self> {
        let message = match (has_unsaved_chat, has_edited_excerpt) {
            (false, false) => return None,
            (false, true) => "Your edited notebook excerpt will be discarded.",
            (true, false) => "Unsaved paper chats, drafts, and pending AI work will be discarded.",
            (true, true) => {
                "Your edited notebook excerpt, unsaved paper chats, drafts, and pending AI work will be discarded."
            }
        };

        Some(Self {
            action: ConfirmedAction::Quit,
            message: message.into(),
            submit_focused: Cell::default(),
            scroll: 0,
        })
    }

    pub(super) fn remove_highlight(paper: PaperId, highlight: HighlightId) -> Self {
        Self {
            message: "Remove the selected highlight from this paper?".into(),
            action: ConfirmedAction::RemoveHighlight(paper, highlight),
            submit_focused: Cell::default(),
            scroll: 0,
        }
    }

    pub(super) fn clear_highlights(id: PaperId, count: usize) -> Self {
        let noun = if count == 1 {
            "highlight"
        } else {
            "highlights"
        };
        Self {
            message: format!("Clear {count} {noun} from this paper?"),
            action: ConfirmedAction::ClearHighlights(id, count),
            submit_focused: Cell::default(),
            scroll: 0,
        }
    }

    pub(super) fn remove(record: &SavedPaper, memberships: SavedMemberships) -> Self {
        let paper = &record.paper;
        let mut affected = Vec::new();
        for (count, kind) in [
            (memberships.projects.active, "active"),
            (memberships.projects.archived, "archived"),
        ] {
            if count > 0 {
                let noun = if count == 1 { "project" } else { "projects" };
                affected.push(format!("{count} {kind} {noun}"));
            }
        }
        if memberships.queued_since.is_some() {
            affected.push("the reading queue".into());
        }

        // Keep the edition and consequences above long titles on short screens.
        let mut lines = vec![paper.id.edition_hint()];
        if !affected.is_empty() {
            lines.push(format!("Remove from {}", affected.join(", ")));
        }
        if memberships.finished {
            lines.push("Finished status cleared".into());
        }

        lines.push(render_prose(&paper.title).into_owned());
        lines.push(String::new());
        lines.push("The PDF, notes, and chat are kept.".into());

        let consent = RemovalConsent::new(record, memberships);
        Self {
            action: ConfirmedAction::Remove(paper.id.clone(), consent),
            message: lines.join("\n"),
            submit_focused: Cell::default(),
            scroll: 0,
        }
    }

    pub(super) fn into_action(self) -> ConfirmedAction {
        self.action
    }

    fn labels(&self) -> (&'static str, &'static str) {
        match self.action {
            ConfirmedAction::RemoveHighlight(..) => (" Remove highlight? ", "Remove"),
            ConfirmedAction::ClearHighlights(..) => (" Clear highlights? ", "Clear all"),
            ConfirmedAction::Quit => (" Quit Didakt? ", "Quit & discard"),
            ConfirmedAction::Remove(..) => (" Remove from Library? ", "Remove"),
        }
    }

    fn layout(&self, screen: Rect) -> FormLayout {
        let (_, label) = self.labels();
        let mut layout = FormLayout::new(screen, &self.message, label);
        let cancel_width = CANCEL_LABEL.len() as u16;
        if layout.buttons[0].width < cancel_width {
            // Use the whole row for Cancel when the buttons cannot fit side by side.
            let cancel = &mut layout.buttons[0];
            cancel.x = layout.body.x;
            cancel.width = if layout.body.width >= cancel_width {
                layout.body.width
            } else {
                0
            };
            layout.buttons[1] = Rect::default();
        }

        if layout.body.is_empty()
            || self.scroll < layout.max_scroll
            || layout.buttons[1].width < label.len() as u16 + 2
        {
            layout.buttons[1] = Rect::default();
            self.submit_focused.set(false);
        }
        layout
    }

    pub(super) fn handle(&mut self, event: Event, screen: Rect) -> Option<DialogAction> {
        let layout = self.layout(screen);
        let can_submit = !layout.buttons[1].is_empty();

        match event {
            Event::Key(key) if key.kind == KeyEventKind::Press => match key.code {
                KeyCode::Esc => return Some(DialogAction::Cancel),
                KeyCode::Left => self.submit_focused.set(false),
                KeyCode::Right if can_submit => self.submit_focused.set(true),
                KeyCode::Up => self.scroll = self.scroll.saturating_sub(1),
                KeyCode::Down => self.scroll = self.scroll.saturating_add(1),
                KeyCode::PageUp => self.scroll = self.scroll.saturating_sub(layout.body.height),
                KeyCode::PageDown => self.scroll = self.scroll.saturating_add(layout.body.height),
                KeyCode::Tab | KeyCode::BackTab if can_submit => {
                    self.submit_focused.set(!self.submit_focused.get());
                }
                KeyCode::Enter if self.submit_focused.get() => return Some(DialogAction::Submit),
                KeyCode::Enter if !layout.buttons[0].is_empty() => {
                    return Some(DialogAction::Cancel);
                }
                _ => {}
            },
            Event::Mouse(mouse) => match mouse.kind {
                MouseEventKind::ScrollUp => self.scroll = self.scroll.saturating_sub(1),
                MouseEventKind::ScrollDown => self.scroll = self.scroll.saturating_add(1),
                MouseEventKind::Down(MouseButton::Left) => {
                    let point = Position::new(mouse.column, mouse.row);
                    let [cancel, submit] = layout.buttons;
                    if cancel.contains(point) {
                        return Some(DialogAction::Cancel);
                    }
                    if can_submit && submit.contains(point) {
                        return Some(DialogAction::Submit);
                    }
                }
                _ => {}
            },
            _ => {}
        }
        self.scroll = self.scroll.min(layout.max_scroll);
        None
    }

    pub(super) fn hover_actions(&self, frame: &mut Frame, hover: &theme::Hover) {
        let layout = self.layout(frame.area());
        hover.paint_all(frame, layout.buttons);
    }

    pub(super) fn draw(&self, frame: &mut Frame) {
        let (title, submit_label) = self.labels();
        let layout = self.layout(frame.area());

        theme::draw_dialog(frame, layout.area, title);

        frame.render_widget(
            Paragraph::new(self.message.as_str())
                .wrap(Wrap { trim: false })
                .scroll((self.scroll.min(layout.max_scroll), 0)),
            layout.body,
        );

        let [cancel, submit] = layout.buttons;
        draw_button(
            frame,
            cancel,
            CANCEL_LABEL,
            !self.submit_focused.get(),
            false,
        );
        if self.scroll < layout.max_scroll {
            let more = Rect::new(
                cancel.right(),
                cancel.y,
                layout.body.right().saturating_sub(cancel.right()),
                cancel.height,
            );
            theme::draw_keys(frame, more, &[("↓", "More")], false);
        } else {
            draw_button(frame, submit, submit_label, self.submit_focused.get(), true);
        }
        if !layout.help.is_empty() {
            super::view::draw_footer_rule(frame, layout.rule);

            draw_shortcuts(frame, layout.help, !submit.is_empty());
        }
    }
}

pub(super) fn draw_shortcuts(frame: &mut Frame, area: Rect, can_submit: bool) {
    if !can_submit {
        theme::draw_keys(frame, area, &[("Enter/Esc", "Close")], false);
        return;
    }

    let mut help = confirmation_shortcuts("Activate");
    if help.width() > usize::from(area.width) {
        help = confirmation_shortcuts("Select");
    }
    if help.width() <= usize::from(area.width) {
        frame.render_widget(help, area);
    } else {
        theme::draw_keys(frame, area, &[("Esc", "Close"), ("←/→", "Move")], false);
    }
}

fn confirmation_shortcuts(enter_label: &str) -> Line<'static> {
    theme::shortcuts(&[("Enter", enter_label), ("Esc", "Close"), ("←/→", "Move")])
}

pub(super) fn draw_button(
    frame: &mut Frame,
    area: Rect,
    label: &str,
    focused: bool,
    destructive: bool,
) {
    let style = match (destructive, focused) {
        (true, true) => Style::new().bg(theme::ERROR).fg(theme::CANVAS),
        (true, false) => Style::new().fg(theme::ERROR),
        (false, true) => theme::focus_rail(true).bg(theme::SELECTION),
        (false, false) => theme::title(false),
    };
    let label = if focused && usize::from(area.width) >= label.len() + 2 {
        format!("› {label}")
    } else {
        label.to_owned()
    };
    let style = if focused {
        style.add_modifier(Modifier::BOLD)
    } else {
        style
    };
    frame.render_widget(
        Paragraph::new(label)
            .alignment(Alignment::Center)
            .style(style),
        area,
    );
}

#[test]
fn narrow_quit_requires_a_visible_cancel_button_for_enter() {
    use ratatui::{Terminal, backend::TestBackend};

    let mut confirmation = Confirmation::quit(true, true).unwrap();
    let wide = Rect::new(0, 0, 80, 24);
    confirmation.handle(Event::Key(KeyCode::Right.into()), wide);

    for width in [12, 11, 12, 26] {
        let mut terminal = Terminal::new(TestBackend::new(width, 16)).unwrap();
        terminal.draw(|frame| confirmation.draw(frame)).unwrap();
        let screen = terminal.backend().to_string();
        let area = Rect::new(0, 0, width, 16);
        let enter = confirmation.handle(Event::Key(KeyCode::Enter.into()), area);
        if width == 11 {
            assert!(!screen.contains("Cancel"), "{screen}");
            assert!(enter.is_none());
        } else {
            assert!(screen.contains("Cancel"), "{screen}");
            assert!(matches!(enter, Some(DialogAction::Cancel)));
        }
        assert!(matches!(
            confirmation.handle(Event::Key(KeyCode::Esc.into()), area),
            Some(DialogAction::Cancel)
        ));
    }
}

#[test]
fn dialog_requires_visible_consequences_before_confirming() {
    let mut confirmation = Confirmation::quit(true, true).unwrap();
    let compact = Rect::new(0, 0, 26, 5);
    let enter = Event::Key(KeyCode::Enter.into());
    let wide = Rect::new(0, 0, 120, 32);
    let right = Event::Key(KeyCode::Right.into());
    confirmation.handle(right.clone(), wide);
    assert!(confirmation.layout(compact).buttons[1].is_empty());
    for key in [KeyCode::Right, KeyCode::Tab, KeyCode::BackTab] {
        confirmation.handle(Event::Key(key.into()), compact);
        for screen in [compact, wide] {
            assert!(matches!(
                confirmation.handle(enter.clone(), screen),
                Some(DialogAction::Cancel)
            ));
        }
    }

    confirmation.handle(right, wide);
    assert!(matches!(
        confirmation.handle(enter, wide),
        Some(DialogAction::Submit)
    ));
}
