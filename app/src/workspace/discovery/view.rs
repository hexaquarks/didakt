mod start;
mod title;

use std::{
    borrow::Cow,
    collections::HashMap,
    ops::Range,
    sync::{Arc, Weak},
};

use crossterm::event::KeyCode;
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Margin, Rect, Size},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, List, ListItem, ListState, Padding, Paragraph, Wrap},
};

use crate::{
    arxiv::RANKING_SAMPLE_SIZE,
    discovery::{Feed, MAX_RESULTS},
    math::render_prose,
    paper::Paper,
    scrollbar::{ListRows, ListScroll},
    theme,
    workspace::{
        Workspace, cite,
        keybindings::{ABSTRACT_HINT, ACTIONS_HINT},
        library::{
            PaperPreview,
            row::{metadata_line, publication_line},
        },
        pdf_loading::{PdfLoading, Surface},
        sidebar::{Destination, guide_style, tree_branch},
        terminal_icons::ghostty_icons_available,
        text::{trailing_excerpt, truncate, truncate_with_suffix, wrapped_excerpt},
        view::{PaneFooter, StatusCommand, below_header, draw_empty_state},
    },
};

use super::{
    Discovery, Input, Pane, Results,
    form::{FormLayout, SUBJECT_SCROLLBAR_COLUMNS, draw_rule},
    mouse::{ChoiceHit, HitAreas, Panel},
    preview::{ResultList, Status},
    tree::{CategoryList, SubjectRow, SubjectTree},
};

const TREE_STEP: usize = 2;
const TREE_NAME_OFFSET: usize = 9;
// Both cells before the star accept disclosure clicks.
const DISCLOSURE_COLUMNS: usize = 2;
const FAVORITE_ROW_INSET: usize = 1;
const STAR_TARGET_COLUMNS: u16 = 2;
const MIN_SUBJECT_CODE_COLUMNS: usize = 5;
const SUBJECT_CODE_GAP: usize = 2;
// Stacking a code above its name still counts toward the same row budget.
const MAX_TREE_ITEM_ROWS: usize = 3;
const MAX_FAVORITE_NAME_ROWS: usize = 2;
const MIN_SUBJECT_NAME_COLUMNS: usize = 10;
// Ghostty bundles the matching filled and outlined Material Design stars.
const GHOSTTY_FAVORITE_STAR: &str = "󰓎";
const GHOSTTY_UNSTARRED: &str = "󰓒";
const PORTABLE_FAVORITE_STAR: &str = "★";
const PORTABLE_UNSTARRED: &str = "☆";
const CATEGORY_TAB_LABELS: [(CategoryList, &str); 2] = [
    (CategoryList::All, "All"),
    (CategoryList::Favorites, "Favorites"),
];
const PAPER_CURSOR_WIDTH: usize = 2;
const PAPER_SELECTION_BAR: &str = "▌";
const PDF_NOTICE_GAP: &str = "  ";
const MIN_PAPER_TEXT_COLUMNS_WITH_NOTICE: usize = 8;
// Ghostty bundles these Font Awesome tag, text document and image symbols.
const SUBJECTS_ICON: &str = "";
const RESULTS_ICON: &str = "";
const PREVIEW_ICON: &str = "";
const MIN_CATEGORY_BODY_ROWS: u16 = 3;
const MIN_CATEGORY_ROWS_AFTER_GAP: u16 = 2;
// Keep a row available below the tab bar.
const MIN_CATEGORY_TAB_ROWS: u16 = 3;
const LIST_TITLE_ROWS: usize = 2;
const LIST_TITLE_ROWS_WITH_DETAILS: usize = 4;
const MIN_COMPACT_PAPER_LIST_ROWS: u16 = 2 * (LIST_TITLE_ROWS as u16 + 1);
const MIN_SPACED_LIST_ROWS: u16 = 8;
const MIN_PREVIEW_BODY_ROWS: u16 = 9;
const MIN_EXCERPT_ROWS: u16 = 3;
const MAX_EXCERPT_ROWS: u16 = 6;
const DETAILS_WIDTH: u16 = 28;
const DETAILS_GUTTER: u16 = 3;
const MIN_PAPER_LIST_WIDTH: u16 = 39;
pub(super) const MIN_DETAILS_COLUMNS: u16 = MIN_PAPER_LIST_WIDTH + DETAILS_GUTTER + DETAILS_WIDTH;
const MIN_DETAILS_ROWS: u16 = 16;
const ALIGNED_HEADING_ROWS: u16 = 1;
const ALIGNED_HEADING_GAP: u16 = 1;
const MIN_THUMBNAIL_ROWS: u16 = 6;
const MAX_THUMBNAIL_ROWS: u16 = 10;
const MAX_DETAILS_THUMBNAIL_ROWS: u16 = 15;
const MIN_DETAILS_ABSTRACT_ROWS: u16 = 2;
const DETAILS_EXCERPT_AND_GAP_ROWS: u16 = 7;
pub(super) const THUMBNAIL_SIDE_INSET: u16 = 2;
const THUMBNAIL_MARGIN: Margin = Margin::new(THUMBNAIL_SIDE_INSET, 0);
const COMPACT_THUMBNAIL_WIDTH: u16 = 16;
pub(super) const COMPACT_THUMBNAIL_BOUNDS: Size = Size::new(
    COMPACT_THUMBNAIL_WIDTH - 2 * THUMBNAIL_SIDE_INSET,
    MAX_THUMBNAIL_ROWS,
);
pub(super) const DETAILS_THUMBNAIL_BOUNDS: Size = Size::new(
    DETAILS_WIDTH - 2 * THUMBNAIL_SIDE_INSET,
    MAX_DETAILS_THUMBNAIL_ROWS,
);
const MIN_COMPACT_LIST_WIDTH: u16 = 28;
const COMPACT_GUTTER: u16 = 1;
pub(super) const MIN_INLINE_PREVIEW_COLUMNS: u16 =
    MIN_COMPACT_LIST_WIDTH + COMPACT_GUTTER + COMPACT_THUMBNAIL_WIDTH;
const MAX_DETAILS_TITLE_ROWS: usize = 3;
const ABSTRACT_MEASURE: u16 = 76;
const ABSTRACT_TITLE_ROWS: u16 = 3;
const SEARCH_BOX_HEIGHT: u16 = 3;
const MIN_BOXED_BODY_ROWS: u16 = MIN_DETAILS_ROWS + SEARCH_BOX_HEIGHT;
const MIN_DRAFT_COLUMNS: u16 = 6;
const SEARCH_PROMPT: &str = "Search";
const CLEAR_BUTTON_WIDTH: u16 = 3;
// Keep a wide character visible alongside the caret or ellipsis.
const MIN_VISIBLE_TEXT: usize = 3;
const FILTER_PROMPT: &str = "Filter";
const MIN_SUBJECT_FILTER_WIDTH: u16 = 20;
const MIN_SEARCH_LABEL_WIDTH: u16 = 34;
const PROMPT_GAP: &str = "  ";
const MAX_BROWSE_SCOPE_ROWS: u16 = 2;
const POPULAR_SOURCE: &str = "Hugging Face monthly picks by votes";
const MIN_SCOPE_NAME_COLUMNS: u16 = 12;
const SCOPE_COUNT_GAP: u16 = 2;
const FEED_CONTROL_GAP: u16 = 2;
// Below the shortest regular toolbar, preserve the paper count in the heading instead.
const MIN_FEED_COLUMNS: usize = "Newest Any date Trending".len();
const CONTROL_GAP_ROWS: u16 = 1;
const MIN_ROWS_WITH_FEED_CONTROLS: u16 = 4;
const ANNOUNCEMENTS_SOURCE: &str = "arXiv daily announcements";
pub(super) const MIN_FINDINGS_COLUMNS: u16 = 70;
const FINDINGS_LIST_WIDTH: u16 = 30;
const MIN_FINDINGS_LIST_ROWS: u16 = 3;
const MIN_COMPACT_FINDINGS_ROWS_WITH_FILTERS: u16 = 15;

pub(in crate::workspace) fn draw(
    frame: &mut Frame,
    area: Rect,
    workspace: &Workspace,
    framed: bool,
    footer_rows: u16,
) {
    let discovery = &workspace.discovery;
    let focused = workspace.discovery_has_focus();
    let workspace_visible = !workspace.overlay_open();
    let loading = &workspace.pdf_loading;

    let pane = discovery.visible_pane();
    let layout = FormLayout::new(area, framed, footer_rows);
    let subject_split = layout.subject_split(discovery.subject_width);
    let [categories, papers] = layout.content_areas(pane, subject_split);
    let split = !categories.is_empty() && !papers.is_empty();
    let browsing = discovery.input.is_none() && discovery.abstract_scroll.get().is_none();
    let needs_toggle =
        !split || (pane == Pane::Papers && matches!(discovery.results, Results::Idle));
    let toggle = (browsing && needs_toggle).then_some(pane.other());

    let mut hits = discovery.hits.borrow_mut();
    hits.reset(frame.area());

    // Allow a wrapped title, one metadata line and one blank line.
    let rows_per_paper = LIST_TITLE_ROWS + 2;
    hits.paper_capacity = usize::from(layout.body.height).div_ceil(rows_per_paper);

    layout.draw_heading(frame, workspace, focused, toggle, &mut hits);

    if let Some(scroll) = discovery.abstract_scroll.get()
        && let Some(paper) = discovery.selected_paper()
    {
        let scroll = draw_abstract(frame, layout.body, paper, scroll, &mut hits);
        discovery.abstract_scroll.set(Some(scroll));
        if workspace_visible {
            hits.hover_actions(frame, &workspace.hover.borrow());
        }
        return;
    }

    hits.subject_split = subject_split;
    if let Some(split) = subject_split {
        let handle = split.handle;
        let divider = Block::default()
            .borders(Borders::LEFT)
            .border_style(theme::muted());
        frame.render_widget(divider, handle);
    }

    let results_column = ResultsColumn {
        area: papers,
        split,
    };
    let results = draw_results(frame, results_column, workspace, focused, &mut hits);
    draw_tree(
        frame,
        categories,
        discovery,
        focused,
        &mut hits,
        results.column_rows,
    );
    if workspace_visible {
        hits.hover_actions(frame, &workspace.hover.borrow());
    }

    if let Some(bounds) = results.thumbnail
        && let Results::Loaded { papers, .. } = &discovery.results
        && let Some(paper) = papers.get(discovery.result_cursor)
    {
        hits.preview_bounds = bounds;
        let mut preview = discovery.preview.borrow_mut();
        let target = PaperPreview::new(paper, workspace.dashboard.saved());
        if discovery.checking_pdf(paper) && !target.linked {
            loading.draw(
                frame,
                bounds.inner(THUMBNAIL_MARGIN),
                Surface::Discover,
                &paper.id,
                None,
            );
            return;
        }
        draw_preview_thumbnail(
            frame,
            bounds,
            target,
            &mut preview,
            loading,
            Surface::Discover,
            !workspace_visible,
        );
        let row = discovery.result_cursor;
        preview.preload(
            ResultList::Browse(discovery.generation),
            row,
            papers[..row].iter().rev(),
            papers[row + 1..].iter(),
        );
    }
}

