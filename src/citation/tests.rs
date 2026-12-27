mod zotero;

use super::*;
use crate::paper::Publication;
use time::OffsetDateTime;

fn article() -> Paper {
    let publication = Publication {
        doi: Some("https://doi.org/10.1234/snow".into()),
        venue: Some("Alpine Studies".into()),
        volume: Some("12".into()),
        issue: Some("3".into()),
        first_page: Some("41".into()),
        last_page: Some("55".into()),
        ..Publication::default()
    };

    Paper {
        id: PaperId::openalex("W123", &"a".repeat(64)).unwrap(),
        title: "Snowmelt timing in high basins".into(),
        authors: vec!["Lin Chen".into(), "Maya Rao".into()],
        summary: String::new(),
        categories: Vec::new(),
        pdf_url: String::new(),
        pdf_check_failed: false,
        published_at: Some(OffsetDateTime::UNIX_EPOCH.replace_year(2022).unwrap()),
        publication: Some(Box::new(publication)),
    }
}

#[test]
fn repository_exports_keep_publication_dates_separate_from_archive_dates() {
    let mut paper = article();
    paper.id = PaperId::record("USGS-sir20165084").unwrap();
    paper.publication = Some(Box::new(Publication {
        venue: Some("USGS Scientific Investigations Report".into()),
        journal_year: Some(2016),
        ..Publication::default()
    }));

    let ris = format_ris(&[&paper]);
    assert!(ris.contains("PY  - 2016\n"), "{ris}");
    assert!(!ris.contains("DA  - 2022/"), "{ris}");
    assert!(ris.contains("TY  - RPRT"), "{ris}");
    assert!(ris.contains("UR  - https://pubs.usgs.gov/publication/sir20165084"));

    let bib = format_set(&[&paper], CitationStyle::Bibtex);
    assert!(bib.starts_with("@techreport{"), "{bib}");
    assert!(bib.contains("year = {2016}"));
    assert!(!bib.contains("journal = "));
}

#[test]
fn a_psyarxiv_preprint_never_borrows_an_arxiv_identifier() {
    let mut paper = article();
    paper.id =
        PaperId::repository("PSY-wsyz4", std::num::NonZeroU32::new(2), &"a".repeat(64)).unwrap();
    paper.publication = None;
    for style in CitationStyle::ALL {
        let text = format_set(&[&paper], style);
        assert!(text.contains("PsyArXiv"), "{style:?} {text}");
        assert!(!text.contains("arXiv:"), "{style:?} {text}");
        assert!(text.contains("/preprint/wsyz4/v2.pdf"), "{style:?} {text}");
    }
}

#[test]
fn article_matches_plain_text_examples_without_a_pdf() {
    let paper = article();
    assert_eq!(short_label(&paper), "Chen & Rao, 2022");
    assert!(missing_fields(&paper).is_empty());
    assert_eq!(
        format_set(&[&paper], CitationStyle::Apa7),
        "Chen, L., & Rao, M. (2022). Snowmelt timing in high basins. Alpine Studies, 12(3), 41–55. https://doi.org/10.1234/snow"
    );
    assert_eq!(
        format_set(&[&paper], CitationStyle::Ieee),
        "[1] L. Chen and M. Rao, “Snowmelt timing in high basins,” Alpine Studies, vol. 12, no. 3, pp. 41–55, 2022, doi: 10.1234/snow."
    );
    assert_eq!(
        format_set(&[&paper], CitationStyle::Chicago),
        "Chen, Lin, and Maya Rao. 2022. “Snowmelt Timing in High Basins.” Alpine Studies 12 (3): 41–55. https://doi.org/10.1234/snow"
    );

    let bib = format_set(&[&paper], CitationStyle::Bibtex);
    assert!(bib.starts_with("@article{chen2022snowmelt,"));
    assert!(bib.contains("author = {Chen, Lin and Rao, Maya}"));
    assert!(bib.contains("pages = {41--55}"));
    assert!(bib.contains("doi = {10.1234/snow}"));
}

fn six_author_article_without_issue() -> Paper {
    let mut paper = article();
    paper.authors = vec![
        "Lin Chen".into(),
        "Maya Rao".into(),
        "Ari Bell".into(),
        "Eva Park".into(),
        "Luis Diaz".into(),
        "Noor Ali".into(),
    ];
    paper.publication.as_mut().unwrap().issue = None;
    paper
}

