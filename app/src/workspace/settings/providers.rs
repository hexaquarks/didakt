use ratatui::{
    Frame,
    layout::Rect,
    text::{Line, Span},
    widgets::Paragraph,
};

use super::{Control, SettingsDialog, SettingsLayout};
use crate::workspace::{provider_catalog, terminal_icons};
use crate::{
    discovery::{OpenAlexQuota, Provider},
    scrollbar::ListRows,
    theme,
};

pub(in crate::workspace) const ORDER: [Provider; Provider::ALL.len()] = {
    let mut providers = Provider::ALL;
    // Settings puts the one provider with a credit meter first.
    providers.swap(0, 1);
    providers
};

pub(super) fn index(provider: Provider) -> usize {
    ORDER
        .iter()
        .position(|&item| item == provider)
        .expect("provider in Settings")
}

const OPENALEX_ROWS: u16 = 3;
const DESCRIPTION_START: u16 = 14;
const INLINE_WIDTH: u16 = DESCRIPTION_START + 27 + 1 + 8;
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

pub(super) struct ProviderRows {
    pub(super) options: [Rect; ORDER.len()],
    area: Rect,
    rows: ListRows,
    start: usize,
    inline: bool,
}

impl SettingsDialog {
    pub(super) fn provider_rows(&self, layout: &SettingsLayout) -> ProviderRows {
        let content = super::with_marker_space(layout.content, layout.dialog);
        let mut area = provider_area(content);
        let inline = area.width >= INLINE_WIDTH && area.height >= ORDER.len() as u16 + 2;
        if inline && area.width >= 54 && area.height >= 15 {
            area.y += 2;
            area.height -= 2;
        }
        let compact_meter = area.height == ORDER.len() as u16 + 2;

        // Reserve the selected source's details. At the shortest sizes keep a
        // checkbox and one scrollable line of credits visible together.
        let details = if inline {
            0
        } else if area.height <= 3 {
            area.height.saturating_sub(1).min(1)
        } else {
            area.height.saturating_sub(2).min(OPENALEX_ROWS)
        };
        area.height -= details;
        let heights = ORDER.map(|provider| match provider {
            Provider::OpenAlex if inline && !compact_meter => 3,
            Provider::OpenAlex if inline => 2,
            Provider::Arxiv if inline => 2,
            _ => 1,
        });
        let rows = ListRows::new(heights, area.height);
        let visible = self
            .sources_scroll
            .borrow()
            .visible(&rows, Some(index(self.detail)));
        let body = rows.body(area);
        let mut options = [Rect::ZERO; ORDER.len()];
        let mut y = body.y;
        for i in visible.clone() {
            options[i] = Rect {
                y,
                height: 1,
                ..body
            };
            y += heights[i] as u16;
        }

        ProviderRows {
            options,
            area,
            rows,
            start: visible.start,
            inline,
        }
    }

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
        let list = self.provider_rows(layout);
        if list.inline && list.area.y >= layout.content.y + 2 {
            provider_catalog::columns(
                frame,
                catalog_area(Rect {
                    y: list.area.y - 2,
                    height: 1,
                    ..list.area
                }),
                None,
                false,
            );
        }
        for (provider, row) in ORDER.into_iter().zip(list.options) {
            if !row.is_empty() {
                self.draw_provider(frame, row, provider, list.inline);
            }
        }
        self.sources_scroll
            .borrow_mut()
            .draw(frame, list.area, list.rows, list.start, true);

        if list.inline {
            for provider in [Provider::OpenAlex, Provider::Arxiv] {
                let row = list.options[index(provider)];
                let left = row.x + terminal_icons::CHECKBOX_WIDTH;
                let width = row.right() - left;
                let mut lines = metrics(provider, quota, width);
                let height = list.options[index(provider) + 1].y - row.bottom();
                if height == 1
                    && let [label, _] = lines.as_slice()
                    && let Some(quota) = quota
                {
                    let mut line = label.clone();
                    line.push_span("  ");
                    let available = width.saturating_sub(line.width() as u16);
                    line.spans.extend(credit_meter(quota, available).spans);
                    lines = vec![line];
                }
                let area = Rect::new(left, row.bottom(), width, lines.len() as u16);
                frame.render_widget(Paragraph::new(lines), area);
            }
            *self.details_scroll.borrow_mut() = Default::default();
            return;
        }

        let content = provider_area(layout.content);
        let indent =
            terminal_icons::CHECKBOX_WIDTH.min(content.width.saturating_sub(MIN_DETAIL_WIDTH));
        let top = list.area.bottom();
        let area = Rect::new(
            content.x + indent,
            top,
            content.width - indent,
            content.bottom().saturating_sub(top),
        );
        let mut lines = provider_details(self.detail, quota, area.width);
        let rows = ListRows::single_lines(lines.len(), area.height);
        let body = rows.body(area);
        if body.width != area.width {
            lines = provider_details(self.detail, quota, body.width);
        }

        let mut scroll = self.details_scroll.borrow_mut();
        let visible = scroll.visible(&rows, None);
        for (line, row) in lines.into_iter().skip(visible.start).zip(body.rows()) {
            frame.render_widget(line, row);
        }
        scroll.draw(frame, area, rows, visible.start, true);
    }

    fn draw_provider(&self, frame: &mut Frame, area: Rect, provider: Provider, inline: bool) {
        let enabled = self.draft.sources.allows(provider);
        let style = if self.focus == Control::Source(provider) {
            theme::selected_control(theme::TEXT)
        } else if !inline && self.detail == provider {
            theme::page_title(true)
        } else {
            theme::title(true)
        };

        let mut label = Line::from(vec![
            terminal_icons::checkbox(enabled),
            Span::raw(provider.name()),
        ]);
        if inline && area.width < 54 {
            let padding = usize::from(DESCRIPTION_START).saturating_sub(label.width());
            label.push_span(Span::raw(" ".repeat(padding)));
            label.push_span(Span::styled(
                provider_catalog::entry(provider).field,
                theme::muted(),
            ));
        }
        frame.render_widget(Paragraph::new(label).style(style), area);

        if inline && area.width >= 54 {
            provider_catalog::columns(frame, catalog_area(area), Some(provider), !enabled);
        }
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

fn catalog_area(area: Rect) -> Rect {
    Rect::new(
        area.x.saturating_sub(2),
        area.y,
        area.width.saturating_sub(9),
        1,
    )
}

fn provider_details(
    provider: Provider,
    quota: Option<OpenAlexQuota>,
    width: u16,
) -> Vec<Line<'static>> {
    let mut lines = vec![Line::styled(
        provider_catalog::entry(provider).field,
        theme::muted(),
    )];
    lines.extend(metrics(provider, quota, width));
    lines
}

fn metrics(provider: Provider, quota: Option<OpenAlexQuota>, width: u16) -> Vec<Line<'static>> {
    let mut lines = Vec::new();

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
        Provider::Repository(_) => {}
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