pub(in crate::workspace) fn draw_preview_thumbnail(
    frame: &mut Frame,
    bounds: Rect,
    target: PaperPreview<'_>,
    preview: &mut super::preview::Preview,
    loading: &PdfLoading,
    surface: Surface,
    dimmed: bool,
) {
    let image = bounds.inner(THUMBNAIL_MARGIN);
    if image.is_empty() {
        return;
    }

    let paper = target.paper;
    let status = if target.notice().is_some() {
        Status::Unavailable
    } else {
        preview.draw(frame, image, paper, dimmed)
    };
    let label = match status {
        Status::Ready => return,
        Status::Loading => {
            if !loading.draw(frame, image, surface, &paper.id, None) {
                return;
            }
            "Loading preview…"
        }
        Status::Unavailable if !paper.id.has_pdf() => {
            target.draw_record_label(frame, image, image.y + image.height / 2);
            return;
        }
        Status::Unavailable if bounds.width <= COMPACT_THUMBNAIL_WIDTH => "No preview",
        Status::Unavailable => "PDF preview unavailable",
    };

    let status_row = Rect::new(bounds.x, bounds.bottom() - 1, bounds.width, 1);
    frame.render_widget(Line::styled(label, theme::muted()), status_row);
}

#[derive(Clone, Copy)]
struct BrowseColumnRows {
    heading: u16,
    field_top: u16,
    list_top: u16,
}

#[derive(Default)]
struct DrawnResults {
    thumbnail: Option<Rect>,
    column_rows: Option<BrowseColumnRows>,
}

// Preview the same subject and star that Enter will select, even on shared rows.
fn visible_filter(discovery: &Discovery) -> &str {
    match &discovery.input {
        Some(Input::Filter { draft, .. }) => draft,
        _ => &discovery.tree.filter,
    }
}

pub(super) struct SubjectHeights {
    area: Rect,
    list: CategoryList,
    labels: Vec<SubjectLabel>,
    heights: Vec<usize>,
}

#[derive(PartialEq)]
struct SubjectLabel {
    row: SubjectRow,
    code: Cow<'static, str>,
    name: &'static str,
}

fn draw_tree(
    frame: &mut Frame,
    area: Rect,
    discovery: &Discovery,
    focused: bool,
    hits: &mut HitAreas,
    column_rows: Option<BrowseColumnRows>,
) {
    if area.is_empty() {
        return;
    }

    let tree = &discovery.tree;
    let editing = matches!(&discovery.input, Some(Input::Filter { .. }));
    let filter = visible_filter(discovery);
    let active = focused && discovery.pane == Pane::Categories && discovery.input.is_none();
    let error = tree.favorites_error();
    let field_height = search_height(area);
    let (heading, field, mut body) = if let Some(rows) = column_rows.filter(|_| error.is_none()) {
        let mut tabs = area;
        draw_category_tabs(frame, &mut tabs, tree.list, hits);
        let heading = Rect::new(area.x, rows.heading, area.width, 1);
        let field = Rect::new(area.x, rows.field_top, area.width, field_height);
        (heading, field, below_header(area, rows.list_top - area.y))
    } else if area.height <= field_height + 2 {
        // Share the top row only when stacking would hide the first matching subject.
        let row = Rect { height: 1, ..area };
        let title_width = subjects_heading(area.width).width() as u16 + 1;
        let [heading, field] = if area.width >= title_width + MIN_DRAFT_COLUMNS {
            Layout::horizontal([Constraint::Length(title_width), Constraint::Fill(1)]).areas(row)
        } else {
            [Rect::default(), row]
        };

        (heading, field, below_header(area, 1))
    } else {
        let (heading, mut body) = split_heading(area, MIN_CATEGORY_BODY_ROWS + field_height);
        let field = Rect {
            height: field_height.min(body.height),
            ..body
        };
        body = below_header(body, field.height);

        let error_rows = u16::from(error.is_some());
        // Narrow subject names need room for two wrapped rows before adding whitespace.
        let narrow = usize::from(area.width)
            < TREE_NAME_OFFSET + MIN_SUBJECT_NAME_COLUMNS + MIN_SUBJECT_CODE_COLUMNS;
        let reserve = if narrow {
            MIN_SPACED_LIST_ROWS
        } else {
            MIN_CATEGORY_TAB_ROWS
        };
        if body.height > reserve + error_rows {
            body = below_header(body, 1);
        }

        let before_tabs = body;
        draw_category_tabs(frame, &mut body, tree.list, hits);
        if body != before_tabs && body.height > MIN_CATEGORY_ROWS_AFTER_GAP + error_rows {
            body = below_header(body, 1);
        }

        (heading, field, body)
    };

    frame.render_widget(subjects_heading(heading.width), heading);
    hits.categories.field = field;
    let inner = draw_input_box(frame, field, editing && focused);
    let prompt = if !editing && filter.is_empty() && inner.width >= MIN_SUBJECT_FILTER_WIDTH {
        "Filter subjects"
    } else {
        FILTER_PROMPT
    };
    draw_input(frame, inner, prompt, filter, editing && focused);

    if let Some(error) = error {
        let [message, remaining] =
            Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(body);
        frame.render_widget(
            Line::styled(error, theme::dialog().fg(theme::ERROR)),
            message,
        );
        body = remaining;
    }

    if tree.sources == crate::discovery::Sources::UNAVAILABLE {
        // The papers pane already shows the reason in a split layout.
        if hits.subject_split.is_none() {
            draw_empty_state(frame, body, "Provider disabled in Settings");
        }
        return;
    }

    let visible = tree.visible(filter);
    if visible.is_empty() {
        let message = match tree.list {
            CategoryList::All => "No matching categories",
            CategoryList::Favorites if tree.visible("").is_empty() => "No favorites yet",
            CategoryList::Favorites => "No matching favorites",
        };
        draw_empty_state(frame, body, message);
        return;
    }

    let filtering = !filter.trim().is_empty();
    let anchor = if editing && filtering {
        visible.first().copied()
    } else {
        tree.cursor.or(discovery.subject.map(SubjectRow::catalog))
    };
    let cursor = anchor.and_then(|index| visible.iter().position(|&node| node == index));
    let labels: Vec<_> = visible
        .iter()
        .map(|&row| {
            let (code, name) = subject_label(tree, row, filter);
            SubjectLabel { row, code, name }
        })
        .collect();
    let siblings = sibling_columns(tree, &labels);
    let normalized = filter.to_lowercase();
    let words = normalized.split_whitespace().collect::<Vec<_>>();
    let guides = SubjectGuides::new(tree, &visible, words);

    let items = |content: Rect, range: Range<usize>| {
        let labels = &labels;
        let guides = &guides;
        let siblings = &siblings;
        range.map(move |position| {
            let label = &labels[position];
            let index = label.row.index;
            let selected = active && tree.cursor == Some(label.row);
            let disclosure = guides.disclosure(tree, index);
            let columns = siblings.get(&column_group(tree, index));
            let lines = tree_item(
                discovery, label, disclosure, content, selected, columns, guides,
            );
            Choice::new(position, lines, 0)
        })
    };

    // Provider aliases can change wrapping even when the catalog indices agree.
    // Reuse geometry only. Repaint stars, guides and focus from current state.
    if labels.len() > usize::from(body.height)
        && body.width > SUBJECT_SCROLLBAR_COLUMNS
        && !body.is_empty()
    {
        let mut content = body;
        content.width -= SUBJECT_SCROLLBAR_COLUMNS;

        let cached = hits.subject_heights.take().filter(|cached| {
            cached.area == content && cached.list == tree.list && cached.labels == labels
        });
        let heights = cached.map(|cached| cached.heights).unwrap_or_else(|| {
            items(content, 0..labels.len())
                .map(|choice| choice.height())
                .collect()
        });
        let rows = ListRows::new(heights.iter().copied(), body.height).with_clipped_records();
        render_choices(
            frame,
            body,
            ChoiceLayout {
                body: content,
                rows,
                count: labels.len(),
                visible_items: |range| items(content, range),
            },
            cursor,
            Pane::Categories,
            &mut hits.categories,
            active,
        );
        hits.subject_heights = Some(SubjectHeights {
            area: content,
            list: tree.list,
            labels,
            heights,
        });
    } else {
        hits.subject_heights = None;
        draw_choices(
            frame,
            body,
            |area| items(area, 0..labels.len()).collect(),
            cursor,
            Pane::Categories,
            &mut hits.categories,
            active,
        );
    }

    // Mouse and scroll targets are positions in the rendered list. Several
    // Favorites can share a catalog index.
    hits.subject_rows = visible;
    for hit in &hits.categories.choices {
        let ChoiceHit {
            area: row,
            index: position,
            first_line_visible,
        } = *hit;
        let subject_row = hits.subject_rows[position];
        let index = subject_row.index;
        let current = is_current_subject(discovery, subject_row);
        let focused = active && tree.cursor == Some(subject_row);

        if current || focused {
            let background = if current || discovery.subject.is_none() {
                theme::SELECTION
            } else {
                theme::SECONDARY_SELECTION
            };
            frame
                .buffer_mut()
                .set_style(row, Style::new().bg(background));
        }

        let column = star_column(tree, index) as u16;
        if first_line_visible
            && !filtering
            && tree.list == CategoryList::All
            && tree.has_children(index)
        {
            let arrow = row.x + column - DISCLOSURE_COLUMNS as u16;
            let disclosure = Rect::new(arrow, row.y, DISCLOSURE_COLUMNS as u16, 1);
            hits.branches.push((disclosure.intersection(row), index));
        }

        if first_line_visible
            && column + STAR_TARGET_COLUMNS <= row.width
            && tree
                .available_route_for_filter(subject_row, filter)
                .is_some()
        {
            let star = Rect::new(row.x + column, row.y, STAR_TARGET_COLUMNS, 1);
            hits.stars.push((star, position));
        }
    }
}

fn draw_category_tabs(
    frame: &mut Frame,
    body: &mut Rect,
    current: CategoryList,
    hits: &mut HitAreas,
) {
    let gap = 1;
    let [(_, all), (_, favorites)] = CATEGORY_TAB_LABELS;
    let all_width = Line::raw(all).width() as u16;
    let favorites_width = Line::raw(favorites).width() as u16;
    let label_width = all_width + favorites_width + gap;
    if body.height < MIN_CATEGORY_TAB_ROWS || body.width < label_width {
        return;
    }

    let tab_star =
        subject_star(true).patch_style(theme::attention(current == CategoryList::Favorites));
    let favorites_with_star = Line::from(vec![tab_star, Span::raw(" "), Span::raw(favorites)]);
    let marker_width = favorites_with_star.width() as u16 - favorites_width;
    let show_star = body.width >= label_width + marker_width;
    let marker_columns = if show_star { marker_width } else { 0 };
    let padding = u16::from(body.width >= label_width + marker_columns + 4);

    let [toolbar, remaining] =
        Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(*body);
    let [all_area, _, favorites_area, _] = Layout::horizontal([
        Constraint::Length(all_width + 2 * padding),
        Constraint::Length(gap),
        Constraint::Length(favorites_width + marker_columns + 2 * padding),
        Constraint::Fill(1),
    ])
    .areas(toolbar);

    for (slot, ((list, label), area)) in CATEGORY_TAB_LABELS
        .into_iter()
        .zip([all_area, favorites_area])
        .enumerate()
    {
        let style = theme::active_tab(list == current);

        let line = if list == CategoryList::Favorites && show_star {
            favorites_with_star.clone()
        } else {
            Line::raw(label)
        };

        frame.render_widget(Paragraph::new(line.centered()).style(style), area);
        hits.category_tabs[slot] = (area, list);
    }

    *body = remaining;
}

#[derive(Clone, Copy)]
struct SubjectColumns {
    shortest_code: usize,
    longest_code: usize,
    longest_word: usize,
}

impl SubjectColumns {
    fn longest_word_width(name: &str) -> usize {
        name.split_whitespace()
            .map(|word| Span::raw(word).width())
            .max()
            .unwrap_or_default()
    }

    fn measure(code_width: usize, name: &str) -> Self {
        Self {
            shortest_code: code_width,
            longest_code: code_width,
            longest_word: Self::longest_word_width(name),
        }
    }

