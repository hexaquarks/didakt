use std::borrow::Cow;
use std::ops::Range;

use ratatui::{
    Frame,
    layout::{Margin, Rect},
    style::Style,
    text::{Line, Span},
    widgets::{Block, Clear, Paragraph, Wrap},
};

use crate::assistant::{panel::draw_chat_status, usage::Usage};
use crate::{scrollbar::ListRows, theme};

use super::{Command, LoginPrompt, ProviderDialog, Step};

const DIALOG_WIDTH: u16 = 62;
const MESSAGE_ROWS: u16 = 3;
const ERROR_ROWS: u16 = 2;
const MIN_ROWS_WITH_FILTER_HINT: u16 = 4;
const ROW_MARKER_WIDTH: u16 = 3;
const CURRENT_MODEL_SUFFIX: &str = " (current)";
const FILE_WARNING: &str = concat!(
    "Secret Service is unavailable. Save your API key as unencrypted plaintext ",
    "in ~/.didakt-keys? Anyone with access to your account can read it."
);

impl ProviderDialog {
    fn login_prompt(&self) -> Option<zeroize::Zeroizing<String>> {
        let message = match self.copilot_prompt.as_ref()? {
            LoginPrompt::Browser => "Finish signing in to GitHub in your browser.".to_owned(),
            LoginPrompt::Device(code) => {
                let page = crate::assistant::copilot::DEVICE_PAGE;
                format!("Open {page}\nEnter code {}", code.as_str())
            }
        };

        Some(zeroize::Zeroizing::new(message))
    }

    fn centered_layout(&self, screen: Rect) -> (Rect, Rect, u16) {
        let width = screen.width.min(DIALOG_WIDTH);
        let inner_width = width.saturating_sub(2);
        let inset = self.method_inset(inner_width, screen.height.saturating_sub(2));
        let inner_width = inner_width.saturating_sub(2 * inset);
        let rows = if self.step == Step::Message {
            let message = Paragraph::new(self.message.as_str()).wrap(Wrap { trim: false });
            let text_width = inner_width.max(1);
            let message_rows = message.line_count(text_width);

            u16::try_from(message_rows).unwrap_or(u16::MAX)
        } else if matches!(self.step, Step::ConfirmFile(_)) {
            wrapped_rows(FILE_WARNING, inner_width) + 1 + self.choices().len() as u16
        } else if self.step == Step::ConnectingCopilot
            && let Some(prompt) = self.login_prompt()
        {
            let message = Paragraph::new(prompt.as_str()).wrap(Wrap { trim: false });
            u16::try_from(message.line_count(inner_width.max(1))).unwrap_or(u16::MAX)
        } else if self.step == Step::ChooseModel {
            // Keep the frame in place while a filter shortens the list.
            (self.models.len() + usize::from(self.filtering())) as u16
        } else {
            self.choices().len() as u16
        };
        let extra = if !self.message.is_empty()
            && matches!(
                self.step,
                Step::ChooseMethod | Step::ChooseModel | Step::EnterKey
            ) {
            ERROR_ROWS
        } else {
            0
        };

        let content_rows = if matches!(self.step, Step::ChooseMethod | Step::Message | Step::Saving)
        {
            rows.max(1)
        } else {
            rows.max(MESSAGE_ROWS)
        };
        let account_rows = self.centered_account_rows(inner_width);
        let required = content_rows.saturating_add(2 + extra + account_rows);
        let spare = screen.height.saturating_sub(required);
        let padding = spare.min(3);
        let height = screen.height.min(required.saturating_add(padding));

        let area = Rect::new(
            screen.x + (screen.width - width) / 2,
            screen.y + (screen.height - height) / 2,
            width,
            height,
        );
        let inner = Block::bordered().inner(area).inner(Margin::new(inset, 0));
        (area, inner, required - 2)
    }

