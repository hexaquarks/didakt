use std::{
    collections::{HashMap, HashSet},
    num::{NonZeroU32, NonZeroUsize},
    ops::Range,
};

use percent_encoding::{AsciiSet, CONTROLS, percent_decode_str, utf8_percent_encode};
use pulldown_cmark::{Event, Parser, Tag, TagEnd};

use crate::arxiv::valid_arxiv_id;
use crate::markdown;
use crate::paper::PaperId;

const REPOSITORY_PREFIX: &str = "didakt://repository/";
const EUROPE_PMC_PREFIX: &str = "didakt://europe-pmc/";
const DOAJ_PREFIX: &str = "didakt://doaj/";
const OPENALEX_PREFIX: &str = "didakt://openalex/";
const ZOTERO_PREFIX: &str = "didakt://zotero/";
const SOURCE_PREFIX: &str = "didakt://arxiv/";
const PAGE_QUERY_PREFIX: &str = "?p=";
// A validated identifier needs only its legacy archive slash escaped.
const ID_PATH_ENCODING: &AsciiSet = &CONTROLS.add(b'/');

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(super) struct SourceLink {
    paper_id: PaperId,
    page: Option<NonZeroUsize>,
}

impl SourceLink {
    pub(super) fn new(paper_id: PaperId, page: Option<NonZeroUsize>) -> Option<Self> {
        if !paper_id.has_pdf() {
            return None;
        }

        if paper_id.version().is_some() && !valid_arxiv_id(paper_id.work_id()) {
            return None;
        }

        Some(Self { paper_id, page })
    }

    pub(super) fn paper_id(&self) -> &PaperId {
        &self.paper_id
    }

    pub(super) fn page(&self) -> Option<NonZeroUsize> {
        self.page
    }

    pub(super) fn markdown_link(&self) -> String {
        let mut label = self.paper_id.label();
        if let Some(page) = self.page {
            label.push_str(&format!(", p. {page}"));
        }

        format!("[{label}]({})", self.destination())
    }

    pub(super) fn citation(&self, paper: &crate::paper::Paper) -> String {
        let label = crate::citation::short_label(paper);
        let mut escaped = Self::escape_label(&label);
        if let Some(page) = self.page {
            escaped.push_str(&format!(", p. {page}"));
        }
        format!("[{escaped}]({})", self.destination())
    }

    pub(super) fn quote(
        paper: &crate::paper::Paper,
        first: usize,
        last: usize,
        passage: &str,
    ) -> Option<String> {
        let source = Self::new(paper.id.clone(), Some(NonZeroUsize::new(first)?))?;
        let author = crate::citation::short_label(paper);
        let pages = if first == last {
            format!("PDF p. {first}")
        } else {
            format!("PDF pp. {first}–{last}")
        };
        let label = Self::escape_label(&format!("{author}, {}, {pages}", paper.id));
        let mut quote = String::new();
        for line in passage.lines() {
            quote.push_str("> ");
            Self::push_literal_line(&mut quote, line);
            quote.push('\n');
        }

        quote.push_str(&format!("\n[{label}]({})", source.destination()));
        Some(quote)
    }

    fn push_literal_line(quote: &mut String, line: &str) {
        let digits = line.bytes().take_while(u8::is_ascii_digit).count();
        for (index, character) in line.char_indices() {
            // Keep Markdown lists, headings and formatting literal without escaping
            // punctuation in ordinary prose. Escaped brackets would start TeX in Notes.
            let block_marker = index == 0 && matches!(character, '#' | '-' | '+' | '=');
            let list_marker = digits > 0 && index == digits && matches!(character, '.' | ')');
            let formatting = matches!(
                character,
                '\\' | '`' | '*' | '_' | '~' | '<' | '>' | '|' | '$'
            );
            if block_marker || list_marker || formatting {
                quote.push('\\');
            }

            match character {
                '[' => quote.push_str("&lbrack;"),
                ']' => quote.push_str("&rbrack;"),
                '&' => quote.push_str("&amp;"),
                ' ' if index == 0 => quote.push_str("&#32;"),
                '\t' if index == 0 => quote.push_str("&Tab;"),
                _ => quote.push(character),
            }
        }
    }

