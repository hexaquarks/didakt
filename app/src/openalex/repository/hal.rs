use reqwest::Url;
use serde::Deserialize;

use super::{
    Deposit, DiscoveryError, INVALID, Page, Paper, PaperId, Repository, Search, date, works,
};
use crate::paper::Publication;

const COLUMNS: &str = concat!(
    "halId_s,version_i,uri_s,title_s,en_title_s,authFullName_s,abstract_s,en_abstract_s,",
    "fileMain_s,domain_s,releasedDate_tdate,producedDate_s,language_s,docType_s,doiId_s,",
    "journalTitle_s,submitType_s",
);

pub(super) fn url(search: &Search) -> Url {
    let query = if search.terms.is_empty() {
        "*:*".to_owned()
    } else {
        // Query splits quotes and backslashes. Keep operators and field names
        // inside quoted literals, separate from the filter query.
        search
            .terms
            .iter()
            .map(|term| format!(r#"(title_t:"{term}" OR abstract_t:"{term}")"#))
            .collect::<Vec<_>>()
            .join(" AND ")
    };

    let mut filters = vec!["docType_s:ART".to_owned(), "language_s:en".to_owned()];
    if !search.include_without_pdf {
        filters.push("submitType_s:file".into());
    }
    if let Some(scope) = search.scope {
        let domains = scope.filters.join("\" OR \"");
        filters.push(format!(r#"domain_s:("{domains}")"#));
    }

    let lower = search
        .from
        .map_or_else(|| "*".into(), |from| format!("{from}T00:00:00Z"));
    filters.push(format!(
        "releasedDate_tdate:[{lower} TO {}T23:59:59Z]",
        search.through
    ));
    let sort = if search.best_match {
        "score desc,docid asc"
    } else {
        "releasedDate_tdate desc,docid desc"
    };

    let mut url = Url::parse("https://api.archives-ouvertes.fr/search/").unwrap();
    url.query_pairs_mut()
        .append_pair("q", &query)
        .append_pair("fq", &filters.join(" AND "))
        .append_pair("fl", COLUMNS)
        .append_pair("rows", &search.size.to_string())
        .append_pair("start", &search.offset.to_string())
        .append_pair("sort", sort)
        .append_pair("wt", "json");
    url
}

#[derive(Deserialize)]
struct Response {
    response: Results,
}

#[derive(Deserialize)]
struct Results {
    #[serde(rename = "numFound")]
    count: usize,
    start: usize,
    docs: Vec<serde_json::Value>,
}

pub(super) fn page(search: &Search, bytes: &[u8]) -> Result<Page, DiscoveryError> {
    let response: Response = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
    let results = response.response;
    if results.start != search.offset {
        return Err(INVALID.into());
    }
    search.page(results.count, results.docs, |value| deposit(search, &value))
}

fn strings(row: &serde_json::Value, field: &str) -> Vec<String> {
    row[field]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|value| value.as_str())
        .map(works::clean)
        .filter(|text| !text.is_empty())
        .collect()
}

fn english(row: &serde_json::Value, field: &str) -> Option<String> {
    let english = strings(row, &format!("en_{field}"));
    english
        .into_iter()
        .next()
        .or_else(|| strings(row, field).into_iter().next())
}

fn deposit(search: &Search, row: &serde_json::Value) -> Option<Deposit> {
    if row["docType_s"] != "ART" || !strings(row, "language_s").iter().any(|tag| tag == "en") {
        return None;
    }

    let posted = date(row["releasedDate_tdate"].as_str()?.split_once('T')?.0).ok()?;
    let domains = strings(row, "domain_s");
    if !search.accepts(posted, &domains) {
        return None;
    }

    let native = row["halId_s"].as_str()?;
    let work = Repository::Hal.work_key(native)?;
    let version = serde_json::from_value(row["version_i"].clone()).ok()?;
    let file = if row["submitType_s"] == "file"
        && row["fileMain_s"]
            .as_str()
            .is_some_and(|link| !link.is_empty())
    {
        let path = Repository::Hal.file_path(native, Some(version))?;
        // Use the version URI when hosted on HAL itself. Some institutional
        // aliases point elsewhere, so resolve those via HAL's canonical host.
        let mut url = row["uri_s"]
            .as_str()
            .and_then(|source| Url::parse(source).ok())
            .filter(|uri| {
                uri.scheme() == "https"
                    && uri.domain().and_then(Repository::file_host) == Some(Repository::Hal)
                    && uri.username().is_empty()
                    && uri.password().is_none()
                    && uri.port().is_none()
                    && uri.query().is_none()
                    && uri.fragment().is_none()
                    && uri.path() == format!("/{native}v{version}")
            })
            .unwrap_or_else(|| Url::parse("https://hal.science").unwrap());
        url.set_path(&path);
        Some(url)
    } else {
        None
    };

    let journal_year = row["producedDate_s"]
        .as_str()
        .and_then(|value| value.split('-').next())
        .filter(|year| year.len() == 4)
        .and_then(|year| year.parse().ok());
    let publication = Publication {
        doi: row["doiId_s"].as_str().map(works::clean),
        venue: row["journalTitle_s"].as_str().map(works::clean),
        journal_year,
        ..Publication::default()
    };
    let paper = Paper {
        id: PaperId::record(&work)?,
        title: english(row, "title_s")?,
        authors: strings(row, "authFullName_s"),
        summary: english(row, "abstract_s").unwrap_or_default(),
        categories: search.categories(&domains),
        published_at: Some(posted.midnight().assume_utc()),
        publication: publication.into_details(),
        pdf_url: String::new(),
        pdf_check_failed: false,
    };
    Some(Deposit::new(paper, Some(version), file))
}
