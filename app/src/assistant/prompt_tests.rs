use std::collections::HashSet;

use super::prompt::{
    Action, ExplanationLevel, MAX_EXCERPT_BYTES, MAX_HISTORY_FIELD_BYTES, MAX_HISTORY_TURNS,
    PaperEvidence, Turn, build_findings_prompt, build_prompt,
};
use crate::paper::PaperId;

fn pages_for(
    pages: &[String],
    current_page: usize,
    level: ExplanationLevel,
    action: Action<'_>,
) -> (String, serde_json::Value) {
    let id = PaperId::new("2611.01234", 2.try_into().unwrap());
    let paper = PaperEvidence {
        id: &id,
        title: "Synthetic observations",
        current_page,
        pages,
    };

    let prompt = build_prompt(paper, level, action, &[]).unwrap();
    let input = serde_json::from_str(&prompt.input).unwrap();

    (prompt.instructions, input)
}

#[test]
fn retrieves_the_relevant_passage_after_a_long_preamble() {
    let mut pages = vec!["Generic material about observations.".to_owned(); 12];
    pages[10] = format!(
        "{}\nThe calibration rejects observations below the photon threshold.",
        "A long preamble. ".repeat(900)
    );

    let (_, input) = pages_for(
        &pages,
        3,
        ExplanationLevel::Intermediate,
        Action::Question("Which photon threshold does the calibration apply?"),
    );
    let excerpts = input["excerpts"].as_array().unwrap();

    assert_eq!(input["paper_version"], "2611.01234v2");
    assert_eq!(excerpts[0]["pdf_page"], 3);
    assert_eq!(excerpts[1]["pdf_page"], 11);
    assert!(
        excerpts[1]["text"]
            .as_str()
            .unwrap()
            .contains("photon threshold")
    );
}

#[test]
fn preserves_physical_page_numbers_and_reports_unavailable_requested_pages() {
    let pages = [
        "First page".to_owned(),
        String::new(),
        "Last page".to_owned(),
    ];

    let (_, input) = pages_for(
        &pages,
        2,
        ExplanationLevel::Novice,
        Action::Question("Compare page 2 with PDF p. 3 and page 99."),
    );
    let excerpts = input["excerpts"].as_array().unwrap();

    assert_eq!(input["current_pdf_page"], 2);
    assert_eq!(input["current_page_has_text"], false);
    assert_eq!(
        input["unavailable_requested_pages"],
        serde_json::json!([2, 99])
    );
    assert_eq!(excerpts[0]["pdf_page"], 3);
    assert_eq!(excerpts[1]["pdf_page"], 1);
}

#[test]
fn bounds_large_unicode_excerpts() {
    let pages = vec!["λ".repeat(30_000); 20];

    let (_, input) = pages_for(&pages, 10, ExplanationLevel::Advanced, Action::Explain);
    let excerpts = input["excerpts"].as_array().unwrap();

    assert!(excerpts.len() <= 6);
    for excerpt in excerpts {
        let text = excerpt["text"].as_str().unwrap();
        assert!(!text.is_empty());
        assert!(text.len() <= 2_400);
    }
}

#[test]
fn explanation_skills_supply_five_distinct_teaching_tasks() {
    let pages = ["Measured photon counts".to_owned()];
    let markers = [
        (ExplanationLevel::Beginner, "everyday question"),
        (ExplanationLevel::Novice, "worked example"),
        (
            ExplanationLevel::Intermediate,
            "method, evidence, and assumptions",
        ),
        (ExplanationLevel::Advanced, "design choices"),
        (ExplanationLevel::Expert, "alternative interpretations"),
    ];
    let mut instructions_seen = HashSet::new();

    for (level, marker) in markers {
        let (instructions, input) = pages_for(&pages, 1, level, Action::Explain);

        let heading = format!("# {}", level.label());
        assert!(
            instructions.lines().any(|line| line == heading),
            "{heading}"
        );
        assert!(instructions.contains(marker), "skill for {}", level.label());
        assert!(instructions.contains("physical PDF"));
        assert!(instructions.contains("current page's main point"));
        assert!(instructions.contains("narrow terminal pane"));
        assert_eq!(input["task"], "explain_current_page");
        assert!(instructions_seen.insert(instructions));
    }
}

