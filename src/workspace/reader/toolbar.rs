use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
    Frame,
    layout::{Position, Rect},
    style::{Color, Style, Stylize},
    text::{Line, Span},
};

use super::{super::text::truncate, Reader};
use crate::{page_graphics::PageGraphics, theme};

pub(in crate::workspace) enum ToolbarInput {
    Pass,
    Handled,
    Activate(KeyCode),
}

struct Item {
    line: Line<'static>,
    action: Option<KeyCode>,
    enabled: bool,
    click_alias: Option<KeyCode>,
}

impl Item {
    fn button(key: KeyCode, caption: &str, label: &str, enabled: bool) -> Self {
        let color = if enabled { theme::FOCUS } else { theme::MUTED };
        let mut line = Line::from(theme::keycap(caption).fg(color).bg(theme::HOVER_ROW).bold());
        if !label.is_empty() {
            line.push_span(Span::raw(label.to_owned()).fg(theme::TEXT));
        }
        Self {
            line,
            action: Some(key),
            enabled,
            click_alias: None,
        }
    }

    fn value(line: Line<'static>) -> Self {
        Self {
            line,
            action: None,
            enabled: false,
            click_alias: None,
        }
    }
}

type Group = Vec<Item>;

fn content_width(groups: &[Group]) -> usize {
    groups.iter().flatten().map(|item| item.line.width()).sum()
}

fn highlight_controls(graphics: &PageGraphics) -> Group {
    let mut square = Item::button(KeyCode::Char('h'), "■", "", true);
    let [red, green, blue] = graphics.ink.rgb();
    square.line.spans[0].style.fg = Some(Color::Rgb(red, green, blue));

    let arrow = Item::button(KeyCode::Char('c'), "▾", "", true);
    vec![square, arrow]
}

impl Reader {
    pub(in crate::workspace) fn palette_anchor(&self) -> Option<Position> {
        self.toolbar_keys.borrow().iter().find_map(|(rect, key)| {
            (*key == KeyCode::Char('h')).then_some(Position::new(rect.x, rect.bottom()))
        })
    }

    pub(in crate::workspace) fn toolbar_input(&mut self, key: KeyEvent) -> ToolbarInput {
        // Use the actions from the last paint so compact layouts skip hidden controls.
        let actions = self.toolbar_order.get_mut();
        if self.search_field.is_some() || actions.is_empty() {
            self.toolbar_focus.set(None);
            return ToolbarInput::Pass;
        }

        let Some(focused) = self.toolbar_focus.get() else {
            if key.code == KeyCode::Enter && key.modifiers.is_empty() {
                self.toolbar_focus.set(actions.first().copied());
                return ToolbarInput::Handled;
            }
            return ToolbarInput::Pass;
        };

        let Some(index) = actions.iter().position(|action| *action == focused) else {
            self.toolbar_focus.set(None);
            return ToolbarInput::Pass;
        };

        let count = actions.len();
        match (key.code, key.modifiers) {
            (KeyCode::Right | KeyCode::Tab, KeyModifiers::NONE) => {
                self.toolbar_focus.set(Some(actions[(index + 1) % count]));
            }
            (KeyCode::Left, KeyModifiers::NONE)
            | (KeyCode::BackTab, _)
            | (KeyCode::Tab, KeyModifiers::SHIFT) => {
                self.toolbar_focus
                    .set(Some(actions[(index + count - 1) % count]));
            }
            (KeyCode::Esc, KeyModifiers::NONE) => self.toolbar_focus.set(None),
            (KeyCode::Enter, KeyModifiers::NONE) => {
                if self
                    .toolbar_keys
                    .get_mut()
                    .iter()
                    .any(|&(_, key)| key == focused)
                {
                    return ToolbarInput::Activate(focused);
                }
            }
            _ => {
                self.toolbar_focus.set(None);
                return ToolbarInput::Pass;
            }
        }
        ToolbarInput::Handled
    }

