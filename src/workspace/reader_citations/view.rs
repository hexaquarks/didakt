use crossterm::event::KeyCode;
use ratatui::{
    Frame,
    layout::Rect,
    style::Stylize,
    text::{Line, Span},
    widgets::{Paragraph, Wrap},
};

use super::{CitationAvailability, CitationRow, Panel, Provider, Results, State, readable};
use crate::{
    scrollbar::ListRows,
    theme,
    workspace::text::{search_paste, truncate, wrapped_excerpt},
};

pub(super) struct Hit {
    pub(super) area: Rect,
    pub(super) target: Target,
}

#[derive(Clone, Copy)]
pub(super) enum Target {
    Key(KeyCode),
    Row(usize),
}

fn take_line(area: &mut Rect) -> Rect {
    let line = Rect::new(area.x, area.y, area.width, area.height.min(1));
    area.y = line.bottom();
    area.height = area.height.saturating_sub(1);
    line
}

impl Panel {
    pub(in crate::workspace) fn draw(&self, frame: &mut Frame, mut area: Rect, focused: bool) {
        let mut hits = self.hits.borrow_mut();
        hits.clear();
        let results = self.current();

        self.controls(frame, &mut area, &mut hits);

        if results.provider.is_some() && area.height > 1 {
            let summary = results.summary(area.width);
            frame.render_widget(Line::styled(summary, theme::muted()), take_line(&mut area));
        }

        if let Some(age) = results.cached_age
            && area.height > 1
        {
            let message = format!("Cached {} min ago", age.as_secs() / 60);
            frame.render_widget(Line::styled(message, theme::muted()), take_line(&mut area));
        }

        if area.height > 1
            && let Some(message) = self.notice
        {
            frame.render_widget(
                Line::styled(message, theme::attention(true)),
                take_line(&mut area),
            );
        }
        if area.height > 6 {
            take_line(&mut area);
        }

        if let Some(message) = results.message(self.incoming) {
            let reserve = u16::from(results.count() > 0);
            let height = area.height.saturating_sub(reserve).min(3);
            let status = Rect { height, ..area };
            frame.render_widget(
                Paragraph::new(message)
                    .style(theme::muted())
                    .wrap(Wrap { trim: true }),
                status,
            );
            area.y += height;
            area.height -= height;
        }
        if results.count() > 0 && !area.is_empty() {
            results.draw_rows(frame, area, focused, &mut hits);
        } else {
            results.scroll.borrow_mut().clear_geometry();
        }
    }

    fn controls(&self, frame: &mut Frame, area: &mut Rect, hits: &mut Vec<Hit>) {
        let mut line = take_line(area);
        for (incoming, label, key) in [
            (false, "References", KeyCode::Left),
            (true, "Cited by", KeyCode::Right),
        ] {
            let bounds = Rect {
                width: line.width.min(label.len() as u16),
                ..line
            };
            let style = theme::active_tab(incoming == self.incoming);
            frame.render_widget(Line::styled(label, style), bounds);
            hits.push(Hit {
                area: bounds,
                target: Target::Key(key),
            });
            let gap = (bounds.width + 3).min(line.width);
            line.x += gap;
            line.width -= gap;
        }

        if area.height > 1 {
            let label = if self.only() {
                "[x] Readable only"
            } else {
                "[ ] Readable only"
            };
            let mut bounds = take_line(area);
            if let Some(provider) = self.current().provider {
                let name = match provider {
                    Provider::Arxiv => "arXiv",
                    Provider::OpenAlex => "OpenAlex",
                    Provider::EuropePmc => "Europe PMC",
                };
                if usize::from(bounds.width) > name.len() + label.len() {
                    frame.render_widget(Line::styled(name, theme::muted()).right_aligned(), bounds);
                }
            }
            bounds.width = bounds.width.min(label.len() as u16);
            frame.render_widget(Line::styled(label, theme::title(self.only())), bounds);
            hits.push(Hit {
                area: bounds,
                target: Target::Key(KeyCode::Char(' ')),
            });
        }
    }
}

impl Results {
    pub(super) fn summary(&self, width: u16) -> String {
        let count = self.rows.iter().filter(|row| readable(row)).count();
        let total = self
            .total
            .map_or_else(|| "Total unknown".into(), |n| format!("{n} indexed"));
        let partial = self.incomplete();
        let verified = if count == 0 && partial {
            "PDFs unconfirmed".into()
        } else if partial {
            format!("{count} readable so far")
        } else {
            format!("{count} readable")
        };

        let counts = format!("{verified} / {total}");
        if counts.len() <= usize::from(width) {
            counts
        } else if count == 0 && partial {
            format!("{total} / PDFs unknown")
        } else {
            let suffix = if partial { "+" } else { "" };
            format!("{total} / {count}{suffix} readable")
        }
    }