#[test]
fn explanations_and_questions_share_narrow_pane_guidance() {
    let pages = ["Measured photon counts".to_owned()];

    for action in [Action::Explain, Action::Question("What was measured?")] {
        let (instructions, _) = pages_for(&pages, 1, ExplanationLevel::Intermediate, action);

        assert!(instructions.contains("only in each passage's pages array"));
        assert!(instructions.contains("bare lists like [2, 4, 6]"));
        assert!(instructions.contains("one short sentence"));
        assert!(instructions.contains("simple question, stop there"));
        assert!(instructions.contains("one or two short sentences"));
        assert!(instructions.contains("descriptive ## headings"));
        assert!(instructions.contains("numbered steps"));
        assert!(instructions.contains("bullets"));
        assert!(instructions.contains("Never bold a whole sentence"));
        assert!(instructions.contains("same pages in one passage"));
        assert!(instructions.contains("when the supporting pages change"));
    }
}

#[test]
fn quick_findings_quote_wrapped_results_with_physical_pages() {
    let papers =
        crate::arxiv::parse_feed(include_str!("../../tests/fixtures/arxiv/papers.xml")).unwrap();
    let pages = [
        "Background.".to_owned(),
        String::new(),
        "Results showed star formation rates\nwere 18% higher in pairs.".to_owned(),
        "Methods.".to_owned(),
        "Appendix.".to_owned(),
    ];
    let prepared = build_findings_prompt(&papers[0], &pages).unwrap();
    let quote = prepared.quote.unwrap();

    assert_eq!(
        quote,
        "Results showed star formation rates were 18% higher in pairs."
    );
    assert_eq!(prepared.prompt.supplied_pages.len(), 3);
    assert!(prepared.prompt.supplied_pages.contains(&3));

    let instructions = prepared.prompt.instructions;
    assert!(!instructions.contains("narrow terminal pane"));
    assert!(instructions.contains("everyday language"));
    assert!(instructions.contains("what the researchers wanted"));
    assert!(instructions.contains("main finding"));
    assert!(instructions.contains("why that result matters"));
}

#[test]
fn quick_findings_skip_incomplete_or_spoofed_quotes() {
    let mut papers =
        crate::arxiv::parse_feed(include_str!("../../tests/fixtures/arxiv/papers.xml")).unwrap();
    let paper = &mut papers[0];
    for summary in [
        "We find a signal [PDF p. 7].",
        "We find no association unless",
    ] {
        paper.summary = summary.to_owned();
        assert!(build_findings_prompt(paper, &[]).unwrap().quote.is_none());
    }
}

#[test]
fn large_pastes_report_missing_pages_once_in_request_order() {
    use std::fmt::Write;

    let mut question = String::new();
    for page in (2..=10_000).rev() {
        write!(question, "p {page} page {page} ").unwrap();
    }

    let (_, input) = pages_for(
        &["First page".to_owned()],
        1,
        ExplanationLevel::Novice,
        Action::Question(&question),
    );

    let expected: Vec<_> = (2..=10_000).rev().collect();
    assert_eq!(
        input["unavailable_requested_pages"],
        serde_json::json!(expected)
    );
}

