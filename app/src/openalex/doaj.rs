use std::time::Duration;

use reqwest::Url;
use serde::Deserialize;
use time::{Date, OffsetDateTime, format_description::well_known::Rfc3339};
use tokio::time::{Instant, sleep_until};

use super::{DiscoveryError, MAX_RESPONSE_BYTES, Page, Shared, Work, inbox, retry_after, works};
use crate::{
    catalog::{Catalog, Subject},
    paper::{Paper, PaperId, Publication, valid_doaj_id},
    pdf::publisher_url,
    provider::{Feed, Route},
    search::Query,
};

const ENDPOINT: &str = "https://doaj.org/api/search/articles/";
const INTERVAL: Duration = Duration::from_millis(500);
const PAUSE: Duration = Duration::from_secs(60);
const LIMITED: &str = "DOAJ is limiting requests. Try again later.";

pub(super) fn url(query: &Query) -> Option<Url> {
    let Route::Doaj(key) = query.route() else {
        return None;
    };
    let from = query
        .window
        .days()
        .map(|days| query.today - time::Duration::days(days - 1));
    let mut url = search(key, from, query.today, &query.terms)?;
    position(&mut url, query.start, works::PAGE_SIZE, query.feed);
    Some(url)
}

pub(super) fn arrival_url(key: &str, from: Date, through: Date, start: usize) -> Url {
    let mut url = search(Some(key), Some(from), through, &[]).expect("validated DOAJ subscription");
    position(&mut url, start, inbox::PAGE_SIZE, Feed::Recent);
    url
}

fn position(url: &mut Url, start: usize, size: usize, feed: Feed) {
    url.query_pairs_mut()
        .append_pair("pageSize", &size.to_string())
        .append_pair("page", &(start / size + 1).to_string());
    if feed == Feed::Recent {
        url.query_pairs_mut()
            .append_pair("sort", "created_date:desc");
    }
}

fn alternatives(values: &[&str]) -> String {
    values
        .iter()
        .map(|value| format!("\"{value}\""))
        .collect::<Vec<_>>()
        .join(" OR ")
}

fn scope(subject: &Subject) -> Option<String> {
    if subject.doaj_terms.is_empty() {
        return None;
    }

    let terms = alternatives(&subject.doaj_terms);
    let title = format!("bibjson.title:({terms})");
    let keywords = format!("bibjson.keywords:({terms})");
    if subject.doaj_codes.is_empty() {
        return Some(format!("({title} OR {keywords})"));
    }

    // A journal class alone is too broad, as is a single word like
    // "finiteness" in a paper about number fields.
    let codes = alternatives(&subject.doaj_codes);
    let class = format!("bibjson.subject.code.exact:({codes})");
    let within_class =
        format!("({class} AND ({title} OR {keywords} OR bibjson.abstract:({terms})))");
    let phrases: Vec<_> = subject
        .doaj_terms
        .iter()
        .copied()
        .filter(|term| term.contains(' '))
        .collect();
    if phrases.is_empty() {
        return Some(within_class);
    }

    let strong = alternatives(&phrases);
    Some(format!("(bibjson.title:({strong}) OR {within_class})"))
}

fn search(key: Option<&str>, from: Option<Date>, through: Date, terms: &[String]) -> Option<Url> {
    let mut url = Url::parse(ENDPOINT).ok()?;
    let mut clauses = vec![
        "bibjson.link.content_type:pdf".to_owned(),
        "bibjson.journal.language:EN".to_owned(),
    ];
    if let Some(key) = key {
        let subject = Catalog::bundled()
            .by_code(key)
            .filter(|s| s.doaj == Some(key))?;
        clauses.push(scope(subject)?);
        // Internal cache keys are removed before sending the request.
        url.query_pairs_mut().append_pair("scope", key);
    }

    // DOAJ records publication years and sometimes months. Only the date of
    // indexing has the day precision needed for rolling discovery windows.
    if let Some(from) = from {
        clauses.push(format!("created_date:[{from} TO {through}]"));
        url.query_pairs_mut().append_pair("from", &from.to_string());
    }
    url.query_pairs_mut()
        .append_pair("through", &through.to_string());

    for term in terms {
        let literal = words(term);
        if literal.is_empty() {
            return None;
        }

        // Keep the actual query in the local cache key. DOAJ's tokenizer
        // cannot distinguish, for example, C, C++ and C#.
        url.query_pairs_mut()
            .append_pair("term", &term.to_lowercase());
        let phrase = format!("\"{literal}\"");
        clauses.push(format!(
            "(bibjson.title:{phrase} OR bibjson.keywords:{phrase} OR bibjson.abstract:{phrase})"
        ));
    }
    let query = clauses.join(" AND ");
    url.path_segments_mut().ok()?.pop_if_empty().push(&query);
    (url.as_str().len() <= 7500).then_some(url)
}

