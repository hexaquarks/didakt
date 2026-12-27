//! Offline references. A citation describes the selected snapshot, never a title match.
use std::collections::{HashMap, HashSet};

use crate::{
    discovery::{Provider, Repository},
    paper::{Paper, PaperId},
};

mod bibtex;
mod names;
mod ris;
mod styles;

use names::Author;
pub(crate) use ris::format_ris;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CitationStyle {
    Apa7,
    Bibtex,
    Ieee,
    Chicago,
}

impl CitationStyle {
    pub const ALL: [Self; 4] = [Self::Apa7, Self::Bibtex, Self::Ieee, Self::Chicago];

    pub fn label(self) -> &'static str {
        match self {
            Self::Apa7 => "APA 7",
            Self::Bibtex => "BibTeX",
            Self::Ieee => "IEEE",
            Self::Chicago => "Chicago author-date",
        }
    }
}

#[derive(PartialEq)]
enum Kind {
    Preprint,
    Report,
    Article,
    Proceedings,
    Other,
}

struct Record<'a> {
    id: &'a PaperId,
    kind: Kind,
    title: String,
    authors: Vec<Author>,
    year: Option<i32>,
    venue: Option<String>,
    report_number: Option<String>,
    volume: Option<String>,
    issue: Option<String>,
    pages: Option<String>,
    doi: Option<String>,
}

fn clean(value: &str) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace(char::is_control, "")
}

pub(crate) fn doi_identifier(value: &str) -> Option<String> {
    let prefixes = [
        "https://doi.org/",
        "http://doi.org/",
        "https://dx.doi.org/",
        "http://dx.doi.org/",
        "doi:",
    ];
    let lower = value.to_ascii_lowercase();
    let doi = prefixes
        .iter()
        .find(|prefix| lower.starts_with(**prefix))
        .map_or(value, |prefix| value[prefix.len()..].trim());

    let (registrant, suffix) = doi.strip_prefix("10.")?.split_once('/')?;
    if registrant.is_empty()
        || !registrant.bytes().all(|b| b.is_ascii_digit())
        || suffix.is_empty()
        || suffix.contains(char::is_whitespace)
    {
        return None;
    }

    Some(doi.to_owned())
}

impl<'a> Record<'a> {
    fn new(paper: &'a Paper) -> Self {
        let publication = paper.publication.as_deref();
        let field = |value: Option<&str>| value.map(clean).filter(|s| !s.is_empty());
        let venue = field(publication.and_then(|p| p.venue.as_deref()));

        let provider = paper.id.provider();
        let kind = if matches!(
            provider,
            Provider::Arxiv | Provider::Repository(Repository::PsyArxiv)
        ) {
            Kind::Preprint
        } else if matches!(
            provider,
            Provider::Repository(Repository::Usgs | Repository::WorldBank)
        ) || publication.is_some_and(|p| p.report_number.is_some())
        {
            Kind::Report
        } else if let Some(name) = &venue {
            if name.to_ascii_lowercase().starts_with("proceedings of ")
                && !name.starts_with("Proceedings of the National Academy")
            {
                Kind::Proceedings
            } else {
                Kind::Article
            }
        } else {
            Kind::Other
        };

        let first = field(publication.and_then(|p| p.first_page.as_deref()));
        let last = field(publication.and_then(|p| p.last_page.as_deref()));
        let pages = match (first, last) {
            (Some(start), Some(end)) if start != end => Some(format!("{start}–{end}")),
            (start, _) => start,
        };

        let openalex = provider == Provider::OpenAlex;
        let europe_pmc = provider == Provider::EuropePmc;
        let authors = paper
            .authors
            .iter()
            .filter_map(|name| field(Some(name)))
            .map(|name| Author::parse(name, europe_pmc))
            .collect();
        let doi = field(publication.and_then(|p| p.doi.as_deref()))
            .and_then(|value| doi_identifier(&value));

        Self {
            id: &paper.id,
            kind,
            // OpenAlex substitutes the internal label for a missing title.
            title: if openalex && paper.title == paper.id.label() {
                String::new()
            } else {
                clean(&paper.title)
            },
            authors,
            year: publication
                .and_then(|entry| entry.journal_year)
                .or_else(|| paper.published_at.map(|date| date.year())),
            venue,
            report_number: field(publication.and_then(|p| p.report_number.as_deref())),
            volume: field(publication.and_then(|p| p.volume.as_deref())),
            issue: field(publication.and_then(|p| p.issue.as_deref())),
            pages,
            doi,
        }
    }

    fn title_or_id(&self) -> String {
        if self.title.is_empty() {
            self.id.label()
        } else {
            self.title.clone()
        }
    }

    fn date(&self) -> String {
        self.year
            .map_or_else(|| "n.d.".into(), |year| year.to_string())
    }
}

pub fn short_label(paper: &Paper) -> String {
    let record = Record::new(paper);
    let author = match record.authors.as_slice() {
        [] => record.title_or_id(),
        [one] => one.family.clone(),
        [one, two] => format!("{} & {}", one.family, two.family),
        [one, ..] => format!("{} et al.", one.family),
    };
    format!("{author}, {}", record.date())
}

pub fn missing_fields(paper: &Paper) -> Vec<&'static str> {
    let record = Record::new(paper);
    let mut fields = Vec::new();
    if record.title.is_empty() {
        fields.push("title");
    }
    if record.authors.is_empty()
        || record.authors.len() < paper.authors.len()
        || record.authors.iter().any(Author::incomplete)
    {
        fields.push("author details");
    }
    if record.year.is_none() {
        fields.push("year");
    }
    if record.kind == Kind::Other {
        fields.push("venue");
    }
    fields
}

// Spreadsheet-style suffixes keep large collision groups distinct after z.
fn suffix(mut index: usize) -> String {
    let alphabet = b"abcdefghijklmnopqrstuvwxyz";
    let mut result = String::new();
    loop {
        result.insert(0, alphabet[index % alphabet.len()] as char);
        if index < alphabet.len() {
            return result;
        }
        index = index / alphabet.len() - 1;
    }
}

/// Preserve caller order and number each distinct edition once.
pub fn format_set(papers: &[&Paper], style: CitationStyle) -> String {
    let mut seen = HashSet::new();
    let records: Vec<_> = papers
        .iter()
        .filter(|p| seen.insert(&p.id))
        .map(|p| Record::new(p))
        .collect();

    let mut groups = HashMap::new();
    for (index, record) in records.iter().enumerate() {
        let key = match style {
            CitationStyle::Bibtex => record.key(),
            _ => format!("{} {}", record.byline(style), record.date()),
        };
        groups.entry(key).or_insert_with(Vec::new).push(index);
    }

    let mut entries = vec![String::new(); records.len()];
    for (key, mut group) in groups {
        group.sort_by_key(|&index| (&records[index].title, records[index].id));
        let ambiguous = group.len() > 1;
        for (position, index) in group.into_iter().enumerate() {
            let extra = if ambiguous {
                suffix(position)
            } else {
                String::new()
            };
            let record = &records[index];
            entries[index] = match style {
                CitationStyle::Bibtex => {
                    let key = if ambiguous {
                        format!("{key}-{extra}")
                    } else {
                        key.clone()
                    };
                    record.bibtex(&key)
                }
                CitationStyle::Ieee => record.ieee(index + 1),
                CitationStyle::Apa7 => record.apa(&extra),
                CitationStyle::Chicago => record.chicago(&extra),
            };
        }
    }

    entries.join("\n\n")
}

#[cfg(test)]
mod tests;