    fn draw_controls(&self, frame: &mut Frame, mut inner: Rect, required: u16) -> Rect {
        let spare = inner.height.saturating_sub(required);
        if spare >= 3 {
            inner.y += 1;
            inner.height -= 1;
        }

        let [body, rule, keys] = theme::shortcut_rows(inner, u16::from(spare > 0), required);
        theme::draw_footer_rule(frame, rule);
        if self.step == Step::Saving {
            if keys.is_empty() {
                draw_text(frame, body, "Saving…", theme::muted());
                return Rect::default();
            }

            draw_text(frame, keys, "Saving…", theme::muted());
            return body;
        }

        let actions: &[(&str, &str)] = match self.step {
            _ if !self.can_activate(body) => &[("Esc", "Cancel")],
            Step::Message => {
                let mut close = theme::shortcuts(&[("Enter/Esc", "Close")]);
                if close.width() > usize::from(keys.width) {
                    close = theme::shortcuts(&[("Esc", "Close")]);
                }
                if !keys.is_empty() && close.width() <= usize::from(keys.width) {
                    let target = Rect {
                        width: close.width() as u16,
                        ..keys
                    };
                    frame.render_widget(close, target);
                    self.close.set(target);
                }
                return body;
            }
            Step::EnterKey if !self.key_rejected => &[("Enter", "Continue"), ("Esc", "Cancel")],
            Step::ChooseModel if self.models.is_empty() => &[("Enter", "Retry"), ("Esc", "Cancel")],
            Step::ChooseModel if self.choices().is_empty() => &[("Esc", "Clear")],
            Step::ChooseModel if self.filtering() => &[("Enter", "Select"), ("Esc", "Clear")],
            Step::ChooseProvider
            | Step::ChooseMethod
            | Step::ChooseModel
            | Step::ConfirmFile(_)
                if !self.choices().is_empty() =>
            {
                &[("Enter", "Select"), ("Esc", "Cancel")]
            }
            _ => &[("Esc", "Cancel")],
        };
        theme::draw_keys(frame, keys, actions, actions.len() > 1);
        body
    }

    fn method_inset(&self, width: u16, height: u16) -> u16 {
        if self.step != Step::ChooseMethod {
            return if width >= 40 { theme::PANEL_PADDING } else { 0 };
        }

        let padded_width = width.saturating_sub(2 * theme::PANEL_PADDING);
        if height < self.methods().len() as u16 + self.error_rows(padded_width) {
            return 0;
        }

        let fits = self
            .choices()
            .iter()
            .all(|label| provider_row(label, false).width() <= usize::from(padded_width));

        if fits { theme::PANEL_PADDING } else { 0 }
    }

    pub(super) fn choice_window(&self, area: Rect, count: usize) -> Range<usize> {
        let rows = ListRows::single_lines(count, area.height);
        self.scroll.borrow().visible(&rows, Some(self.selected))
    }

    pub(in crate::assistant) fn hover_actions(&self, frame: &mut Frame, hover: &theme::Hover) {
        let body = self.body.get();
        if self.step == Step::Message {
            hover.paint(frame, self.close.get());
            return;
        }

        let area = self.choice_area(body);
        if !self.can_activate(body) {
            return;
        }
        let count = self.choices().len();
        let window = self.choice_window(area, count);
        let body = ListRows::single_lines(count, area.height).body(area);

        hover.paint_rows(frame, body.rows().take(window.len()));
    }

    pub(in crate::assistant) fn draw(
        &self,
        frame: &mut Frame,
        chat: Rect,
        model: &str,
        usage: Usage,
    ) {
        self.close.set(Rect::default());
        self.scroll.borrow_mut().clear_geometry();
        let body = if self.picking_model() && !chat.is_empty() {
            self.draw_model_panel(frame, theme::paper_side_content(chat), model, usage)
        } else {
            self.draw_centered_panel(frame)
        };

        // Clicks and hover must use the same rows as the last rendered frame.
        if self.body.replace(body) != body {
            self.scroll.borrow_mut().reveal_selection();
        }
        if body.is_empty() {
            return;
        }

        match self.step {
            Step::Message => draw_text(frame, body, &self.message, theme::title(false)),
            Step::ConnectingCopilot => {
                if let Some(prompt) = self.login_prompt() {
                    draw_text(frame, body, &prompt, theme::dialog());
                } else {
                    draw_text(frame, body, "Connecting to GitHub…", theme::muted());
                }
            }
            Step::ConnectingCodex => {
                draw_text(frame, body, "Waiting for Codex sign-in…", theme::muted())
            }
            Step::LoadingModels => {
                draw_text(frame, body, "Loading available models…", theme::muted())
            }
            Step::Saving => {
                let subject = match self.command {
                    Command::Login => "Sign-in preferences",
                    Command::Logout => "Sign out",
                    Command::Model => "Model selection",
                };
                draw_text(frame, body, subject, theme::title(false));
            }
            Step::EnterKey => self.draw_key(frame, body),
            _ => self.draw_choices(frame, body, model),
        }
    }