    fn incomplete(&self) -> bool {
        self.next.is_some()
            || self.total.is_none_or(|total| total > self.rows.len())
            || self
                .rows
                .iter()
                .any(|row| row.availability == CitationAvailability::Unchecked)
    }

    fn message(&self, incoming: bool) -> Option<String> {
        match &self.state {
            State::Initial | State::Pending(_) => Some("Loading…".into()),
            State::Unsupported(reason) | State::Failed(reason) => Some(reason.clone()),
            State::Loaded if self.rows.is_empty() && !self.incomplete() => Some(if incoming {
                "No citing papers found".into()
            } else {
                "No references found".into()
            }),
            State::Loaded if self.filtered.is_empty() && self.incomplete() => {
                Some("No verified PDFs yet".into())
            }
            State::Loaded if self.filtered.is_empty() => Some("No readable PDFs".into()),
            State::Loaded => None,
        }
    }

    fn layout(&self, area: Rect) -> (ListRows, Vec<Vec<String>>) {
        let width = usize::from(area.width.saturating_sub(2));
        let options =
            textwrap::Options::new(width).wrap_algorithm(textwrap::WrapAlgorithm::FirstFit);
        let height = usize::from(area.height);
        let titles: Vec<_> = self
            .filtered
            .iter()
            .map(|&index| {
                let title = search_paste(&self.rows[index].paper.title);
                wrapped_excerpt(&title, options.clone(), height.min(2))
            })
            .collect();

        let heights = titles
            .iter()
            .map(|lines| (lines.len().max(1) + 1).min(height));
        let tail = self.tail_action().map(|_| 1);
        let geometry = ListRows::new(heights.chain(tail), area.height);
        (geometry, titles)
    }

    fn draw_rows(&self, frame: &mut Frame, area: Rect, focused: bool, hits: &mut Vec<Hit>) {
        let (mut geometry, mut titles) = self.layout(area);
        let mut body = geometry.body(area);
        if body.width != area.width {
            // The scrollbar can push an exact-fit title onto a second line.
            (geometry, titles) = self.layout(body);
        }

        let mut scroll = self.scroll.borrow_mut();
        let visible = scroll.visible(&geometry, Some(self.selected));
        let start = visible.start;

        for index in visible {
            let selected = self.selected == index;
            let mut bounds = body;
            if let Some(&row) = self.filtered.get(index) {
                draw_title(frame, &mut body, &titles[index], selected, focused);
                if body.height > 0 {
                    draw_metadata(frame, take_line(&mut body), &self.rows[row], selected);
                }
            } else if let Some(action) = self.tail_action() {
                let line = theme::choice_line(Line::from(action), selected, focused);
                frame.render_widget(line, take_line(&mut body));
            }

            bounds.height = body.y - bounds.y;
            hits.push(Hit {
                area: bounds,
                target: Target::Row(index),
            });
        }
        scroll.draw(frame, area, geometry, start, focused);
    }
}

fn draw_title(frame: &mut Frame, body: &mut Rect, lines: &[String], selected: bool, focused: bool) {
    let label = lines.first().map_or("", String::as_str);
    let first = theme::choice_line(Line::from(label), selected, focused);
    let style = first.style;
    frame.render_widget(first, take_line(body));

    if let Some(rest) = lines.get(1) {
        let line = Line::styled(format!("  {rest}"), style);
        frame.render_widget(line, take_line(body));
    }
}

fn draw_metadata(frame: &mut Frame, area: Rect, row: &CitationRow, selected: bool) {
    let status = match row.availability {
        CitationAvailability::Readable if readable(row) => "Readable",
        CitationAvailability::Unchecked => "Unchecked",
        _ => "External",
    };
    let style = if readable(row) {
        theme::muted()
    } else {
        theme::attention(true)
    };
    let mut line = Line::from(Span::styled(format!("  {status}"), style));
    let author = row
        .paper
        .authors
        .first()
        .map(String::as_str)
        .unwrap_or_default();
    let year = row
        .paper
        .published_at
        .map(|date| date.date().year().to_string())
        .unwrap_or_default();
    let details = format!("  {year}  {}", search_paste(author));
    let width = usize::from(area.width).saturating_sub(line.width());
    line.push_span(Span::styled(truncate(&details, width), theme::muted()));
    if selected {
        line = line.bg(theme::SELECTION);
    }
    frame.render_widget(line, area);
}
