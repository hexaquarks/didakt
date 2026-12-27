use std::{io::Write, rc::Rc};

use serde_json::{Value, json};
use tempfile::NamedTempFile;

use super::*;
use crate::{
    discovery::{FeedResults, Provider, PublicationWindow, Sources},
    openalex::{Quota, Worker},
    pdf::PdfCache,
};

const FIXTURE: &[u8] = include_bytes!("../../../tests/fixtures/pixel-smoke.pdf");

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
}

fn query(repo: Repository, key: &'static str) -> Query {
    Query::for_feed(
        Route::Repository(repo, Some(key)),
        "",
        Feed::Recent,
        PublicationWindow::Week,
        date("2026-12-27").unwrap(),
    )
    .unwrap()
}

fn search(repo: Repository, key: &'static str) -> Search {
    Search::from_key(&url(&query(repo, key)).unwrap()).unwrap()
}

fn shared(dir: &tempfile::TempDir) -> Rc<Shared> {
    let cache = PdfCache::new(dir.path().to_owned());
    Rc::new(Shared::new(cache, reqwest::Client::new(), Quota::default()))
}

fn enqueue(shared: &Shared, url: Url, json: Value) {
    let response = Response {
        bytes: serde_json::to_vec(&json).unwrap(),
        total: None,
    };
    shared
        .repository_responses
        .borrow_mut()
        .push_back((url, response));
}

fn stage(shared: &Shared, url: Url, bytes: &[u8]) {
    let mut file = NamedTempFile::new_in(shared.cache.directory()).unwrap();
    file.write_all(bytes).unwrap();
    shared.pdf_responses.borrow_mut().insert(url, file);
}

fn hal_article(number: usize) -> Value {
    json!({
        "halId_s": format!("hal-{number:08}"),
        "version_i": 2,
        "docType_s": "ART",
        "title_s": ["Other title"],
        "en_title_s": ["An English title"],
        "language_s": ["en"],
        "producedDate_s": "2024-01",
        "releasedDate_tdate": "2026-12-21T12:00:00Z",
        "domain_s": ["1.stat.ml"],
        "submitType_s": "file",
        "fileMain_s": "https://institution.example/download"
    })
}

fn hal_file(number: usize) -> Url {
    Url::parse(&format!("https://hal.science/hal-{number:08}v2/document")).unwrap()
}

#[test]
fn hal_paging_counts_raw_ranks_and_reuses_a_verified_copy() {
    let directory = tempfile::tempdir().unwrap();
    let shared = shared(&directory);
    let mut worker = Worker::new(shared.clone());
    let mut request = query(Repository::Hal, "hal:machine-learning");
    request.verification_target = Some(3);

    let readable = [1, 4, 6, 15, 18, 24, 31, 39, 48, 51];
    for number in readable {
        stage(&shared, hal_file(number), FIXTURE);
    }

    for (start, end) in [(0, 25), (25, 50), (50, 52)] {
        let page = request.clone().page(start);
        let search = Search::from_key(&url(&page).unwrap()).unwrap();
        let mut docs: Vec<_> = (start..end).map(hal_article).collect();
        if start == 0 {
            docs[0] = Value::Null;
            docs[2]["domain_s"] = json!(["1.scco.comp"]);
            docs[5]["releasedDate_tdate"] = "2026-12-20T23:59:59Z".into();
        }
        if start == 25 {
            docs[0] = hal_article(24);
        }

        let response = json!({"response":{"numFound":52,"start":start,"docs":docs}});
        enqueue(&shared, hal::url(&search), response);
    }

    let mut offset = 0;
    let mut ranks = Vec::new();
    let runtime = runtime();
    loop {
        let page = request.clone().page(offset);
        let outcome = runtime
            .block_on(worker.discover(page, |rank, paper| {
                ranks.push(rank);
                assert!(paper.id.has_pdf());
                assert_eq!(paper.title, "An English title");
                assert_eq!(paper.publication.unwrap().journal_year, Some(2024));
                assert!(
                    matches!(paper.id, PaperId::Repository { version: Some(v), .. } if v.get() == 2)
                );
            }))
            .unwrap();

        let next = match outcome {
            FeedResults::Verified { next } | FeedResults::Skipped { next } => next,
            _ => panic!("unexpected repository result"),
        };
        let Some(next) = next else { break };
        assert!((offset + 1..52).contains(&next));
        offset = next;
    }

    ranks.sort_unstable();
    // The workspace deduplicates by work. The worker preserves both raw ranks.
    assert_eq!(ranks, [1, 4, 6, 15, 18, 24, 25, 31, 39, 48, 51]);
    assert!(shared.repository_responses.borrow().is_empty());
    assert!(shared.pdf_responses.borrow().is_empty());
}

