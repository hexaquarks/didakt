use std::num::NonZeroU32;

use reqwest::Url;
use serde::Deserialize;
use serde_json::Value;

use super::{
    Deposit, DiscoveryError, INVALID, Page, Paper, PaperId, Repository, Search, date, plain_text,
    works,
};
use crate::paper::Publication;

pub(super) fn url(search: &Search) -> Url {
    let mut url = Url::parse("https://api.elifesciences.org/search").unwrap();
    let mut pairs = url.query_pairs_mut();
    pairs
        .append_pair("for", &search.quoted_terms(" "))
        .append_pair("type[]", "research-article")
        .append_pair("per-page", &search.size.to_string())
        .append_pair("page", &(1 + search.offset / search.size).to_string())
        .append_pair(
            "sort",
            if search.best_match {
                "relevance"
            } else {
                "date"
            },
        )
        .append_pair("use-date", "published")
        .append_pair("end-date", &search.through.to_string());

    if let Some(from) = search.from {
        pairs.append_pair("start-date", &from.to_string());
    }
    if let Some(scope) = search.scope {
        for code in &scope.filters {
            pairs.append_pair("subject[]", code);
        }
    }

    drop(pairs);
    url
}

#[derive(Deserialize)]
struct Results {
    total: usize,
    items: Vec<Value>,
}

pub(super) fn page(search: &Search, bytes: &[u8]) -> Result<Page, DiscoveryError> {
    let results: Results = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
    search.page(results.total, results.items, |row| deposit(search, &row))
}

fn published(row: &Value) -> bool {
    row["stage"] == "published" && row["status"] == "vor" && row["type"] == "research-article"
}

fn deposit(search: &Search, row: &Value) -> Option<Deposit> {
    let title = plain_text(row["title"].as_str()?);
    if !published(row) || title.is_empty() {
        return None;
    }

    let posted = date(row["published"].as_str()?.split_once('T')?.0).ok()?;
    let subjects: Vec<_> = row["subjects"]
        .as_array()?
        .iter()
        .filter_map(|subject| subject["id"].as_str().map(str::to_owned))
        .collect();
    if !search.accepts(posted, &subjects) {
        return None;
    }

    let native = row["id"].as_str()?;
    let work = Repository::Elife.work_key(native)?;
    let version = serde_json::from_value(row["version"].clone()).ok()?;
    let doi = row["doi"].as_str()?;
    if !doi.eq_ignore_ascii_case(&format!("10.7554/eLife.{native}")) {
        return None;
    }

    let file = row["pdf"]
        .as_str()
        .and_then(|url| Url::parse(url).ok())
        .filter(|url| Repository::Elife.permits_file(native, Some(version), url));
    let summary = row["abstract"]["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|paragraph| paragraph["text"].as_str())
        .map(plain_text)
        .collect::<Vec<_>>()
        .join(" ");
    let publication = Publication {
        doi: Some(doi.to_owned()),
        venue: Some("eLife".into()),
        volume: row["volume"].as_u64().map(|number| number.to_string()),
        first_page: row["elocationId"].as_str().map(works::clean),
        ..Publication::default()
    };

    let paper = Paper {
        id: PaperId::record(&work)?,
        title,
        // The search byline abbreviates multi-author lists. Fetch the names
        // from this edition only when it reaches the verification queue.
        authors: Vec::new(),
        summary,
        categories: search.categories(&subjects),
        published_at: Some(posted.midnight().assume_utc()),
        publication: publication.into_details(),
        pdf_url: String::new(),
        pdf_check_failed: false,
    };
    Some(Deposit::new(paper, Some(version), file))
}

pub(super) fn version_url(native: &str, version: NonZeroU32) -> Url {
    Url::parse(&format!(
        "https://api.elifesciences.org/articles/{native}/versions/{version}"
    ))
    .unwrap()
}

pub(super) fn byline(
    bytes: &[u8],
    native: &str,
    version: NonZeroU32,
    url: &Url,
) -> Option<Vec<String>> {
    let row: Value = serde_json::from_slice(bytes).ok()?;
    if !published(&row)
        || row["id"] != native
        || row["version"] != version.get()
        || row["pdf"] != url.as_str()
    {
        return None;
    }

    let mut names = Vec::new();
    for author in row["authors"].as_array()? {
        let name = &author["name"];
        let text = name["preferred"].as_str().or_else(|| name.as_str())?;
        let cleaned = works::clean(text);
        if cleaned.is_empty() {
            return None;
        }
        names.push(cleaned);
    }
    (!names.is_empty()).then_some(names)
}