#[test]
fn ieee_lists_six_authors_then_only_the_first_on_a_single_page_article() {
    let mut paper = six_author_article_without_issue();
    paper.publication.as_mut().unwrap().last_page = None;

    assert_eq!(
        format_set(&[&paper], CitationStyle::Ieee),
        concat!(
            "[1] L. Chen, M. Rao, A. Bell, E. Park, L. Diaz, and N. Ali, ",
            "“Snowmelt timing in high basins,” Alpine Studies, vol. 12, p. 41, 2022, doi: 10.1234/snow."
        )
    );

    paper.authors.push("Tom Reed".into());
    assert_eq!(
        format_set(&[&paper], CitationStyle::Ieee),
        concat!(
            "[1] L. Chen et al., “Snowmelt timing in high basins,” ",
            "Alpine Studies, vol. 12, p. 41, 2022, doi: 10.1234/snow."
        )
    );
}

#[test]
fn chicago_lists_six_authors_then_only_the_first_three_without_an_issue() {
    let mut paper = six_author_article_without_issue();

    assert_eq!(
        format_set(&[&paper], CitationStyle::Chicago),
        concat!(
            "Chen, Lin, Maya Rao, Ari Bell, Eva Park, Luis Diaz, and Noor Ali. 2022. ",
            "“Snowmelt Timing in High Basins.” Alpine Studies 12: 41–55. https://doi.org/10.1234/snow"
        )
    );

    paper.authors.push("Tom Reed".into());
    assert_eq!(
        format_set(&[&paper], CitationStyle::Chicago),
        concat!(
            "Chen, Lin, Maya Rao, Ari Bell, et al. 2022. ",
            "“Snowmelt Timing in High Basins.” Alpine Studies 12: 41–55. https://doi.org/10.1234/snow"
        )
    );
}

#[test]
fn apa_lists_twenty_authors_then_keeps_the_first_nineteen_and_last() {
    let mut paper = six_author_article_without_issue();
    paper.authors.extend([
        "Tom Reed".to_owned(),
        "Zoe Tran".to_owned(),
        "Sam Hill".to_owned(),
        "Iris Ray".to_owned(),
        "Omar Khan".to_owned(),
        "Sara Yang".to_owned(),
        "Lea King".to_owned(),
        "Ian Fox".to_owned(),
        "Yuki Ito".to_owned(),
        "Ana Silva".to_owned(),
        "Ben Wu".to_owned(),
        "Ada Moss".to_owned(),
        "Nina Das".to_owned(),
        "Theo Lane".to_owned(),
    ]);

    assert_eq!(
        format_set(&[&paper], CitationStyle::Apa7),
        concat!(
            "Chen, L., Rao, M., Bell, A., Park, E., Diaz, L., Ali, N., Reed, T., Tran, Z., Hill, S., ",
            "Ray, I., Khan, O., Yang, S., King, L., Fox, I., Ito, Y., Silva, A., Wu, B., Moss, A., ",
            "Das, N., & Lane, T. (2022). Snowmelt timing in high basins. ",
            "Alpine Studies, 12, 41–55. https://doi.org/10.1234/snow"
        )
    );

    paper.authors.push("Mary Scott".into());
    assert_eq!(
        format_set(&[&paper], CitationStyle::Apa7),
        concat!(
            "Chen, L., Rao, M., Bell, A., Park, E., Diaz, L., Ali, N., Reed, T., Tran, Z., Hill, S., ",
            "Ray, I., Khan, O., Yang, S., King, L., Fox, I., Ito, Y., Silva, A., Wu, B., Moss, A., ",
            "Das, N., … Scott, M. (2022). Snowmelt timing in high basins. ",
            "Alpine Studies, 12, 41–55. https://doi.org/10.1234/snow"
        )
    );
}