    fn include(&mut self, other: Self) {
        self.shortest_code = self.shortest_code.min(other.shortest_code);
        self.longest_code = self.longest_code.max(other.longest_code);
        self.longest_word = self.longest_word.max(other.longest_word);
    }

    fn name_offset(self) -> usize {
        // Longer codes can borrow one gap cell before moving every name.
        let usual = self.shortest_code.max(MIN_SUBJECT_CODE_COLUMNS) + SUBJECT_CODE_GAP;
        usual.max(self.longest_code + 1)
    }
}

fn column_group(tree: &SubjectTree, index: usize) -> Option<usize> {
    match tree.list {
        CategoryList::All => Some(tree.depth(index)),
        CategoryList::Favorites => None,
    }
}

fn subject_label(
    tree: &SubjectTree,
    row: SubjectRow,
    filter: &str,
) -> (Cow<'static, str>, &'static str) {
    let node = tree.node(row.index);
    if node.folded() {
        let code = node.code.strip_prefix("topic:").unwrap_or(node.code);
        return (Cow::Borrowed(code), node.name);
    }

    let native = tree.available_route_for_filter(row, filter);
    let also_shown = |key: &str| {
        row.favorite.is_some()
            && tree.follows(key)
            && node
                .native_route(key)
                .is_some_and(|route| tree.sources.allows(route.provider()))
    };

    // Fields normally show just their name. Use the same codes as Following
    // when two saved routes would otherwise have identical labels.
    if node.field() {
        let routes = node.subscription_keys().filter(|key| also_shown(key));
        let shared = row.favorite.is_some()
            && node.native_route(filter.trim()).is_none()
            && routes.count() > 1;

        if !shared {
            return (Cow::Borrowed(""), node.name);
        }
    }

    let code = node.display_scope_code(native, also_shown);
    (code, node.scope_name(native))
}

// Measure before scrolling clips the list. Favorites are one flat group, even
// when their saved routes come from different branches or providers.
fn sibling_columns(
    tree: &SubjectTree,
    labels: &[SubjectLabel],
) -> HashMap<Option<usize>, SubjectColumns> {
    let mut groups = HashMap::<_, SubjectColumns>::new();
    let mut longest_field_word = 0;

    for SubjectLabel { row, code, name } in labels {
        let index = row.index;
        if code.is_empty() {
            if tree.list == CategoryList::Favorites {
                let width = SubjectColumns::longest_word_width(name);
                longest_field_word = longest_field_word.max(width);
            }
            continue;
        }

        let columns = SubjectColumns::measure(Span::raw(code.as_ref()).width(), name);
        groups
            .entry(column_group(tree, index))
            .and_modify(|group| group.include(columns))
            .or_insert(columns);
    }

    // Fields influence wrapping only when sharing a column with coded favorites.
    if let Some(columns) = groups.get_mut(&None) {
        columns.longest_word = columns.longest_word.max(longest_field_word);
    }

    groups
}

fn star_column(tree: &SubjectTree, index: usize) -> usize {
    if tree.list == CategoryList::Favorites {
        return FAVORITE_ROW_INSET;
    }

    let depth = tree.depth(index);
    if depth == 0 {
        DISCLOSURE_COLUMNS
    } else {
        // Reserve one cell after the guide for the nested arrow.
        depth * TREE_STEP + 1
    }
}

fn subject_star(favorite: bool) -> Span<'static> {
    let glyph = match (ghostty_icons_available(), favorite) {
        (true, true) => GHOSTTY_FAVORITE_STAR,
        (true, false) => GHOSTTY_UNSTARRED,
        (false, true) => PORTABLE_FAVORITE_STAR,
        (false, false) => PORTABLE_UNSTARRED,
    };

    Span::styled(glyph, theme::attention(favorite).bold())
}

struct SubjectGuides<'a> {
    last_child: HashMap<usize, usize>,
    words: Vec<&'a str>,
}

impl<'a> SubjectGuides<'a> {
    fn new(tree: &SubjectTree, visible: &[SubjectRow], words: Vec<&'a str>) -> Self {
        let mut last_child = HashMap::new();
        if tree.list == CategoryList::All {
            // The last visible child can differ from the last catalog child after filtering.
            for &SubjectRow { index, .. } in visible {
                if let Some(parent) = tree.node(index).parent {
                    last_child.insert(parent, index);
                }
            }
        }

        Self { last_child, words }
    }

    fn disclosure(&self, tree: &SubjectTree, index: usize) -> Option<&'static str> {
        if tree.list == CategoryList::Favorites || !tree.has_children(index) {
            return None;
        }

        if !self.words.is_empty() {
            return self.last_child.contains_key(&index).then_some("▾");
        }

        Some(if tree.is_expanded(index) {
            "▾"
        } else {
            "▸"
        })
    }

    fn prefix(&self, tree: &SubjectTree, index: usize, title: bool) -> String {
        let mut segments = Vec::new();
        let mut child = index;
        while let Some(parent) = tree.node(child).parent {
            let last = self.last_child.get(&parent) == Some(&child);
            let branch = tree_branch(title && child == index, last);
            segments.push(format!("{branch:<TREE_STEP$}"));
            child = parent;
        }

        segments.reverse();
        let mut prefix = segments.concat();

        // On wrapped nested rows, the empty disclosure cell lines up with the child guide.
        if !title && tree.node(index).parent.is_some() && self.last_child.contains_key(&index) {
            prefix.push('│');
        }

        prefix
    }
}

fn is_current_subject(discovery: &Discovery, row: SubjectRow) -> bool {
    if discovery.subject != Some(row.index) {
        return false;
    }

    // Two aliases can share a catalog row but lead to different searches.
    let tree = &discovery.tree;
    let displayed = tree.available_route_for_filter(row, visible_filter(discovery));
    displayed.is_some() && displayed == discovery.eligible_route()
}

fn tree_item(
    discovery: &Discovery,
    label: &SubjectLabel,
    disclosure: Option<&'static str>,
    area: Rect,
    active: bool,
    siblings: Option<&SubjectColumns>,
    guides: &SubjectGuides<'_>,
) -> Vec<Line<'static>> {
    let tree = &discovery.tree;
    let row = label.row;
    let index = row.index;
    let node = tree.node(index);
    let current = is_current_subject(discovery, row);
    let filter = visible_filter(discovery);
    let indent = star_column(tree, index);

    let mut style = theme::title(active);
    if current {
        style = style.fg(theme::REFERENCE_TEXT);
    }

    let in_tree = tree.list == CategoryList::All;
    let code_style = Style::new().fg(theme::ACCENT).bold();
    let mut name_style = style;
    if active && discovery.subject.is_some() && !current {
        name_style = code_style;
    } else if in_tree && !guides.words.is_empty() && !tree.matches_filter(index, &guides.words) {
        name_style = name_style.fg(theme::MUTED);
    }
    if in_tree && node.field() {
        name_style = name_style.bold();
    }

    let line_start = |width: usize, title: bool| {
        let mut line = Line::default().style(style);
        if in_tree {
            let guide = guides.prefix(tree, index, title);
            line.push_span(Span::styled(guide, guide_style()));

            if let Some(arrow) = disclosure.filter(|_| title) {
                line.push_span(arrow);
            }
        }

        line.push_span(" ".repeat(width.saturating_sub(line.width())));
        line
    };

    let mut prefix = line_start(indent, true);

    if let Some(favorite) = tree.favorite_for_filter(row, filter) {
        prefix.spans.push(subject_star(favorite));
    } else {
        prefix.push_span(" ");
    }
    prefix.push_span(" ");

    let code = label.code.clone();
    let name = label.name;
    let has_code = !code.is_empty();
    let mut max_rows = usize::from(area.height).min(MAX_TREE_ITEM_ROWS);
    let mut lines = Vec::new();
    if let Some(columns) = siblings {
        let available = usize::from(area.width).saturating_sub(prefix.width());
        // All shares a code column by depth, but only long names need to stack.
        let (code_columns, longest_word) = if in_tree {
            (
                TREE_NAME_OFFSET.max(columns.longest_code + 1),
                SubjectColumns::longest_word_width(name),
            )
        } else {
            (columns.name_offset(), columns.longest_word)
        };
        let inline_width = available.saturating_sub(code_columns);
        let fits_inline = inline_width >= longest_word;

        let code = Span::styled(code, code_style);
        let code_width = code.width();

        if inline_width >= MIN_SUBJECT_NAME_COLUMNS && (max_rows == 1 || fits_inline) {
            prefix.spans.push(code);
            prefix.push_span(" ".repeat(code_columns - code_width));
        } else if has_code && available >= code_width && max_rows > 1 {
            // Keep long codes intact and give the name the full remaining width.
            let name_indent = prefix.width();
            prefix.spans.push(code);
            lines.push(prefix);
            prefix = line_start(name_indent, false);
            max_rows -= 1;
        }
    }

    if tree.list == CategoryList::Favorites && has_code {
        max_rows = max_rows.min(MAX_FAVORITE_NAME_ROWS);
    }

    let name_column = prefix.width();
    let width = usize::from(area.width).saturating_sub(name_column);
    let mut wrapped_name = wrapped_excerpt(name, width, max_rows).into_iter();
    if let Some(first) = wrapped_name.next() {
        prefix.push_span(Span::styled(first, name_style));
    }
    lines.push(prefix);

    for name in wrapped_name {
        let mut continuation = line_start(name_column, false);
        continuation.push_span(Span::styled(name, name_style));
        lines.push(continuation);
    }

    lines
}

#[derive(Clone, Copy)]
struct ResultsColumn {
    area: Rect,
    split: bool,
}

