use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
    Frame,
    layout::{Position, Rect},
    style::{Color, Style, Stylize},
    text::{Line, Span},
};

use super::{
    super::{terminal_icons, text::truncate},
    Reader,
};
use crate::{page_graphics::PageGraphics, theme};

const PAGES_LABEL: &str = "Pages";
const FIND_LABEL: &str = "Find";
const SECTIONS_LABEL: &str = "Sections";
const VIEWER_LABEL: &str = " Open in PDF viewer ↗ ";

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
        let mut line = Line::from(theme::keycap(caption).fg(color).bg(theme::INSET).bold());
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

fn shorten_pages_and_find(groups: &mut [Group]) {
    for item in groups.iter_mut().flatten() {
        if matches!(item.action, Some(KeyCode::Char('p' | '/'))) {
            item.line.spans.truncate(1);
        }
    }
}

fn fit_width_button(ascii: bool) -> Item {
    if !ascii {
        return Item::button(KeyCode::Char('w'), "w", "|⟷| ", true);
    }

    // Spend the two outer padding cells on the longer arrow, keeping the same hit area.
    let mut button = Item::button(KeyCode::Char('w'), "w", "|<->|", true);
    button.line.spans[0].content = "w ".into();
    button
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
        mut area: Rect,
        graphics: &PageGraphics,
        pages_visible: bool,
        viewer: Rect,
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
            .set_style(area, Style::new().bg(theme::INSET));
        let drawer_open = self.pages.borrow().drawer.open;
        let label = if area.width >= 46 { SECTIONS_LABEL } else { "" };
        // Show the drawer state independently of keyboard focus.
        let icon = if drawer_open { "▸" } else { "≡" };
        let mut sections = Item::button(KeyCode::Char('t'), icon, label, true);
        if area.width < 20 {
            let padding = if area.width == 1 { "" } else { " " };
            sections.line.spans[0].content = format!("{icon}{padding}").into();
        }
        let width = (sections.line.width() as u16).min(area.width);
        let mut button = Rect { width, ..area };
        area.x += width;
        area.width -= width;

        if self.search_field.is_some() {
            self.draw_item(frame, button, sections, previous_focus);
            self.draw_search(frame, area);
            return;
        }

        let ghostty = terminal_icons::ghostty_icons_available();
        let icon = if ghostty { "" } else { "i" };
        let info = Item::button(KeyCode::Char('i'), icon, "", true);

        let search = self.search.borrow();
        let search = search
            .as_ref()
            .map(|search| (search.query.as_str(), search.status()));
        let feedback_width = search
            .as_ref()
            .map_or(0, |(_, status)| Line::raw(status.as_str()).width());

        let (back, forward) = self.history_buttons(graphics);
        let (previous, next) = if ghostty {
            ("󱞳", "󱞷")
        } else {
            ("<", ">")
        };
        let history = [
            Item::button(KeyCode::Char('b'), previous, "", back),
            Item::button(KeyCode::Char('f'), next, "", forward),
        ];
        let history_width = history
            .iter()
            .map(|item| item.line.width() as u16)
            .sum::<u16>();

        let reserved = history_width + 1;
        let show_history = history_fits(area.width, reserved, feedback_width);
        if show_history {
            area.x += reserved;
            area.width -= reserved;
        }

        let info_width = info.line.width() as u16;
        let show_info = search.is_none() && area.width >= info_width;
        let controls_end = if show_info {
            area.right() - info_width
        } else {
            area.right()
        };
        let mut available = usize::from(controls_end - area.x);
        let (groups, following_action) = if let Some((query, status)) = search {
            (search_groups(query, status, available), KeyCode::Esc)
        } else {
            let (groups, icon_only) =
                self.reading_groups(graphics, document.page_count(), pages_visible, available);
            if icon_only {
                sections.line.spans.truncate(1);
                button.width = sections.line.width() as u16;
                area.x -= width - button.width;
                available = usize::from(controls_end - area.x);
            }
            (groups, KeyCode::Char('/'))
        };

        let spare = available.saturating_sub(content_width(&groups));
        let (margin, spacing) = if show_info {
            // Reserve one gap per group, including the gap before Info.
            let margin = theme::PANEL_PADDING.min((spare.saturating_sub(groups.len()) / 2) as u16);
            (margin, spare - 2 * usize::from(margin))
        } else {
            let gap = spare / groups.len();
            let margin = (spare - gap * (groups.len() - 1)) / 2;
            (margin as u16, spare)
        };

        let gap = spacing / groups.len();
        let extra_cells = spacing % groups.len();
        let mut x = area.x + margin;

        // Keep the existing keyboard routes to zoom, Find and the first search result.
        let viewer_index = groups
            .iter()
            .position(|group| {
                group
                    .iter()
                    .any(|item| item.action == Some(following_action))
            })
            .unwrap_or(groups.len() - 1);

        for (index, group) in groups.into_iter().enumerate() {
            if index == viewer_index && !viewer.is_empty() {
                self.draw_viewer_button(frame, viewer, previous_focus);
            }

            for item in group {
                // A clipped keycap can leave only its blank padding as a focus target.
                let width = item.line.width();
                if width > usize::from(controls_end.saturating_sub(x)) {
                    // Stop painting toolbar cells, but still visit the floating
                    // viewer action at its normal keyboard position.
                    x = controls_end;
                    break;
                }

                let width = width as u16;
                let rect = Rect::new(x, area.y, width, 1);
                self.draw_item(frame, rect, item, previous_focus);
                x += width;
            }
            let extra = u16::from(show_info && index < extra_cells);
            x = x.saturating_add(gap as u16 + extra);
        }

        if show_info {
            let rect = Rect::new(controls_end - margin, area.y, info_width, 1);
            self.draw_item(frame, rect, info, previous_focus);
        }

        if !button.is_empty() {
            self.draw_item(frame, button, sections, previous_focus);
        }

        // Register history last so Enter still starts on the page or Find controls.
        if show_history {
            let mut history_x = button.right() + margin;
            for item in history {
                let rect = Rect::new(history_x, area.y, item.line.width() as u16, 1);
                self.draw_item(frame, rect, item, previous_focus);
                history_x = rect.right();
            }
        }
    }

    fn draw_viewer_button(&self, frame: &mut Frame, area: Rect, previous_focus: Option<KeyCode>) {
        let label = Span::raw(VIEWER_LABEL)
            .fg(theme::FOCUS)
            .bg(theme::RAISED_BUTTON);
        let line = Line::from(label);
        let width = line.width() as u16;
        if width > area.width {
            return;
        }

        let rect = Rect::new(area.x + (area.width - width) / 2, area.y, width, 1);
        frame.render_widget(ratatui::widgets::Clear, rect);
        let button = Item {
            line,
            action: Some(KeyCode::Char('o')),
            enabled: true,
            click_alias: None,
        };
        self.draw_item(frame, rect, button, previous_focus);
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
                    // The toolbar itself already uses the focus background.
                    span.style = if span.content.trim() == "■" {
                        theme::selected_control(span.style.fg.unwrap_or(color))
                    } else {
                        theme::selected_control(color).reversed()
                    };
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
    ) -> (Vec<Group>, bool) {
        // Reserve the widest values so repeated clicks stay on the same button.
        let digits = count.to_string().len();
        let (page, percent) = graphics.toolbar_values(self.position);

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

        let mut groups = vec![navigation(" / ")];
        if let Some(label) = graphics.text_action() {
            groups.push(vec![Item::button(KeyCode::Char('m'), "m", label, true)]);
        }

        let fit_index = if graphics.reading_text() {
            None
        } else {
            groups.push(self.zoom_controls(graphics, percent));
            let index = groups.len();
            // Keep the space between the two hover targets outside both buttons.
            let ghostty = terminal_icons::ghostty_icons_available();
            let fit_page = if ghostty { "|⤢| " } else { "Fit " };
            groups.push(vec![
                fit_width_button(!ghostty),
                Item::value(Line::raw(" ")),
                Item::button(KeyCode::Char('0'), "0", fit_page, true),
            ]);
            groups.push(highlight_controls(graphics));
            Some(index)
        };

        if !pages_visible {
            let can_toggle = self.pages.borrow().can_toggle();
            groups.push(vec![Item::button(
                KeyCode::Char('p'),
                "p",
                PAGES_LABEL,
                can_toggle,
            )]);
        }
        groups.push(vec![Item::button(
            KeyCode::Char('/'),
            "/",
            FIND_LABEL,
            true,
        )]);

        if content_width(&groups) + groups.len() <= available {
            return (groups, false);
        }

        groups[0] = navigation("/");
        if let Some(index) = fit_index {
            groups.push(vec![Item::button(KeyCode::Char('?'), "?", "", true)]);

            // Extra cells go to the first groups. Keep a gap after Fit page
            // so the next cell cannot activate the highlighter.
            let gaps_through_fit = index + 1;
            let compact_width = content_width(&groups) + gaps_through_fit;
            if compact_width <= available {
                return (groups, false);
            }
            let icon_only_width = available + SECTIONS_LABEL.len();
            if compact_width <= icon_only_width {
                return (groups, true);
            }

            // Keep the keycaps and their hit areas when the labels no longer fit.
            let pages_width = if pages_visible { 0 } else { PAGES_LABEL.len() };
            if compact_width <= icon_only_width + pages_width + FIND_LABEL.len() {
                shorten_pages_and_find(&mut groups);
                return (groups, true);
            }
            groups.remove(index);
        }

        if content_width(&groups) + groups.len() > available {
            shorten_pages_and_find(&mut groups);
        }
        if content_width(&groups) > available {
            // Drop key padding only when even the abbreviated controls overflow.
            for item in groups
                .iter_mut()
                .flatten()
                .filter(|item| item.action.is_some())
            {
                let cap = &mut item.line.spans[0];
                let key = if item.action == Some(KeyCode::Char('m')) {
                    cap.content.trim_start()
                } else {
                    cap.content.trim()
                };
                cap.content = key.to_owned().into();
            }
        }
        (groups, false)
    }

    fn zoom_controls(&self, graphics: &PageGraphics, percent: Option<u16>) -> Group {
        // The percentage shares Fit width's shortcut without a second focus stop.
        let zoom = percent
            .map(|percent| format!("{percent:>3}%"))
            .unwrap_or_else(|| "    ".to_owned());
        let mut reset_zoom = Item::value(Line::raw(zoom).fg(theme::TEXT).bold());
        if percent.is_some() {
            reset_zoom.click_alias = Some(KeyCode::Char('w'));
        }

        vec![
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
        ]
    }
}