#[test]
fn distinguish_editions_without_substituting_journal_metadata() {
    let mut first = article();
    first.id = PaperId::new("2501.12345", 1.try_into().unwrap());
    let mut second = first.clone();
    second.id = PaperId::new("2501.12345", 2.try_into().unwrap());
    let papers = [&second, &first, &second];

    for style in CitationStyle::ALL {
        let text = format_set(&papers, style);
        assert_eq!(text.split("\n\n").count(), 2);
        assert!(text.find("2501.12345v2").unwrap() < text.find("2501.12345v1").unwrap());
        assert!(!text.contains("10.1234"));
        assert!(!text.contains("Alpine Studies"));
    }

    let bib = format_set(&papers, CitationStyle::Bibtex);
    assert!(bib.starts_with("@misc{chen2022snowmelt-b,"));
    assert!(bib.contains("@misc{chen2022snowmelt-a,"));
    assert!(format_set(&papers, CitationStyle::Apa7).contains("(2022b)"));
    assert!(format_set(&papers, CitationStyle::Ieee).contains("[2]"));
    assert_eq!(suffix(26), "aa");
}

#[test]
fn preserve_literals_particles_unicode_and_escape_tex() {
    let mut paper = article();
    paper.authors = vec![
        "Lin van der Meer".into(),
        "Science & Art Group".into(),
        "张伟".into(),
    ];
    paper.title = "α {x}\\y_#%$~^\n".into();
    paper.publication.as_mut().unwrap().venue = Some("Proceedings of TUI".into());

    let bib = format_set(&[&paper], CitationStyle::Bibtex);
    assert!(bib.starts_with("@inproceedings{"));
    assert!(bib.contains(r"van der Meer, Lin and {Science \& Art Group} and {张伟}"));
    assert!(bib.contains(r"α \{x\}\textbackslash{}y\_\#\%\$\textasciitilde{}\textasciicircum{}"));
    assert!(bib.contains("booktitle = {Proceedings of TUI}"));
    assert_eq!(short_label(&paper), "van der Meer et al., 2022");
}

#[test]
fn missing_values_are_flagged_and_never_invented() {
    let mut paper = article();
    paper.id = PaperId::europe_pmc("PMC10", 2.try_into().unwrap(), &"b".repeat(64)).unwrap();
    paper.authors.clear();
    paper.publication = None;
    paper.published_at = None;
    assert_eq!(short_label(&paper), "Snowmelt timing in high basins, n.d.");
    paper.title.clear();
    assert_eq!(
        missing_fields(&paper),
        ["title", "author details", "year", "venue"]
    );

    for style in CitationStyle::ALL {
        assert!(format_set(&[], style).is_empty());
        let text = format_set(&[&paper], style);
        assert!(text.contains("PMC10.2"));
        assert!(!text.contains("year ="));
    }
}

#[test]
fn malformed_metadata_cannot_break_an_entry_or_expose_a_pdf_url() {
    let mut paper = article();
    paper.title = "Unmatched } and { { in DNA\nwith eLife".into();
    paper.pdf_url = "https://example.org/private?token=secret".into();
    let publication = paper.publication.as_mut().unwrap();
    publication.doi = Some("DOI: 10.1234/x#section?".into());
    publication.last_page = publication.first_page.clone();

    let bib = format_set(&[&paper], CitationStyle::Bibtex);
    assert_eq!(bib.matches('{').count(), bib.matches('}').count());
    assert!(bib.contains("pages = {41}"));
    assert!(!bib.contains("secret"));

    let chicago = format_set(&[&paper], CitationStyle::Chicago);
    assert!(chicago.contains("in DNA with eLife"));
    assert!(chicago.ends_with("https://doi.org/10.1234/x%23section%3F"));

    paper.publication.as_mut().unwrap().doi = Some("not a DOI".into());
    let ieee = format_set(&[&paper], CitationStyle::Ieee);
    assert!(ieee.contains("p. 41,"));
    assert!(ieee.ends_with("https://openalex.org/W123"));
}

