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
    workspace::text::{search_paste, truncate},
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

    fn draw_rows(&self, frame: &mut Frame, area: Rect, focused: bool, hits: &mut Vec<Hit>) {
        let height = if area.height < 2 { 1 } else { 2 };
        let heights = (0..self.count()).map(|i| if i == self.filtered.len() { 1 } else { height });
        let geometry = ListRows::new(heights, area.height);
        let mut body = geometry.body(area);
        let mut scroll = self.scroll.borrow_mut();
        let visible = scroll.visible(&geometry, Some(self.selected));
        let start = visible.start;

        for index in visible {
            let selected = self.selected == index;
            let mut bounds = take_line(&mut body);
            let width = usize::from(bounds.width.saturating_sub(2));
            let label = if let Some(row) = self.filtered.get(index).map(|index| &self.rows[*index])
            {
                if height == 2 {
                    draw_metadata(frame, take_line(&mut body), row, selected);
                    bounds.height += 1;
                }
                truncate(&search_paste(&row.paper.title), width)
            } else {
                self.tail_action().unwrap_or_default().to_owned()
            };

            let line = theme::choice_line(Line::from(label), selected, focused);
            frame.render_widget(
                line,
                Rect {
                    height: 1,
                    ..bounds
                },
            );
            hits.push(Hit {
                area: bounds,
                target: Target::Row(index),
            });
        }
        scroll.draw(frame, area, geometry, start, focused);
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
