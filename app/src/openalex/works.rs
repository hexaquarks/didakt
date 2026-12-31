use std::collections::HashMap;

use reqwest::Url;
use serde::Deserialize;
use time::{Date, Duration, format_description::well_known::Iso8601};

use crate::{
    paper::{Paper, PaperId, Publication},
    pdf::external_url,
    provider::{Feed, OpenAlexFilter, Route},
    search::Query,
};

pub(super) const PAGE_SIZE: usize = 25;
const MAX_ABSTRACT_WORDS: usize = 8_192;
const MAX_ABSTRACT_BYTES: usize = 64 * 1024;
const MAX_LOCATIONS: usize = 2;
pub(super) const WORKS: &str = "https://api.openalex.org/works";
const ENGLISH: &str = "en";
pub(super) const COLUMNS: &str = concat!(
    "id,title,language,publication_date,authorships,abstract_inverted_index,",
    "primary_topic,locations,has_content,doi,primary_location,biblio,cited_by_count",
);

pub(super) fn url(query: &Query) -> Option<Url> {
    let Route::OpenAlex(filter) = query.route() else {
        return None;
    };

    let from = query
        .window
        .days()
        .map(|days| query.today - Duration::days(days - 1));
    let mut url = page_url(
        filter,
        from,
        query.today,
        query.start,
        PAGE_SIZE,
        query.include_without_pdf,
    );

    if !query.terms.is_empty() {
        url.query_pairs_mut()
            .append_pair("search", &query.terms.join(" "));
    }
    if query.feed == Feed::MostCited {
        url.query_pairs_mut()
            .append_pair("sort", "cited_by_count:desc");
    } else if query.feed == Feed::Recent {
        url.query_pairs_mut()
            .append_pair("sort", "publication_date:desc");
    }

    Some(url)
}

pub(super) fn subject_filter(filter: OpenAlexFilter) -> String {
    match filter {
        OpenAlexFilter::Domain(id) => format!("primary_topic.domain.id:{id}"),
        OpenAlexFilter::Field(id) => format!("primary_topic.field.id:{id}"),
        OpenAlexFilter::Subfield(id) => format!("primary_topic.subfield.id:{id}"),
        OpenAlexFilter::Topic(id) => format!("primary_topic.id:{id}"),
    }
}

pub(super) fn page_url(
    filter: Option<OpenAlexFilter>,
    from: Option<Date>,
    through: Date,
    start: usize,
    page_size: usize,
    include_without_pdf: bool,
) -> Url {
    let mut filters = vec![
        format!("language:{ENGLISH}"),
        format!("to_publication_date:{through}"),
    ];
    if !include_without_pdf {
        filters.insert(1, "has_pdf_url:true".to_owned());
        filters.insert(2, "has_content.pdf:true".to_owned());
    }
    if let Some(start) = from {
        filters.push(format!("from_publication_date:{start}"));
    }

    if let Some(filter) = filter {
        filters.push(subject_filter(filter));
    }

    let page = start / page_size + 1;
    let mut url = Url::parse(WORKS).unwrap();
    url.query_pairs_mut()
        .append_pair("filter", &filters.join(","))
        .append_pair("select", COLUMNS)
        .append_pair("per_page", &page_size.to_string())
        .append_pair("page", &page.to_string());

    url
}

#[derive(Deserialize)]
pub(super) struct Page {
    pub results: Vec<Work>,
    pub meta: Meta,
}

#[derive(Deserialize)]
pub(super) struct Meta {
    pub count: usize,
}

#[derive(Default, Deserialize)]
pub(super) struct Work {
    #[serde(skip)]
    pub(super) doaj: Option<super::doaj::Article>,
    #[serde(skip)]
    pub(super) article: Option<super::europe::Article>,
    #[serde(skip)]
    pub(super) deposit: Option<Box<super::repository::Deposit>>,
    id: String,
    title: Option<String>,
    language: Option<String>,
    publication_date: Option<String>,
    doi: Option<String>,
    primary_location: Option<PrimaryLocation>,
    biblio: Option<Publication>,
    cited_by_count: Option<usize>,
    authorships: Option<Vec<Authorship>>,
    abstract_inverted_index: Option<HashMap<String, Vec<usize>>>,
    primary_topic: Option<Topic>,
    locations: Option<Vec<Location>>,
    has_content: Option<Content>,
}

#[derive(Deserialize)]
struct Authorship {
    author: Option<Author>,
    raw_author_name: Option<String>,
}

