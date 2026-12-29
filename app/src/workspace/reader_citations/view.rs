use crossterm::event::KeyCode;
use ratatui::{
    Frame,
    layout::Rect,
    text::{Line, Span},
    widgets::{Paragraph, Wrap},
};

use super::{
    CitationAvailability, CitationRow, Panel, Paper, Results, State, readable,
    series::{self, SeriesTitle},
};
use crate::{
    paper::PaperId,
    scrollbar::ListRows,
    theme,
    workspace::{
        discovery::view::draw_loading_papers,
        library::row::{Selection, metadata_line},
        pdf_loading::PdfLoading,
        terminal_icons,
        text::{search_paste, truncate, wrapped_excerpt},
    },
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
    pub(in crate::workspace) fn draw(
        &self,
        frame: &mut Frame,
        mut area: Rect,
        focused: bool,
        source: Option<&PaperId>,
        loading: &PdfLoading,
    ) {
        let mut hits = self.hits.borrow_mut();
        hits.clear();
        let results = self.current();

        let paper_level = results.provider == Some(super::Provider::OpenAlex)
            && source.is_some_and(|id| id.version().is_some());
        let pending = matches!(results.state, State::Initial | State::Pending(_));
        let loading_more = pending && results.next.is_some();
        if loading_more && !area.is_empty() {
            // Keep progress visible even when the list is scrolled away from its tail.
            area.height = area.height.saturating_sub(1);
            let row = Rect::new(area.x, area.bottom(), area.width, 1);
            draw_loading_papers(frame, row, loading, true);
        }
        let message = results.message(self.incoming);
        if !pending || area.height > 1 {
            let status_rows = match message.as_deref() {
                None => 0,
                Some(text) if Span::raw(text).width() <= usize::from(area.width) => 1,
                Some(_) => 3,
            };
            let details = u16::from(results.provider.is_some())
                + u16::from(results.cached_age.is_some())
                + u16::from(self.notice.is_some())
                + status_rows;
            self.controls(frame, &mut area, &mut hits, paper_level, details);
        }
        if pending && !loading_more {
            draw_loading_papers(frame, area, loading, false);
            results.scroll.borrow_mut().clear_geometry();
            return;
        }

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
        // Leave enough room for grouped titles before adding a decorative gap.
        if area.height > MIN_SERIES_HEIGHT {
            take_line(&mut area);
        }

        if let Some(message) = message {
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

    pub(in crate::workspace) fn hover_papers(&self, frame: &mut Frame, hover: &theme::Hover) {
        let paper_count = self.current().filtered.len();
        let hits = self.hits.borrow();
        let rows = hits.iter().filter_map(|hit| match hit.target {
            Target::Row(index) if index < paper_count => Some(hit.area),
            _ => None,
        });

        hover.paint_rows(frame, rows);
    }

    fn controls(
        &self,
        frame: &mut Frame,
        area: &mut Rect,
        hits: &mut Vec<Hit>,
        paper_level: bool,
        details: u16,
    ) {
        let mut line = take_line(area);
        let full_tab_width = "References   Cited by   OpenAlex".len();
        let compact = paper_level && usize::from(line.width) < full_tab_width;
        let tab_gap = if compact { 1 } else { 3 };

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
            let advance = (bounds.width + tab_gap).min(line.width);
            line.x += advance;
            line.width -= advance;
        }

        if area.height > 1 {
            let full_scope = "OpenAlex  Paper-level";
            let separate_scope = paper_level
                && usize::from(line.width) < "OpenAlex".len()
                && usize::from(area.width) >= full_scope.len();

            // Reserve the summary even while loading. In short panels keep the
            // gap below the filter first so grouped results still fit.
            let controls = 1 + u16::from(separate_scope);
            let remaining = area.height.saturating_sub(controls);
            if remaining >= details.max(1) + MIN_SERIES_HEIGHT + 2 {
                take_line(area);
            }

            let label = Line::from(vec![
                terminal_icons::checkbox(self.only()),
                Span::raw("Available PDF"),
            ]);
            let mut bounds = take_line(area);
            if remaining > details + 1 {
                take_line(area);
            }

            if let Some(provider) = self.current().provider {
                let name = provider.name();
                let inset = bounds.width.min(label.width() as u16 + 1);
                let mut caption_area = Rect {
                    x: bounds.x + inset,
                    width: bounds.width - inset,
                    ..bounds
                };
                let caption = if !paper_level {
                    name
                } else if usize::from(caption_area.width) >= full_scope.len() {
                    full_scope
                } else if usize::from(line.width) >= name.len() {
                    frame.render_widget(Line::styled(name, theme::muted()).right_aligned(), line);
                    "Paper-level"
                } else if separate_scope && area.height > 1 {
                    caption_area = take_line(area);
                    full_scope
                } else {
                    "Paper-level"
                };

                if caption.len() <= usize::from(caption_area.width) {
                    frame.render_widget(
                        Line::styled(caption, theme::muted()).right_aligned(),
                        caption_area,
                    );
                }
            }
            bounds.width = bounds.width.min(label.width() as u16);
            frame.render_widget(label.style(theme::title(true)), bounds);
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
            State::Initial | State::Deferred | State::Pending(_) => None,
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
        let papers: Vec<_> = self.filtered.iter().map(|&i| &self.rows[i].paper).collect();

        // Reserve the longest status, its spacing and a scrollbar beside each version.
        let status_width = "     Unchecked".len() + 1;
        let series = if area.height >= MIN_SERIES_HEIGHT && area.width >= 22 {
            series::shared_titles(&papers, usize::from(area.width) - status_width)
        } else {
            vec![None; papers.len()]
        };

        let gap = usize::from(area.height >= 7);
        let tail = self.tail_action();
        let mut titles = wrap_titles(&papers, &series, area);
        let mut geometry = measure(&titles, &series, area.height, gap, tail.is_some());
        let mut body = geometry.body(area);
        if body.width != area.width {
            titles = wrap_titles(&papers, &series, body);
            geometry = measure(&titles, &series, body.height, gap, tail.is_some());
        }

        let mut scroll = self.scroll.borrow_mut();
        let mut visible = scroll.visible(&geometry, Some(self.selected));
        if series
            .get(visible.start)
            .copied()
            .flatten()
            .is_some_and(|entry| !entry.starts_group)
        {
            // Repeat the heading when the beginning of a series scrolls out of view.
            geometry = measure(
                &titles,
                &series,
                area.height - HEADER_ROWS,
                gap,
                tail.is_some(),
            );
            visible = scroll.visible(&geometry, Some(self.selected));
        }
        let start = visible.start;

        for index in visible {
            let selected = self.selected == index;
            let group = series.get(index).copied().flatten();
            if let Some(entry) = group
                && (entry.starts_group || index == start)
            {
                draw_heading(frame, &mut body, entry, papers[index]);
            }
            let mut bounds = body;
            let selection = Selection::new(selected, focused);
            if let Some(&row) = self.filtered.get(index) {
                for title in &titles[index] {
                    let line = Line::styled(format!("  {title}"), selection.title());
                    frame.render_widget(line, take_line(&mut body));
                }
                if body.height > 0 {
                    draw_metadata(frame, take_line(&mut body), &self.rows[row], group);
                }
                bounds.height = body.y - bounds.y;
                selection.draw(frame, bounds);
            } else if let Some(action) = tail {
                bounds = take_line(&mut body);
                if !self.draw_action(frame, bounds, action, selected, focused) {
                    break;
                }
            }

            let label_visible = match titles.get(index) {
                Some(lines) => title_visible(lines, bounds),
                None => bounds.width > 2,
            };
            if label_visible && !bounds.is_empty() {
                hits.push(Hit {
                    area: bounds,
                    target: Target::Row(index),
                });
            }
            if gap > 0 {
                take_line(&mut body);
            }
        }
        scroll.draw(frame, area, geometry, start, focused);
    }

    fn next_batch(&self) -> Option<usize> {
        use crate::openalex::CITATION_PAGE_SIZE;

        // Indexed pages advance before deduplication and PDF filtering.
        let offset = self.next?.checked_sub(1)?.checked_mul(CITATION_PAGE_SIZE)?;
        let remaining = self.total?.saturating_sub(offset);
        (remaining > 0).then_some(remaining.min(CITATION_PAGE_SIZE))
    }

    fn draw_action(
        &self,
        frame: &mut Frame,
        row: Rect,
        action: &str,
        selected: bool,
        focused: bool,
    ) -> bool {
        let use_enter = matches!(self.state, State::Failed(_) | State::Deferred);
        let key = if use_enter { "↵" } else { "+" };
        let label = match self.next_batch() {
            Some(count) if !use_enter => format!("{action} (+{count})"),
            _ => action.to_owned(),
        };

        let active = selected && focused;
        let mut line = if active {
            theme::keycap_action(key, &label, theme::primary_action())
        } else if use_enter && !selected {
            Line::styled(format!("    {action}"), theme::muted())
        } else {
            theme::shortcuts(&[(key, &label)])
        };
        let width = usize::from(row.width.saturating_sub(2));
        if line.width() > width {
            let short = if !use_enter && width < action.len() {
                "More"
            } else {
                action
            };
            if width < short.len() {
                return false;
            }
            line = Line::styled(short, theme::active_tab(active));
        }
        line.spans.insert(0, Span::raw("  "));
        Selection::new(selected, focused).draw(frame, row);
        frame.render_widget(line, row);
        true
    }
}

const MIN_SERIES_HEIGHT: u16 = 9;
const HEADER_ROWS: u16 = 3;

fn wrap_titles(
    papers: &[&Paper],
    series: &[Option<SeriesTitle<'_>>],
    area: Rect,
) -> Vec<Vec<String>> {
    let width = usize::from(area.width.saturating_sub(2));
    let options = textwrap::Options::new(width).wrap_algorithm(textwrap::WrapAlgorithm::FirstFit);
    let limit = usize::from(area.height.min(2));

    papers
        .iter()
        .zip(series)
        .map(|(paper, group)| {
            let title = group.map_or(paper.title.as_str(), |entry| entry.subtitle);
            wrapped_excerpt(&search_paste(title), options.clone(), limit)
        })
        .collect()
}

fn measure(
    titles: &[Vec<String>],
    series: &[Option<SeriesTitle<'_>>],
    height: u16,
    gap: usize,
    has_tail: bool,
) -> ListRows {
    let heights = titles.iter().zip(series).map(|(lines, group)| {
        let header = if group.is_some_and(|entry| entry.starts_group) {
            HEADER_ROWS
        } else {
            0
        };
        let content = (lines.len().max(1) + 1).min(usize::from(height));
        usize::from(header) + content + gap
    });
    let tail = has_tail.then_some(1 + gap);
    ListRows::with_trailing_gap(heights.chain(tail), height, gap)
}

fn draw_heading(frame: &mut Frame, body: &mut Rect, entry: SeriesTitle<'_>, paper: &Paper) {
    let width = usize::from(body.width);
    let name = truncate(&search_paste(entry.name), width);
    frame.render_widget(Line::styled(name, theme::title(true)), take_line(body));

    frame.render_widget(byline(paper, width), take_line(body));
    take_line(body);
}

fn title_visible(lines: &[String], bounds: Rect) -> bool {
    // Allow for the selection marker and space. A wide glyph may leave only an ellipsis.
    let width = usize::from(bounds.width.saturating_sub(2));
    lines.iter().take(usize::from(bounds.height)).any(|line| {
        let text = line.trim_end_matches('…');
        (1..=width).contains(&Span::raw(text).width())
    })
}

fn byline(paper: &Paper, width: usize) -> Line<'static> {
    let year = paper.published_at.map(|date| date.year().to_string());
    metadata_line(paper, None, year, "Unknown author", width, None)
}

fn draw_metadata(frame: &mut Frame, area: Rect, row: &CitationRow, group: Option<SeriesTitle<'_>>) {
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
    let mut line = Line::from("  ");
    if let Some(entry) = group {
        line.push_span(Span::styled(
            format!("{}   ", entry.version),
            theme::muted(),
        ));
    }
    line.push_span(Span::styled(status, style));

    if group.is_none() {
        line.push_span("  ");
        let width = usize::from(area.width).saturating_sub(line.width());
        line.extend(byline(&row.paper, width).spans);
    }
    frame.render_widget(line, area);
}