#[test]
fn hal_metadata_opt_in_is_separate_and_failed_copies_can_recover() {
    let directory = tempfile::tempdir().unwrap();
    let shared = shared(&directory);
    let mut worker = Worker::new(shared.clone());
    let mut request = query(Repository::Hal, "hal:machine-learning");
    let mut metadata = hal_article(1);
    metadata["submitType_s"] = "notice".into();
    let docs = json!([metadata, hal_article(2)]);
    let response = json!({"response":{"numFound":2,"start":0,"docs":docs}});

    let runtime = runtime();
    for include in [false, true] {
        request.include_without_pdf = include;
        let key = url(&request).unwrap();
        let remote = hal::url(&Search::from_key(&key).unwrap());
        let filter = remote.query_pairs().find(|(key, _)| key == "fq").unwrap().1;
        assert_eq!(filter.contains("submitType_s:file"), !include);
        enqueue(&shared, remote, response.clone());
        stage(&shared, hal_file(2), b"<html>no file</html>");

        let mut rows = Vec::new();
        runtime
            .block_on(worker.discover(request.clone(), |rank, paper| {
                assert!(!paper.id.has_pdf());
                assert!(paper.pdf_url.is_empty());
                rows.push((rank, paper.pdf_check_failed));
            }))
            .unwrap();

        if include {
            assert_eq!(rows, [(0, false), (1, true)]);
        } else {
            assert!(rows.is_empty());
        }
    }

    request.include_without_pdf = false;
    stage(&shared, hal_file(2), FIXTURE);
    let mut recovered = Vec::new();
    runtime
        .block_on(worker.discover(request, |rank, paper| {
            assert!(paper.id.has_pdf());
            assert!(!paper.pdf_check_failed);
            recovered.push(rank);
        }))
        .unwrap();
    assert_eq!(recovered, [1]);
}

#[test]
fn each_native_scope_round_trips_and_rejects_a_different_repository() {
    for subject in Catalog::bundled().subjects() {
        for scope in &subject.repositories {
            let mut request = query(scope.repository, scope.key);
            request.terms = vec!["ice".into(), "core".into()];
            let key = url(&request).unwrap();
            let search = Search::from_key(&key).unwrap();
            assert_eq!(search.scope.unwrap().key, scope.key);
            assert_eq!(search.terms, request.terms);
            assert_eq!(search.from, Some(date("2026-12-21").unwrap()));
            assert_eq!(search.through, request.today);
            assert!(search.accepts(request.today, &[scope.filters[0].to_string()]));
            assert!(!search.accepts(request.today, &[]));

            request.include_without_pdf = true;
            assert_ne!(key, url(&request).unwrap());
            let other = if scope.repository == Repository::Hal {
                Repository::Osti
            } else {
                Repository::Hal
            };
            assert!(url(&query(other, scope.key)).is_none());
        }
    }
}

#[test]
fn disabled_sources_never_consume_a_repository_response() {
    let directory = tempfile::tempdir().unwrap();
    let shared = shared(&directory);
    shared
        .cache
        .repositories
        .configure(Sources::only(Provider::OpenAlex));

    for repo in Repository::ALL {
        let query = Query::new(Route::Repository(repo, None), "ice").unwrap();
        let key = url(&query).unwrap();
        assert!(runtime().block_on(shared.repository_page(&key)).is_err());
    }
    assert!(shared.repository_responses.borrow().is_empty());
}