#[test]
fn large_sets_number_in_input_order_and_disambiguate_independently_of_order() {
    let papers: Vec<_> = (1..=28)
        .map(|version: u32| {
            let mut paper = article();
            paper.id = PaperId::new("2601.00300", version.try_into().unwrap());
            paper.published_at = None;
            paper
        })
        .collect();
    let mut refs = papers.iter().collect::<Vec<_>>();
    let bib = format_set(&refs, CitationStyle::Bibtex);
    let keys: HashSet<_> = bib
        .split("\n\n")
        .map(|entry| entry.lines().next().unwrap())
        .collect();
    assert_eq!(keys.len(), 28);
    refs.reverse();
    let reversed = format_set(&refs, CitationStyle::Bibtex);
    assert_eq!(bib.split("\n\n").next(), reversed.rsplit("\n\n").next());

    let apa = format_set(&refs, CitationStyle::Apa7);
    assert!(apa.starts_with("Chen, L., & Rao, M. (n.d.-ab)."));
    let ieee = format_set(&refs, CitationStyle::Ieee);
    assert!(ieee.starts_with("[1] L. Chen"));
    assert!(ieee.contains("[28] L. Chen"));
}

#[test]
fn europe_pmc_author_strings_preserve_family_names_and_initials() {
    let mut paper = article();
    paper.id = PaperId::europe_pmc("PMC10", 2.try_into().unwrap(), &"b".repeat(64)).unwrap();
    paper.authors = vec!["Smith JA".into(), "Lee B.".into()];
    assert_eq!(short_label(&paper), "Smith & Lee, 2022");
    assert!(format_set(&[&paper], CitationStyle::Apa7).starts_with("Smith, J. A., & Lee, B."));
    assert!(format_set(&[&paper], CitationStyle::Ieee).starts_with("[1] J. A. Smith and B. Lee"));
    assert!(format_set(&[&paper], CitationStyle::Bibtex).contains("{Smith, J. A. and Lee, B.}"));

    paper.authors = vec!["Lin Chen".into()];
    assert_eq!(short_label(&paper), "Chen, 2022");
}

#[test]
fn europe_pmc_distinguishes_roman_initials_from_suffixes_in_any_position() {
    let mut paper = article();
    paper.id = PaperId::europe_pmc("PMC10", 2.try_into().unwrap(), &"b".repeat(64)).unwrap();

    for (name, expected) in [
        ("Ivanov II", "Ivanov, I. I."),
        ("de Silva IV", "de Silva, I. V."),
        ("Smith JA III", "Smith, III, J. A."),
    ] {
        paper.authors = vec![name.into(), "Lee B.".into()];
        let bib = format_set(&[&paper], CitationStyle::Bibtex);
        assert!(bib.contains(&format!("{{{expected} and Lee, B.}}")));
        assert!(missing_fields(&paper).is_empty());

        paper.authors = vec!["Lee B".into(), format!("{name}.")];
        let bib = format_set(&[&paper], CitationStyle::Bibtex);
        assert!(bib.contains(&format!("{{Lee, B. and {expected}}}")));
        assert!(missing_fields(&paper).is_empty());
    }
}

#[test]
fn openalex_display_fallback_does_not_become_a_title() {
    let mut paper = article();
    paper.title = paper.id.label();
    assert_eq!(missing_fields(&paper), ["title"]);
    let bib = format_set(&[&paper], CitationStyle::Bibtex);
    assert!(!bib.contains("title ="));
    assert!(bib.contains("https://openalex.org/W123"));
    for style in CitationStyle::ALL {
        assert!(!format_set(&[&paper], style).contains(&paper.title));
    }
}

#[test]
fn generational_suffixes_are_separate_from_the_family_name() {
    let mut paper = article();
    paper.authors = vec!["René Smith Jr.".into(), "Élodie García".into()];

    assert_eq!(short_label(&paper), "Smith & García, 2022");
    let apa = format_set(&[&paper], CitationStyle::Apa7);
    assert!(apa.starts_with("Smith, R., Jr., & García, É."));
    let ieee = format_set(&[&paper], CitationStyle::Ieee);
    assert!(ieee.starts_with("[1] R. Smith Jr. and É. García"));
    let chicago = format_set(&[&paper], CitationStyle::Chicago);
    assert!(chicago.starts_with("Smith, René, Jr., and Élodie García."));
    let bib = format_set(&[&paper], CitationStyle::Bibtex);
    assert!(bib.contains("{Smith, Jr., René and García, Élodie}"));

    for name in ["René Smith, Jr.", "Smith, René, Jr.", "Smith, Jr., René"] {
        paper.authors[0] = name.into();
        assert_eq!(format_set(&[&paper], CitationStyle::Bibtex), bib);
    }

    paper.authors[0] = "René de la Cruz III".into();
    assert_eq!(short_label(&paper), "de la Cruz & García, 2022");
}