fn history_fits(width: u16, reserved: u16, feedback_width: usize) -> bool {
    // Keep compact page and zoom controls visible, and never shorten Find feedback for history.
    const MIN_CONTROLS_WIDTH: usize = 24;
    usize::from(width.saturating_sub(reserved)) >= MIN_CONTROLS_WIDTH.max(feedback_width)
}

fn search_groups(query: &str, status: String, available: usize) -> Vec<Group> {
    let mut find = Item::button(KeyCode::Char('/'), "/", "", true);
    let count = if available < 18 {
        status.clone()
    } else {
        status.replace('/', " / ")
    };
    let result = Line::raw(count).fg(theme::TEXT).bold();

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
    fn pdf_toolbar_fit_width_keeps_the_same_target_in_kitty() {
        let unicode = fit_width_button(false);
        let ascii = fit_width_button(true);

        assert_eq!(unicode.line.to_string(), " w |⟷| ");
        assert_eq!(ascii.line.to_string(), "w |<->|");
        assert_eq!(ascii.line.width(), unicode.line.width());
        assert_eq!(ascii.action, unicode.action);
    }

    #[test]
    fn history_leaves_room_for_incomplete_search_feedback() {
        let feedback = "Search failed (incomplete)";
        let reserved = 7;
        for width in [31, 32] {
            assert!(!history_fits(width, reserved, feedback.len()));
        }
        assert!(history_fits(33, reserved, feedback.len()));
    }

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