fn draw_results(
    frame: &mut Frame,
    column: ResultsColumn,
    workspace: &Workspace,
    focused: bool,
    hits: &mut HitAreas,
) -> DrawnResults {
    if column.area.is_empty() {
        return DrawnResults::default();
    }

    let discovery = &workspace.discovery;
    let announcements = matches!(
        &discovery.results,
        Results::Loaded {
            announcements: true,
            ..
        }
    );
    let ResultsHeader {
        body,
        controls_fit,
        has_findings_room,
        top_toolbar,
        fallback_position,
    } = draw_results_header(frame, column, discovery, hits);

    let field_height = search_height(column.area).min(body.height);
    // Keep both the failure heading and its reason visible above Retry.
    let result_rows = match discovery.results {
        Results::Failed(_) => 2,
        _ => 1,
    };
    let show_scope =
        body.height > field_height + result_rows && (has_findings_room || announcements);
    let name = scope_label(discovery);
    let scope = show_scope.then(|| scope_line(discovery, announcements, name.clone()));

    // Use the same heading width as papers load and their position appears.
    let capacity = match &discovery.results {
        Results::Loaded { papers, .. } => papers.len().max(MAX_RESULTS),
        _ => MAX_RESULTS,
    };
    let count_width = paper_position(capacity, capacity).width() as u16;
    let position_columns = count_width + SCOPE_COUNT_GAP;
    // A disambiguating group name is more important than a position count.
    let name_rows = |width| scope_text_paragraph(Line::raw(name.clone())).line_count(width);
    let heading_width_at = |width: u16| {
        let available = width.saturating_sub(position_columns);
        if available >= MIN_SCOPE_NAME_COLUMNS
            && name_rows(available) <= usize::from(MAX_BROWSE_SCOPE_ROWS)
        {
            available
        } else {
            width
        }
    };
    let scope_rows_at = |width: u16| {
        scope.as_ref().map_or(0, |scope| {
            scope_text_paragraph(scope.clone())
                .line_count(heading_width_at(width))
                .min(usize::from(MAX_BROWSE_SCOPE_ROWS))
                .min(usize::from(
                    body.height.saturating_sub(field_height + result_rows),
                )) as u16
        })
    };
    let detail_scope_width = body.width.saturating_sub(DETAILS_WIDTH + DETAILS_GUTTER);
    let can_show_details = discovery.findings.is_none() && body.width >= MIN_DETAILS_COLUMNS;
    // Keep Search stable even if a longer announcement heading pushes the preview inline.
    let reserve_preview =
        can_show_details && body.height >= MIN_DETAILS_ROWS + ALIGNED_HEADING_ROWS;
    let aligned_columns = column.split && reserve_preview;
    let has_papers =
        matches!(&discovery.results, Results::Loaded { papers, .. } if !papers.is_empty());
    let details_scope_rows = scope_rows_at(detail_scope_width);
    // Keep attribution on one line when the preview would otherwise wrap it in a short pane.
    let min_details_rows =
        if top_toolbar && announcements && details_scope_rows > scope_rows_at(body.width) {
            MIN_DETAILS_ROWS + CONTROL_GAP_ROWS + ALIGNED_HEADING_GAP
        } else {
            MIN_DETAILS_ROWS
        };

    let details_fit =
        reserve_preview && body.height.saturating_sub(details_scope_rows) >= min_details_rows;
    let scope_width = if details_fit {
        detail_scope_width
    } else {
        body.width
    };
    let scope_rows = scope_rows_at(scope_width);

    let full_scope =
        scope_rows > 0 && name_rows(heading_width_at(scope_width)) <= usize::from(scope_rows);
    let aligned_heading_rows = if aligned_columns {
        ALIGNED_HEADING_ROWS
    } else {
        0
    };

    // Reserve scope and results space before adding a gap below the controls.
    let heading_rows = scope_rows.max(aligned_heading_rows);
    let content = below_header(body, heading_rows + field_height);
    let has_scope_heading = scope_rows > 0;
    let preview = if details_fit {
        PaperPreviewLayout::Details { heading_row: None }
    } else {
        // Leave space on both sides of the scope before growing the compact excerpt.
        let mut scope_spacing = if top_toolbar && has_scope_heading {
            CONTROL_GAP_ROWS + ALIGNED_HEADING_GAP
        } else {
            0
        };
        if content.width >= MIN_INLINE_PREVIEW_COLUMNS
            && content.height >= MAX_THUMBNAIL_ROWS + CONTROL_GAP_ROWS
        {
            scope_spacing = scope_spacing.min(content.height - MAX_THUMBNAIL_ROWS);
        }

        PaperPreviewLayout::inline(below_header(content, scope_spacing))
    };
    let reserved_rows = match &discovery.results {
        Results::Loaded { papers, .. } if !papers.is_empty() && discovery.findings.is_some() => {
            // Keep the Findings heading and its first line below a compact list.
            MIN_FINDINGS_LIST_ROWS + 2
        }
        Results::Loaded { papers, .. } if !papers.is_empty() => preview.reserved_rows(),
        Results::Loading if has_scope_heading => preview.reserved_rows(),
        _ => result_rows,
    };
    // In aligned columns, the Subjects tabs need the toolbar row and its spacer.
    let room_below_controls = aligned_columns || content.height > reserved_rows;
    let controls_gap = if controls_fit && room_below_controls {
        CONTROL_GAP_ROWS
    } else {
        0
    };
    // The details pane starts at the scope heading, so this gap only costs the lists a row.
    let scope_gap = if aligned_columns {
        ALIGNED_HEADING_GAP
    } else {
        u16::from(
            has_scope_heading && (details_fit || content.height > reserved_rows + controls_gap),
        )
    };
    let scope_top = body.y + controls_gap;
    let mut position_area = fallback_position;
    if scope.is_some() {
        let heading_width = heading_width_at(scope_width);
        let mut scope_area = Rect {
            width: heading_width,
            height: scope_rows,
            y: scope_top,
            ..body
        };

        // Fit ancestry after layout so it never displaces a count, attribution or result.
        let popular =
            discovery.trending == Some(Feed::Popular) && !announcements && scope_rows == 2;
        let attribution = popular.then(|| popular_attribution(scope_width));
        let separate_source = attribution
            .as_ref()
            .is_some_and(|source| source.width() <= usize::from(scope_width));
        let subject = fitted_scope(
            discovery,
            name.clone(),
            scope_area,
            full_scope,
            announcements,
            separate_source,
        );
        let scope = scope_line(discovery, announcements, subject.clone());
        let scope = if has_scope_heading {
            with_heading_icon(
                scope,
                RESULTS_ICON,
                heading_width,
                ghostty_icons_available(),
            )
        } else {
            scope
        };
        let mut paragraph = scope_text_paragraph(scope);
        if let Some(attribution) = attribution {
            // The position only occupies the first row. Give the source and limit the full second row.
            let subject = Span::styled(subject, theme::title(true));

            if subject.width() <= usize::from(heading_width)
                && attribution.width() <= usize::from(scope_width)
            {
                scope_area.width = scope_width;
                paragraph = Paragraph::new(vec![Line::from(subject), Line::from(attribution)]);
            } else {
                let compact = Line::from(vec![subject, Span::raw(" / "), attribution]);
                paragraph = scope_text_paragraph(compact);
            }
        }

        frame.render_widget(paragraph, scope_area);

        if has_scope_heading && heading_width < scope_width {
            position_area = Rect::new(
                scope_area.x + heading_width,
                scope_top,
                scope_width - heading_width,
                1,
            );
        }
    }

    if !position_area.is_empty()
        && let Results::Loaded { papers, .. } = &discovery.results
        && !papers.is_empty()
    {
        let mut count = paper_position(discovery.result_cursor + 1, papers.len());
        if discovery.paging.verified && matches!(discovery.pending, Some(super::Fetch::Next)) {
            count.push_span(Span::styled("…", theme::muted()));
        }
        if count.width() <= usize::from(position_area.width) {
            frame.render_widget(count.right_aligned(), position_area);
        }
    }

    let field_top = scope_top + heading_rows + scope_gap;
    let field_width = if reserve_preview && !discovery.idle_search() {
        detail_scope_width
    } else {
        body.width
    };
    hits.papers.field = Rect::new(body.x, field_top, field_width, field_height);
    let scope = if announcements && !has_scope_heading {
        Some(ANNOUNCEMENTS_SOURCE)
    } else if full_scope {
        None
    } else {
        Some(name.as_ref())
    };

    let heading_row = (details_fit && has_scope_heading).then_some(scope_top);
    let preview = if details_fit {
        PaperPreviewLayout::Details { heading_row }
    } else {
        preview
    };

    // A side preview starts at the heading. Only an inline preview competes for list rows.
    let room_for_gap = content.height > reserved_rows + controls_gap + scope_gap;
    let field_gap = u16::from(aligned_columns || details_fit || room_for_gap);
    let body = below_header(content, controls_gap + scope_gap + field_gap);

    let column_rows = aligned_columns.then_some(BrowseColumnRows {
        heading: scope_top,
        field_top,
        list_top: body.y,
    });

    let show_suggestions = discovery.idle_search() && start::fits(body, discovery);
    let on_suggestion = show_suggestions && discovery.suggestion.is_some();
    draw_paper_search(frame, discovery, focused, scope, hits, on_suggestion);

    if has_papers {
        let focused = focused && discovery.paper_has_focus();
        let needs_list_gap = field_gap == 0;
        let thumbnail = draw_papers(
            frame,
            body,
            workspace,
            hits,
            preview,
            focused,
            needs_list_gap,
        );
        if details_fit {
            hits.preview_column = thumbnail.map(|area| area.x);
        }

        return DrawnResults {
            thumbnail,
            column_rows,
        };
    }

    match &discovery.results {
        Results::Idle => {
            if discovery.tree.sources == crate::discovery::Sources::UNAVAILABLE {
                draw_empty_state(frame, body, "Provider disabled in Settings");
            } else if discovery.eligible_route().is_none() {
                draw_empty_state(frame, body, "Subject unavailable with enabled sources");
            } else if !matches!(discovery.input, Some(Input::Search(_))) {
                draw_empty_state(frame, body, "Choose a subject or search papers");
                if show_suggestions {
                    start::draw(frame, body, workspace, focused, hits);
                }
            }
        }
        Results::Loading => draw_loading_papers(frame, body, &workspace.pdf_loading, false),
        Results::Loaded { announcements, .. } => {
            let message = if *announcements {
                "No papers announced"
            } else {
                "No papers found"
            };
            draw_empty_state(frame, body, message);
        }
        Results::ScoresUnavailable => {
            draw_empty_state(frame, body, "No Hugging Face scores for this period")
        }
        Results::NoRankedMatches => {
            draw_empty_state(frame, body, "Matching papers have no ranking here")
        }
        Results::Failed(reason) => {
            let message = vec![
                Line::styled("Could not load papers", Style::new().fg(theme::ERROR)),
                Line::styled(reason.as_str(), theme::muted()),
            ];
            frame.render_widget(Paragraph::new(message).wrap(Wrap { trim: true }), body);
        }
    }

    DrawnResults {
        thumbnail: None,
        column_rows,
    }
}

struct ResultsHeader {
    body: Rect,
    controls_fit: bool,
    has_findings_room: bool,
    top_toolbar: bool,
    fallback_position: Rect,
}

fn draw_results_header(
    frame: &mut Frame,
    column: ResultsColumn,
    discovery: &Discovery,
    hits: &mut HitAreas,
) -> ResultsHeader {
    let area = column.area;

    let sort_enabled = discovery.can_sort();
    let controls = FeedControls::new(discovery, sort_enabled, area.width);
    let controls_width = controls.width().max(MIN_FEED_COLUMNS);
    let top_toolbar = discovery.findings.is_none()
        && area.height > MIN_ROWS_WITH_FEED_CONTROLS
        && controls_width <= usize::from(area.width);

    let (heading_area, body) = if top_toolbar || area.height <= MIN_ROWS_WITH_FEED_CONTROLS {
        (Rect::default(), area)
    } else {
        split_heading(area, MIN_ROWS_WITH_FEED_CONTROLS)
    };

    let has_findings_room = discovery.findings.is_none()
        || body.width >= MIN_FINDINGS_COLUMNS
        || body.height >= MIN_COMPACT_FINDINGS_ROWS_WITH_FILTERS;
    let controls_fit = body.height >= MIN_ROWS_WITH_FEED_CONTROLS
        && has_findings_room
        && controls_width <= usize::from(body.width);
    let (toolbar, body) = if controls_fit {
        (
            Rect::new(body.x, body.y, body.width, 1),
            below_header(body, 1),
        )
    } else {
        (heading_area, body)
    };

    let mut fallback_position = Rect::default();
    if !heading_area.is_empty() {
        let heading = section_title(Pane::Papers);
        let offset = (heading.width() as u16 + SCOPE_COUNT_GAP).min(heading_area.width);
        fallback_position = Rect::new(
            heading_area.x + offset,
            heading_area.y,
            heading_area.width - offset,
            1,
        );
        frame.render_widget(heading, heading_area);
    }

    if controls_fit {
        hits.papers.sort_enabled = sort_enabled;
        controls.draw(frame, toolbar, &mut hits.papers);
    }

    ResultsHeader {
        body,
        controls_fit,
        has_findings_room,
        top_toolbar,
        fallback_position,
    }
}

pub(in crate::workspace) fn draw_loading_papers(
    frame: &mut Frame,
    area: Rect,
    loading: &PdfLoading,
    centered: bool,
) {
    if area.is_empty() {
        return;
    }

    let glyph = loading.text_glyph(Surface::Discover, area);
    let line = Line::from(vec![
        Span::styled(glyph, Style::new().fg(theme::ACCENT)),
        Span::styled(" Loading papers…", theme::muted()),
    ]);
    let label = Paragraph::new(line).wrap(Wrap { trim: true });
    frame.render_widget(if centered { label.centered() } else { label }, area);
}