#[test]
fn explicit_page_lists_and_ranges_win_over_nearby_keyword_matches() {
    let mut pages = vec!["Results on calibration.".to_owned(); 24];
    pages[16].clear();
    for page in [14, 16, 18, 21, 23, 24] {
        pages[page - 1] = format!("Observation on sheet {page}.");
    }

    let (_, input) = pages_for(
        &pages,
        1,
        ExplanationLevel::Advanced,
        Action::Question(
            "Compare calibration results on pp. 16–18, 23 and 21 with pages 14, 24 and 28.",
        ),
    );
    let supplied: Vec<_> = input["excerpts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|excerpt| excerpt["pdf_page"].as_u64().unwrap())
        .collect();

    assert_eq!(supplied, [16, 18, 23, 21, 14, 24]);
    assert_eq!(
        input["unavailable_requested_pages"],
        serde_json::json!([17, 28])
    );
    assert_eq!(input["current_pdf_page"], 1);
}

#[test]
fn page_ranges_are_bounded_and_do_not_promote_unrelated_measurements() {
    let pages = vec!["Repeated header".to_owned(); 16];
    let question = format!(
        "Pages 9-{} and p. 9. A p < 0.05 result cost $300.",
        usize::MAX
    );

    let (_, input) = pages_for(
        &pages,
        2,
        ExplanationLevel::Intermediate,
        Action::Question(&question),
    );

    let excerpts = input["excerpts"].as_array().unwrap();
    assert_eq!(excerpts.len(), 6);
    assert_eq!(excerpts[0]["pdf_page"], 9);
    assert_eq!(excerpts[5]["pdf_page"], 14);
    assert_eq!(
        input["unavailable_requested_pages"],
        serde_json::json!([usize::MAX])
    );
    assert_eq!(
        input["omitted_requested_pages"],
        serde_json::json!([15, 16])
    );
}

#[test]
fn a_question_about_the_previous_result_keeps_the_matching_part_of_its_page() {
    let id = PaperId::new("2611.01234", 2.try_into().unwrap());
    let mut pages = vec!["An unrelated introduction.".to_owned(); 20];
    pages[18] = format!(
        "{}The vortex threshold was 17 K.",
        "Background. ".repeat(450)
    );
    let paper = PaperEvidence {
        id: &id,
        title: "Vortex measurements",
        current_page: 1,
        pages: &pages,
    };
    let previous = Turn {
        question: "What was the vortex threshold?".to_owned(),
        answer: "17 K.\n[PDF p. 19]".to_owned(),
        cited_pages: vec![19],
    };

    let prompt = build_prompt(
        paper,
        ExplanationLevel::Novice,
        Action::Question("Why is that?"),
        &[previous],
    )
    .unwrap();

    let input: serde_json::Value = serde_json::from_str(&prompt.input).unwrap();
    let last_source = input["excerpts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|excerpt| excerpt["pdf_page"] == 19)
        .unwrap();

    assert!(last_source["text"].as_str().unwrap().contains("17 K"));
}

#[test]
fn page_references_ignore_p_values_units_and_unrelated_numbers() {
    let pages = vec!["Methods".to_owned(); 20];
    let (_, input) = pages_for(
        &pages,
        1,
        ExplanationLevel::Expert,
        Action::Question("See p.17, [PDF p. 14] and page 16. n = 19, p < 0.01, p 0.5, p 20ms."),
    );

    let excerpts = input["excerpts"].as_array().unwrap();
    assert_eq!(excerpts[0]["pdf_page"], 17);
    assert_eq!(excerpts[1]["pdf_page"], 14);
    assert_eq!(excerpts[2]["pdf_page"], 16);
    assert_eq!(excerpts[3]["pdf_page"], 1);
    assert_eq!(input["unavailable_requested_pages"], serde_json::json!([]));
}

#[test]
fn history_is_limited_to_recent_complete_turns_at_utf8_boundaries() {
    let id = PaperId::new("2611.01234", 2.try_into().unwrap());
    let pages = ["A physical page.".to_owned()];
    let paper = PaperEvidence {
        id: &id,
        title: "History limits",
        current_page: 1,
        pages: &pages,
    };
    let history: Vec<_> = (1..=100)
        .map(|turn| Turn {
            question: format!("Request {turn} {}", "界".repeat(600)),
            answer: format!("Answer {turn} {}", "λ".repeat(800)),
            cited_pages: vec![1],
        })
        .collect();
    let prompt = build_prompt(
        paper,
        ExplanationLevel::Expert,
        Action::Question("What changed?"),
        &history,
    )
    .unwrap();

    let input: serde_json::Value = serde_json::from_str(&prompt.input).unwrap();
    let dialogue = input["earlier_dialogue"].as_array().unwrap();
    let first = history.len() - MAX_HISTORY_TURNS;
    assert_eq!(dialogue.len(), MAX_HISTORY_TURNS);

    for (entry, turn) in dialogue.iter().zip(&history[first..]) {
        for (field, source) in [("question", &turn.question), ("answer", &turn.answer)] {
            let sent = entry[field].as_str().unwrap();
            assert_eq!(
                sent,
                &source[..source.floor_char_boundary(MAX_HISTORY_FIELD_BYTES)]
            );
        }
    }
}

#[test]
fn an_excerpt_can_span_a_window_boundary_without_cutting_off_the_result() {
    let pages = [format!(
        "{} photon threshold was 17 K. {}",
        "x".repeat(MAX_EXCERPT_BYTES - " photon ".len()),
        "background ".repeat(320)
    )];

    let (_, input) = pages_for(
        &pages,
        1,
        ExplanationLevel::Expert,
        Action::Question("What photon threshold was used?"),
    );
    let excerpt = input["excerpts"][0]["text"].as_str().unwrap();

    assert!(excerpt.contains("photon threshold was 17 K."));
    assert!(excerpt.len() <= MAX_EXCERPT_BYTES);
}

#[test]
fn numbered_page_labels_keep_hashes_colons_and_range_endpoints() {
    let pages = vec!["Generic text".to_owned(); 20];
    let (_, input) = pages_for(
        &pages,
        1,
        ExplanationLevel::Novice,
        Action::Question("Read page #17, page: 9, pp. #12–#13 and page #99. See p. #99."),
    );

    let excerpts = input["excerpts"].as_array().unwrap();
    assert_eq!(excerpts[0]["pdf_page"], 17);
    assert_eq!(excerpts[1]["pdf_page"], 9);
    assert_eq!(excerpts[2]["pdf_page"], 12);
    assert_eq!(excerpts[3]["pdf_page"], 13);
    assert_eq!(
        input["unavailable_requested_pages"],
        serde_json::json!([99])
    );
}