    pub(super) fn draw_toolbar(
        &self,
        frame: &mut Frame,
        area: Rect,
        graphics: &PageGraphics,
        pages_visible: bool,
    ) {
        // Only restore focus if this layout still paints the control.
        let previous_focus = self.toolbar_focus.take();
        let Some(document) = self.document() else {
            return;
        };
        if area.is_empty() {
            return;
        }

        frame
            .buffer_mut()
            .set_style(area, Style::new().bg(theme::HOVER_ROW));
        if self.search_field.is_some() {
            self.draw_search(frame, area);
            return;
        }

        let icon = if super::super::terminal_icons::ghostty_icons_available() {
            ""
        } else {
            "ⓘ"
        };
        let info = Item::button(KeyCode::Char('i'), icon, "", true);
        let info_width = info.line.width() as u16;
        let show_info = self.search.borrow().is_none() && area.width >= info_width;
        let controls_end = if show_info {
            area.right() - info_width
        } else {
            area.right()
        };
        let available = usize::from(controls_end - area.x);
        let groups = if let Some(search) = self.search.borrow().as_ref() {
            search_groups(&search.query, search.status(), available)
        } else {
            self.reading_groups(graphics, document.page_count(), pages_visible, available)
        };

        let spare = available.saturating_sub(content_width(&groups));
        let gap = spare / groups.len();
        let mut x = area.x + ((spare - gap * (groups.len() - 1)) / 2) as u16;
        'controls: for group in groups {
            for item in group {
                // A clipped keycap can leave only its blank padding as a focus target.
                let width = item.line.width();
                if width > usize::from(controls_end.saturating_sub(x)) {
                    break 'controls;
                }

                let width = width as u16;
                let rect = Rect::new(x, area.y, width, 1);
                self.draw_item(frame, rect, item, previous_focus);
                x += width;
            }
            x = x.saturating_add(gap as u16);
        }

        if show_info {
            let rect = Rect::new(controls_end, area.y, info_width, 1);
            self.draw_item(frame, rect, info, previous_focus);
        }
    }

    fn draw_item(
        &self,
        frame: &mut Frame,
        rect: Rect,
        mut item: Item,
        previous_focus: Option<KeyCode>,
    ) {
        if let Some(key) = item.action {
            let focused = previous_focus == Some(key);
            // Keep focus at a newly reached limit so reversing direction
            // starts here. Only enabled controls accept clicks or Enter.
            if item.enabled || focused {
                self.toolbar_order.borrow_mut().push(key);
            }
            if item.enabled {
                self.toolbar_keys.borrow_mut().push((rect, key));
            }

            if focused {
                self.toolbar_focus.set(Some(key));
                let color = if item.enabled {
                    theme::TEXT
                } else {
                    theme::METADATA
                };
                for span in &mut item.line.spans {
                    let foreground = if span.content.trim() == "■" {
                        span.style.fg.unwrap_or(color)
                    } else {
                        color
                    };
                    span.style = theme::selected_control(foreground);
                }
            }
        }

        if let Some(key) = item.click_alias {
            self.toolbar_keys.borrow_mut().push((rect, key));
        }

        frame.render_widget(item.line, rect);
    }

    fn reading_groups(
        &self,
        graphics: &PageGraphics,
        count: usize,
        pages_visible: bool,
        available: usize,
    ) -> Vec<Group> {
        // Reserve the widest values so repeated clicks stay on the same button.
        let digits = count.to_string().len();
        let (page, percent) = graphics.toolbar_values(self.position);
        let zoom = percent
            .map(|percent| format!("{percent:>3}%"))
            .unwrap_or_else(|| "    ".to_owned());

        // Keep the page and zoom values between their respective controls.
        let navigation = |separator: &str| {
            vec![
                Item::button(KeyCode::Left, "←", "", self.position.page > 1),
                Item::value(Line::from(vec![
                    Span::raw(format!("{page:>digits$}")).fg(theme::TEXT).bold(),
                    Span::raw(format!("{separator}{count}")).fg(theme::METADATA),
                ])),
                Item::button(KeyCode::Right, "→", "", self.position.page < count),
            ]
        };

        // The percentage shares Fit width's shortcut without a second focus stop.
        let mut reset_zoom = Item::value(Line::raw(zoom).fg(theme::TEXT).bold());
        if percent.is_some() {
            reset_zoom.click_alias = Some(KeyCode::Char('w'));
        }

        let zoom_controls = vec![
            Item::button(
                KeyCode::Char('-'),
                "-",
                "",
                graphics.can_zoom(self.position.page, false),
            ),
            reset_zoom,
            Item::button(
                KeyCode::Char('+'),
                "+",
                "",
                graphics.can_zoom(self.position.page, true),
            ),
        ];

        let mut groups = vec![navigation(" / "), zoom_controls];
        let fit = vec![
            Item::button(KeyCode::Char('w'), "w", "Fit width", true),
            Item::button(KeyCode::Char('0'), "0", "Fit page", true),
        ];
        let fit_index = groups.len();
        groups.push(fit);

        if !pages_visible {
            let can_toggle = self.pages.borrow().can_toggle();
            groups.push(vec![Item::button(
                KeyCode::Char('p'),
                "p",
                "Pages",
                can_toggle,
            )]);
        }
        groups.push(vec![Item::button(KeyCode::Char('/'), "/", "Find", true)]);

        // Keep the reader's page counter stable as the highlight color changes.
        let compact = content_width(&groups) + groups.len() > available;
        if compact {
            groups.remove(fit_index);
            groups[0] = navigation("/");
            groups.push(vec![Item::button(KeyCode::Char('?'), "?", "", true)]);
        }

        let highlight_index = if compact { fit_index } else { fit_index + 1 };
        groups.insert(highlight_index, highlight_controls(graphics));

        if !compact && content_width(&groups) + groups.len() > available {
            for button in &mut groups[fit_index] {
                button.line.spans.truncate(1);
            }
        }

        if content_width(&groups) + groups.len() > available {
            for item in groups.iter_mut().flatten() {
                if matches!(item.action, Some(KeyCode::Char('p' | '/'))) {
                    item.line.spans.truncate(1);
                }
            }
        }
        if content_width(&groups) > available {
            // Drop key padding only when even the abbreviated controls overflow.
            for item in groups
                .iter_mut()
                .flatten()
                .filter(|item| item.action.is_some())
            {
                let cap = &mut item.line.spans[0];
                cap.content = cap.content.trim().to_owned().into();
            }
        }
        groups
    }
}