fn search_height(area: Rect) -> u16 {
    if area.height >= MIN_BOXED_BODY_ROWS {
        SEARCH_BOX_HEIGHT
    } else {
        1
    }
}

fn draw_paper_search(
    frame: &mut Frame,
    discovery: &Discovery,
    focused: bool,
    scope: Option<&str>,
    hits: &mut HitAreas,
    on_suggestion: bool,
) {
    let (editing, value) = match &discovery.input {
        Some(Input::Search(draft)) => (true, draft),
        _ => (false, &discovery.text),
    };

    let active = editing && focused;
    let field = hits.papers.field;
    let selected =
        focused && discovery.paper_has_focus() && discovery.idle_search() && !on_suggestion;
    let mut inner = draw_input_box(frame, field, active || selected);
    if !value.is_empty() && inner.width > CLEAR_BUTTON_WIDTH {
        // Include the right padding in the click target, leaving the border untouched.
        let right = if inner.right() < field.right() {
            inner.right() + 1
        } else {
            inner.right()
        };
        let left = right - CLEAR_BUTTON_WIDTH;
        hits.clear_query = Rect::new(left, inner.y, CLEAR_BUTTON_WIDTH, 1);
        frame.render_widget(
            Line::styled("×", theme::text()).centered(),
            hits.clear_query,
        );
        inner.width = left - inner.x;
    }

    // Reclaim the left padding before dropping the Search label on narrow terminals.
    let minimum = SEARCH_PROMPT.len() + 1 + MIN_VISIBLE_TEXT;
    if usize::from(inner.width) < minimum && inner.x > field.x + 1 {
        inner.x -= 1;
        inner.width += 1;
    }

    if discovery.idle_search()
        && !editing
        && scope.is_none()
        && inner.width >= MIN_SEARCH_LABEL_WIDTH
    {
        let mut label = Line::from(vec![
            search_icon(selected),
            Span::styled("Search papers", theme::page_title(selected)),
            Span::styled(" by topic or title", theme::muted()),
        ]);
        if selected {
            label = label.style(theme::title(true).bg(theme::SELECTION));
        }

        frame.render_widget(label, inner);
        return;
    }

    let prompt = search_prompt(scope, inner.width);
    draw_input(frame, inner, &prompt, value, active);
}

fn section_title(pane: Pane) -> Line<'static> {
    Line::from(Span::styled(
        pane.label(),
        theme::text().add_modifier(Modifier::BOLD),
    ))
}

fn subjects_heading(width: u16) -> Line<'static> {
    with_heading_icon(
        section_title(Pane::Categories),
        SUBJECTS_ICON,
        width,
        ghostty_icons_available(),
    )
}

fn with_heading_icon(
    mut heading: Line<'static>,
    glyph: &'static str,
    width: u16,
    icons_available: bool,
) -> Line<'static> {
    if !icons_available {
        return heading;
    }

    let icon = Span::styled(format!("{glyph} "), Style::new().fg(theme::TEXT));
    // Keep the full heading on its current row, including any feed attribution.
    if heading.width() + icon.width() <= usize::from(width) {
        heading.spans.insert(0, icon);
    }

    heading
}

fn paper_position(position: usize, total: usize) -> Line<'static> {
    Line::styled(format!("({position}/{total})"), theme::muted())
}

fn split_heading(area: Rect, min_body_rows: u16) -> (Rect, Rect) {
    let gap = u16::from(area.height > 1 + min_body_rows);
    let [heading, _, body] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(gap),
        Constraint::Fill(1),
    ])
    .areas(area);

    (heading, body)
}

fn search_prompt(scope: Option<&str>, width: u16) -> Cow<'static, str> {
    if let Some(scope) = scope {
        let prompt = format!("{SEARCH_PROMPT} [{scope}]");
        let available = usize::from(width.saturating_sub(MIN_DRAFT_COLUMNS));
        if Line::raw(&prompt).width() + PROMPT_GAP.len() <= available {
            return Cow::Owned(prompt);
        }
    }

    Cow::Borrowed(SEARCH_PROMPT)
}

fn draw_input_box(frame: &mut Frame, area: Rect, editing: bool) -> Rect {
    if area.is_empty() {
        return area;
    }

    let borders = if area.height == SEARCH_BOX_HEIGHT {
        Borders::ALL
    } else {
        Borders::LEFT | Borders::RIGHT
    };
    let field = Block::new()
        .borders(borders)
        .border_style(theme::focus_rail(editing))
        .padding(Padding::horizontal(1));
    let inner = field.inner(area);
    if inner.width >= MIN_DRAFT_COLUMNS {
        frame.render_widget(field, area);
        inner
    } else {
        area
    }
}

fn search_icon(focused: bool) -> Span<'static> {
    Destination::Browse
        .heading_prefix()
        .patch_style(theme::pane_title(focused))
}

fn draw_input(frame: &mut Frame, area: Rect, prompt: &str, value: &str, editing: bool) {
    let icon = search_icon(editing);
    let label_width = Span::raw(prompt).width();
    let reserved = if value.is_empty() {
        1
    } else {
        MIN_VISIBLE_TEXT
    };
    let minimum = label_width + 1 + reserved;
    let area = if usize::from(area.width) >= icon.width() + minimum {
        let width = icon.width() as u16;
        frame.render_widget(icon, area);
        Rect::new(area.x + width, area.y, area.width - width, 1)
    } else {
        area
    };

    let label = if label_width + PROMPT_GAP.len() + reserved <= usize::from(area.width) {
        format!("{prompt}{PROMPT_GAP}")
    } else if minimum <= usize::from(area.width) {
        format!("{prompt} ")
    } else {
        String::new()
    };

    let label = Span::styled(label, theme::pane_title(editing));
    let [label_area, draft] = Layout::horizontal([
        Constraint::Length(label.width() as u16),
        Constraint::Fill(1),
    ])
    .areas(area);

    let style = if editing {
        theme::text()
    } else {
        theme::muted()
    };
    frame.render_widget(label, label_area);

    let line = Line::styled(value, style);
    let length = u16::try_from(line.width()).unwrap_or(u16::MAX);
    let last_column = draft.width.saturating_sub(1);
    if !editing && length > draft.width {
        let excerpt = if prompt == FILTER_PROMPT {
            // Native codes often differ only at the end, as in physics.acc-ph and physics.bio-ph.
            let suffix = trailing_excerpt(value, usize::from(last_column));
            format!("…{suffix}")
        } else {
            truncate(value, usize::from(draft.width))
        };
        frame.render_widget(Line::styled(excerpt, style), draft);
        return;
    }

    let offset = if editing {
        length.saturating_sub(last_column)
    } else {
        0
    };

    frame.render_widget(Paragraph::new(line).scroll((0, offset)), draft);
    if editing && !draft.is_empty() {
        let caret = Rect::new(draft.x + length.min(last_column), draft.y, 1, 1);
        frame.render_widget(Span::styled("▏", theme::pane_title(true)), caret);
    }
}

struct FeedControls {
    sort: Line<'static>,
    date: Line<'static>,
    trending: Option<Line<'static>>,
    gap: u16,
}

impl FeedControls {
    fn new(discovery: &Discovery, sort_enabled: bool, width: u16) -> Self {
        const SORT_KEY: &str = "s";

        // Size all three slots even when Trending is hidden so the other controls stay put.
        let spacing = ControlSpacing::for_width(width);

        let paused = discovery.trending.is_some();
        let sort = match discovery.feed {
            _ if paused => "Sort",
            Feed::BestMatch => "Best match",
            Feed::MostCited => "Most cited",
            _ if matches!(discovery.eligible_route(), Some(super::Route::Doaj(_))) => "Indexed",
            _ => "Newest",
        };

        let window = discovery.publication_window;
        let date = if paused {
            "Paused".to_owned()
        } else {
            window.label()
        };

        let trending = match discovery.trending {
            Some(Feed::Hot) => "Hot this week",
            Some(Feed::Popular) => "Popular this month",
            _ => "Trending",
        };

        let sort_active = !paused && discovery.feed != Feed::Recent;
        let date_active = !paused && window != Default::default();

        let mut available = usize::from(width.saturating_sub(2 * spacing.gap()));
        let labels = [sort, &date, trending];
        let label_width: usize = labels.iter().map(|label| label.len()).sum();
        let date = if label_width > available {
            date.strip_prefix("Last ").unwrap_or(&date)
        } else {
            &date
        };

        // Below the keycap threshold, keep a share for each action even on a two-button row.
        let share = available / labels.len();
        let mut button = |key: &str, label: &str, active: bool, reserved: usize| {
            let limit = available.saturating_sub(reserved);
            let selectable = key != SORT_KEY || sort_enabled;
            let mut line = spacing.control(key, label, active, selectable, limit);
            available = available.saturating_sub(line.width());

            // Keep the passive sort label aligned when the sort menu is unavailable.
            if !selectable && !matches!(spacing, ControlSpacing::LabelsOnly) {
                let keycap = &mut line.spans[0];
                *keycap = Span::raw(" ".repeat(keycap.width()));
            }

            line
        };

        let trend_space = share.min(trending.len());
        Self {
            sort: button(
                SORT_KEY,
                sort,
                sort_active,
                share.min(date.len()) + trend_space,
            ),
            date: button("d", date, date_active, trend_space),
            trending: discovery
                .supports_trending()
                .then(|| button("t", trending, paused, 0)),
            gap: spacing.gap(),
        }
    }

    fn width(&self) -> usize {
        let gap = usize::from(self.gap);
        let regular = self.sort.width() + gap + self.date.width();
        regular + self.trending.as_ref().map_or(0, |line| gap + line.width())
    }

    fn draw(self, frame: &mut Frame, toolbar: Rect, panel: &mut Panel) {
        let mut x = toolbar.x;
        let mut draw = |line: Line<'_>| {
            let rect = Rect::new(x, toolbar.y, line.width() as u16, 1);
            frame.render_widget(line, rect);
            x = rect.right() + self.gap;
            rect
        };

        panel.feed = draw(self.sort);
        panel.date = draw(self.date);
        if let Some(trending) = self.trending {
            panel.trending = draw(trending);
        }
    }
}

enum ControlSpacing {
    WithArrows,
    Normal,
    Compact,
    LabelsOnly,
}

impl ControlSpacing {
    fn for_width(width: u16) -> Self {
        // All labels and keys are ASCII. Compact buttons have a single-cell key and a space.
        let labels = ["Best match", "Last 30 days", "Trending"];
        let label_width: usize = labels.iter().map(|label| label.len()).sum();
        let padding = theme::keycap_action("s", "", theme::muted()).width();
        let normal = label_width + labels.len() * padding + 2 * usize::from(FEED_CONTROL_GAP);
        let compact = label_width + labels.len() * "s ".len() + 2;

        let arrows = labels.len() * Span::raw(" ▾").width();
        if usize::from(width) >= normal + arrows {
            Self::WithArrows
        } else if usize::from(width) >= normal {
            Self::Normal
        } else if usize::from(width) >= compact {
            Self::Compact
        } else {
            Self::LabelsOnly
        }
    }

    fn gap(&self) -> u16 {
        match self {
            Self::Normal | Self::WithArrows => FEED_CONTROL_GAP,
            Self::Compact | Self::LabelsOnly => 1,
        }
    }