    fn draw_model_panel(&self, frame: &mut Frame, chat: Rect, model: &str, usage: Usage) -> Rect {
        // Replace the composer while picking. Keep the committed model below the list.
        let status_height = u16::from(chat.height > 1);
        let bottom = chat.bottom() - status_height;
        let status = Rect::new(chat.x, bottom, chat.width, status_height);
        frame.render_widget(Clear, status);
        if !status.is_empty() {
            draw_chat_status(frame, chat, model, usage);
        }

        let available = chat.height - status_height;
        let empty = self.step == Step::ChooseModel && self.models.is_empty();

        let margin = if chat.width >= 42 {
            1 + theme::PANEL_PADDING
        } else {
            1
        };
        let width = chat.width.saturating_sub(2 * margin);
        let title = self.model_heading();
        let min_rows = self
            .error_rows(width)
            .saturating_add(u16::from(!empty))
            .max(1);
        let wrap_account = title.len() + 4 > usize::from(chat.width);
        let mut required = min_rows;
        if wrap_account {
            required = required.saturating_add(self.centered_account_rows(width));
        }
        if available >= required.saturating_add(2) && width > 3 {
            let rows = if self.saving_model() {
                required
            } else {
                required
                    .saturating_add(self.models.len().saturating_sub(1) as u16)
                    .saturating_add(u16::from(self.filtering()))
            };
            let height = available.min(rows.saturating_add(5));
            let area = Rect::new(chat.x, bottom - height, chat.width, height);
            let heading = if self.saving_model() {
                "Provider settings"
            } else if wrap_account {
                "Choose a model"
            } else {
                &title
            };
            theme::draw_dialog(frame, area, heading);

            let inner = area.inner(Margin::new(margin, 1));
            let body = self.draw_controls(frame, inner, required);
            return if wrap_account {
                self.draw_account(frame, body)
            } else {
                body
            };
        }

        // When even the full terminal cannot fit a frame, keep the selected row visible.
        if frame.area().height < 3 {
            let body = Rect::new(chat.x, chat.y, chat.width, available);
            frame.render_widget(Clear, body);
            return body;
        }

        // A short Chat pane cannot hold the frame. Use the whole screen for the picker.
        self.draw_centered_panel(frame)
    }

    fn centered_account_rows(&self, width: u16) -> u16 {
        if matches!(self.step, Step::ChooseModel | Step::LoadingModels)
            && let Some(account) = &self.copilot_account
        {
            return wrapped_rows(&format!("@{account}"), width);
        }

        0
    }

    fn model_heading(&self) -> String {
        match &self.copilot_account {
            Some(account) => format!("Choose a model for @{account}"),
            None => "Choose a model".into(),
        }
    }

    fn draw_centered_panel(&self, frame: &mut Frame) -> Rect {
        let (area, body, required) = self.centered_layout(frame.area());
        if area.is_empty() {
            return body;
        }

        let title = match self.step {
            Step::ChooseProvider => " Choose a provider ",
            Step::ConfirmFile(_) => " Save API key? ",
            Step::ChooseMethod if self.provider == super::Provider::Copilot => {
                let disclosure = " GitHub Copilot receives paper excerpts and chat ";
                let width = Block::bordered().inner(area).width;

                if disclosure.len() <= usize::from(width) {
                    disclosure
                } else {
                    " Copilot gets excerpts and chat "
                }
            }
            Step::ChooseMethod => " Choose a sign-in method ",
            Step::EnterKey => " Enter an API key ",
            Step::ChooseModel | Step::LoadingModels => " Choose a model ",
            Step::ConnectingCopilot => " GitHub Copilot ",
            Step::ConnectingCodex => " ChatGPT / Codex ",
            Step::Saving | Step::Message => " Provider settings ",
        };
        theme::draw_dialog(frame, area, title);
        let body = self.draw_controls(frame, body, required);

        if matches!(self.step, Step::ConfirmFile(_)) {
            let rows = wrapped_rows(FILE_WARNING, body.width);
            let choices = self.choices();
            let fits = choices
                .iter()
                .all(|label| provider_row(label, false).width() <= usize::from(body.width));
            if !fits || body.height < rows + 1 + choices.len() as u16 {
                draw_text(
                    frame,
                    body,
                    "Enlarge to review or Esc to cancel.",
                    theme::dialog(),
                );
                return Rect::default();
            }

            draw_text(frame, body, FILE_WARNING, theme::dialog());
            return Rect::new(body.x, body.y + rows + 1, body.width, choices.len() as u16);
        }

        self.draw_account(frame, body)
    }