#[test]
fn chicago_capitalizes_unicode_words_and_preserves_scientific_case() {
    let mut paper = article();
    paper.title = "élan and inertia in Öresund: à propos of mRNA".into();
    let chicago = format_set(&[&paper], CitationStyle::Chicago);
    assert!(chicago.contains("“Élan and Inertia in Öresund: À Propos of mRNA.”"));
    assert!(format_set(&[&paper], CitationStyle::Bibtex).contains(&paper.title));
}

#[test]
fn records_without_pdfs_cite_their_source_and_keep_the_arxiv_version() {
    let mut paper = article();
    paper.publication = None;
    for (key, url) in [
        ("W42", "https://openalex.org/W42"),
        ("MED42", "https://europepmc.org/article/MED/42"),
        ("PMC42", "https://europepmc.org/article/PMC/PMC42"),
    ] {
        paper.id = PaperId::record(key).unwrap();
        for style in CitationStyle::ALL {
            let citation = format_set(&[&paper], style);
            assert!(citation.contains(url), "{citation}");
        }
    }

    paper.id = PaperId::ArxivRecord {
        submission: "2501.12345".into(),
        version: 2.try_into().unwrap(),
    };
    let bib = format_set(&[&paper], CitationStyle::Bibtex);
    assert!(bib.contains("eprint = {2501.12345v2}"), "{bib}");
    assert!(bib.contains("https://arxiv.org/abs/2501.12345v2"), "{bib}");
}

#[test]
fn bibtex_keeps_suffixes_and_literal_organizations_distinct_and_escapes_doi_text() {
    let mut paper = article();
    paper.authors = vec![
        "René de la Cruz III".into(),
        "Arts and Sciences Group".into(),
    ];
    let publication = paper.publication.as_mut().unwrap();
    publication.doi = Some("doi:10.1234/a_b#c?d=1&e%20f".into());

    let bib = format_set(&[&paper], CitationStyle::Bibtex);
    assert!(bib.contains("  author = {de la Cruz, III, René and {Arts and Sciences Group}},\n"));
    assert!(bib.contains("  doi = {10.1234/a\\_b\\#c?d=1\\&e\\%20f},\n"));
    assert!(bib.ends_with("  url = {https://openalex.org/W123}\n}"));
}

#[test]
fn bibtex_keeps_field_and_entry_delimiters_in_venue_text() {
    let mut paper = article();
    let publication = paper.publication.as_mut().unwrap();
    publication.venue = Some("Studies },\nyear = {1900}}\n@misc{fake,".into());

    let bib = format_set(&[&paper], CitationStyle::Bibtex);
    assert!(bib.contains("  year = {2022},\n  journal = {Studies "));
    assert!(bib.contains("1900"));
    assert!(bib.contains("fake,},\n  volume = {12},"));
    assert!(!bib.contains("Studies }"));
    assert!(!bib.contains("1900}}"));
    assert!(!bib.contains("year = {1900}"));
    assert!(!bib.contains("@misc{"));
}

#[test]
fn bibtex_undated_unicode_editions_keep_their_keys_when_reordered() {
    let edition = |version: u32| {
        let mut paper = article();
        paper.id = PaperId::new("2501.12345", version.try_into().unwrap());
        paper.title = "雪解け".into();
        paper.authors = vec!["张伟".into()];
        paper.published_at = None;
        paper
    };
    let first = edition(1);
    let second = edition(2);
    let third = edition(3);

    let entry = |key: &str, id: &str| {
        "@misc{KEY,
  author = {{张伟}},
  title = {{雪解け}},
  archivePrefix = {arXiv},
  eprinttype = {arXiv},
  eprint = {ID},
  url = {https://arxiv.org/abs/ID}
}"
        .replace("KEY", key)
        .replace("ID", id)
    };
    let a = entry("nd-a", "2501.12345v1");
    let b = entry("nd-b", "2501.12345v2");
    let c = entry("nd-c", "2501.12345v3");

    let original = format_set(&[&third, &first, &second, &first], CitationStyle::Bibtex);
    let reordered = format_set(&[&second, &third, &first], CitationStyle::Bibtex);
    assert_eq!(original, format!("{c}\n\n{a}\n\n{b}"));
    assert_eq!(reordered, format!("{b}\n\n{c}\n\n{a}"));
}

