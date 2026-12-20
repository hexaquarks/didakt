use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
    Frame,
    layout::Rect,
    style::{Style, Stylize},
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

impl Reader {
    pub(in crate::workspace) fn toolbar_input(&mut self, key: KeyEvent) -> ToolbarInput {
        // Use the actions from the last paint so compact layouts skip hidden controls.
        let actions = self.toolbar_order.get_mut();
        if self.search_field.is_some() || actions.is_empty() {
            self.toolbar_focus = None;
            return ToolbarInput::Pass;
        }

        let Some(focused) = self.toolbar_focus else {
            if key.code == KeyCode::Enter && key.modifiers.is_empty() {
                self.toolbar_focus = actions.first().copied();
                return ToolbarInput::Handled;
            }
            return ToolbarInput::Pass;
        };

        let index = actions.iter().position(|action| *action == focused);
        let count = actions.len();
        match (key.code, key.modifiers) {
            (KeyCode::Right | KeyCode::Tab, KeyModifiers::NONE) => {
                self.toolbar_focus = Some(actions[(index.unwrap_or(count - 1) + 1) % count]);
            }
            (KeyCode::Left, KeyModifiers::NONE)
            | (KeyCode::BackTab, _)
            | (KeyCode::Tab, KeyModifiers::SHIFT) => {
                self.toolbar_focus = Some(actions[(index.unwrap_or(0) + count - 1) % count]);
            }
            (KeyCode::Esc, KeyModifiers::NONE) => self.toolbar_focus = None,
            (KeyCode::Enter, KeyModifiers::NONE) => {
                if index.is_none() {
                    self.toolbar_focus = actions.first().copied();
                } else if self
                    .toolbar_keys
                    .get_mut()
                    .iter()
                    .any(|&(_, key)| key == focused)
                {
                    return ToolbarInput::Activate(focused);
                }
            }
            _ => {
                self.toolbar_focus = None;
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

        let available = usize::from(area.width);
        let groups = if let Some(search) = self.search.borrow().as_ref() {
            search_groups(&search.query, search.status(), available)
        } else {
            self.reading_groups(graphics, document.page_count(), pages_visible, available)
        };

        let spare = available.saturating_sub(content_width(&groups));
        let gap = spare / groups.len();
        let mut x = area.x + ((spare - gap * (groups.len() - 1)) / 2) as u16;
        for group in groups {
            for mut item in group {
                let width = area.right().saturating_sub(x).min(item.line.width() as u16);
                if width == 0 {
                    continue;
                }
                let rect = Rect::new(x, area.y, width, 1);
                if let Some(key) = item.action {
                    let focused = self.toolbar_focus == Some(key);
                    // Keep focus at a newly reached limit so reversing direction
                    // starts here. Only enabled controls accept clicks or Enter.
                    if item.enabled || focused {
                        self.toolbar_order.borrow_mut().push(key);
                    }
                    if item.enabled {
                        self.toolbar_keys.borrow_mut().push((rect, key));
                    }

                    if focused {
                        let color = if item.enabled {
                            theme::TEXT
                        } else {
                            theme::METADATA
                        };
                        for span in &mut item.line.spans {
                            span.style = theme::selected_control(color);
                        }
                    }
                }

                if let Some(key) = item.click_alias {
                    self.toolbar_keys.borrow_mut().push((rect, key));
                }

                frame.render_widget(item.line, rect);
                x += width;
            }
            x = x.saturating_add(gap as u16);
        }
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

        // In compact panes the same fit shortcuts remain available through Help.
        if content_width(&groups) + groups.len() * 2 > available {
            groups.remove(fit_index);
            groups[0] = navigation("/");
            groups.push(vec![Item::button(KeyCode::Char('?'), "?", "", true)]);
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
    let mut groups = vec![
        vec![Item::value(
            Line::raw(status.replace('/', " / ")).fg(theme::TEXT).bold(),
        )],
        vec![Item::button(KeyCode::Char('N'), "N", "Prev", true)],
        vec![Item::button(KeyCode::Char('n'), "n", "Next", true)],
        vec![Item::button(KeyCode::Esc, "Esc", "Clear", true)],
    ];
    let mut find = Item::button(KeyCode::Char('/'), "/", "", true);
    if content_width(&groups) + find.line.width() + groups.len() > available {
        for item in groups
            .iter_mut()
            .flatten()
            .filter(|item| item.action.is_some())
        {
            item.line.spans.truncate(1);
        }
    }

    let room = available.saturating_sub(content_width(&groups) + find.line.width() + groups.len());
    let text = truncate(query, room);
    find.line.push_span(Span::raw(text).fg(theme::TEXT));
    groups.insert(0, vec![find]);
    groups
}
