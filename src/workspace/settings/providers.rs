use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    text::{Line, Span},
    widgets::Paragraph,
};

use super::{Control, SettingsDialog, SettingsLayout, draw_heading};
use crate::workspace::terminal_icons;
use crate::{
    discovery::{OpenAlexQuota, Provider},
    scrollbar::ListRows,
    theme,
};

// Keep all toggles on screen even when only one provider's details fit.
const OPENALEX_ROWS: u16 = 3;
const ARXIV_ROWS: u16 = 2;
const EXPANDED_HEIGHT: u16 = OPENALEX_ROWS + ARXIV_ROWS + 8;
const COMPACT_DOAJ: &str = "Open access journals, 2 requests/s";
const HEADING_HEIGHT: u16 = EXPANDED_HEIGHT + 3;
const SPACIOUS_HEIGHT: u16 = HEADING_HEIGHT + 5;
const MIN_DETAIL_WIDTH: u16 = 30;
const MIN_STATUS_WIDTH: u16 = 22;
const MAX_METER_WIDTH: usize = 24;
const VALUE_COLUMN: usize = 18;

pub(super) fn pdf_row(layout: &SettingsLayout) -> Rect {
    let content = super::with_marker_space(layout.content, layout.dialog);
    // At six lines the only free space is beside Cancel and Apply.
    if content.height <= 2 {
        let width = layout.cancel.x.saturating_sub(content.x);
        return Rect::new(content.x, layout.cancel.y, width, 1);
    }

    Rect::new(content.x, content.bottom() - 1, content.width, 1)
}

fn provider_area(mut content: Rect) -> Rect {
    if content.height > 2 {
        content.height -= 1;
    }
    content
}

fn expanded_details(content: Rect) -> bool {
    let detail_width = content.width.saturating_sub(terminal_icons::CHECKBOX_WIDTH);
    content.height >= EXPANDED_HEIGHT
        || (content.height == EXPANDED_HEIGHT - 1
            && usize::from(detail_width) >= COMPACT_DOAJ.len())
}

pub(super) fn options(content: Rect) -> [Rect; 4] {
    let content = provider_area(content);
    if content.height == 1 && content.width < 32 {
        // The section menu wraps at this width, leaving one row for all four.
        return Layout::horizontal([
            Constraint::Length(4),
            Constraint::Length(7),
            Constraint::Length(5),
            Constraint::Fill(1),
        ])
        .spacing(1)
        .areas(content);
    }
    if content.height <= 3 && content.width >= 32 {
        // Keep a scrollable detail line even on six-line screens.
        return Layout::horizontal([
            Constraint::Length(10),
            Constraint::Length(7),
            Constraint::Fill(1),
            Constraint::Fill(1),
        ])
        .spacing(1)
        .areas(Rect {
            height: 1,
            ..content
        });
    }

    if content.height <= 3 || (content.height <= 6 && content.width >= 46) {
        let mut rows = content.rows();
        let halves = Layout::horizontal([Constraint::Fill(1); 2]).spacing(3);
        let [openalex, arxiv] = halves.areas(rows.next().unwrap_or_default());
        let [europe, doaj] = halves.areas(rows.next().unwrap_or_default());
        return [openalex, arxiv, europe, doaj];
    }

    let mut first = Rect {
        height: 1,
        ..content
    };
    if content.height >= HEADING_HEIGHT {
        first.y += 2;
    }

    let mut second = first;
    second.y += 1;
    if expanded_details(content) {
        second.y += OPENALEX_ROWS;
        if content.height >= SPACIOUS_HEIGHT {
            second.y += 2;
        }
    }
    let mut third = second;
    third.y += 1;
    if expanded_details(content) {
        third.y += ARXIV_ROWS;
        if content.height >= SPACIOUS_HEIGHT {
            third.y += 1;
        }
    }
    let mut fourth = third;
    fourth.y += 1;
    if expanded_details(content) {
        fourth.y += 2 + u16::from(content.height >= SPACIOUS_HEIGHT);
    }

    [first, second, third, fourth]
}

