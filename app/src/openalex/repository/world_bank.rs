use std::{collections::BTreeMap, fmt};

use reqwest::Url;
use serde::{
    Deserialize, Deserializer,
    de::{MapAccess, Visitor},
};
use serde_json::Value;

use super::{
    Deposit, DiscoveryError, INVALID, Page, Paper, PaperId, Repository, Search, date, works,
};
use crate::paper::Publication;

const SERIES: &str = "Policy Research Working Paper";
const COLUMNS: &str = "id,docdt,lang,docty,display_title,authr,abstracts,pdfurl,repnb,url,guid";

pub(super) fn url(search: &Search) -> Url {
    let mut url = Url::parse("https://search.worldbank.org/api/v3/wds").unwrap();
    let mut pairs = url.query_pairs_mut();
    pairs
        .append_pair("format", "json")
        .append_pair("rows", &search.size.to_string())
        .append_pair("os", &search.offset.to_string())
        .append_pair("docty_exact", SERIES)
        .append_pair("lang_exact", "English")
        .append_pair("fl", COLUMNS)
        .append_pair("enddate", &search.through.to_string());

    if let Some(from) = search.from {
        pairs.append_pair("strdate", &from.to_string());
    }
    if !search.best_match {
        pairs
            .append_pair("srt", "docdt")
            .append_pair("order", "desc");
    }
    if !search.terms.is_empty() {
        pairs.append_pair("qterm", &search.quoted_terms(" "));
    }
    drop(pairs);
    url
}

#[derive(Deserialize)]
struct Results {
    total: usize,
    os: usize,
    #[serde(deserialize_with = "ranked_documents")]
    documents: Vec<Value>,
}

// The API encodes the ranked list as an object keyed by document number.
// Deserializing into a sorted map would silently reorder the results.
fn ranked_documents<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<Value>, D::Error> {
    struct Documents;

    impl<'de> Visitor<'de> for Documents {
        type Value = Vec<Value>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a World Bank document list")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut rows = Vec::new();
            while let Some((key, row)) = map.next_entry::<String, Value>()? {
                if key != "facets" {
                    rows.push(row);
                }
            }
            Ok(rows)
        }
    }

    deserializer.deserialize_map(Documents)
}

pub(super) fn page(search: &Search, bytes: &[u8]) -> Result<Page, DiscoveryError> {
    let results: Results = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
    if results.os != search.offset {
        return Err(INVALID.into());
    }

    search.page(results.total, results.documents, |row| {
        deposit(search, serde_json::from_value(row).ok()?)
    })
}

#[derive(Deserialize)]
struct Record {
    guid: String,
    docdt: String,
    lang: String,
    docty: String,
    display_title: String,
    #[serde(default)]
    authors: BTreeMap<usize, Author>,
    abstracts: Option<Abstract>,
    pdfurl: Option<String>,
    repnb: String,
}

#[derive(Deserialize)]
struct Author {
    author: String,
}

#[derive(Deserialize)]
struct Abstract {
    #[serde(rename = "cdata!")]
    text: String,
}

fn file_url(source: &str, guid: &str) -> Option<Url> {
    let mut url = Url::parse(source).ok()?;
    // Older WDS records still advertise the same curated paths over HTTP.
    // Upgrade before validation. No request is ever made over plain HTTP.
    if url.scheme() == "http" {
        url.set_scheme("https").ok()?;
    }

    Repository::WorldBank
        .permits_file(guid, None, &url)
        .then_some(url)
}

fn deposit(search: &Search, row: Record) -> Option<Deposit> {
    let title = works::clean(&row.display_title);
    let number = row.repnb.strip_prefix("WPS")?;
    if row.lang != "English"
        || row.docty != SERIES
        || title.is_empty()
        || number.is_empty()
        || !number.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }

    let posted = date(row.docdt.split_once('T')?.0).ok()?;
    let series = ["WPS".to_owned()];
    if !search.accepts(posted, &series) {
        return None;
    }

    let work = Repository::WorldBank.work_key(&row.guid)?;
    let file = row
        .pdfurl
        .as_deref()
        .and_then(|source| file_url(source, &row.guid));
    let authors = row
        .authors
        .into_values()
        .map(|item| super::given_name_first(&item.author))
        .filter(|name| !name.is_empty())
        .collect();
    let publication = Publication {
        venue: Some(format!("World Bank {SERIES}")),
        report_number: Some(row.repnb),
        ..Publication::default()
    };
    let paper = Paper {
        id: PaperId::record(&work)?,
        title,
        authors,
        summary: row
            .abstracts
            .map(|text| works::clean(&text.text))
            .unwrap_or_default(),
        categories: search.categories(&series),
        published_at: Some(posted.midnight().assume_utc()),
        publication: publication.into_details(),
        pdf_url: String::new(),
        pdf_check_failed: false,
    };
    Some(Deposit::new(paper, None, file))
}
