use super::*;

#[test]
fn titles_and_venues_keep_nested_and_empty_brace_pairs() {
    let mut paper = article();
    paper.title = r"Literal \{x\}".into();
    let publication = paper.publication.as_mut().unwrap();
    publication.venue = Some("Proceedings of {a{b}c} {}".into());

    let bib = format_set(&[&paper], CitationStyle::Bibtex);
    assert!(bib.contains(r"title = {{Literal \textbackslash{}\{x\textbackslash{}\}}},"));
    assert!(bib.contains(r"booktitle = {Proceedings of \{a\{b\}c\} \{\}},"));
    assert!(!bib.contains("eprinttype"));
}

#[test]
fn unmatched_braces_cannot_close_a_journal_or_start_an_entry() {
    let mut paper = article();
    let publication = paper.publication.as_mut().unwrap();
    publication.venue = Some("Studies },\nyear = {1900}}\n@misc{fake,".into());

    let bib = format_set(&[&paper], CitationStyle::Bibtex);
    let venue =
        r"Studies \textbraceright{}, year = \{1900\}\textbraceright{} @misc\textbraceleft{}fake,";
    assert!(bib.contains(&format!("  journal = {{{venue}}},\n  volume = {{12}},")));
}

#[test]
fn zotero_receives_the_versioned_arxiv_identifier() {
    let mut paper = article();
    paper.id = PaperId::new("2501.12345", 3.try_into().unwrap());

    let bib = format_set(&[&paper], CitationStyle::Bibtex);
    let fields = "  archivePrefix = {arXiv},
  eprinttype = {arXiv},
  eprint = {2501.12345v3},
  url = {https://arxiv.org/abs/2501.12345v3}";
    assert!(bib.contains(fields));
}