    fn escape_label(label: &str) -> String {
        let text = label.split_whitespace().collect::<Vec<_>>().join(" ");
        let mut escaped = String::new();
        for character in text.chars() {
            if matches!(
                character,
                '\\' | '[' | ']' | '`' | '*' | '_' | '~' | '<' | '>' | '|'
            ) {
                escaped.push('\\');
            }
            escaped.push(character);
        }

        escaped
    }

    fn destination(&self) -> String {
        let mut destination = match &self.paper_id {
            PaperId::Zotero {
                zotero_id,
                pdf_digest: Some(digest),
            } => {
                format!("{ZOTERO_PREFIX}{zotero_id}/{digest}")
            }
            PaperId::ArxivRecord { .. } | PaperId::Record { .. } | PaperId::Zotero { .. } => {
                unreachable!("notebook sources require a PDF edition")
            }
            PaperId::Arxiv { arxiv_id, version } => {
                let encoded_id = utf8_percent_encode(arxiv_id, ID_PATH_ENCODING);
                format!("{SOURCE_PREFIX}{encoded_id}/v{version}")
            }
            PaperId::Repository {
                repository_id,
                version,
                pdf_digest,
            } => {
                let suffix = version.map_or_else(String::new, |v| format!(".{v}"));
                format!("{REPOSITORY_PREFIX}{repository_id}{suffix}/{pdf_digest}")
            }
            PaperId::EuropePmc {
                pmcid,
                version,
                pdf_digest,
            } => {
                format!("{EUROPE_PMC_PREFIX}{pmcid}.{version}/{pdf_digest}")
            }
            PaperId::Doaj {
                doaj_id,
                pdf_digest,
            } => {
                format!("{DOAJ_PREFIX}{doaj_id}/{pdf_digest}")
            }
            PaperId::OpenAlex {
                openalex_id,
                pdf_digest,
            } => {
                format!("{OPENALEX_PREFIX}{openalex_id}/{pdf_digest}")
            }
        };

        if let Some(page) = self.page {
            destination.push_str(&format!("{PAGE_QUERY_PREFIX}{page}"));
        }

        destination
    }

    pub(super) fn parse_destination(destination: &str) -> Option<Self> {
        let (edition, page) = match destination.split_once(PAGE_QUERY_PREFIX) {
            Some((edition, page)) => (edition, Some(page.parse::<NonZeroUsize>().ok()?)),
            None => (destination, None),
        };

        let id = if let Some(path) = edition.strip_prefix(EUROPE_PMC_PREFIX) {
            let (work, digest) = path.split_once('/')?;
            let (pmcid, version) = work.split_once('.')?;
            PaperId::europe_pmc(pmcid, version.parse().ok()?, digest)?
        } else if let Some(path) = edition.strip_prefix(REPOSITORY_PREFIX) {
            let (work, digest) = path.split_once('/')?;
            PaperId::repository_edition(work, digest)?
        } else if let Some(path) = edition.strip_prefix(ZOTERO_PREFIX) {
            let (work, digest) = path.split_once('/')?;
            PaperId::zotero(work, Some(digest))?
        } else if let Some(path) = edition.strip_prefix(DOAJ_PREFIX) {
            let (work, digest) = path.split_once('/')?;
            PaperId::doaj(work, digest)?
        } else if let Some(path) = edition.strip_prefix(OPENALEX_PREFIX) {
            let (work, digest) = path.split_once('/')?;
            PaperId::openalex(work, digest)?
        } else {
            let path = edition.strip_prefix(SOURCE_PREFIX)?;
            let (encoded_id, version) = path.rsplit_once("/v")?;
            let id = percent_decode_str(encoded_id).decode_utf8().ok()?;
            PaperId::new(id.as_ref(), version.parse::<NonZeroU32>().ok()?)
        };
        let source = Self::new(id, page)?;

        // Require the written form so URL normalization can't admit alternate paths or queries.
        if source.destination() != destination {
            return None;
        }

        Some(source)
    }
}

pub(super) fn extract(markdown: &str) -> Vec<SourceLink> {
    let mut seen = HashSet::new();
    links(markdown)
        .map(|(_, source)| source)
        .filter(|source| seen.insert(source.clone()))
        .collect()
}

pub(super) struct Citations {
    pub(super) entries: Vec<SourceLink>,
    pub(super) malformed: usize,
    pub(super) editions: usize,
}

