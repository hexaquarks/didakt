use super::*;
use crate::{
    discovery::{FeedResults, PublicationWindow, Sources},
    openalex::{Quota, Worker},
    pdf::PdfCache,
};
use serde_json::json;
use std::{io::Write, rc::Rc};
use tempfile::NamedTempFile;

const ROUTE: Route = Route::Doaj(Some("doaj:linguistics"));
const READABLE: &[u8] = include_bytes!("../../../tests/fixtures/pixel-smoke.pdf");

fn article(n: usize) -> Value {
    json!({
        "id": format!("{n:032x}"),
        "created_date": "2026-12-21T10:28:08Z",
        "bibjson": {
            "title": format!("Studies of phonology {n}"),
            "year": "2021",
            "subject": [{"scheme": "LCC", "code": "P101-410"}],
            "journal": {"language": ["EN"], "title": "Example"},
            "link": [{
                "type": "fulltext",
                "content_type": "application/pdf",
                "url": format!("https://journal.example/{n}.pdf")
            }]
        }
    })
}

fn recent() -> Query {
    let today = Date::from_calendar_date(2026, time::Month::December, 26).unwrap();
    Query::for_feed(ROUTE, "", Feed::Recent, PublicationWindow::Week, today).unwrap()
}

fn page(query: &Query, total: usize, rows: Vec<Value>) -> Page {
    let data = json!({"total": total, "results": rows});
    parse_page(&url(query).unwrap(), &serde_json::to_vec(&data).unwrap()).unwrap()
}

fn staged(bytes: &[u8]) -> NamedTempFile {
    let mut file = NamedTempFile::new().unwrap();
    file.write_all(bytes).unwrap();
    file
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
}