fn words(text: &str) -> String {
    text.split(|ch: char| !ch.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

#[derive(Default)]
pub(super) struct Access {
    next: Option<Instant>,
    retry: Option<Instant>,
}

impl Access {
    async fn reserve(&mut self) -> Result<(), DiscoveryError> {
        if self.retry.is_some_and(|until| until > Instant::now()) {
            return Err(LIMITED.into());
        }
        if let Some(next) = self.next {
            sleep_until(next).await;
        }
        self.next = Some(Instant::now() + INTERVAL);
        Ok(())
    }

    fn restrict(&mut self, delay: Option<Duration>) {
        let now = Instant::now();
        let delay = delay.unwrap_or(PAUSE).max(INTERVAL);
        self.retry = Some(now.checked_add(delay).unwrap_or(now + PAUSE));
    }
}

impl Shared {
    pub(super) async fn doaj_page(&self, url: Url) -> Result<Page, DiscoveryError> {
        let mut access = self.doaj.lock().await;
        access.reserve().await?;

        #[cfg(test)]
        if url.host_str() == Some("doaj.org") {
            let (expected, page) = self
                .page_responses
                .borrow_mut()
                .pop_front()
                .expect("unexpected DOAJ request");
            assert_eq!(url, expected);
            return Ok(page);
        }

        let mut request = url.clone();
        request.query_pairs_mut().clear().extend_pairs(
            url.query_pairs()
                .filter(|(key, _)| matches!(key.as_ref(), "pageSize" | "page" | "sort")),
        );
        let mut response =
            self.http.get(request).send().await.map_err(|error| {
                DiscoveryError::transport(&error, "Could not reach DOAJ.".into())
            })?;
        let status = response.status();
        if !status.is_success() {
            let delay = retry_after(response.headers());
            if matches!(status.as_u16(), 401 | 403 | 429 | 503) || delay.is_some() {
                access.restrict(delay);
                return Err(LIMITED.into());
            }

            return Err(DiscoveryError::Failed(format!(
                "DOAJ search failed (HTTP {}).",
                status.as_u16()
            )));
        }
        drop(access);

        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| "Incomplete DOAJ response.")?
        {
            if chunk.len() > MAX_RESPONSE_BYTES - bytes.len() {
                return Err("DOAJ response exceeds the size limit.".into());
            }
            bytes.extend_from_slice(&chunk);
        }

        parse_page(&url, &bytes).ok_or_else(|| "Could not read DOAJ results.".into())
    }
}

#[derive(Deserialize)]
struct Results {
    total: usize,
    results: Vec<serde_json::Value>,
}

fn parse_page(url: &Url, bytes: &[u8]) -> Option<Page> {
    let param = |name: &str| {
        url.query_pairs()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.into_owned())
    };
    let subject = match param("scope") {
        Some(key) => Some(Catalog::bundled().by_code(&key)?),
        None => None,
    };
    let terms: Vec<_> = url
        .query_pairs()
        .filter(|(key, _)| key == "term")
        .map(|(_, value)| value.into_owned())
        .collect();
    let through = param("through")?;
    let from = param("from").unwrap_or_default();
    let data: Results = serde_json::from_slice(bytes).ok()?;
    if data.results.len() > param("pageSize")?.parse::<usize>().ok()? {
        return None;
    }

    // Keep every raw offset, including malformed and out-of-scope records.
    let results = data
        .results
        .into_iter()
        .map(|row| {
            Article::parse(row, subject, &terms, &from, &through)
                .map(Work::from_doaj)
                .unwrap_or_default()
        })
        .collect();

    Some(Page {
        meta: works::Meta { count: data.total },
        results,
    })
}

pub(super) struct Article {
    pub key: String,
    pub copies: Vec<Url>,
    pub indexed: OffsetDateTime,
    title: String,
    authors: Vec<String>,
    summary: String,
    categories: Vec<String>,
    publication: Publication,
}

type Value = serde_json::Value;

fn entries<'a>(record: &'a Value, name: &str) -> impl Iterator<Item = &'a Value> {
    record
        .get(name)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

fn text(record: &Value, name: &str) -> Option<String> {
    let value = works::clean(record.get(name)?.as_str()?);
    (!value.is_empty()).then_some(value)
}

fn matches_subject(record: &Value, subject: &Subject) -> bool {
    let classified = entries(record, "subject").any(|tag| {
        tag["scheme"] == "LCC"
            && tag["code"]
                .as_str()
                .is_some_and(|code| subject.doaj_codes.contains(&code))
    });

    let supported = classified || subject.doaj_codes.is_empty();
    let matches = |field: &str, phrases_only: bool| {
        let text = format!(" {} ", words(field));
        subject
            .doaj_terms
            .iter()
            .filter(|term| !phrases_only || term.contains(' '))
            .any(|term| text.contains(&format!(" {term} ")))
    };

    if record["title"]
        .as_str()
        .is_some_and(|title| matches(title, !supported))
    {
        return true;
    }

    if supported
        && entries(record, "keywords")
            .filter_map(Value::as_str)
            .any(|keyword| matches(keyword, false))
    {
        return true;
    }

    classified
        && record["abstract"]
            .as_str()
            .is_some_and(|text| matches(text, false))
}