fn search_groups(query: &str, status: String, available: usize) -> Vec<Group> {
    let mut find = Item::button(KeyCode::Char('/'), "/", "", true);
    let result = Line::raw(status.replace('/', " / ")).fg(theme::TEXT).bold();

    // Keep errors and progress visible even when the Find key would displace them.
    if find.line.width() + result.width() > available {
        let feedback = Line::raw(truncate(&status, available))
            .fg(theme::TEXT)
            .bold();
        return vec![vec![Item::value(feedback)]];
    }

    let mut groups = vec![
        vec![Item::value(result)],
        vec![Item::button(KeyCode::Char('N'), "N", "Prev", true)],
        vec![Item::button(KeyCode::Char('n'), "n", "Next", true)],
        vec![Item::button(KeyCode::Esc, "Esc", "Clear", true)],
    ];

    // The layout divides spare cells by the final group count, including Find.
    let group_count = groups.len() + 1;
    let reserved = find.line.width() + group_count;
    if content_width(&groups) + reserved >= available {
        for item in groups
            .iter_mut()
            .flatten()
            .filter(|item| item.action.is_some())
        {
            item.line.spans.truncate(1);
        }
    }

    let room = available.saturating_sub(content_width(&groups) + reserved);
    let text = truncate(query, room);
    find.line.push_span(Span::raw(text).fg(theme::TEXT));
    groups.insert(0, vec![find]);
    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn narrow_find_preserves_search_feedback_before_controls() {
        let cases = [
            (20, "No searchable text"),
            (28, "Search failed (incomplete)"),
        ];

        for (width, status) in cases {
            let groups = search_groups("survey", status.to_owned(), width);
            assert_eq!(groups[0][0].line.to_string(), status);
            assert!(content_width(&groups) <= width);
        }
    }

    #[test]
    fn compact_search_leaves_a_gap_before_the_match_count() {
        for width in 32..=70 {
            for query in ["123", "survey of particle physics"] {
                let groups = search_groups(query, "1/4".into(), width);
                let spare = width.saturating_sub(content_width(&groups));
                assert!(spare >= groups.len(), "missing gap at {width} for {query}");
            }
        }
    }
}