impl Citations {
    pub(super) fn collect(markdown: &str) -> Self {
        let mut seen = HashSet::new();
        let mut groups = HashMap::new();
        let mut editions = Vec::<Vec<SourceLink>>::new();
        let mut malformed = 0;

        for (_, destination) in destinations(markdown) {
            let Some(link) = SourceLink::parse_destination(&destination) else {
                malformed += 1;
                continue;
            };
            if !seen.insert(link.clone()) {
                continue;
            }

            // Each page remains independently selectable, adjacent to its edition's other pages.
            let index = groups.entry(link.paper_id.clone()).or_insert_with(|| {
                editions.push(Vec::new());
                editions.len() - 1
            });
            editions[*index].push(link);
        }

        Self {
            editions: editions.len(),
            entries: editions.into_iter().flatten().collect(),
            malformed,
        }
    }

    pub(super) fn ids(&self) -> impl Iterator<Item = &PaperId> {
        self.entries
            .chunk_by(|left, right| left.paper_id == right.paper_id)
            .map(|group| group[0].paper_id())
    }
}

pub(super) fn links(markdown: &str) -> impl Iterator<Item = (Range<usize>, SourceLink)> + '_ {
    destinations(markdown).filter_map(|(range, destination)| {
        Some((range, SourceLink::parse_destination(&destination)?))
    })
}