    fn control(
        &self,
        key: &str,
        label: &str,
        active: bool,
        selectable: bool,
        limit: usize,
    ) -> Line<'static> {
        let style = theme::active_tab(active);
        match self {
            Self::WithArrows => {
                // A passive sort label keeps its space without implying it can open a menu.
                let arrow = if selectable { " ▾" } else { "  " };
                theme::keycap_action(key, &format!("{label}{arrow}"), style)
            }
            Self::Normal => theme::keycap_action(key, label, style),
            Self::Compact => {
                let key = Span::styled(key.to_owned(), theme::keycap(key).style);
                Line::from(vec![key, Span::styled(format!(" {label}"), style)])
            }
            Self::LabelsOnly => Line::styled(truncate(label, limit), style),
        }
    }
}

fn scope_label(discovery: &Discovery) -> Cow<'static, str> {
    discovery
        .subject
        .map_or(Cow::Borrowed("All subjects"), |index| {
            discovery.tree.subject_label(index)
        })
}

fn popular_attribution(width: u16) -> Span<'static> {
    let full = format!("{POPULAR_SOURCE} (max {RANKING_SAMPLE_SIZE})");
    let label = if full.len() <= usize::from(width) {
        full
    } else {
        format!("Hugging Face monthly votes (max {RANKING_SAMPLE_SIZE})")
    };

    Span::styled(label, theme::muted())
}

fn fitted_scope(
    discovery: &Discovery,
    name: Cow<'static, str>,
    area: Rect,
    full_scope: bool,
    announcements: bool,
    separate_source: bool,
) -> Cow<'static, str> {
    let Some(index) = discovery.subject else {
        return name;
    };

    let width = usize::from(area.width);
    if !full_scope {
        return clipped_subject(&name, width, area.height).into();
    }

    let ancestors = discovery.tree.ancestor_names(index);
    let fits = |path: &str| {
        if Span::raw(path).width() > width {
            return false;
        }

        if separate_source {
            return true;
        }

        let candidate = scope_line(discovery, announcements, path.to_owned().into());
        scope_text_paragraph(candidate).line_count(area.width) <= usize::from(area.height)
    };

    subject_path(&ancestors, &name, fits).into()
}

fn clipped_subject(leaf: &str, width: usize, rows: u16) -> String {
    if let Some((name, group)) = leaf.rsplit_once(" (")
        && group.ends_with(')')
        && let Some(first) = name.split_whitespace().next()
    {
        // Give the qualifier its own row when the full alias would wrap onto a third.
        if rows > 1 {
            let name = truncate(name, width);
            let qualifier = truncate_with_suffix(&format!("({group}"), width, "…)");
            return format!("{name} {qualifier}");
        }

        let suffix = format!("… ({group}");
        if Span::raw(format!("{first}{suffix}")).width() <= width {
            return truncate_with_suffix(leaf, width, &suffix);
        }
    }

    truncate(leaf, width)
}

fn subject_path(ancestors: &[&str], leaf: &str, fits: impl Fn(&str) -> bool) -> String {
    let Some(root) = ancestors.first() else {
        return leaf.to_owned();
    };

    let full = format!("{} > {leaf}", ancestors.join(" > "));
    if fits(&full) {
        return full;
    }

    if ancestors.len() > 1 {
        let shortened = format!("{root} > … > {leaf}");
        if fits(&shortened) {
            return shortened;
        }
    }

    let tail = format!("… > {leaf}");
    if fits(&tail) {
        return tail;
    }

    leaf.to_owned()
}

fn scope_line(
    discovery: &Discovery,
    announcements: bool,
    scope: Cow<'static, str>,
) -> Line<'static> {
    let heading_style = theme::title(true);
    let heading = Span::styled(scope, heading_style);

    let ranking = match discovery.trending {
        Some(Feed::Popular) => Some(POPULAR_SOURCE),
        Some(Feed::Hot) => Some("Hugging Face weekly picks by votes/day"),
        _ => None,
    };

    let mut line = Line::from(heading);
    if announcements {
        line.push_span(format!(" / {ANNOUNCEMENTS_SOURCE}"));
    } else if let Some(source) = ranking {
        line.push_span(format!(" / {source} (max {RANKING_SAMPLE_SIZE})"));
    }

    line
}

fn scope_text_paragraph(line: Line<'static>) -> Paragraph<'static> {
    Paragraph::new(line)
        .style(theme::muted())
        .wrap(Wrap { trim: true })
}

#[derive(PartialEq)]
pub(super) struct LoadingTail {
    generation: u64,
    count: usize,
    list: Rect,
}

// Keep only the last layout. A weak reference identifies the immutable result
// batch without keeping its titles, abstracts or other paper data alive.
pub(super) struct PaperHeights {
    papers: Weak<[Paper]>,
    list: Rect,
    title_limit: usize,
    reserve_tail: bool,
    heights: Vec<usize>,
}

fn draw_papers(
    frame: &mut Frame,
    area: Rect,
    workspace: &Workspace,
    hits: &mut HitAreas,
    preview: PaperPreviewLayout,
    focused: bool,
    needs_list_gap: bool,
) -> Option<Rect> {
    if area.is_empty() {
        return None;
    }

    let discovery = &workspace.discovery;
    let Results::Loaded { papers, .. } = &discovery.results else {
        return None;
    };
    let paper = discovery.selected_paper()?;
    let (mut list, thumbnail) = if let Some(findings) = &discovery.findings {
        let [list, reply] = findings_layout(frame, area);
        hits.findings.draw(frame, reply, findings);
        (list, None)
    } else {
        let abstract_scroll = hits.preview_abstract(&paper.id);
        draw_paper_layout(frame, area, paper, preview, abstract_scroll)
    };

    // A compact cover can need the full height even when the adjacent list has room.
    if needs_list_gap && thumbnail.is_some() && list.height > MIN_COMPACT_PAPER_LIST_ROWS {
        list = below_header(list, ALIGNED_HEADING_GAP);
    }

    let gap = u16::from(list.height >= MIN_SPACED_LIST_ROWS);
    let title_limit = if thumbnail.is_some() {
        LIST_TITLE_ROWS_WITH_DETAILS
    } else {
        LIST_TITLE_ROWS
    };
    let show_pdf_notice = thumbnail.is_none() && discovery.findings.is_none();
    let saved = workspace.dashboard.saved();

    // The loader and its blank line scroll with the last paper, outside its hit area.
    const LOADING_ROWS: u16 = 2;
    let loading_more =
        matches!(discovery.pending, Some(super::Fetch::Next)) && list.height > LOADING_ROWS;

    // Removing the space on timeout would pull earlier papers back into view.
    // Keep it only while the same tail is still visible in the same viewport.
    let tail = LoadingTail {
        generation: discovery.generation,
        count: papers.len(),
        list,
    };
    let previous_tail = hits.loading_tail.take();
    let reserve_tail = loading_more || previous_tail.as_ref() == Some(&tail);

    let terms = discovery
        .active_query
        .iter()
        .flat_map(|query| query.terms())
        .map(|term| unicase::UniCase::new(term).to_folded_case())
        .collect::<Vec<_>>();

    let item_area = |mut area: Rect, index: usize| {
        if reserve_tail && index + 1 == papers.len() {
            area.height -= LOADING_ROWS;
            (area, LOADING_ROWS)
        } else {
            (area, gap)
        }
    };

    let items = |area: Rect, indices: Range<usize>| {
        let notice_width = usize::from(area.width).saturating_sub(
            PAPER_CURSOR_WIDTH + PDF_NOTICE_GAP.len() + MIN_PAPER_TEXT_COLUMNS_WITH_NOTICE,
        );

        let terms = &terms;
        indices.map(move |index| {
            let paper = &papers[index];
            let (area, gap) = item_area(area, index);
            let selected = index == discovery.result_cursor;
            let pdf_notice = if show_pdf_notice && notice_width > 0 && !paper.id.has_pdf() {
                let preview = PaperPreview::new(paper, saved);
                if discovery.checking_pdf(paper) && !preview.linked {
                    Some(workspace.pdf_loading.text_glyph(Surface::Discover, area))
                } else {
                    let notice = preview.record_label(notice_width as u16);
                    (notice.len() <= notice_width).then_some(notice)
                }
            } else {
                None
            };

            let mut lines = paper_item(
                paper,
                area,
                title_limit,
                selected,
                focused,
                terms,
                pdf_notice,
            );
            lines.resize_with(lines.len() + usize::from(gap), Line::default);
            Choice::new(index, lines, gap)
        })
    };

    hits.papers.show_partial_tail = discovery.paging.verified;
    let cursor = Some(discovery.result_cursor);

    // Each paper has at least a metadata row at this height (or the loading
    // tail). Reserve the scrollbar immediately when overflow is certain.
    // Saved status can change the width of a PDF notice between frames.
    let overflow = list.width > 1 && list.height >= 2 && papers.len() > usize::from(list.height);
    if overflow && (!show_pdf_notice || papers.iter().all(|paper| paper.id.has_pdf())) {
        let mut body = list;
        body.width -= 1;

        let batch = Arc::downgrade(papers);
        let cached = hits.paper_heights.take().filter(|cached| {
            cached.papers.ptr_eq(&batch)
                && cached.list == list
                && cached.title_limit == title_limit
                && cached.reserve_tail == reserve_tail
        });
        let layout = cached.unwrap_or_else(|| PaperHeights {
            papers: batch,
            list,
            title_limit,
            reserve_tail,
            // Only visible papers need highlighted spans and a formatted byline.
            heights: papers
                .iter()
                .enumerate()
                .map(|(index, paper)| {
                    let (area, gap) = item_area(body, index);
                    paper_height_without_notice(paper, area, title_limit) + usize::from(gap)
                })
                .collect(),
        });
        let rows =
            ListRows::new(layout.heights.iter().copied(), list.height).with_clipped_records();
        hits.paper_heights = Some(layout);

        render_choices(
            frame,
            list,
            ChoiceLayout {
                body,
                rows,
                count: papers.len(),
                visible_items: |range| items(body, range),
            },
            cursor,
            Pane::Papers,
            &mut hits.papers,
            focused,
        );
    } else {
        hits.paper_heights = None;
        draw_choices(
            frame,
            list,
            |body| items(body, 0..papers.len()).collect(),
            cursor,
            Pane::Papers,
            &mut hits.papers,
            focused,
        );
    }

    if reserve_tail
        && let Some(last) = hits.papers.choices.last()
        && last.index + 1 == papers.len()
        && last.area.bottom() + LOADING_ROWS <= list.bottom()
    {
        let position = hits.papers.scroll.position();
        if position.record > 0 || position.skipped_lines > 0 {
            hits.loading_tail = Some(tail);
        }

        if loading_more {
            let row = Rect::new(last.area.x, last.area.bottom() + 1, last.area.width, 1);
            draw_loading_papers(frame, row, &workspace.pdf_loading, true);
        }
    }

    thumbnail
}

fn findings_layout(frame: &mut Frame, area: Rect) -> [Rect; 2] {
    if area.width >= MIN_FINDINGS_COLUMNS {
        let [list, gutter, findings] = Layout::horizontal([
            Constraint::Length(FINDINGS_LIST_WIDTH),
            Constraint::Length(DETAILS_GUTTER),
            Constraint::Fill(1),
        ])
        .areas(area);

        let divider = Rect::new(gutter.x + gutter.width / 2, gutter.y, 1, gutter.height);
        frame.render_widget(
            Block::default()
                .borders(Borders::LEFT)
                .border_style(theme::muted()),
            divider,
        );
        return [list, findings];
    }

    let list_rows = (area.height / 3)
        .max(MIN_FINDINGS_LIST_ROWS)
        .min(area.height.saturating_sub(2));
    Layout::vertical([Constraint::Length(list_rows), Constraint::Fill(1)]).areas(area)
}

enum PaperPreviewLayout {
    Details { heading_row: Option<u16> },
    Inline { thumbnail: bool, excerpt_rows: u16 },
}

impl PaperPreviewLayout {
    fn inline(area: Rect) -> Self {
        let thumbnail =
            area.width >= MIN_INLINE_PREVIEW_COLUMNS && area.height >= MIN_THUMBNAIL_ROWS;

        // Give the abstract up to a quarter of the body when the page still fits beside the list.
        let excerpt_rows = (area.height / 4).clamp(MIN_EXCERPT_ROWS, MAX_EXCERPT_ROWS);
        let fits_excerpt = area.height >= MIN_PREVIEW_BODY_ROWS
            && (!thumbnail || area.height >= MAX_THUMBNAIL_ROWS + excerpt_rows);

        Self::Inline {
            thumbnail,
            excerpt_rows: if fits_excerpt { excerpt_rows } else { 0 },
        }
    }

    fn reserved_rows(&self) -> u16 {
        match *self {
            Self::Details { .. } => MIN_DETAILS_ROWS,
            Self::Inline {
                thumbnail,
                excerpt_rows,
            } => {
                // Keep two wrapped records, or the rows for a preview when it already fits.
                let list_rows = if thumbnail {
                    MIN_THUMBNAIL_ROWS
                } else {
                    MIN_COMPACT_PAPER_LIST_ROWS
                };
                list_rows + excerpt_rows
            }
        }
    }
}

fn draw_paper_layout(
    frame: &mut Frame,
    area: Rect,
    paper: &Paper,
    preview: PaperPreviewLayout,
    abstract_scroll: &mut ListScroll,
) -> (Rect, Option<Rect>) {
    let (thumbnail, excerpt_rows) = match preview {
        PaperPreviewLayout::Details { heading_row } => {
            let [list, _, mut details] = Layout::horizontal([
                Constraint::Min(MIN_PAPER_LIST_WIDTH),
                Constraint::Length(DETAILS_GUTTER),
                Constraint::Length(DETAILS_WIDTH),
            ])
            .areas(area);
            if let Some(heading_row) = heading_row {
                details.height = details.bottom() - heading_row;
                details.y = heading_row;
            }

            return (
                list,
                Some(draw_paper_details(frame, details, paper, abstract_scroll)),
            );
        }
        PaperPreviewLayout::Inline {
            thumbnail,
            excerpt_rows,
        } => (thumbnail, excerpt_rows),
    };
    let results = if excerpt_rows > 0 {
        let [list, excerpt] =
            Layout::vertical([Constraint::Fill(1), Constraint::Length(excerpt_rows)]).areas(area);
        draw_preview(frame, excerpt, paper, abstract_scroll);
        list
    } else {
        area
    };

    if !thumbnail {
        return (results, None);
    }

    let [list, _, preview] = Layout::horizontal([
        Constraint::Fill(1),
        Constraint::Length(COMPACT_GUTTER),
        Constraint::Length(COMPACT_THUMBNAIL_WIDTH),
    ])
    .areas(results);
    let thumbnail = Rect {
        height: preview.height.min(MAX_THUMBNAIL_ROWS),
        ..preview
    };

    (list, Some(thumbnail))
}

pub(in crate::workspace) fn draw_paper_details(
    frame: &mut Frame,
    area: Rect,
    paper: &Paper,
    abstract_scroll: &mut ListScroll,
) -> Rect {
    let title = wrapped_excerpt(
        &render_prose(&paper.title),
        usize::from(area.width),
        MAX_DETAILS_TITLE_ROWS,
    );

    let heading_rows = 1;
    let heading_gap = 1;
    let title_rows = title.len() as u16;
    let text_rows = heading_rows + heading_gap + title_rows;

    // In a short preview leave at least one scrollable row below the title.
    let summary_row = u16::from(!paper.summary.is_empty());
    let image_budget = area.height.saturating_sub(text_rows + summary_row);
    let base_image_rows = (area.height / 2).min(MAX_THUMBNAIL_ROWS).min(image_budget);
    let short_image_rows = area
        .height
        .saturating_sub(text_rows + MIN_DETAILS_ABSTRACT_ROWS)
        .min(MAX_THUMBNAIL_ROWS)
        .max(base_image_rows);

    // Grow the cover only after reserving a gap and six rows of abstract.
    let image_rows = area
        .height
        .saturating_sub(text_rows + DETAILS_EXCERPT_AND_GAP_ROWS)
        .min(MAX_DETAILS_THUMBNAIL_ROWS)
        .max(short_image_rows);

    // Spend the row on the abstract when the larger page uses the remaining space.
    let title_gap = u16::from(area.height > text_rows + image_rows + MIN_DETAILS_ABSTRACT_ROWS);
    let [heading, _, image, _, title_area, abstract_area] = Layout::vertical([
        Constraint::Length(heading_rows),
        Constraint::Length(heading_gap),
        Constraint::Length(image_rows),
        Constraint::Length(title_gap),
        Constraint::Length(title_rows),
        Constraint::Min(0),
    ])
    .areas(area);

    let heading_line = Line::styled("Preview", theme::title(true));
    let heading_line = with_heading_icon(
        heading_line,
        PREVIEW_ICON,
        heading.width,
        ghostty_icons_available(),
    );
    frame.render_widget(heading_line, heading);

    let title = title.into_iter().map(Line::raw).collect::<Vec<_>>();
    frame.render_widget(Paragraph::new(title).style(theme::title(true)), title_area);
    if !paper.summary.is_empty() {
        draw_preview_abstract(frame, abstract_area, &paper.summary, abstract_scroll);
    }

    image
}

struct Choice<'a> {
    index: usize,
    lines: Vec<Line<'a>>,
    gap: u16,
}

