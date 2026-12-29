use std::{collections::HashMap, num::NonZeroU32, sync::LazyLock};

use reqwest::Url;
use serde::Deserialize;

use super::{
    Deposit, DiscoveryError, INVALID, Page, Paper, PaperId, Repository, Search, date, works,
};
use crate::paper::Publication;

const PREPRINTS: &str = "https://www.psyarxiv.org/api/v1/preprints";

pub(super) fn url(search: &Search) -> Url {
    let mut url = Url::parse(PREPRINTS).unwrap();
    let mut pairs = url.query_pairs_mut();
    pairs
        .append_pair("language", "en")
        .append_pair("per_page", &search.size.to_string())
        .append_pair("page", &(1 + search.offset / search.size).to_string())
        .append_pair(
            "sort",
            if search.best_match {
                "relevance"
            } else {
                "newest"
            },
        )
        .append_pair("to", &search.through.to_string());

    if let Some(from) = search.from {
        pairs.append_pair("from", &from.to_string());
    }
    if let Some(scope) = search.scope {
        pairs.append_pair("subject", &scope.filters.join(","));
    }
    if !search.terms.is_empty() {
        pairs.append_pair("q", &search.quoted_terms(" "));
    }
    drop(pairs);
    url
}

pub(super) fn version_url(native: &str, version: NonZeroU32) -> Url {
    Url::parse(&format!("{PREPRINTS}/{native}/versions/{version}")).unwrap()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Results {
    total: usize,
    page: usize,
    per_page: usize,
    results: Vec<serde_json::Value>,
}

pub(super) fn page(search: &Search, bytes: &[u8]) -> Result<Page, DiscoveryError> {
    let results: Results = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
    if results.per_page != search.size || results.page != search.offset / search.size + 1 {
        return Err(INVALID.into());
    }
    search.page(results.total, results.results, |row| {
        deposit(search, serde_json::from_value(row).ok()?)
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Preprint {
    id: String,
    version: NonZeroU32,
    state: String,
    language: String,
    title: String,
    #[serde(rename = "abstract")]
    summary: Option<String>,
    authors: Vec<Author>,
    subjects: Vec<Subject>,
    first_posted_at: String,
    doi: Option<String>,
}

#[derive(Deserialize)]
struct Author {
    name: String,
}

#[derive(Deserialize)]
struct Subject {
    id: String,
}

// Subject searches include descendants. Some preprints list only the leaf.
fn ancestors(subjects: Vec<Subject>) -> Vec<String> {
    static PARENTS: LazyLock<HashMap<&str, &str>> = LazyLock::new(|| {
        include_str!("../../../../data/psyarxiv-subjects.tsv")
            .lines()
            .skip(1)
            .filter_map(|line| {
                let mut fields = line.split('\t');
                let (id, parent) = (fields.next()?, fields.next()?);
                (parent != "-").then_some((id, parent))
            })
            .collect()
    });

    let mut ids = Vec::new();
    for subject in subjects {
        let mut id = subject.id.as_str();
        while !ids.iter().any(|seen| seen == id) {
            ids.push(id.to_owned());
            let Some(parent) = PARENTS.get(id) else { break };
            id = parent;
        }
    }
    ids
}

fn deposit(search: &Search, row: Preprint) -> Option<Deposit> {
    let title = works::clean(&row.title);
    if row.state != "published" || row.language != "en" || title.is_empty() {
        return None;
    }

    let posted = date(row.first_posted_at.split_once(' ')?.0).ok()?;
    let subjects = ancestors(row.subjects);
    if !search.accepts(posted, &subjects) {
        return None;
    }

    let work = Repository::PsyArxiv.work_key(&row.id)?;
    let path = Repository::PsyArxiv.file_path(&row.id, Some(row.version))?;
    let file = Url::parse(&format!("https://www.psyarxiv.org{path}")).ok()?;
    let publication = Publication {
        doi: row.doi.map(|value| works::clean(&value)),
        ..Publication::default()
    };
    let paper = Paper {
        id: PaperId::record(&work)?,
        title,
        authors: row
            .authors
            .into_iter()
            .map(|author| works::clean(&author.name))
            .filter(|name| !name.is_empty())
            .collect(),
        summary: row.summary.as_deref().map(works::clean).unwrap_or_default(),
        categories: search.categories(&subjects),
        published_at: Some(posted.midnight().assume_utc()),
        publication: publication.into_details(),
        pdf_url: String::new(),
        pdf_check_failed: false,
    };
    Some(Deposit::new(paper, Some(row.version), Some(file)))
}

// A listing alone does not establish that this exact version is still public.
pub(super) fn available(bytes: &[u8], native: &str, version: NonZeroU32, url: &Url) -> bool {
    let Ok(details) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        return false;
    };
    details["id"] == native
        && details["version"] == version.get()
        && details["state"] == "published"
        && details["withdrawnAt"].is_null()
        && details["purgedAt"].is_null()
        && details["filesAvailable"] == true
        && details["fileUrl"] == url.path()
}