#[test]
fn psyarxiv_checks_the_listed_version_and_native_ancestry_before_fetching() {
    let directory = tempfile::tempdir().unwrap();
    let shared = shared(&directory);
    let search = search(Repository::PsyArxiv, "psyarxiv:psychology");
    let listed = json!({
        "id":"abcd3", "version":2, "state":"published", "language":"en",
        "title":"Short term memory", "authors":[{"name":"Sam Lee"}],
        "subjects":[{"id":"5b4e7427c6983001430b6ca5"}],
        "firstPostedAt":"2026-12-23 15:45:19"
    });
    let mut unrelated = listed.clone();
    unrelated["subjects"] = json!([{"id":"unrecognized"}]);
    let mut withdrawn = listed.clone();
    withdrawn["state"] = "withdrawn".into();
    let response = json!({
        "page":1, "perPage":25, "total":3,
        "results":[listed, unrelated, withdrawn]
    });
    let page = psyarxiv::page(&search, &serde_json::to_vec(&response).unwrap()).unwrap();
    assert_eq!(
        page.results
            .iter()
            .filter_map(Work::key)
            .collect::<Vec<_>>(),
        ["PSY-abcd3"]
    );

    let work = &page.results[0];
    let version = NonZeroU32::new(2).unwrap();
    let details = psyarxiv::version_url("abcd3", version);
    let file = work.copies().pop().unwrap();
    let available = json!({
        "id":"abcd3", "version":2, "state":"published", "filesAvailable":true,
        "fileUrl":"/preprint/abcd3/v2.pdf"
    });
    stage(&shared, file.clone(), FIXTURE);
    let runtime = runtime();
    for (key, bad) in [
        ("id", json!("abcd4")),
        ("version", json!(3)),
        ("purgedAt", json!("2026-12-27")),
        ("filesAvailable", json!(false)),
        ("fileUrl", json!("/preprint/abcd3/v1.pdf")),
    ] {
        let mut changed = available.clone();
        changed[key] = bad;
        enqueue(&shared, details.clone(), changed);
        let (paper, _) = runtime
            .block_on(shared.verify(work, work.copies(), false))
            .unwrap();
        assert!(paper.is_none(), "{key}");
        assert!(shared.pdf_responses.borrow().contains_key(&file));
    }

    enqueue(&shared, details, available);
    let (paper, _) = runtime
        .block_on(shared.verify(work, work.copies(), false))
        .unwrap();
    assert!(
        matches!(paper.unwrap().id, PaperId::Repository { version: Some(v), .. } if v == version)
    );
    assert!(shared.pdf_responses.borrow().is_empty());
}

#[test]
fn elife_uses_the_full_author_list_of_the_verified_edition() {
    let directory = tempfile::tempdir().unwrap();
    let shared = shared(&directory);
    let search = search(Repository::Elife, "elife:neuroscience");
    let mut row = json!({
        "id":"12345", "version":2, "title":"A <i>working</i> model",
        "stage":"published", "status":"vor", "type":"research-article",
        "doi":"10.7554/eLife.12345", "published":"2026-12-22T08:00:00Z",
        "subjects":[{"id":"neuroscience"}], "authorLine":"A James et al.",
        "abstract":{"content":[{"text":"<p>First.</p><p>Second.</p>"}]},
        "pdf":"https://cdn.elifesciences.org/articles/12345/elife-12345-v2.pdf"
    });
    let response = json!({"total":1, "items":[row]});
    let page = elife::page(&search, &serde_json::to_vec(&response).unwrap()).unwrap();
    let work = &page.results[0];
    let details = elife::version_url("12345", NonZeroU32::new(2).unwrap());
    let mut wrong = row.clone();
    wrong["version"] = 1.into();
    enqueue(&shared, details.clone(), wrong);
    row["authors"] = json!([{"name":{"preferred":"Anna James"}},{"name":"Study Group"}]);
    enqueue(&shared, details, row);
    stage(&shared, work.copies().pop().unwrap(), FIXTURE);

    let runtime = runtime();
    let (paper, _) = runtime
        .block_on(shared.verify(work, work.copies(), false))
        .unwrap();
    assert!(paper.is_none());

    for _ in 0..2 {
        let (paper, _) = runtime
            .block_on(shared.verify(work, work.copies(), false))
            .unwrap();
        let paper = paper.unwrap();
        assert_eq!(paper.authors, ["Anna James", "Study Group"]);
        assert_eq!(paper.title, "A working model");
        assert_eq!(paper.summary, "First. Second.");
    }
    assert!(shared.repository_responses.borrow().is_empty());
}