#[derive(Deserialize)]
struct Author {
    display_name: Option<String>,
}

#[derive(Deserialize)]
struct Topic {
    id: String,
}

#[derive(Deserialize)]
struct Content {
    pdf: Option<bool>,
}

#[derive(Deserialize)]
struct PrimaryLocation {
    source: Option<Source>,
}

#[derive(Deserialize)]
struct Source {
    display_name: Option<String>,
}

#[derive(Deserialize)]
struct Location {
    is_oa: Option<bool>,
    pdf_url: Option<String>,
}

impl Work {
    pub(super) fn from_doaj(article: super::doaj::Article) -> Self {
        Self {
            publication_date: Some(article.indexed.date().to_string()),
            doaj: Some(article),
            ..Self::default()
        }
    }

    pub(super) fn from_deposit(deposit: super::repository::Deposit) -> Self {
        Self {
            publication_date: deposit
                .paper
                .published_at
                .map(|posted| posted.date().to_string()),
            deposit: Some(Box::new(deposit)),
            ..Self::default()
        }
    }

    pub(super) fn from_article(article: super::europe::Article) -> Self {
        Self {
            publication_date: Some(article.date().to_owned()),
            article: Some(article),
            ..Self::default()
        }
    }

    pub(super) fn matches_doi(&self, expected: &str) -> bool {
        self.doi.as_deref().is_some_and(|doi| {
            let identifier = doi.strip_prefix("https://doi.org/").unwrap_or(doi);
            identifier.eq_ignore_ascii_case(expected)
        })
    }

    pub(super) fn key(&self) -> Option<&str> {
        if let Some(deposit) = &self.deposit {
            return Some(deposit.paper.id.work_id());
        }

        if let Some(article) = &self.article {
            return self.publication_date().map(|_| article.key());
        }
        if let Some(article) = &self.doaj {
            return Some(&article.key);
        }
        let key = self.id.strip_prefix("https://openalex.org/")?;
        let number = key.strip_prefix('W')?;
        if number.starts_with('0') || !number.as_bytes().first()?.is_ascii_digit() {
            return None;
        }

        number.parse::<u64>().ok()?;
        Some(key)
    }

    pub(super) fn publication_date(&self) -> Option<Date> {
        Date::parse(self.publication_date.as_deref()?, &Iso8601::DEFAULT).ok()
    }

    pub(super) fn copies(&self) -> Vec<Url> {
        if let Some(article) = &self.doaj {
            return article.copies.clone();
        }

        if let Some(deposit) = &self.deposit {
            return deposit.file.iter().cloned().collect();
        }

        let mut urls = Vec::new();
        if self.language.as_deref() != Some(ENGLISH)
            || self.has_content.as_ref().and_then(|content| content.pdf) != Some(true)
        {
            return urls;
        }

        for location in self.locations.iter().flatten() {
            if location.is_oa == Some(true)
                && let Some(url) = location.pdf_url.as_deref().and_then(external_url)
                && !urls.contains(&url)
            {
                urls.push(url);
                if urls.len() == MAX_LOCATIONS {
                    break;
                }
            }
        }

        urls
    }

    pub(super) fn failed_check(&self, include_without_pdf: bool) -> Option<Paper> {
        if !include_without_pdf {
            return None;
        }

        let mut paper = self.metadata()?;
        paper.pdf_check_failed = true;
        Some(paper)
    }

    pub(super) fn external_only(&self) -> bool {
        if let Some(deposit) = &self.deposit {
            return deposit.file.is_none();
        }

        if let Some(article) = &self.article {
            return article.external_only();
        }

        self.has_content.as_ref().and_then(|content| content.pdf) == Some(false)
            && self.locations.as_ref().is_some_and(|locations| {
                locations.iter().all(|location| location.pdf_url.is_none())
            })
    }

    pub(super) fn citation_record(&self) -> Option<Paper> {
        let id = PaperId::record(self.key()?)?;
        Some(self.details(id, String::new()))
    }

    pub(super) fn metadata(&self) -> Option<Paper> {
        if self.doaj.is_some() {
            return None;
        }
        if self.article.is_none()
            && self.deposit.is_none()
            && (self.language.as_deref() != Some(ENGLISH) || self.title.as_ref()?.trim().is_empty())
        {
            return None;
        }
        Some(self.details(PaperId::record(self.key()?)?, String::new()))
    }