    fn draw_account(&self, frame: &mut Frame, body: Rect) -> Rect {
        let account_rows = self
            .centered_account_rows(body.width)
            .min(body.height.saturating_sub(1));
        if account_rows > 0
            && let Some(account) = &self.copilot_account
        {
            let label = Rect::new(body.x, body.y, body.width, account_rows);
            draw_text(frame, label, &format!("@{account}"), theme::title(true));
            return Rect::new(
                body.x,
                label.bottom(),
                body.width,
                body.height - account_rows,
            );
        }

        body
    }

    fn draw_key(&self, frame: &mut Frame, body: Rect) {
        let mask = "*".repeat(
            self.key
                .len()
                .min(usize::from(body.width.saturating_sub(3))),
        );
        frame.render_widget(
            Line::from(vec![
                Span::styled(" › ", theme::focus_rail(true)),
                Span::styled(mask, theme::title(false)),
            ])
            .style(theme::dialog().bg(theme::SELECTION)),
            Rect {
                height: body.height.min(1),
                ..body
            },
        );

        let below_input = Rect::new(
            body.x,
            body.y + body.height.min(1),
            body.width,
            body.height.saturating_sub(1),
        );
        draw_text(
            frame,
            below_input,
            &self.message,
            Style::new().fg(theme::ERROR),
        );
    }

    fn draw_filter(&self, frame: &mut Frame, row: Rect) {
        let (text, style) = match self.filter.as_deref() {
            Some(filter) if !filter.is_empty() => (filter, theme::title(false)),
            _ => ("Filter models", theme::muted()),
        };
        let line = Line::from(vec![
            Span::styled(" / ", theme::focus_rail(self.filtering())),
            Span::styled(fitted_name(text, row.width), style),
        ]);
        frame.render_widget(line, row);
    }

    fn draw_choices(&self, frame: &mut Frame, body: Rect, model: &str) {
        let list = self.choice_area(body);
        if list.y > body.y {
            self.draw_filter(frame, Rect { height: 1, ..body });
        }

        let choices = self.choices();
        if choices.is_empty() && self.filtering() {
            draw_text(frame, list, "   No matching models", theme::muted());
        }

        let rows = ListRows::single_lines(choices.len(), list.height);
        let mut scroll = self.scroll.borrow_mut();
        let window = scroll.visible(&rows, Some(self.selected));
        let choices = choices.into_iter().enumerate().skip(window.start);

        for ((index, choice), row) in choices.zip(rows.body(list).rows()) {
            let selected = index == self.selected;
            let line = if self.step == Step::ChooseModel {
                let current = self.command == Command::Model && choice == model;
                model_row(choice, selected, current, row.width)
            } else {
                provider_row(choice, selected)
            };

            let style = line.style;
            frame.render_widget(Paragraph::new(line).style(style), row);
        }

        scroll.draw(frame, list, rows, window.start, true);

        let feedback = Rect {
            y: list.bottom(),
            height: body.bottom() - list.bottom(),
            ..body
        };
        let color = if self.empty_copilot_catalog {
            theme::ATTENTION
        } else {
            theme::ERROR
        };
        draw_text(frame, feedback, &self.message, Style::new().fg(color));
    }