impl SettingsDialog {
    pub(super) fn draw_sources(
        &self,
        frame: &mut Frame,
        layout: &SettingsLayout,
        quota: Option<OpenAlexQuota>,
    ) {
        let row = pdf_row(layout);
        let title = "Show only papers with a readable PDF";
        let name = if row.width >= title.len() as u16 + terminal_icons::CHECKBOX_WIDTH {
            title
        } else if row.width >= "Readable PDFs only".len() as u16 + terminal_icons::CHECKBOX_WIDTH {
            "Readable PDFs only"
        } else {
            "PDFs only"
        };
        let label = Line::from(vec![
            terminal_icons::checkbox(!self.draft.include_without_pdf),
            Span::raw(name),
        ]);
        let style = if self.focus == Control::ReadableOnly {
            theme::selected_control(theme::TEXT)
        } else {
            theme::title(true)
        };
        frame.render_widget(Paragraph::new(label).style(style), row);
        let content = provider_area(layout.content);
        let [openalex, arxiv, europe, doaj] = layout.options;
        let expanded = expanded_details(content);
        let spacious = content.height >= SPACIOUS_HEIGHT;

        if content.height >= HEADING_HEIGHT {
            draw_heading(frame, content, "Paper sources");
        }

        self.draw_provider(frame, openalex, Provider::OpenAlex, "OpenAlex", expanded);
        self.draw_provider(frame, arxiv, Provider::Arxiv, "arXiv", expanded);

        self.draw_provider(frame, europe, Provider::EuropePmc, "Europe PMC", expanded);
        self.draw_provider(frame, doaj, Provider::Doaj, "DOAJ", expanded);

        let indent =
            terminal_icons::CHECKBOX_WIDTH.min(content.width.saturating_sub(MIN_DETAIL_WIDTH));
        let details = |top: u16, bottom: u16| {
            Rect::new(
                content.x + indent,
                top,
                content.width - indent,
                bottom.saturating_sub(top),
            )
        };

        if expanded {
            let alex_area = details(openalex.bottom(), arxiv.y);
            let arxiv_area = details(arxiv.bottom(), europe.y);
            let europe_area = details(europe.bottom(), doaj.y);
            let doaj_area = details(doaj.bottom(), content.bottom());
            let doaj_lines = if doaj_area.height == 1 {
                vec![Line::styled(COMPACT_DOAJ, theme::muted())]
            } else {
                provider_details(Provider::Doaj, quota, doaj_area.width, spacious)
            };
            frame.render_widget(Paragraph::new(doaj_lines), doaj_area);
            let europe_lines =
                provider_details(Provider::EuropePmc, quota, europe_area.width, spacious);
            frame.render_widget(Paragraph::new(europe_lines), europe_area);
            let alex_lines = provider_details(Provider::OpenAlex, quota, alex_area.width, spacious);
            let arxiv_lines = provider_details(Provider::Arxiv, quota, arxiv_area.width, spacious);

            frame.render_widget(Paragraph::new(alex_lines), alex_area);
            frame.render_widget(Paragraph::new(arxiv_lines), arxiv_area);
            *self.details_scroll.borrow_mut() = Default::default();
            return;
        }

        let remaining = content.bottom().saturating_sub(doaj.bottom());
        let gap = u16::from(remaining > OPENALEX_ROWS);
        let area = details(doaj.bottom() + gap, content.bottom());
        let mut lines = provider_details(self.detail, quota, area.width, spacious);
        if self.detail == Provider::OpenAlex
            && area.height == 2
            && let Some(quota) = quota
            && lines[1].width() + 20 <= usize::from(area.width)
        {
            let mut label = lines.remove(1);
            label.push_span("  ");
            let meter = credit_meter(quota, area.width - label.width() as u16);
            label.spans.extend(meter.spans);
            lines.truncate(1);
            lines.push(label);
        }

        let rows = ListRows::single_lines(lines.len(), area.height);
        let body = rows.body(area);
        if body.width != area.width {
            lines = provider_details(self.detail, quota, body.width, spacious);
        }

        let mut scroll = self.details_scroll.borrow_mut();
        let visible = scroll.visible(&rows, None);
        for (line, row) in lines.into_iter().skip(visible.start).zip(body.rows()) {
            frame.render_widget(line, row);
        }
        scroll.draw(frame, area, rows, visible.start, true);
    }

