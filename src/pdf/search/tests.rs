use super::*;
use crate::pdf::PageDimensions;

fn search(pages: usize) -> Search {
    let size = PageDimensions {
        height_over_width: 1.0,
    };
    let document = PdfDocument::new(PathBuf::new(), vec![size; pages]);
    Search::new(&document, "test".to_owned(), ReadingPosition::default())
}

fn one_match() -> PageMatches {
    let region = Region {
        left: 0.1,
        top: 0.2,
        right: 0.3,
        bottom: 0.4,
    };
    let hit = Hit {
        lines: vec![region],
    };
    PageMatches {
        has_text: true,
        hits: vec![hit],
    }
}

#[test]
fn partial_counts_wait_for_unknown_pages_and_skip_failures_both_ways() {
    let mut search = search(3);
    search.record(1, Some(one_match()));
    search.record(3, Some(one_match()));
    search.resolve();
    search.finish_reveal(true);

    assert_eq!(search.status(), "Searching 2/3 pages");
    search.navigate(true);
    assert_eq!(search.needed_page(), Some(2));
    assert_eq!(search.current.unwrap().page, 1);

    search.record(2, None);
    search.resolve();
    assert_eq!(search.reveal().unwrap().0, 3);
    search.finish_reveal(true);
    assert_eq!(search.status(), "2/2 (incomplete)");

    search.navigate(false);
    assert_eq!(search.reveal().unwrap().0, 1);
    search.finish_reveal(true);
    assert_eq!(search.status(), "1/2 (incomplete)");
}

#[test]
fn failed_reveal_preserves_the_current_hit_and_allows_another_step() {
    let mut search = search(3);
    for page in 1..=3 {
        search.record(page, Some(one_match()));
    }
    search.resolve();
    search.finish_reveal(true);

    search.navigate(true);
    assert_eq!(search.reveal().unwrap().0, 2);
    search.finish_reveal(false);
    assert_eq!(search.reveal().unwrap().0, 1);
    assert_eq!(search.status(), "1/3  Reveal failed");

    search.navigate(true);
    assert_eq!(search.reveal().unwrap().0, 3);
    search.finish_reveal(true);
    assert_eq!(search.status(), "3/3");

    search.navigate(true);
    assert_eq!(search.reveal().unwrap().0, 1);
    search.manual_move();
    assert!(search.reveal().is_none());
    assert_eq!(search.status(), "3/3");
}

#[test]
fn cancelled_first_reveal_and_evicted_geometry_can_be_requested_again() {
    let pages = GEOMETRY_PAGES + 1;
    let mut search = search(pages);
    search.manual_move();
    for page in 1..=pages {
        search.record(page, Some(one_match()));
    }

    assert!(search.reveal().is_none());
    search.navigate(true);
    assert_eq!(search.needed_page(), Some(1));
    search.record(1, Some(one_match()));
    search.resolve();
    search.finish_reveal(true);
    assert_eq!(search.status(), format!("1/{pages}"));
}

#[test]
fn image_only_and_unmatched_text_have_different_results() {
    let mut search = search(2);
    search.record(1, Some(PageMatches::default()));
    search.record(2, Some(PageMatches::default()));
    search.resolve();
    assert_eq!(search.status(), "No searchable text");

    search.record(
        2,
        Some(PageMatches {
            has_text: true,
            hits: Vec::new(),
        }),
    );
    assert_eq!(search.status(), "No matches");
}

#[test]
fn normalized_text_uses_rotated_quads_and_separate_line_bounds() {
    let xml = r#"<page width="100" height="200">
        <block>
            <line><char c="É" quad="60 20 60 40 40 20 40 40"/></line>
            <line><char c="İ" quad="30 30 30 40 10 30 10 40"/></line>
        </block>
        <block><line><char c="x" quad="5 5 10 5 5 10 10 10"/></line></block>
    </page>"#;
    let query = text::normalize("  é  \n İ ");
    let result = text::matches(xml, &query).unwrap();
    assert_eq!(result.hits.len(), 1);
    let lines = &result.hits[0].lines;
    assert_eq!(lines.len(), 2);
    assert_eq!((lines[0].left, lines[0].bottom), (0.4, 0.2));
    assert_eq!((lines[1].right, lines[1].top), (0.3, 0.15));

    let across_columns = text::normalize("İ x");
    assert!(text::matches(xml, &across_columns).unwrap().hits.is_empty());
    assert!(text::matches(&xml.replace("60 20", "NaN 20"), &query).is_err());
}

#[test]
fn dense_pages_keep_all_non_overlapping_literal_matches() {
    let glyph = r#"<char c="." quad="1 2 3 2 1 4 3 4"/>"#;
    let chars = glyph.repeat(1201);
    let xml = format!(r#"<page width="5" height="5"><block><line>{chars}</line></block></page>"#);
    assert_eq!(text::matches(&xml, "..").unwrap().hits.len(), 600);
}

#[test]
fn all_visible_hits_stay_cached_while_other_pages_are_scanned() {
    let visible = GEOMETRY_PAGES + 1;
    let mut search = search(visible + BATCH_PAGES);
    search.visible_pages(1..=visible);
    for page in 1..=visible {
        search.record(page, Some(one_match()));
    }
    search.resolve();
    search.finish_reveal(true);

    search.visible_pages(1..=visible);
    for page in visible + 1..=visible + BATCH_PAGES {
        search.record(page, Some(one_match()));
    }

    assert!(search.schedule().is_empty());
    assert!((1..=visible).all(|page| search.highlight(page).is_some()));
}

#[test]
fn uncached_navigation_does_not_reveal_the_old_hit_after_manual_scrolling() {
    let pages = GEOMETRY_PAGES + 3;
    let mut search = search(pages);
    search.record(1, Some(one_match()));
    search.resolve();
    search.finish_reveal(true);
    search.manual_move();

    for page in 2..=pages {
        search.visible_pages(std::iter::once(page));
        search.record(page, Some(one_match()));
    }

    search.navigate(true);
    assert_eq!(search.needed_page(), Some(2));
    assert!(search.reveal().is_none());
    assert_eq!(search.highlight(1).unwrap().0.current, Some(0));

    search.record(2, Some(one_match()));
    search.resolve();
    assert_eq!(search.reveal().unwrap().0, 2);
}