    fn error_rows(&self, width: u16) -> u16 {
        if self.message.is_empty() {
            return 0;
        }
        if self.step != Step::ChooseModel {
            return ERROR_ROWS;
        }

        let message = Paragraph::new(self.message.as_str()).wrap(Wrap { trim: false });
        u16::try_from(message.line_count(width.max(1))).unwrap_or(u16::MAX)
    }

    pub(super) fn can_activate(&self, body: Rect) -> bool {
        if self.step == Step::Message {
            return true;
        }
        if self.choices().is_empty() {
            return body.width > 3 && !body.is_empty();
        }

        let area = self.choice_area(body);
        let rows = ListRows::single_lines(self.choices().len(), area.height);
        !area.is_empty() && rows.body(area).width > 3
    }

    // Invite filtering once the list overflows. In a short pane its rows go to the models.
    fn filter_rows(&self, height: u16) -> u16 {
        let visible = if self.filtering() {
            height > 1
        } else {
            self.step == Step::ChooseModel
                && height >= MIN_ROWS_WITH_FILTER_HINT
                && self.models.len() > usize::from(height)
        };

        u16::from(visible)
    }

    pub(super) fn choice_area(&self, body: Rect) -> Rect {
        if self.step == Step::ChooseModel && self.models.is_empty() {
            return Rect { height: 0, ..body };
        }

        let available = body.height.saturating_sub(1);
        let message_rows = self.error_rows(body.width).min(available);

        let mut height = body.height - message_rows;
        if self.step == Step::ChooseMethod {
            height = height.min(self.methods().len() as u16);
        }

        let filter_rows = self.filter_rows(height);

        Rect {
            y: body.y + filter_rows,
            height: height - filter_rows,
            ..body
        }
    }
}

fn model_row(label: &str, selected: bool, current: bool, width: u16) -> Line<'_> {
    let marker = if selected { " › " } else { "   " };
    let mut line = Line::from(vec![
        Span::raw(marker),
        Span::raw(fitted_name(label, width)),
    ]);
    if current && line.width() + CURRENT_MODEL_SUFFIX.len() <= usize::from(width) {
        line.push_span(CURRENT_MODEL_SUFFIX);
    }

    if selected {
        line.style(Style::new().fg(theme::CANVAS).bg(theme::ACCENT).bold())
    } else {
        line.style(theme::dialog())
    }
}

// Long provider/model names differ at the end, so clip them from the start.
fn fitted_name(name: &str, row_width: u16) -> Cow<'_, str> {
    let width = usize::from(row_width.saturating_sub(ROW_MARKER_WIDTH));
    let excess = name.chars().count().saturating_sub(width);
    if excess == 0 {
        return name.into();
    }

    let end: String = name.chars().skip(excess + 1).collect();
    format!("…{end}").into()
}

fn provider_row(choice: &str, selected: bool) -> Line<'_> {
    let marker = if selected { " › " } else { "   " };
    let background = if selected {
        theme::SELECTION
    } else {
        theme::DIALOG_BACKGROUND
    };

    Line::from(vec![
        Span::styled(marker, theme::focus_rail(selected)),
        Span::styled(choice, theme::title(selected)),
    ])
    .style(theme::dialog().bg(background))
}

fn wrapped_rows(text: &str, width: u16) -> u16 {
    let paragraph = Paragraph::new(text).wrap(Wrap { trim: false });
    paragraph.line_count(width.max(1)) as u16
}

fn draw_text(frame: &mut Frame, area: Rect, text: &str, style: Style) {
    if !area.is_empty() && !text.is_empty() {
        frame.render_widget(
            Paragraph::new(text).style(style).wrap(Wrap { trim: false }),
            area,
        );
    }
}

#[test]
fn dialog_short_chat_uses_a_framed_model_picker() {
    use ratatui::{Terminal, backend::TestBackend};

    let mut dialog = ProviderDialog::new();
    dialog.step = Step::ChooseModel;
    dialog.models = vec!["sample-model".into(), "another-model".into()];

    for height in [6, 5, 4] {
        let mut terminal = Terminal::new(TestBackend::new(120, height)).unwrap();
        terminal
            .draw(|frame| {
                let chat = Rect::new(75, 1, 45, height - 2);
                dialog.draw(frame, chat, "", Usage::default());
            })
            .unwrap();
        let screen = terminal.backend().to_string();
        assert!(
            screen.contains("Choose a model") && screen.contains('┌'),
            "{screen}"
        );
        assert!(screen.contains("sample-model"), "{screen}");
    }
}