    fn draw_provider(
        &self,
        frame: &mut Frame,
        area: Rect,
        provider: Provider,
        name: &str,
        expanded: bool,
    ) {
        let enabled = self.draft.sources.allows(provider);
        let style = if self.focus == Control::Source(provider) {
            theme::selected_control(theme::TEXT)
        } else if !expanded && self.detail == provider {
            theme::page_title(true)
        } else {
            theme::title(true)
        };

        let name = match provider {
            Provider::OpenAlex if area.width < 10 => "OA",
            Provider::EuropePmc if area.width < 6 => "PMC",
            Provider::EuropePmc if area.width < 12 => "EPMC",
            _ => name,
        };
        let label = Line::from(vec![terminal_icons::checkbox(enabled), Span::raw(name)]);
        frame.render_widget(Paragraph::new(label).style(style), area);

        if area.width >= MIN_STATUS_WIDTH {
            let state = if enabled {
                Span::styled("Enabled", theme::title(false).fg(theme::GREEN))
            } else {
                Span::styled("Disabled", theme::muted())
            };
            frame.render_widget(Line::from(state).right_aligned(), area);
        }
    }
}

fn provider_details(
    provider: Provider,
    quota: Option<OpenAlexQuota>,
    width: u16,
    spacious: bool,
) -> Vec<Line<'static>> {
    let coverage = match provider {
        Provider::OpenAlex => "Papers across all fields",
        Provider::EuropePmc => "Biomedical research",
        Provider::Doaj => "Open access journals",
        Provider::Arxiv => "Science and math preprints",
    };
    let mut lines = vec![Line::styled(coverage, theme::muted())];
    if spacious {
        lines.push(Line::default());
    }

    match provider {
        Provider::OpenAlex => {
            if let Some(quota) = quota {
                let mut label = Line::styled("Daily credits", theme::title(true));
                if quota.estimated {
                    label.push_span(Span::styled(" (estimated)", theme::muted()));
                }
                lines.push(label);
                lines.push(credit_meter(quota, width));
            } else {
                lines.push(metric("Daily credits", "Unavailable"));
            }
        }
        Provider::Doaj => lines.push(metric("Requests/second", "2")),
        Provider::EuropePmc => lines.push(metric("Quota", "Unknown")),
        Provider::Arxiv => lines.push(metric("Request interval", "3 seconds")),
    }
    lines
}

fn metric(label: &str, value: &str) -> Line<'static> {
    Line::styled(
        format!("{label:<VALUE_COLUMN$}{value}"),
        theme::title(false),
    )
}

fn credit_meter(quota: OpenAlexQuota, width: u16) -> Line<'static> {
    let balance = format!("{} / {}", credits(quota.remaining), credits(quota.limit));
    let cells = usize::from(width)
        .saturating_sub(balance.len() + 2)
        .min(MAX_METER_WIDTH);
    if quota.limit == 0 || cells == 0 {
        return Line::from(balance);
    }

    let fraction = f64::from(quota.remaining.min(quota.limit)) / f64::from(quota.limit);
    let filled = (fraction * cells as f64).round() as usize;
    Line::from(vec![
        Span::styled(
            " ".repeat(filled),
            theme::title(false).bg(theme::READING_FILL),
        ),
        Span::styled(
            " ".repeat(cells - filled),
            theme::title(false).bg(theme::READING_TRACK),
        ),
        Span::raw(format!("  {balance}")),
    ])
}

fn credits(value: u32) -> String {
    const GROUP_SIZE: usize = 3;

    let mut digits = value.to_string();
    let mut end = digits.len();
    while end > GROUP_SIZE {
        end -= GROUP_SIZE;
        digits.insert(end, ',');
    }
    digits
}