#[test]
fn search_is_literal_and_paging_never_loses_the_native_scope() {
    let mut query = recent();
    assert!(!query.recover(Sources::ALL));
    let request = url(&query.page(25)).unwrap();
    let path = percent_encoding::percent_decode_str(request.path()).decode_utf8_lossy();
    assert!(path.contains("bibjson.link.content_type:pdf AND bibjson.journal.language:EN"));
    assert!(path.contains("bibjson.subject.code.exact:("));
    assert!(path.contains("OR bibjson.abstract:("));
    assert!(path.contains("created_date:[2026-12-20 TO 2026-12-26]"));
    assert!(request.query_pairs().any(|(k, v)| k == "page" && v == "2"));
    assert!(
        request
            .query_pairs()
            .any(|(k, v)| k == "sort" && v == "created_date:desc")
    );

    let query = Query::new(ROUTE, "language OR title:other*").unwrap();
    let request = url(&query).unwrap();
    let path = percent_encoding::percent_decode_str(request.path()).decode_utf8_lossy();
    assert!(path.contains(r#"AND (bibjson.title:"or" OR"#));
    assert!(path.contains(r#"bibjson.title:"title other""#));
    assert!(!request.query_pairs().any(|(k, _)| k == "sort"));
    assert!(url(&Query::new(Route::Doaj(Some("cs.AI")), "language").unwrap()).is_none());
    assert!(url(&Query::new(ROUTE, "*").unwrap()).is_none());
}

#[test]
fn provider_matches_still_have_to_contain_each_search_term_and_a_pdf() {
    let query = Query::new(ROUTE, "phonology rhythm").unwrap();
    let mut good = article(1);
    good["bibjson"]["keywords"] = json!(["Rhythm"]);
    let mut no_pdf = good.clone();
    no_pdf["bibjson"]["link"] = json!([]);
    let page = page(&query, 3, vec![article(2), no_pdf, good]);
    assert!(page.results[0].key().is_none());
    assert!(page.results[1].key().is_none());
    assert!(page.results[2].key().is_some());
}

#[test]
fn journal_classes_alone_and_multilingual_metadata_cannot_prove_a_match() {
    let mut unrelated = article(1);
    unrelated["bibjson"]["title"] = json!("Traditional costume");
    let mut matched = unrelated.clone();
    matched["bibjson"]["abstract"] = json!("A study of phonology.");
    let mut wrong_class = matched.clone();
    wrong_class["bibjson"]["subject"][0]["code"] = json!("RK1-715");
    let mut wrong_language = article(2);
    wrong_language["bibjson"]["journal"]["language"] = json!(["RU", "EN"]);
    let mut old = article(3);
    old["created_date"] = json!("2026-12-19T23:59:59Z");
    let mut bad_id = article(4);
    bad_id["id"] = json!("../escape");
    let mut keyword = matched.clone();
    keyword["bibjson"]["abstract"] = Value::Null;
    keyword["bibjson"]["keywords"] = json!(["Computational Linguistics"]);

    wrong_class["bibjson"]["keywords"] = json!(["phonetics"]);
    let rows = vec![
        Value::Null,
        unrelated,
        wrong_class,
        wrong_language,
        old,
        bad_id,
        matched,
        keyword,
    ];
    let page = page(&recent(), rows.len(), rows);
    assert_eq!(page.results.len(), 8);
    assert!(page.results[..6].iter().all(|work| work.key().is_none()));
    for work in &page.results[6..] {
        assert!(work.key().is_some());
        assert!(work.metadata().is_none());
        assert!(work.failed_check(true).is_none());
    }
}

#[test]
fn single_word_titles_need_support_from_the_selected_class() {
    for (key, title, code) in [
        (
            "doaj:linguistics",
            "Finiteness of class groups in number fields",
            "QA1-939",
        ),
        (
            "doaj:accounting",
            "Accounting for confounding in clinical trials",
            "R5-920",
        ),
    ] {
        let scope = Catalog::bundled().by_code(key).unwrap();
        let record = json!({
            "title": title,
            "subject": [{"scheme": "LCC", "code": code}],
        });
        assert!(!matches_subject(&record, scope), "{title}");
    }

    let scope = Catalog::bundled().by_code("doaj:linguistics").unwrap();
    let article = json!({
        "title": "Finiteness in clause structure",
        "subject": [{"scheme": "LCC", "code": "P101-410"}],
    });
    assert!(matches_subject(&article, scope));
}

#[test]
fn symbolic_search_terms_keep_distinct_cache_keys_and_local_matches() {
    let query = |term| Query::new(Route::Doaj(None), term).unwrap();
    let rows: Vec<_> = ["Vitamin C deficiency", "C# compiler", "Learning C++"]
        .into_iter()
        .enumerate()
        .map(|(index, title)| {
            let mut row = article(index + 1);
            row["bibjson"]["title"] = json!(title);
            row
        })
        .collect();

    for (term, expected) in [("C++", 2), ("C#", 1), ("C", 0)] {
        let results = page(&query(term), rows.len(), rows.clone());
        for (index, work) in results.results.iter().enumerate() {
            assert_eq!(
                work.key().is_some(),
                index == expected,
                "{term} row {index}"
            );
        }
    }

    assert_ne!(url(&query("C++")), url(&query("C#")));
}

#[test]
fn only_labeled_public_publisher_copies_can_be_requested() {
    let mut row = article(1);
    let link = &mut row["bibjson"]["link"][0];
    for source in [
        "https://arxiv.org/pdf/123",
        "https://api.openalex.org/works",
        "https://www.ebi.ac.uk/europepmc/webservices/",
        "https://pmc-oa-opendata.s3.amazonaws.com/PMC1.pdf",
        "https://www.shs-conferences.org./article.pdf",
        "https://localhost:443/file.pdf",
        "https://user@example.org/pdf",
        "http://site.org/pdf",
    ] {
        link["url"] = json!(source);
        assert!(copies(&json!({"link": [link]})).is_empty(), "{source}");
    }

    link["url"] = json!("https://journal.example/article.pdf");
    link["content_type"] = json!("text/html");
    assert!(copies(&json!({"link": [link]})).is_empty());
    link["content_type"] = json!("PDF");
    assert_eq!(copies(&json!({"link": [link,link]})).len(), 1);
}

#[test]
fn first_wave_includes_fast_publishers_without_skipping_the_paging_boundary() {
    let mut rows: Vec<_> = (1..=6).map(article).collect();
    rows[4]["bibjson"]["link"][0]["url"] = json!("https://fast.example/article.pdf");
    rows[5]["bibjson"]["link"][0]["url"] = json!("https://later.example/article.pdf");

    let page = page(&recent(), rows.len(), rows);
    for (target, budget, expected) in [
        (5, 8, [0, 4, 1, 2, 3, 5]),
        (4, 7, [0, 1, 2, 3, 4, 5]),
        (6, 4, [0, 1, 2, 3, 4, 5]),
    ] {
        let mut batch: Vec<_> = page.results.iter().enumerate().collect();
        prioritize_publishers(&mut batch, target, budget);
        let ranks: Vec<_> = batch.iter().map(|(index, _)| *index).collect();
        assert_eq!(ranks, expected);
    }
}

#[test]
fn slow_first_copy_does_not_hold_fast_rows_and_cancellation_releases_work() {
    let directory = tempfile::tempdir().unwrap();
    let cache = PdfCache::new(directory.path().to_owned());
    let shared = Rc::new(Shared::new(cache, reqwest::Client::new(), Quota::default()));
    let mut worker = Worker::new(shared.clone());
    let query = recent();
    let page = page(&query, 2, vec![article(1), article(2)]);
    let key = shared.edition(page.results[0].key().unwrap());
    let blocked = key.blocking_lock();
    let fast = page.results[1].copies().remove(0);
    shared
        .pdf_responses
        .borrow_mut()
        .insert(fast, staged(READABLE));
    worker.pages.put(url(&query).unwrap(), page);

    let (send, received) = tokio::sync::oneshot::channel();
    let mut sender = Some(send);
    runtime().block_on(async {
        let pending = worker.discover(query, &|_, _| {}, |rank, _| {
            sender.take().unwrap().send(rank).unwrap()
        });
        let result = futures_util::future::select(Box::pin(pending), received).await;
        let futures_util::future::Either::Right((rank, pending)) = result else {
            panic!("slow publisher unexpectedly completed");
        };
        assert_eq!(rank.unwrap(), 1);
        drop(pending);
        drop(blocked);
        assert!(key.try_lock().is_ok());
    });
}

#[test]
fn paging_after_a_promoted_success_consumes_the_rejected_prefix() {
    let directory = tempfile::tempdir().unwrap();
    let cache = PdfCache::new(directory.path().to_owned());
    let shared = Rc::new(Shared::new(cache, reqwest::Client::new(), Quota::default()));
    let mut worker = Worker::new(shared.clone());
    let mut query = recent();
    query.verification_target = Some(1);

    let page = page(&query, 3, vec![Value::Null, article(1), article(2)]);
    let copy = page.results[1].copies().remove(0);
    shared
        .pdf_responses
        .borrow_mut()
        .insert(copy, staged(READABLE));
    worker.pages.put(url(&query).unwrap(), page);

    let result = runtime()
        .block_on(worker.discover(query, &|_, _| {}, |rank, _| assert_eq!(rank, 1)))
        .unwrap();
    assert!(
        matches!(result, FeedResults::Verified { next: Some(2) }),
        "{result:?}"
    );
}

#[test]
fn broken_and_overlapping_pages_keep_raw_offsets_and_only_publish_readable_editions() {
    let directory = tempfile::tempdir().unwrap();
    let cache = PdfCache::new(directory.path().to_owned());
    let shared = Rc::new(Shared::new(cache, reqwest::Client::new(), Quota::default()));
    let mut worker = Worker::new(shared.clone());
    let mut query = recent();
    query.verification_target = Some(4);
    query.include_without_pdf = true;
    let mut rows = vec![Value::Null; 52];
    for n in [1, 3, 11, 23, 24, 25, 26, 29, 34, 47, 49, 50, 51] {
        rows[n] = article(if n == 25 { 24 } else { n });
    }

    for (index, group) in rows.chunks(25).enumerate() {
        let request = query.page(index * 25);
        let page = page(&request, rows.len(), group.to_vec());
        for work in &page.results {
            if let Some(copy) = work.copies().pop() {
                let bytes = match copy.path() {
                    "/1.pdf" => b"<html>log in</html>".as_slice(),
                    "/3.pdf" => {
                        include_bytes!("../../../tests/fixtures/graphics-pages.pdf").as_slice()
                    }
                    _ => READABLE,
                };
                shared
                    .pdf_responses
                    .borrow_mut()
                    .insert(copy, staged(bytes));
            }
        }
        shared
            .page_responses
            .borrow_mut()
            .push_back((url(&request).unwrap(), page));
    }

    let mut seen = std::collections::HashSet::new();
    let runtime = runtime();
    let mut start = 0;
    loop {
        let result = runtime
            .block_on(
                worker.discover(query.page(start), &|_, _| {}, |rank, paper| {
                    assert!(rank >= start);
                    assert!(paper.id.has_pdf());
                    assert_eq!(paper.categories, ["arts.LL"]);
                    assert_eq!(paper.publication.as_ref().unwrap().year, Some(2021));
                    assert!(paper.published_at.is_none());
                    assert!(shared.cache.verified_preview(&paper.id).unwrap().is_some());
                    seen.insert(paper.id);
                }),
            )
            .unwrap();
        let next = match result {
            FeedResults::Skipped { next } | FeedResults::Verified { next } => next,
            _ => panic!("expected a verified page"),
        };
        let Some(next) = next else { break };
        assert!(next > start && next < rows.len());
        start = next;
    }

    assert_eq!(seen.len(), 10);
    assert!(shared.page_responses.borrow().is_empty());
    assert!(shared.pdf_responses.borrow().is_empty());
}

#[test]
fn throttle_is_shared_across_doaj_search_and_arrivals_only() {
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let loopback = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        for line in BufReader::new(&stream).lines() {
            if line.unwrap().is_empty() {
                break;
            }
        }
        stream
            .write_all(
                b"HTTP/1.1 429 Too Many Requests\r\nRetry-After: 120\r\nContent-Length: 0\r\n\r\n",
            )
            .unwrap();
    });

    let directory = tempfile::tempdir().unwrap();
    let cache = PdfCache::new(directory.path().to_owned());
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let shared = Shared::new(cache, http, Quota::default());
    let query = recent();
    let url = url(&query).unwrap();
    let arrival = arrival_url("doaj:linguistics", query.today, query.today, 0);
    let runtime = runtime();
    runtime.block_on(async {
        let result = shared.doaj_page(loopback).await;
        assert!(matches!(result, Err(DiscoveryError::Failed(message)) if message == LIMITED));
        assert!(shared.doaj.lock().await.retry.unwrap() > Instant::now() + Duration::from_secs(60));
        assert!(shared.load_page(arrival).await.is_err());
        assert!(shared.load_page(url.clone()).await.is_err());
        assert!(shared.quota.snapshot().retry_in.is_none());

        shared.doaj.lock().await.retry = Some(Instant::now());
        shared
            .page_responses
            .borrow_mut()
            .push_back((url.clone(), page(&query, 0, vec![])));
        assert!(shared.load_page(url).await.is_ok());
    });
    server.join().unwrap();
}

#[test]
fn arrivals_verify_once_per_work_and_keep_the_index_day_separate_from_publication() {
    let directory = tempfile::tempdir().unwrap();
    let cache = PdfCache::new(directory.path().to_owned());
    let shared = Rc::new(Shared::new(cache, reqwest::Client::new(), Quota::default()));
    let mut worker = Worker::new(shared.clone());
    let day = recent().today - time::Duration::days(5);
    let key = "doaj:linguistics";
    let request = inbox::ArrivalRequest {
        include_without_pdf: true,
        generation: 1,
        filter: inbox::ArrivalFilter::Doaj(key),
        from: day,
        through: day,
        start: 0,
        known: Default::default(),
        continuation: false,
        previous_sample: Default::default(),
        checkpoint: None,
    };

    let query = arrival_url(key, day, day, 0);
    let rows = json!({"total": 3, "results": [article(1), article(1), article(2)]});
    let page = parse_page(&query, &serde_json::to_vec(&rows).unwrap()).unwrap();
    for (index, bytes) in [(0, READABLE), (2, b"<html>error</html>".as_slice())] {
        let url = page.results[index].copies().remove(0);
        shared.pdf_responses.borrow_mut().insert(url, staged(bytes));
    }
    shared.page_responses.borrow_mut().push_back((query, page));

    let (progress, updates) = std::sync::mpsc::channel();
    let batch = runtime()
        .block_on(worker.arrivals(request, &progress))
        .unwrap();
    assert_eq!(batch.papers.len(), 1);
    assert_eq!(batch.failed.len(), 1);
    let paper = &batch.papers[0];
    assert_eq!(paper.discovery_time().unwrap().date(), day);
    assert_eq!(paper.publication.as_ref().unwrap().year, Some(2021));
    assert!(paper.published_at.is_none());
    assert!(shared.cache.verified_preview(&paper.id).unwrap().is_some());
    assert!(shared.pdf_responses.borrow().is_empty());
    assert_eq!(
        updates.try_recv().unwrap().result.unwrap().papers[0].id,
        paper.id
    );
}

#[test]
fn doaj_transport_keeps_local_filters_private_and_recovers_after_http_errors() {
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;

    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let address = listener.local_addr().unwrap();
    let request = Url::parse(&format!(
        "http://{address}/?pageSize=1&page=2&sort=date&term=private&through=2026-12-26"
    ))
    .unwrap();
    let server = std::thread::spawn(move || {
        for (status, body) in [
            ("502 Bad Gateway", ""),
            ("200 OK", r#"{"total":2,"results":[{},{}]}"#),
            ("200 OK", r#"{"total":0,"results":[]}"#),
        ] {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut lines = BufReader::new(&stream).lines();
            let first = lines.next().unwrap().unwrap();
            assert_eq!(first, "GET /?pageSize=1&page=2&sort=date HTTP/1.1");
            for line in lines {
                if line.unwrap().is_empty() {
                    break;
                }
            }

            write!(
                stream,
                "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
    });

    let directory = tempfile::tempdir().unwrap();
    let cache = PdfCache::new(directory.path().to_owned());
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let shared = Shared::new(cache, http, Quota::default());
    runtime().block_on(async {
        let failure = shared.doaj_page(request.clone()).await;
        assert!(matches!(failure, Err(DiscoveryError::Failed(message)) if message.contains("502")));
        assert!(shared.doaj_page(request.clone()).await.is_err());
        let page = shared.doaj_page(request).await.unwrap();
        assert!(page.results.is_empty());
    });
    server.join().unwrap();
}

#[test]
fn doaj_article_preserves_citation_fields_and_bounds_copy_candidates() {
    let mut row = article(1);
    row["bibjson"]["author"] = json!([{"name":"Alice"}, {}]);
    row["bibjson"]["identifier"] = json!([
        {"type":"issn","id":"other"},
        {"type":"doi","id":"10.1234/example"}
    ]);
    row["bibjson"]["link"] = json!([
        {"type":"fulltext","content_type":"pdf","url":"https://one.example/a"},
        {"type":"fulltext","content_type":"pdf","url":"https://two.example/b"},
        {"type":"fulltext","content_type":"pdf","url":"https://three.example/c"}
    ]);

    let parsed = Article::parse(row.clone(), None, &[], "", "2026-12-26").unwrap();
    assert_eq!(parsed.authors, ["Alice"]);
    assert_eq!(parsed.publication.doi.as_deref(), Some("10.1234/example"));
    assert_eq!(parsed.copies.len(), 2);
    assert_eq!(parsed.copies[1].host_str(), Some("two.example"));

    row["created_date"] = json!("invalid");
    assert!(Article::parse(row, None, &[], "", "2026-12-26").is_none());
}