#[test]
fn dialog_frame_and_keys() {
    use crate::workspace::dialog_tests::assert_dialog;
    let mut dialog = ProviderDialog::new();
    for step in [
        Step::ChooseProvider,
        Step::ConfirmFile(0),
        Step::ChooseMethod,
        Step::EnterKey,
        Step::ConnectingCodex,
        Step::ConnectingCopilot,
        Step::LoadingModels,
        Step::ChooseModel,
        Step::Message,
    ] {
        dialog.step = step;
        dialog.models = vec!["sample-model".into()];
        dialog.message = "Example".into();
        let title = match step {
            Step::ChooseProvider => "Choose a provider",
            Step::ConfirmFile(_) => "Save API key?",
            Step::ChooseMethod => "Choose a sign-in method",
            Step::EnterKey => "Enter an API key",
            Step::ConnectingCodex => "ChatGPT / Codex",
            Step::ConnectingCopilot => "GitHub Copilot",
            Step::LoadingModels | Step::ChooseModel => "Choose a model",
            Step::Message | Step::Saving => "Provider settings",
        };
        assert_dialog(title, "Esc", |frame| {
            dialog.draw(frame, Rect::default(), "", Usage::default())
        });
    }

    dialog.step = Step::ChooseModel;
    dialog.models.clear();
    assert_dialog("Choose a model", "Retry", |frame| {
        dialog.draw(frame, Rect::default(), "", Usage::default())
    });

    dialog.step = Step::Saving;
    crate::workspace::dialog_tests::assert_busy("Provider settings", |frame| {
        dialog.draw(frame, Rect::default(), "", Usage::default())
    });
}

#[cfg(test)]
mod tests {
    use ratatui::{Terminal, backend::TestBackend};

    use super::*;

    #[test]
    fn dialog_message_has_one_close_target_and_clears_it_on_resize() {
        let dialog = ProviderDialog::message("Saved");
        for width in [54, 8, 120] {
            let mut terminal = Terminal::new(TestBackend::new(width, 16)).unwrap();
            terminal
                .draw(|frame| dialog.draw(frame, Rect::default(), "", Usage::default()))
                .unwrap();

            let target = dialog.close.get();
            let screen = terminal.backend().to_string();
            if width == 8 {
                assert!(target.is_empty());
                continue;
            }

            assert_eq!(screen.matches("Close").count(), 1, "{screen}");
            let buffer = terminal.backend().buffer();
            assert_eq!(buffer[(target.x + 1, target.y)].symbol(), "E");
            assert_eq!(buffer[(target.right() - 1, target.y)].symbol(), "e");
        }
    }

    #[test]
    fn copilot_sign_in_can_retry_in_place() {
        let mut dialog = ProviderDialog::new();
        dialog.provider = super::super::Provider::Copilot;
        dialog.step = Step::ConnectingCopilot;

        dialog.recover(super::super::AssistantError::CopilotLogin);

        assert!(dialog.step == Step::ChooseMethod);
        assert_eq!(dialog.message, "GitHub sign-in failed. Try again.");
    }

