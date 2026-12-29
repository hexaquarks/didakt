use std::sync::LazyLock;

use reqwest::Url;
use serde::Deserialize;
use serde_json::Value;
use time::OffsetDateTime;

use super::{
    Deposit, DiscoveryError, INVALID, Page, Paper, PaperId, Repository, Search, date, plain_text,
    works,
};
use crate::{paper::Publication, pdf::MAX_PDF_BYTES};

const SERIES: &str = "Scientific Investigations Report";

// Publications Warehouse supports repeated title substrings, not subject codes.
// Recheck the same phrases locally before assigning a subscription or paper tag.
static PHRASES: LazyLock<Vec<&str>> = LazyLock::new(|| {
    include_str!("../../../../data/usgs-titles.tsv")
        .lines()
        .skip(1)
        .filter_map(|row| row.split_once('\t').map(|(phrase, _)| phrase))
        .collect()
});

pub(super) fn url(search: &Search) -> Url {
    let mut url = Url::parse("https://pubs.usgs.gov/pubs-services/publication/").unwrap();
    let mut pairs = url.query_pairs_mut();
    pairs
        .append_pair("typeName", "Report")
        .append_pair("seriesName", SERIES)
        .append_pair("page_size", &search.size.to_string())
        .append_pair(
            "page_number",
            &(1 + search.offset / search.size).to_string(),
        );

    if let Some(scope) = search.scope {
        for phrase in &scope.filters {
            pairs.append_pair("title", phrase);
        }
    }
    if !search.terms.is_empty() {
        pairs.append_pair("q", &search.terms.join(" "));
    }
    if let Some(from) = search.from {
        // The upstream window counts back from now, even when loading a
        // previous day. Apply both calendar boundaries to returned records.
        let today = OffsetDateTime::now_utc().date();
        let days = (today - from).whole_days().max(0) + 1;
        pairs.append_pair("pub_x_days", &days.to_string());
    }
    drop(pairs);
    url
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Results {
    page_number: String,
    page_row_start: String,
    page_size: String,
    record_count: usize,
    records: Vec<Value>,
}

pub(super) fn page(search: &Search, bytes: &[u8]) -> Result<Page, DiscoveryError> {
    let results: Results = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
    if results.page_row_start != search.offset.to_string()
        || results.page_size != search.size.to_string()
        || results.page_number != (1 + search.offset / search.size).to_string()
    {
        return Err(INVALID.into());
    }

    search.page(results.record_count, results.records, |row| {
        deposit(search, &row)
    })
}

fn author(author: &Value) -> Option<String> {
    let family = author["family"].as_str()?;
    let given = author["given"].as_str().unwrap_or_default();
    let initial = author["middleInitial"].as_str().unwrap_or_default();
    let name = works::clean(&format!("{given} {initial} {family}"));
    (!name.is_empty()).then_some(name)
}

fn too_large(size: &str) -> bool {
    let Some((value, unit)) = size.split_once(' ') else {
        return false;
    };
    let bytes = match unit {
        "MB" => 1_000_000,
        "GB" => 1_000_000_000,
        _ => return false,
    };
    value
        .parse::<f64>()
        .is_ok_and(|number| number * f64::from(bytes) > MAX_PDF_BYTES as f64)
}

fn report_url(link: &Value, native: &str) -> Option<Url> {
    if link["type"]["text"] != "Document"
        || link["linkFileType"]["text"] != "pdf"
        || link["size"].as_str().is_some_and(too_large)
    {
        return None;
    }

    let url = Url::parse(link["url"].as_str()?).ok()?;
    Repository::Usgs
        .permits_file(native, None, &url)
        .then_some(url)
}

fn deposit(search: &Search, row: &Value) -> Option<Deposit> {
    if row["publicationType"]["text"] != "Report"
        || row["seriesTitle"]["text"] != SERIES
        || row["seriesTitle"]["code"] != "SIR"
        || row["language"] != "English"
    {
        return None;
    }
    let title = plain_text(row["title"].as_str()?);
    let native = row["indexId"].as_str()?;
    let work = Repository::Usgs.work_key(native)?;
    let doi = row["doi"].as_str()?;
    if title.is_empty() || !doi.eq_ignore_ascii_case(&format!("10.3133/{native}")) {
        return None;
    }

    let lower = title.to_ascii_lowercase();
    let phrases: Vec<_> = PHRASES
        .iter()
        .filter(|&&term| lower.contains(term))
        .map(|&term| term.to_owned())
        .collect();
    let released = date(row["displayToPublicDate"].as_str()?.split_once('T')?.0).ok()?;
    if !search.accepts(released, &phrases) {
        return None;
    }

    let file = row["links"]
        .as_array()
        .into_iter()
        .flatten()
        .find_map(|link| report_url(link, native));
    let authors = row["contributors"]["authors"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(author)
        .collect();
    let publication = Publication {
        doi: Some(doi.to_owned()),
        venue: Some(format!("USGS {SERIES}")),
        report_number: row["seriesNumber"].as_str().map(works::clean),
        journal_year: date(row["publicationDate"].as_str()?)
            .ok()
            .map(|day| day.year()),
        ..Publication::default()
    };
    let paper = Paper {
        id: PaperId::record(&work)?,
        title,
        authors,
        summary: row["docAbstract"]
            .as_str()
            .map(plain_text)
            .unwrap_or_default(),
        categories: search.categories(&phrases),
        published_at: Some(released.midnight().assume_utc()),
        publication: publication.into_details(),
        pdf_url: String::new(),
        pdf_check_failed: false,
    };
    Some(Deposit::new(paper, None, file))
}
