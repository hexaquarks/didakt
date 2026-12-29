use ratatui::{
    Frame,
    layout::Rect,
    text::{Line, Span},
};

use crate::{
    discovery::{Provider, Repository},
    theme,
};

pub(super) struct Entry {
    pub field: &'static str,
    records: &'static str,
    level: usize,
}

pub(super) fn entry(provider: Provider) -> Entry {
    // Approximate catalog records before optional PDF filtering. Thresholds are
    // 10K, 1M, 10M and 100M. Counts are static so opening a picker stays offline.
    let (field, records, level) = match provider {
        Provider::OpenAlex => ("All disciplines", "~199M", 5),
        Provider::Arxiv => ("Physics, math & computing", "3M+", 3),
        Provider::EuropePmc => ("Medicine & life sciences", "46M+", 4),
        Provider::Doaj => ("Open access across fields", "~1.4M", 3),
        Provider::Repository(Repository::Hal) => ("Sciences & humanities", "~1.6M", 3),
        Provider::Repository(Repository::PsyArxiv) => ("Psychology & behavior", "~55K", 2),
        Provider::Repository(Repository::Osti) => ("Energy & physical sciences", "~2.4M", 3),
        Provider::Repository(Repository::WorldBank) => ("Development economics", "~11K", 2),
        Provider::Repository(Repository::Elife) => ("Biology & medicine", "~15K", 2),
        Provider::Repository(Repository::Usgs) => ("Geology, water & ecology", "~4.8K", 1),
    };
    Entry {
        field,
        records,
        level,
    }
}

pub(super) fn columns(frame: &mut Frame, area: Rect, row: Option<Provider>, disabled: bool) {
    let Some(width) = area.width.checked_sub(17) else {
        return;
    };
    let details = row.map(entry);
    let style = if disabled {
        theme::muted()
    } else {
        theme::muted().fg(theme::METADATA)
    };
    let show_field = width >= 26;
    let counts = width >= 47;
    let meter = area.right().saturating_sub(if counts { 19 } else { 9 });
    let y = area.y;
    let buffer = frame.buffer_mut();

    if row.is_none() {
        buffer.set_string(area.x + 4, y, "Provider", style);
    }
    if show_field {
        let field = details.as_ref().map_or("Field", |item| item.field);
        buffer.set_string(area.x + 17, y, field, style);
    }
    if width < 11 || (show_field && width < 37) {
        return;
    }
    if counts {
        let records = details.as_ref().map_or("Records", |item| item.records);
        let color = if disabled || row.is_none() {
            style
        } else {
            theme::title(false)
        };
        buffer.set_string(area.right() - 7, y, format!("{records:>7}"), color);
    }
    let Some(item) = details else {
        buffer.set_string(meter, y, "Coverage", style);
        return;
    };

    let color = match item.level {
        1 | 2 => theme::ERROR,
        3 => theme::ATTENTION,
        _ => theme::GREEN,
    };
    let filled = if disabled { style } else { style.fg(color) };
    let mut squares = Line::default();
    for cell in 0..5 {
        if cell > 0 {
            squares.push_span(" ");
        }
        let solid = cell < item.level;
        let glyph = match (super::terminal_icons::ghostty_icons_available(), solid) {
            (true, true) => "■",
            (true, false) => "□",
            (false, true) => "#",
            (false, false) => "-",
        };
        squares.push_span(Span::styled(glyph, if solid { filled } else { style }));
    }
    buffer.set_line(meter, y, &squares, 9);
}