fn destinations(
    markdown: &str,
) -> impl Iterator<Item = (Range<usize>, pulldown_cmark::CowStr<'_>)> {
    let mut excluded_depth = 0;

    // Images and struck-out passages still emit link events for their contents.
    Parser::new_ext(markdown, markdown::parser_options())
        .into_offset_iter()
        .filter_map(move |(event, range)| {
            match event {
                Event::Start(Tag::Image { .. } | Tag::Strikethrough) => excluded_depth += 1,
                Event::End(TagEnd::Image | TagEnd::Strikethrough) => excluded_depth -= 1,
                Event::Start(Tag::Link { dest_url, .. })
                    if excluded_depth == 0 && dest_url.starts_with("didakt://") =>
                {
                    return Some((range, dest_url));
                }
                _ => {}
            }

            None
        })
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU32;

    use super::*;

    fn paper(id: &str, version: u32) -> PaperId {
        PaperId::new(id, NonZeroU32::new(version).unwrap())
    }

    fn source(id: &str, version: u32, page: Option<usize>) -> SourceLink {
        SourceLink {
            paper_id: paper(id, version),
            page: page.map(|page| NonZeroUsize::new(page).unwrap()),
        }
    }

    #[test]
    fn doaj_notebook_link_and_cached_filename_pin_the_same_edition() {
        use crate::paper_files::{external_edition, file_stem};

        let work = "0123456789abcdef0123456789abcdef";
        let digest = blake3::hash(b"original").to_hex();
        let destination = format!("didakt://doaj/{work}/{digest}?p=4");
        let source = SourceLink::parse_destination(&destination).unwrap();
        let id = source.paper_id();
        let stem = file_stem(id).unwrap();

        assert_eq!(id.work_id(), work);
        assert_eq!(id.version(), None);
        assert_eq!(id.source_url(), format!("https://doaj.org/article/{work}"));
        assert_eq!(id.label(), format!("DOAJ {work}@{digest:.8}"));
        assert_eq!(external_edition(&stem).as_ref(), Some(id));
        assert_eq!(source.page().unwrap().get(), 4);
        assert_eq!(extract(&source.markdown_link()), vec![source]);
        assert!(external_edition(&format!("doaj-{work}-short")).is_none());
    }

    #[test]
    fn metadata_records_cannot_create_notebook_pdf_sources() {
        let preprint = PaperId::ArxivRecord {
            submission: "2501.12345".into(),
            version: NonZeroU32::MIN,
        };

        for record in [PaperId::record("W42").unwrap(), preprint] {
            assert!(SourceLink::new(record.clone(), None).is_none());
            assert!(SourceLink::new(record, Some(NonZeroUsize::MIN)).is_none());
        }
    }

    #[test]
    fn groups_live_targets_by_first_edition_and_counts_only_broken_internal_links() {
        let text = r#"
~~[deleted](didakt://arxiv/2610.90001/v2)~~
[page](didakt://arxiv/2610.90001/v1?p=7)
[second](didakt://arxiv/2610.90002/v1)
[page](didakt://arxiv/2610.90001/v1?p=8)
[repeat](didakt://arxiv/2610.90001/v1?p=7)
[edition](didakt://arxiv/2610.90001/v2)
[invalid](didakt://arxiv/2610.90002/v1?p=0)
[external](https://example.org)
didakt://missing
`[code](didakt://bad)`
~~![nested [link](didakt://bad)](image.png)~~
"#;
        let citations = Citations::collect(text);
        assert_eq!(citations.malformed, 1);
        assert_eq!(citations.editions, 3);
        assert_eq!(
            citations.ids().cloned().collect::<Vec<_>>(),
            [
                paper("2610.90001", 1),
                paper("2610.90002", 1),
                paper("2610.90001", 2)
            ]
        );
        assert_eq!(
            citations.entries,
            [
                source("2610.90001", 1, Some(7)),
                source("2610.90001", 1, Some(8)),
                source("2610.90002", 1, None),
                source("2610.90001", 2, None),
            ]
        );
    }

    #[test]
    fn writes_readable_links_that_round_trip_exact_editions_and_optional_pages() {
        let cases = [
            (
                "2611.34934",
                1,
                Some(6),
                "[arXiv 2611.34934v1, p. 6](didakt://arxiv/2611.34934/v1?p=6)",
            ),
            (
                "2611.34934",
                2,
                None,
                "[arXiv 2611.34934v2](didakt://arxiv/2611.34934/v2)",
            ),
            (
                "hep-th/9901001",
                3,
                Some(9),
                "[arXiv hep-th/9901001v3, p. 9](didakt://arxiv/hep-th%2F9901001/v3?p=9)",
            ),
            (
                "math.GT/0309136",
                1,
                None,
                "[arXiv math.GT/0309136v1](didakt://arxiv/math.GT%2F0309136/v1)",
            ),
            (
                "0706.0001",
                2,
                Some(1),
                "[arXiv 0706.0001v2, p. 1](didakt://arxiv/0706.0001/v2?p=1)",
            ),
            (
                "hep-th/0703001",
                1,
                None,
                "[arXiv hep-th/0703001v1](didakt://arxiv/hep-th%2F0703001/v1)",
            ),
            (
                "0704.0001",
                1,
                None,
                "[arXiv 0704.0001v1](didakt://arxiv/0704.0001/v1)",
            ),
            (
                "1412.0001",
                1,
                None,
                "[arXiv 1412.0001v1](didakt://arxiv/1412.0001/v1)",
            ),
            (
                "1501.00001",
                1,
                None,
                "[arXiv 1501.00001v1](didakt://arxiv/1501.00001/v1)",
            ),
        ];

        for (id, version, page, expected_markdown) in cases {
            let expected = source(id, version, page);
            let link = SourceLink::new(expected.paper_id.clone(), expected.page).unwrap();

            assert_eq!(link.markdown_link(), expected_markdown);
            assert_eq!(extract(expected_markdown), [expected]);
        }
    }

    #[test]
    fn finds_notebook_citations_in_first_appearance_order() {
        let markdown = r#"
[Older answer, p. 7][previous]
[Older answer, p. 2](didakt://arxiv/2610.90001/v1?p=2)
[Same target and a different label](didakt://arxiv/2610.90001/v1?p=7)

| Finding |
| ------- |
| [A revised edition, p. 7](didakt://arxiv/2610.90001/v2?p=7) |

[Uncited answer](didakt://arxiv/2610.90001/v1)
<didakt://arxiv/hep-th%2F9901001/v1?p=9>

[previous]: didakt://arxiv/2610.90001/v1?p=7 "Older answer"
"#;

        assert_eq!(
            extract(markdown),
            [
                source("2610.90001", 1, Some(7)),
                source("2610.90001", 1, Some(2)),
                source("2610.90001", 2, Some(7)),
                source("2610.90001", 1, None),
                source("hep-th/9901001", 1, Some(9)),
            ],
        );
    }

    #[test]
    fn ignores_markdown_that_does_not_create_a_source_link() {
        let markdown = r#"
Plain [p. 9] and [PDF p. 9]
didakt://arxiv/2611.34934/v1?p=9
`[inline code](didakt://arxiv/2611.34934/v1?p=9)`
\[escaped](didakt://arxiv/2611.34934/v1?p=9)
$[math](didakt://arxiv/2611.34934/v1?p=9)$
![image](didakt://arxiv/2611.34934/v1?p=9)
![image [alt text](didakt://arxiv/2611.34934/v1?p=9)](picture.png)
<a href="didakt://arxiv/2611.34934/v1?p=9">raw HTML</a>
[Missing definition][missing]

```md
[fenced code](didakt://arxiv/2611.34934/v1?p=9)
```

[Real link](didakt://arxiv/2611.34934/v1?p=1)
"#;

        assert_eq!(extract(markdown), [source("2611.34934", 1, Some(1))]);
    }

    #[test]
    fn rejects_invalid_notebook_destinations_written_by_external_editors() {
        let invalid = [
            "https://arxiv.org/abs/2611.34934v1",
            "didakt://example/2611.34934/v1",
            "didakt://arxiv.evil/2611.34934/v1",
            "didakt://arxiv@evil/2611.34934/v1",
            "didakt://arxiv:443/2611.34934/v1",
            "didakt://arxiv/2611.34934",
            "didakt://arxiv/2611.34934/v0",
            "didakt://arxiv/2611.34934/v4294967296",
            "didakt://arxiv/2611.34934/v01",
            "didakt://arxiv/2611.34934/v1?p=0",
            "didakt://arxiv/2611.34934/v1?p=-2",
            "didakt://arxiv/2611.34934/v1?p=18446744073709551616",
            "didakt://arxiv/2611.34934/v1?p=2&p=7",
            "didakt://arxiv/2611.34934/v1?p=2&extra=7",
            "didakt://arxiv/2611.34934/v1?p=",
            "didakt://arxiv/2611.34934/v1?",
            "didakt://arxiv/2611.34934/v1#p=2",
            "didakt://arxiv/2611.34934/v1?p=2#fragment",
            "didakt://arxiv/hep-th/9901001/v1",
            "didakt://arxiv/hep-th%252F9901001/v1",
            "didakt://arxiv/%2E%2E%2F2611.34934/v1",
            "didakt://arxiv/hep-th%5C9901001/v1",
            "didakt://arxiv/hep-th%ZZ9901001/v1",
            "didakt://arxiv/hep-th%2F9901001%2Fextra/v1",
            "didakt://arxiv/%FF/v1",
            "didakt://arxiv/hep-th%2F9901001%00/v1",
            "didakt://arxiv/2613.34934/v1",
            "didakt://arxiv/0703.0001/v1",
            "didakt://arxiv/0706.00001/v1",
            "didakt://arxiv/1501.0001/v1",
            "didakt://arxiv/hep-th%2F9106001/v1",
            "didakt://arxiv/hep-th%2F0704001/v1",
            "didakt://arxiv/some-paper/v1",
        ];

        for destination in invalid {
            let markdown = format!("[External edit]({destination})");
            assert!(extract(&markdown).is_empty(), "{markdown}");
        }
    }

    #[test]
    fn refuses_to_write_links_for_malformed_paper_ids() {
        for id in [
            "",
            "some-paper",
            "../2611.34934",
            "hep-th%2F9901001",
            "2611.34934v2",
        ] {
            assert!(SourceLink::new(paper(id, 1), None).is_none(), "{id}");
        }

        assert!(SourceLink::new(paper("2611.34934", 1), None).is_some());
    }

    #[test]
    fn europe_pmc_source_pins_the_version_digest_and_page() {
        let digest = blake3::hash(b"original").to_hex();
        let destination = format!("didakt://europe-pmc/PMC42.2/{digest}?p=4");
        let source = SourceLink::parse_destination(&destination).unwrap();

        assert_eq!(source.page().unwrap().get(), 4);
        assert_eq!(extract(&source.markdown_link()), vec![source]);
        assert!(SourceLink::parse_destination(&destination.replace(".2/", ".02/")).is_none());
    }

    #[test]
    fn openalex_source_pins_the_full_pdf_digest_and_page() {
        let digest = blake3::hash(b"original").to_hex();
        let destination = format!("didakt://openalex/W123/{digest}?p=4");
        let source = SourceLink::parse_destination(&destination).unwrap();

        assert_eq!(source.paper_id().version(), None);
        assert_eq!(source.page().unwrap().get(), 4);
        assert_eq!(extract(&source.markdown_link()), vec![source]);
        assert!(SourceLink::parse_destination("didakt://openalex/W123/short").is_none());
    }
}