impl<'a> Choice<'a> {
    fn new(index: usize, lines: Vec<Line<'a>>, gap: u16) -> Self {
        Self { index, lines, gap }
    }

    fn height(&self) -> usize {
        self.lines.len()
    }
}

fn draw_choices<'a>(
    frame: &mut Frame,
    area: Rect,
    choices: impl Fn(Rect) -> Vec<Choice<'a>>,
    cursor: Option<usize>,
    pane: Pane,
    panel: &mut Panel,
    focused: bool,
) {
    if area.is_empty() {
        return;
    }

    let mut body = area;
    if pane == Pane::Categories && area.width > SUBJECT_SCROLLBAR_COLUMNS {
        // Keep the subject labels' wrapping stable when the track appears.
        body.width -= SUBJECT_SCROLLBAR_COLUMNS;
    }

    let mut choices_at_width = choices(body);
    let mut rows = choice_rows(&choices_at_width, area.height);
    let scrolling_body = rows.body(area);
    if scrolling_body.width < body.width {
        body = scrolling_body;
        choices_at_width = choices(body);
        rows = choice_rows(&choices_at_width, area.height);
    }

    let layout = ChoiceLayout {
        body,
        rows,
        count: choices_at_width.len(),
        visible_items: |range: Range<usize>| {
            choices_at_width
                .into_iter()
                .skip(range.start)
                .take(range.len())
        },
    };
    render_choices(frame, area, layout, cursor, pane, panel, focused);
}

struct ChoiceLayout<F> {
    body: Rect,
    rows: ListRows,
    count: usize,
    visible_items: F,
}

fn render_choices<'a, I: Iterator<Item = Choice<'a>>>(
    frame: &mut Frame,
    area: Rect,
    layout: ChoiceLayout<impl FnOnce(Range<usize>) -> I>,
    cursor: Option<usize>,
    pane: Pane,
    panel: &mut Panel,
    focused: bool,
) {
    let ChoiceLayout {
        body,
        rows,
        count,
        visible_items,
    } = layout;
    let highlight = if pane == Pane::Papers {
        Style::new().bg(theme::SELECTION)
    } else {
        Style::default()
    };
    let list = List::default().highlight_style(highlight);

    // Show the start of the next wrapped title in any remaining rows.
    let visible = if panel.show_partial_tail {
        panel.scroll.visible_with_partial_tail(&rows, cursor)
    } else {
        panel.scroll.visible(&rows, cursor)
    };

    let selection = cursor
        .filter(|index| visible.contains(index))
        .map(|index| index - visible.start);
    let mut state = ListState::default().with_selected(selection);
    panel.item_count = count;

    // Slice the lines before handing them to Ratatui so its record-based list
    // and the mouse targets agree when the viewport cuts through a record.
    let mut gaps = Vec::new();
    let items = visible
        .clone()
        .zip(visible_items(visible.clone()))
        .map(|(index, choice)| {
            let (area, lines) = panel.scroll.clip_record(&rows, body, visible.start, index);
            let gap_start = choice.height().saturating_sub(usize::from(choice.gap));
            let content_height = gap_start.min(lines.end).saturating_sub(lines.start) as u16;
            if content_height > 0 {
                panel.choices.push(ChoiceHit {
                    area: Rect {
                        height: content_height,
                        ..area
                    },
                    index: choice.index,
                    first_line_visible: lines.start == 0,
                });
            }
            if content_height < area.height {
                gaps.push(Rect::new(
                    area.x,
                    area.y + content_height,
                    area.width,
                    area.height - content_height,
                ));
            }
            ListItem::new(
                choice
                    .lines
                    .into_iter()
                    .skip(lines.start)
                    .take(lines.len())
                    .collect::<Vec<_>>(),
            )
        });
    frame.render_stateful_widget(list.items(items), body, &mut state);

    // Clear the selection tint from gaps before drawing the scrollbar.
    for gap in gaps {
        frame.render_widget(Block::default().style(theme::text()), gap);
    }
    panel.scroll.draw(frame, area, rows, visible.start, focused);
}

fn choice_rows(choices: &[Choice<'_>], height: u16) -> ListRows {
    ListRows::new(choices.iter().map(Choice::height), height).with_clipped_records()
}

fn paper_dimensions(area: Rect, title_limit: usize) -> (usize, usize, usize) {
    let width = usize::from(area.width).saturating_sub(PAPER_CURSOR_WIDTH);
    let available_rows = usize::from(area.height);
    let metadata_rows = usize::from(available_rows >= 2);
    let title_rows = available_rows
        .saturating_sub(metadata_rows)
        .min(title_limit);
    (width, title_rows, metadata_rows)
}

fn paper_height_without_notice(paper: &Paper, area: Rect, title_limit: usize) -> usize {
    let (width, title_rows, metadata_rows) = paper_dimensions(area, title_limit);
    paper_title_lines(paper, width, title_rows).len() + metadata_rows
}

fn paper_item(
    paper: &Paper,
    area: Rect,
    title_limit: usize,
    selected: bool,
    focused: bool,
    terms: &[String],
    pdf_notice: Option<&'static str>,
) -> Vec<Line<'static>> {
    let (width, title_rows, metadata_rows) = paper_dimensions(area, title_limit);
    let title_style = theme::title(selected && focused);

    // Give every content row the same prefix so clipped records keep the selection bar.
    let prefix = if selected {
        Span::styled(
            format!("{PAPER_SELECTION_BAR} "),
            theme::focus_rail(focused),
        )
    } else {
        Span::raw(" ".repeat(PAPER_CURSOR_WIDTH))
    };

    let title = render_prose(&paper.title);
    let mut lines = title::lines(&title, width, title_rows, terms, title_style);
    if let Some(notice) = pdf_notice {
        let notice_columns = PDF_NOTICE_GAP.len() + Line::raw(notice).width();
        let title_width = width - notice_columns;

        // Keep the normal wrap if the final title line already has space for the notice.
        if lines.last().is_some_and(|line| line.width() > title_width) {
            lines = title::lines(&title, title_width, title_rows, terms, title_style);
        }

        if let Some(line) = lines.last_mut() {
            line.push_span(Span::raw(PDF_NOTICE_GAP));
            line.push_span(Span::styled(notice, theme::muted()));
        }
    }

    for line in &mut lines {
        line.spans.insert(0, prefix.clone());
    }

    if metadata_rows > 0 {
        let mut metadata = discovery_metadata(paper, width);
        metadata.spans.insert(0, prefix);
        lines.push(metadata);
    }

    lines
}