fn matches_search(record: &Value, terms: &[String]) -> bool {
    if terms.is_empty() {
        return true;
    }

    let fields: Vec<_> = [record["title"].as_str(), record["abstract"].as_str()]
        .into_iter()
        .flatten()
        .chain(entries(record, "keywords").filter_map(Value::as_str))
        .map(str::to_lowercase)
        .collect();

    terms
        .iter()
        .all(|term| fields.iter().any(|field| contains_term(field, term)))
}

fn contains_term(field: &str, term: &str) -> bool {
    let continues_word = |ch: char| ch.is_alphanumeric() || matches!(ch, '+' | '#');
    field.match_indices(term).any(|(start, _)| {
        let before = field[..start].chars().next_back();
        let after = field[start + term.len()..].chars().next();
        !before.is_some_and(continues_word) && !after.is_some_and(continues_word)
    })
}

// Only reorder work guaranteed to fit before the raw paging boundary, even
// if every work succeeds and uses both copies. Keep the original display ranks.
pub(super) fn prioritize_publishers(
    batch: &mut [(usize, &Work)],
    target: usize,
    mut attempts: usize,
) {
    let mut hosts = std::collections::HashSet::new();
    let mut promoted = 0;
    let mut slots = target;

    for index in 0..batch.len() {
        let work = batch[index].1;
        let Some(article) = &work.doaj else {
            if work.key().is_some() {
                return;
            }
            continue;
        };
        if slots == 0 || article.copies.len() > attempts {
            break;
        }

        slots -= 1;
        attempts -= article.copies.len();
        if hosts.insert(article.copies[0].host_str()) {
            batch[promoted..=index].rotate_right(1);
            promoted += 1;
        }
    }
}

fn copies(record: &Value) -> Vec<Url> {
    let mut copies = Vec::new();
    for link in entries(record, "link") {
        let mime = link["content_type"].as_str().unwrap_or_default();
        if link["type"] == "fulltext"
            && (mime.eq_ignore_ascii_case("pdf") || mime.eq_ignore_ascii_case("application/pdf"))
            && let Some(url) = link["url"].as_str().and_then(publisher_url)
            && !copies.contains(&url)
        {
            copies.push(url);
            if copies.len() == 2 {
                break;
            }
        }
    }
    copies
}

impl Article {
    fn parse(
        row: Value,
        subject: Option<&Subject>,
        terms: &[String],
        from: &str,
        through: &str,
    ) -> Option<Self> {
        let key = row["id"].as_str().filter(|id| valid_doaj_id(id))?;
        let indexed = OffsetDateTime::parse(row["created_date"].as_str()?, &Rfc3339)
            .ok()?
            .to_offset(time::UtcOffset::UTC);
        let day = indexed.date().to_string();
        let record = &row["bibjson"];
        let journal = &record["journal"];
        let [language] = journal["language"].as_array()?.as_slice() else {
            return None;
        };
        if !(from..=through).contains(&day.as_str())
            || !language.as_str()?.eq_ignore_ascii_case("en")
            || subject.is_some_and(|subject| !matches_subject(record, subject))
        {
            return None;
        }

        let title = text(record, "title")?;
        let copies = copies(record);
        if copies.is_empty() || !matches_search(record, terms) {
            return None;
        }

        let authors = entries(record, "author")
            .filter_map(|author| text(author, "name"))
            .collect();
        let doi = entries(record, "identifier")
            .find(|item| item["type"] == "doi")
            .and_then(|item| text(item, "id"));
        let year = text(record, "year")
            .and_then(|value| value.parse::<i32>().ok())
            .filter(|year| (1000..=9999).contains(year));
        let publication = Publication {
            doi,
            year,
            indexed_at: Some(indexed),
            venue: text(journal, "title"),
            volume: text(journal, "volume"),
            issue: text(journal, "number"),
            first_page: text(record, "start_page"),
            last_page: text(record, "end_page"),
            ..Publication::default()
        };

        Some(Self {
            key: key.to_owned(),
            indexed,
            title,
            authors,
            copies,
            summary: text(record, "abstract").unwrap_or_default(),
            categories: subject
                .map(|subject| subject.code.to_owned())
                .into_iter()
                .collect(),
            publication,
        })
    }

    pub(super) fn paper(&self, id: PaperId, pdf_url: String) -> Paper {
        Paper {
            id,
            title: self.title.clone(),
            authors: self.authors.clone(),
            summary: self.summary.clone(),
            categories: self.categories.clone(),
            pdf_url,
            pdf_check_failed: false,
            published_at: None,
            publication: Some(Box::new(self.publication.clone())),
        }
    }
}

#[cfg(test)]
mod tests;