    #[test]
    fn copilot_empty_catalog_keeps_the_signed_in_account_in_the_picker() {
        use super::super::{AssistantError, LoginJob, Outcome, Provider, ProviderSettings};

        // Only drive the simulated sign-in. Drop discovery before the executor can run it.
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let mut settings = ProviderSettings::default();
        let previous = settings.profile.clone();
        let mut dialog = ProviderDialog::new();
        dialog.provider = Provider::Copilot;
        dialog.step = Step::ConnectingCopilot;
        dialog.job = Some(LoginJob::spawn(&runtime, async {
            Ok(Outcome::CopilotSignedIn("test-reader".into()))
        }));

        runtime
            .block_on(&mut dialog.job.as_mut().unwrap().task)
            .unwrap();
        dialog.poll(&mut settings, &runtime);
        assert!(dialog.step == Step::LoadingModels);
        drop(dialog.job.take());
        dialog.recover(AssistantError::NoProviderModels);

        assert!(dialog.step == Step::ChooseModel);
        assert!(dialog.choices().is_empty());
        assert_eq!(dialog.copilot_account.as_deref(), Some("test-reader"));
        assert_eq!(settings.profile, previous);

        for width in [40, 92] {
            let mut terminal = Terminal::new(TestBackend::new(width, 12)).unwrap();
            terminal
                .draw(|frame| dialog.draw(frame, frame.area(), "", Usage::default()))
                .unwrap();

            let screen = terminal.backend().to_string();
            assert!(screen.contains("Choose a model"), "{screen}");
            assert!(screen.contains("@test-reader"), "{screen}");
            assert!(screen.contains("No models available yet"), "{screen}");
            assert!(screen.contains("GitHub"), "{screen}");
            assert!(screen.contains("retry"), "{screen}");

            let cells = terminal.backend().buffer().content();
            assert!(cells.iter().any(|cell| cell.fg == theme::ATTENTION));
            assert!(!cells.iter().any(|cell| cell.fg == theme::ERROR));
            assert!(!screen.contains("Sign in"), "{screen}");
        }
    }

    #[test]
    fn copilot_browser_prompt_keeps_oauth_details_out_of_the_terminal() {
        let mut dialog = ProviderDialog::new();
        dialog.provider = super::super::Provider::Copilot;
        dialog.step = Step::ConnectingCopilot;
        dialog.copilot_prompt = Some(LoginPrompt::Browser);

        for width in [40, 92] {
            let mut terminal = Terminal::new(TestBackend::new(width, 17)).unwrap();
            terminal
                .draw(|frame| {
                    dialog.draw(frame, frame.area(), "", Usage::default());
                })
                .unwrap();

            let screen = terminal.backend().to_string();
            assert!(screen.contains("Finish signing in to GitHub"));
            assert!(screen.contains("browser."));
            assert!(!screen.contains("https://"));
        }
    }

    #[test]
    fn copilot_shows_the_device_page_and_code_together() {
        let mut dialog = ProviderDialog::new();
        dialog.provider = super::super::Provider::Copilot;
        dialog.step = Step::ConnectingCopilot;
        let code = zeroize::Zeroizing::new("ABCD-EFGH".into());
        dialog.copilot_prompt = Some(super::LoginPrompt::Device(code));

        for width in [20, 40, 92] {
            let mut terminal = Terminal::new(TestBackend::new(width, 17)).unwrap();
            terminal
                .draw(|frame| {
                    dialog.draw(frame, frame.area(), "", Usage::default());
                })
                .unwrap();

            let screen = terminal.backend().to_string();
            assert!(screen.contains("ABCD-EFGH"), "{screen}");
            if width >= 40 {
                assert!(screen.contains("Open https://github.com/login/device"));
                assert!(screen.contains("Enter code ABCD-EFGH"));
            }
        }
    }

    #[test]
    fn copilot_shows_the_complete_login_before_the_first_model() {
        let account = "test-reader-with-a-long-github-handle-a";
        assert_eq!(account.len(), 39);

        let mut dialog = ProviderDialog::new();
        dialog.provider = super::super::Provider::Copilot;
        dialog.step = Step::ChooseModel;
        dialog.copilot_account = Some(account.into());
        dialog.models = vec!["sample-model".into()];

        for width in [39, 57, 92] {
            for centered in [false, true] {
                let mut terminal = Terminal::new(TestBackend::new(width, 12)).unwrap();
                terminal
                    .draw(|frame| {
                        let chat = if centered {
                            Rect::default()
                        } else {
                            frame.area()
                        };
                        dialog.draw(frame, chat, "", Usage::default());
                    })
                    .unwrap();

                let screen = terminal.backend().to_string();
                assert!(screen.contains("Enter") && screen.contains('┌'), "{screen}");
                let (heading, _) = screen
                    .split_once("sample-model")
                    .unwrap_or_else(|| panic!("{screen}"));
                let visible: String = heading
                    .chars()
                    .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '@' | '-'))
                    .collect();
                assert!(visible.contains(&format!("@{account}")), "{screen}");
            }
        }
    }
}