#[test]
fn other_record_namespaces_keep_their_titles_and_display_names() {
    let mut paper = article();
    paper.authors = vec!["Jane Smith".into(), "Jane IV".into()];
    let version = std::num::NonZeroU32::MIN;
    assert!(PaperId::record("PPR42").is_none());

    for id in [
        PaperId::new("2501.01234", version),
        PaperId::ArxivRecord {
            submission: "2501.01234".into(),
            version,
        },
        PaperId::Record {
            record_id: "PPR42".into(),
        },
    ] {
        paper.id = id;
        paper.title = paper.id.label();
        let record = Record::new(&paper);
        assert_eq!(record.title, paper.title);
        assert_eq!(record.authors[0].family, "Smith");
        assert_eq!(record.authors[1].family, "Jane");
    }
}

#[test]
fn ris_matches_zotero_fields_and_keeps_records_separate() {
    let mut first = article();
    first.id = PaperId::record("W123").unwrap();
    first.title = "Érosion 雪".into();
    first.authors = vec!["Zoë García".into(), "水 Team".into(), "Chen, Lin".into()];
    first.pdf_url = "https://example.org/study.pdf".into();

    let mut second = article();
    second.id = PaperId::record("PMC42").unwrap();
    second.authors = vec!["de Silva IV".into()];
    second.title = "Follow-up".into();
    second.published_at = None;
    second.publication = Some(Box::new(Publication {
        medline_id: Some("MED17".into()),
        ..Default::default()
    }));

    // Zotero's RIS translator splits AU at the first comma and reads T2 as
    // the journal title. Assert the actual interchange text independently.
    let output = format_ris(&[&first, &second]);
    assert_eq!(output, format_ris(&[&first, &second]));
    assert_eq!(
        output,
        "TY  - JOUR
TI  - Érosion 雪
AU  - García, Zoë
AU  - 水 Team
AU  - Chen, Lin
PY  - 2022
DA  - 2022/01/01
T2  - Alpine Studies
VL  - 12
IS  - 3
SP  - 41
EP  - 55
DO  - 10.1234/snow
ID  - W123
AN  - OpenAlex W123
UR  - https://openalex.org/W123
L1  - https://example.org/study.pdf
ER  -
TY  - GEN
TI  - Follow-up
AU  - de Silva, I. V.
ID  - PMC42
AN  - Europe PMC PMC42 (MED17)
UR  - https://europepmc.org/article/PMC/PMC42
ER  -
"
    );
}

#[test]
fn ris_omits_placeholders_and_private_links_and_contains_multiline_fields() {
    let mut paper = article();
    paper.id = PaperId::record("W71").unwrap();
    paper.title = paper.id.label();
    paper.summary = "First\r\nER  -\nTY  - BOOK\u{2028}AU  - Fake".into();
    paper.authors = vec!["Research Group\rER  -".into()];
    let publication = paper.publication.as_mut().unwrap();
    publication.first_page = Some("17\u{85}TY  - JOUR".into());
    publication.doi = Some("invalid".into());
    publication.venue = Some("Proceedings of Ice\nUR  - injected".into());

    for link in [
        "/tmp/private.pdf",
        "file:///tmp/private.pdf",
        "https://example.org/private?token=secret",
        "https://example.org/private\nTY  - JOUR",
    ] {
        paper.pdf_url = link.into();
        let output = format_ris(&[&paper]);
        let tags: Vec<_> = output
            .lines()
            .map(|line| line.split_once("  -").unwrap().0)
            .collect();
        assert_eq!(
            tags,
            [
                "TY", "AU", "AB", "PY", "DA", "T2", "VL", "IS", "SP", "EP", "ID", "AN", "UR", "ER"
            ]
        );
        assert!(output.starts_with("TY  - CONF\n"));
        assert!(output.contains("AB  - First ER - TY - BOOK AU - Fake\n"));
        assert!(!output.contains("private"));
    }
}