    pub(super) fn paper(&self, id: PaperId, url: Url) -> Paper {
        self.details(id, url.into())
    }

    fn details(&self, id: PaperId, url: String) -> Paper {
        if let Some(deposit) = &self.deposit {
            return deposit.details(id, url);
        }

        if let Some(article) = &self.article {
            return article.paper(id, url, self.publication_date());
        }
        if let Some(article) = &self.doaj {
            return article.paper(id, url);
        }

        let title = self
            .title
            .as_deref()
            .map(clean)
            .filter(|title| !title.is_empty())
            .unwrap_or_else(|| id.label());

        let authors = self
            .authorships
            .iter()
            .flatten()
            .filter_map(|entry| {
                entry
                    .author
                    .as_ref()
                    .and_then(|author| author.display_name.as_deref())
                    .or(entry.raw_author_name.as_deref())
            })
            .map(clean)
            .filter(|name| !name.is_empty())
            .collect();

        let published_at = self
            .publication_date()
            .map(|date| date.midnight().assume_utc());

        let categories = self
            .primary_topic
            .as_ref()
            .and_then(|topic| topic.id.strip_prefix("https://openalex.org/"))
            .map(|topic| format!("topic:{topic}"))
            .into_iter()
            .collect();

        let mut publication = self.biblio.clone().unwrap_or_default();
        publication.cited_by_count = self.cited_by_count;
        publication.doi = self.doi.as_deref().map(clean);
        publication.venue = self
            .primary_location
            .as_ref()
            .and_then(|location| location.source.as_ref())
            .and_then(|source| source.display_name.as_deref())
            .map(clean);

        Paper {
            id,
            publication: publication.into_details(),
            title,
            authors,
            summary: self.summary(),
            categories,
            published_at,
            pdf_url: url,
            pdf_check_failed: false,
        }
    }

    fn summary(&self) -> String {
        // Sort the supplied positions instead of allocating by an untrusted maximum.
        let mut words = Vec::new();
        let mut remaining = MAX_ABSTRACT_BYTES;
        for (word, positions) in self.abstract_inverted_index.iter().flatten() {
            for &position in positions {
                let length = word.len() + 1;
                if length > remaining || words.len() == MAX_ABSTRACT_WORDS {
                    return String::new();
                }

                remaining -= length;
                words.push((position, word.as_str()));
            }
        }

        words.sort_unstable();
        let text = words
            .into_iter()
            .map(|(_, word)| word)
            .collect::<Vec<_>>()
            .join(" ");
        clean(&text)
    }
}

