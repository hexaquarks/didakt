use std::{collections::HashMap, sync::LazyLock};

use reqwest::Url;
use serde::Deserialize;
use time::Date;

use super::{
    Deposit, DiscoveryError, INVALID, Page, Paper, PaperId, Repository, Response, Search, date,
    works,
};
use crate::paper::Publication;

// OSTI searches keywords and controlled categories together. Only an exact
// authority label in the result can establish a match for a saved category.
static CATEGORIES: LazyLock<HashMap<&str, String>> = LazyLock::new(|| {
    include_str!("../../../../data/osti-subjects.tsv")
        .lines()
        .skip(1)
        .map(|line| {
            let (code, name) = line.split_once('\t').expect("OSTI code and name");
            (code, format!("{code} {name}"))
        })
        .collect()
});

fn day(date: Date) -> String {
    format!(
        "{:02}/{:02}/{:04}",
        date.month() as u8,
        date.day(),
        date.year()
    )
}

pub(super) fn url(search: &Search) -> Url {
    let mut url = Url::parse("https://www.osti.gov/api/v1/records").unwrap();
    let mut pairs = url.query_pairs_mut();
    pairs
        .append_pair("language", "English")
        .append_pair("rows", &search.size.to_string())
        .append_pair("page", &(1 + search.offset / search.size).to_string())
        .append_pair("publication_date_end", &day(search.through));

    if !search.include_without_pdf {
        pairs.append_pair("has_fulltext", "true");
    }
    if !search.best_match {
        pairs
            .append_pair("sort", "publication_date")
            .append_pair("order", "desc");
    }
    if let Some(from) = search.from {
        pairs.append_pair("publication_date_start", &day(from));
    }
    if let Some(scope) = search.scope {
        let subjects = scope
            .filters
            .iter()
            .map(|code| format!(r#""{}""#, CATEGORIES[code]))
            .collect::<Vec<_>>()
            .join(" OR ");
        pairs.append_pair("subject", &subjects);
    }
    if !search.terms.is_empty() {
        pairs.append_pair("q", &search.quoted_terms(" AND "));
    }
    drop(pairs);
    url
}

pub(super) fn page(search: &Search, response: &Response) -> Result<Page, DiscoveryError> {
    let rows = serde_json::from_slice(&response.bytes).map_err(|_| INVALID)?;
    search.page(response.total.ok_or(INVALID)?, rows, |row| {
        deposit(search, serde_json::from_value(row).ok()?)
    })
}

#[derive(Deserialize)]
struct Record {
    osti_id: String,
    product_type: String,
    language: String,
    title: String,
    publication_date: String,
    description: Option<String>,
    journal_name: Option<String>,
    report_number: Option<String>,
    #[serde(default)]
    research_orgs: Vec<String>,
    doi: Option<String>,
    #[serde(default)]
    authors: Vec<String>,
    #[serde(default)]
    subjects: Vec<String>,
    #[serde(default)]
    links: Vec<Link>,
}

#[derive(Deserialize)]
struct Link {
    rel: String,
    href: String,
}

fn author(text: &str) -> String {
    // The names precede bracketed institutional affiliations and ORCIDs.
    let name = text.split(" [").next().unwrap_or_default();
    let name = name.split(" (ORCID:").next().unwrap_or_default();
    super::given_name_first(name)
}

fn deposit(search: &Search, row: Record) -> Option<Deposit> {
    let title = works::clean(&row.title);
    if row.language != "English"
        || title.is_empty()
        || !matches!(
            row.product_type.as_str(),
            "Technical Report" | "Journal Article"
        )
    {
        return None;
    }

    let posted = date(row.publication_date.split_once('T')?.0).ok()?;
    let subjects: Vec<_> = row
        .subjects
        .iter()
        .filter_map(|subject| {
            let (code, _) = subject.split_once(' ')?;
            (CATEGORIES.get(code)? == subject).then(|| code.to_owned())
        })
        .collect();
    if !search.accepts(posted, &subjects) {
        return None;
    }

    let work = Repository::Osti.work_key(&row.osti_id)?;
    let path = Repository::Osti.file_path(&row.osti_id, None)?;
    let url = format!("https://www.osti.gov{path}");
    let file = row
        .links
        .iter()
        .find(|link| link.rel == "fulltext" && link.href == url)
        .and_then(|link| Url::parse(&link.href).ok());

    let (venue, report_number) = if row.product_type == "Technical Report" {
        let number = row.report_number.as_deref().map(works::clean);
        let institution = row.research_orgs.first().map(|name| works::clean(name));
        (
            institution,
            number.or_else(|| Some(format!("OSTI {}", row.osti_id))),
        )
    } else {
        (row.journal_name.as_deref().map(works::clean), None)
    };

    let publication = Publication {
        doi: row.doi.map(|value| works::clean(&value)),
        venue,
        report_number,
        ..Publication::default()
    };
    let paper = Paper {
        id: PaperId::record(&work)?,
        title,
        authors: row
            .authors
            .iter()
            .map(|text| author(text))
            .filter(|name| !name.is_empty())
            .collect(),
        summary: row
            .description
            .as_deref()
            .map(works::clean)
            .unwrap_or_default(),
        categories: search.categories(&subjects),
        published_at: Some(posted.midnight().assume_utc()),
        publication: publication.into_details(),
        pdf_url: String::new(),
        pdf_check_failed: false,
    };
    Some(Deposit::new(paper, None, file))
}