fn discovery_metadata(paper: &Paper, width: usize) -> Line<'static> {
    let Some(count) = paper
        .publication
        .as_ref()
        .and_then(|info| info.cited_by_count)
    else {
        return publication_line(paper, width);
    };

    let mut label = format!("Cited by {count}");
    if let Some(date) = paper.published_at {
        let dated = format!("{label}  {}", date.date());
        // Leave enough room for a recognizable byline on narrow lists.
        if width >= dated.len() + 15 {
            label = dated;
        }
    }

    metadata_line(paper, None, Some(label), "Unknown author", width, None)
}

pub(in crate::workspace) fn paper_title_lines(
    paper: &Paper,
    width: usize,
    height: usize,
) -> Vec<String> {
    wrapped_excerpt(&render_prose(&paper.title), width, height)
}

fn draw_preview(frame: &mut Frame, area: Rect, paper: &Paper, abstract_scroll: &mut ListScroll) {
    let gap = u16::from(area.height > MIN_EXCERPT_ROWS);
    let [rule, heading, _, excerpt] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(gap),
        Constraint::Fill(1),
    ])
    .areas(area);
    draw_rule(frame, rule);

    let (label, text) = if paper.summary.is_empty() {
        ("Selected paper", &paper.title)
    } else {
        ("Preview", &paper.summary)
    };
    frame.render_widget(
        Line::styled(label, theme::muted().add_modifier(Modifier::BOLD)),
        heading,
    );

    draw_preview_abstract(frame, excerpt, text, abstract_scroll);
}

fn draw_preview_abstract(frame: &mut Frame, area: Rect, text: &str, scroll: &mut ListScroll) {
    if area.is_empty() {
        return;
    }

    let text = Paragraph::new(render_prose(text))
        .style(theme::muted())
        .wrap(Wrap { trim: true });
    let mut rows = ListRows::single_lines(text.line_count(area.width), area.height);
    let body = rows.body(area);
    if body != area {
        rows = ListRows::single_lines(text.line_count(body.width), area.height);
    }

    let visible = scroll.visible(&rows, None);
    let offset = u16::try_from(visible.start).unwrap_or(u16::MAX);
    frame.render_widget(text.scroll((offset, 0)), body);
    scroll.draw(frame, area, rows, visible.start, true);
}

fn draw_abstract(
    frame: &mut Frame,
    mut area: Rect,
    paper: &Paper,
    scroll: u16,
    hits: &mut HitAreas,
) -> u16 {
    if area.is_empty() {
        return scroll;
    }

    area.width = area.width.min(ABSTRACT_MEASURE);
    let heading_gap = u16::from(area.height >= 5);
    let body_gap = u16::from(area.height >= 7);
    let title_rows = area
        .height
        .saturating_sub(2 + heading_gap + body_gap)
        .min(ABSTRACT_TITLE_ROWS);
    let title = wrapped_excerpt(
        &render_prose(&paper.title),
        usize::from(area.width),
        usize::from(title_rows),
    );
    let [heading, _, title_area, _, body] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(heading_gap),
        Constraint::Length(title.len() as u16),
        Constraint::Length(body_gap),
        Constraint::Fill(1),
    ])
    .areas(area);

    frame.render_widget(
        Line::styled("Abstract", theme::muted().add_modifier(Modifier::BOLD)),
        heading,
    );
    frame.render_widget(Paragraph::new(title.join("\n")), title_area);

    let text = if paper.summary.is_empty() {
        "No abstract available."
    } else {
        &paper.summary
    };
    let abstract_text = Paragraph::new(render_prose(text))
        .style(theme::muted())
        .wrap(Wrap { trim: true });

    let last_line = abstract_text
        .line_count(body.width)
        .saturating_sub(usize::from(body.height));
    hits.abstract_body = body;
    hits.abstract_scroll_limit = u16::try_from(last_line).unwrap_or(u16::MAX);

    let scroll = scroll.min(hits.abstract_scroll_limit);
    frame.render_widget(abstract_text.scroll((scroll, 0)), body);

    scroll
}

pub(in crate::workspace) fn footer_controls(workspace: &Workspace, footer: &mut PaneFooter) {
    let discovery = &workspace.discovery;
    let escape = StatusCommand::Key(KeyCode::Esc);
    if discovery.abstract_scroll.get().is_some() {
        footer.shortcut(escape, "Esc", "Papers");
        footer.cite_shortcut();
        if workspace.queue_shortcut_target().is_some() {
            footer.queue_shortcut();
        }
        return;
    }

    if discovery.input.is_some() {
        footer.open_shortcut("Apply");
        footer.shortcut(escape, "Esc", "Back");
        return;
    }

    if discovery.pane == Pane::Papers && discovery.can_retry() {
        let label = if discovery.has_more() {
            "Continue"
        } else {
            "Retry"
        };
        footer.shortcut(StatusCommand::Key(KeyCode::Char('r')), "r", label);
    }

    let escape_available = !workspace.prefix.armed && !workspace.overlay_open();
    let dismiss = if discovery.findings_pending() {
        Some("Stop")
    } else if discovery.findings.is_some() {
        Some("Back")
    } else {
        None
    };

    let paper_selected = discovery.paper_has_focus() && discovery.selected_paper().is_some();
    let preview_column = discovery.hits.borrow().preview_column;
    if paper_selected {
        footer.browse_paper_controls(
            dismiss,
            escape_available,
            workspace.action_target().is_some(),
            workspace.queue_shortcut_target().is_some(),
            preview_column.is_some(),
            discovery
                .selected_paper()
                .is_some_and(|paper| paper.id.has_pdf()),
        );
    } else {
        if let Some(label) = dismiss {
            if escape_available {
                footer.shortcut(escape, "Esc", label);
            } else {
                footer.link(escape, label);
            }
        }

        if discovery.pane == Pane::Categories {
            subject_controls(&discovery.tree, footer);
        }
    }

    if dismiss.is_none() && workspace.browse_can_go_back() {
        footer.shortcut(escape, "Esc", "Back");
    }

    if discovery.paper_has_focus() && discovery.idle_search() {
        footer.disabled_shortcuts(&[
            (ABSTRACT_HINT, "Abstract"),
            (ACTIONS_HINT, "Actions"),
            (cite::HINT, "Cite"),
            ("i", "Findings"),
        ]);
    }

    if paper_selected {
        footer.cite_shortcut();
    }
    if paper_selected && let Some(column) = preview_column {
        footer.preview_findings(column);
    }
}

fn subject_controls(tree: &SubjectTree, footer: &mut PaneFooter) {
    if let Some(row) = tree.cursor {
        if let Some(favorite) = tree.favorite_for_filter(row, &tree.filter) {
            footer.subject_controls(if favorite { "Unstar" } else { "Star" });
            return;
        }

        let expanded = tree.filter.is_empty() && tree.is_expanded(row.index);
        footer.open_shortcut(if expanded { "Collapse" } else { "Expand" });
    }

    footer.shortcut(StatusCommand::Key(KeyCode::Char('f')), "f", "Filter");
    footer.shortcut(StatusCommand::Key(KeyCode::Char('v')), "v", "Lists");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measured_paper_height_matches_highlighted_rows_without_a_notice() {
        let mut paper =
            crate::arxiv::parse_feed(include_str!("../../../tests/fixtures/arxiv/papers.xml"))
                .unwrap()
                .remove(0);
        let terms = ["galaxy".to_owned()];

        for title in [
            "",
            "Galaxy",
            "Galaxy 銀河 Cafe\u{301} formation and evolution",
        ] {
            paper.title = title.to_owned();

            for (width, height) in [(2, 1), (9, 2), (12, 3), (18, 6), (80, 8)] {
                let area = Rect::new(0, 0, width, height);
                let lines = paper_item(&paper, area, 3, true, true, &terms, None);

                assert_eq!(
                    paper_height_without_notice(&paper, area, 3),
                    lines.len(),
                    "{title:?} in {area:?}"
                );
            }
        }
    }

    #[test]
    fn subject_paths_fit_whole_levels_and_clip_at_grapheme_boundaries() {
        let ancestors = ["科学", "Data"];
        let leaf = "Cafe\u{301}研究";
        let full = "科学 > Data > Cafe\u{301}研究";
        let exact = Span::raw(full).width();

        for (width, expected) in [
            (exact, full),
            (exact - 1, "科学 > … > Cafe\u{301}研究"),
            (12, "… > Cafe\u{301}研究"),
            (11, leaf),
        ] {
            let path = subject_path(&ancestors, leaf, |path| Span::raw(path).width() <= width);
            assert_eq!(path, expected);
        }

        assert_eq!(clipped_subject(leaf, 6, 1), "Cafe\u{301}…");
        assert_eq!(clipped_subject(leaf, 0, 1), "");
        assert_eq!(
            clipped_subject("Machine Learning (Statistics)", 21, 1),
            "Machine… (Statistics)"
        );
    }

    #[test]
    fn only_the_active_provider_is_highlighted_when_a_favorite_returns() {
        use crate::discovery::Sources;

        let mut browse = Discovery::default();
        browse.tree.set_filter("cs.AI".into());
        let row = browse.tree.cursor.unwrap();
        let original = browse.tree.requested_route(row);
        browse.tree.toggle_favorite(row);
        browse.choose_subject(row.index, original, Pane::Papers);

        browse.set_sources(Sources::OPEN_ALEX);
        browse.tree.toggle_favorite(row);
        browse.tree.set_filter(String::new());
        browse.tree.show_list(CategoryList::Favorites);

        let enabled = browse.tree.visible("");
        assert_eq!(enabled.len(), 1);
        assert!(is_current_subject(&browse, enabled[0]));

        browse.set_sources(Sources::ALL);
        let restored = browse.tree.visible("");
        assert_eq!(restored.len(), 2);
        let active: Vec<_> = restored
            .into_iter()
            .filter(|&item| is_current_subject(&browse, item))
            .collect();
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].favorite, original);
    }

    #[test]
    fn an_alias_filter_does_not_relabel_the_active_search() {
        let mut browse = Discovery::default();
        browse.tree.set_filter("stat.ML".into());
        let row = browse.tree.cursor.unwrap();
        browse.choose_subject(row.index, browse.tree.requested_route(row), Pane::Papers);
        assert!(is_current_subject(&browse, row));

        browse.tree.set_filter("cs.LG".into());
        assert_eq!(browse.tree.cursor, Some(row));
        assert!(!is_current_subject(&browse, row));
    }

    #[test]
    fn heading_icons_use_one_cell_and_preserve_the_label_when_they_do_not_fit() {
        let heading = Line::raw("Preview");
        let label_width = heading.width() as u16;
        for glyph in [SUBJECTS_ICON, RESULTS_ICON, PREVIEW_ICON] {
            assert_eq!(Span::raw(glyph).width(), 1);
            assert_eq!(
                with_heading_icon(heading.clone(), glyph, label_width, true),
                heading,
            );
            assert_eq!(
                with_heading_icon(heading.clone(), glyph, label_width + 2, false),
                heading,
            );

            let decorated = with_heading_icon(heading.clone(), glyph, label_width + 2, true);
            assert_eq!(decorated.width(), heading.width() + 2);
            assert_eq!(decorated.spans[0].style.fg, Some(theme::TEXT));
            assert_eq!(decorated.spans[1], heading.spans[0]);
        }
    }
}