pub(super) fn clean(text: &str) -> String {
    text.split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::discovery::PublicationWindow;
    use serde_json::json;
    use time::OffsetDateTime;

    #[test]
    fn indexed_counts_do_not_turn_missing_values_into_zero() {
        for count in [None, Some(0), Some(23)] {
            let work: Work = serde_json::from_value(json!({
                "id": "https://openalex.org/W24",
                "language": "en",
                "title": "Field trials",
                "cited_by_count": count
            }))
            .unwrap();
            let paper = work.metadata().unwrap();
            assert_eq!(
                paper.publication.and_then(|info| info.cited_by_count),
                count
            );
        }
    }

    #[test]
    fn most_cited_search_keeps_native_scope_and_citation_sort_across_pages() {
        let route = Route::OpenAlex(Some(OpenAlexFilter::Subfield("1702")));
        let query = Query::for_feed(
            route,
            "planning",
            Feed::MostCited,
            PublicationWindow::Week,
            OffsetDateTime::now_utc().date(),
        )
        .unwrap();

        for (offset, page) in [(0, "1"), (PAGE_SIZE, "2")] {
            let request = url(&query.page(offset)).unwrap();
            let params: HashMap<_, _> = request.query_pairs().collect();

            assert_eq!(params["page"], page);
            assert_eq!(params["sort"], "cited_by_count:desc");
            assert!(
                params["select"]
                    .split(',')
                    .any(|name| name == "cited_by_count")
            );
            assert_eq!(params["search"], "planning");
            assert!(params["filter"].contains("primary_topic.subfield.id:1702"));
            assert!(params["filter"].contains("from_publication_date:"));
        }
    }

    #[test]
    fn scopes_keep_both_pdf_filters_and_page_by_raw_offset() {
        for (filter, clause) in [
            (OpenAlexFilter::Domain("4"), "primary_topic.domain.id:4"),
            (OpenAlexFilter::Field("35"), "primary_topic.field.id:35"),
            (
                OpenAlexFilter::Subfield("3500"),
                "primary_topic.subfield.id:3500",
            ),
            (OpenAlexFilter::Topic("T11958"), "primary_topic.id:T11958"),
        ] {
            let query = Query::new(Route::OpenAlex(Some(filter)), "dental care")
                .unwrap()
                .page(PAGE_SIZE);
            let request = url(&query).unwrap();
            let params: HashMap<_, _> = request.query_pairs().collect();
            let filters: Vec<_> = params["filter"].split(',').collect();

            assert!(filters.contains(&clause));
            assert!(filters.contains(&"language:en"));
            assert!(params["select"].split(',').any(|name| name == "language"));
            assert!(filters.contains(&"has_pdf_url:true"));
            assert!(filters.contains(&"has_content.pdf:true"));
            assert_eq!(params["page"], "2");
            assert_eq!(params["search"], "dental care");
        }
    }

    #[test]
    fn global_search_only_offers_english_tagged_copies() {
        let query = Query::new(Route::OpenAlex(None), "botany").unwrap();
        let request = url(&query).unwrap();
        let params: HashMap<_, _> = request.query_pairs().collect();
        assert!(
            params["filter"]
                .split(',')
                .any(|filter| filter == "language:en")
        );

        let mut work: Work = serde_json::from_value(json!({
            "id": "https://openalex.org/W123",
            "title": "An English title on a translated record",
            "has_content": {"pdf": true},
            "locations": [{"pdf_url": "https://example.org/copy", "is_oa": true}]
        }))
        .unwrap();
        assert!(work.copies().is_empty());

        work.language = Some("ru".into());
        assert!(work.copies().is_empty());

        work.language = Some("en".into());
        assert_eq!(work.copies().len(), 1);
    }

    #[test]
    fn locations_and_metadata_belong_to_the_verified_work() {
        let mut work: Work = serde_json::from_value(json!({
            "id": "https://openalex.org/W123",
            "has_content": {"pdf": true},
            "title": " A\n  paper ",
            "language": "en",
            "publication_date": "2026-01-04",
            "doi": "https://doi.org/10.0000/study",
            "primary_location": {"source": {"display_name": "Field Studies"}},
            "biblio": {
                "volume": "12",
                "issue": "3",
                "first_page": "41",
                "last_page": "58"
            },
            "primary_topic": {"id": "https://openalex.org/T11958"},
            "authorships": [
                {"author": {"display_name": "A Name"}},
                {"raw_author_name": "B Name"}
            ],
            "abstract_inverted_index": {"again": [1, 2], "Here": [0]},
            "locations": [
                {"pdf_url": "https://content.openalex.org/W123.pdf", "is_oa": true},
                {"pdf_url": "https://doaj.org/article/copy.pdf", "is_oa": true},
                {"pdf_url": "https://example.org/restricted", "is_oa": false},
                {"pdf_url": "https://example.org/copy", "is_oa": true},
                {"pdf_url": "https://example.org/copy", "is_oa": true}
            ]
        }))
        .unwrap();

        let copies = work.copies();
        assert_eq!(copies.len(), 1);
        let digest = blake3::hash(b"copy").to_hex();
        let id = PaperId::openalex(work.key().unwrap(), &digest).unwrap();
        let paper = work.paper(id, copies[0].clone());

        assert_eq!(paper.pdf_url, "https://example.org/copy");
        let details = paper.publication.as_ref().unwrap();
        assert_eq!(details.doi.as_deref(), Some("10.0000/study"));
        assert_eq!(details.venue.as_deref(), Some("Field Studies"));
        assert_eq!(details.volume.as_deref(), Some("12"));
        assert_eq!(details.issue.as_deref(), Some("3"));
        assert_eq!(details.first_page.as_deref(), Some("41"));
        assert_eq!(details.last_page.as_deref(), Some("58"));

        assert_eq!(paper.title, "A paper");
        assert_eq!(paper.summary, "Here again again");
        assert_eq!(paper.categories, ["topic:T11958"]);
        assert_eq!(paper.authors, ["A Name", "B Name"]);
        assert_eq!(paper.published_at.unwrap().date().to_string(), "2026-01-04");

        work.has_content = None;
        assert!(work.copies().is_empty());
        work.abstract_inverted_index = Some(HashMap::from([(
            "word".repeat(MAX_ABSTRACT_BYTES),
            vec![0, 1],
        )]));
        assert!(work.summary().is_empty());
    }
}