#[test]
fn osti_checks_the_authority_label_type_and_fulltext_identifier() {
    let mut search = search(Repository::Osti, "osti:materials-science");
    let remote = osti::url(&search);
    let filters: std::collections::HashMap<_, _> = remote.query_pairs().collect();
    assert_eq!(filters["subject"], r#""36 MATERIALS SCIENCE""#);
    assert_eq!(filters["publication_date_start"], "12/21/2026");
    assert_eq!(filters["has_fulltext"], "true");
    search.include_without_pdf = true;
    assert!(!osti::url(&search).as_str().contains("has_fulltext"));

    let row = json!({
        "osti_id":"24561", "product_type":"Technical Report", "language":"English",
        "authors":["Lee, Ari [Laboratory]"], "subjects":["36 MATERIALS SCIENCE"],
        "title":"Surfaces", "publication_date":"2026-12-27T00:00:00Z",
        "links":[{"rel":"fulltext", "href":"https://www.osti.gov/servlets/purl/24561"}]
    });
    let mut keyword = row.clone();
    keyword["subjects"] = json!(["36 MATERIALS SCIENCE UPDATE"]);
    let mut other_type = row.clone();
    other_type["product_type"] = "Dataset".into();
    let mut mismatch = row.clone();
    mismatch["osti_id"] = "24562".into();
    let rows = [row, keyword, other_type, mismatch];
    let mut response = Response {
        bytes: serde_json::to_vec(&rows).unwrap(),
        total: None,
    };
    assert!(osti::page(&search, &response).is_err());
    response.total = Some(4);
    let page = osti::page(&search, &response).unwrap();
    assert_eq!(page.results[0].copies().len(), 1);
    assert_eq!(page.results[0].metadata().unwrap().authors, ["Ari Lee"]);
    assert!(page.results[1].key().is_none());
    assert!(page.results[2].key().is_none());
    assert!(page.results[3].external_only());
}

#[test]
fn world_bank_keeps_service_order_and_rejects_another_reports_link() {
    let search = search(Repository::WorldBank, "worldbank:development");
    let record = |id: &str| {
        json!({
            "guid":id, "repnb":"WPS1234", "lang":"English", "display_title":"Economic growth",
            "docdt":"2026-12-26T00:00:00Z", "docty":"Policy Research Working Paper",
            "authors":{"2":{"author":"Ng, Ray"},"1":{"author":"Lee, Kim"}},
            "pdfurl":"http://documents.worldbank.org/curated/en/000000000000000001/pdf/report-1.pdf"
        })
    };
    let first = record("000000000000000001");
    let second = record("000000000000000002");
    let response =
        format!(r#"{{"total":2,"os":0,"documents":{{"D9":{first},"facets":{{}},"D1":{second}}}}}"#);
    let page = world_bank::page(&search, response.as_bytes()).unwrap();
    assert_eq!(page.results.len(), 2);
    let work = &page.results[0];
    assert_eq!(work.key(), Some("WB-000000000000000001"));
    assert_eq!(work.copies()[0].scheme(), "https");
    assert_eq!(work.metadata().unwrap().authors, ["Kim Lee", "Ray Ng"]);
    assert!(page.results[1].external_only());
}

#[test]
fn usgs_reports_filter_release_day_title_series_and_size_locally() {
    let search = search(Repository::Usgs, "usgs:water-science-and-technology");
    let report = json!({
        "title":"Groundwater levels", "language":"English", "indexId":"sir20205123",
        "publicationType":{"text":"Report"}, "doi":"10.3133/sir20205123",
        "seriesTitle":{"text":"Scientific Investigations Report", "code":"SIR"},
        "displayToPublicDate":"2026-12-21T14:00:00Z", "publicationDate":"2020-01-10",
        "links":[{"type":{"text":"Document"}, "linkFileType":{"text":"pdf"},
            "url":"https://pubs.usgs.gov/sir/2020/5123/sir20205123.pdf","size":"4 MB"}]
    });
    let mut oversize = report.clone();
    oversize["links"][0]["size"] = "57 MB".into();
    let mut other = report.clone();
    other["seriesTitle"]["code"] = "FS".into();
    let mut old = report.clone();
    old["displayToPublicDate"] = "2026-12-20T23:59:59Z".into();
    let mut unrelated = report.clone();
    unrelated["title"] = "Marine species".into();

    let rows = json!({
        "pageNumber":"1", "pageRowStart":"0", "pageSize":"25", "recordCount":5,
        "records":[report, oversize, other, old, unrelated]
    });
    let page = usgs::page(&search, &serde_json::to_vec(&rows).unwrap()).unwrap();
    let work = &page.results[0];
    assert_eq!(work.copies().len(), 1);
    let paper = work.metadata().unwrap();
    assert_eq!(paper.publication.unwrap().journal_year, Some(2020));
    assert_eq!(work.publication_date(), search.from);
    assert!(page.results[1].external_only());
    assert!(page.results[2..].iter().all(|row| row.key().is_none()));
}
