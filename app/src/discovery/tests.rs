use super::*;
use time::OffsetDateTime;

fn subject_route(id: &str, feed: Feed, enabled: &[Provider]) -> Option<Route> {
    let subject = crate::catalog::Catalog::bundled().by_id(id)?;
    subject.route_with(feed, |provider| enabled.contains(&provider))
}

#[test]
fn global_search_never_accepts_trending() {
    assert_eq!(Route::global(), Route::OpenAlex(None));
    let today = OffsetDateTime::now_utc().date();

    for route in [Route::global(), Route::Arxiv(None)] {
        for feed in [Feed::Popular, Feed::Hot] {
            let query = Query::for_feed(route, "beam", feed, PublicationWindow::Any, today);
            assert!(query.is_none());
        }
    }
}

#[test]
fn display_codes_never_replace_native_filters_on_search_or_paging() {
    let enabled = [Provider::Arxiv, Provider::OpenAlex];
    for (id, display, native) in [
        ("d003", "cs.AI", "cs.AI"),
        ("d377", "phys.ACC", "physics.acc-ph"),
    ] {
        let route = subject_route(id, Feed::Recent, &enabled).unwrap();
        let recent = Query::new(route, "").unwrap();
        assert_eq!(recent.announcement_category(), Some(native), "{display}");

        let search = Query::new(route, "beam").unwrap();
        let page = search.page(MAX_RESULTS);
        assert_eq!(page.route(), route);
        assert_eq!(page.announcement_category(), None);

        let parameters = arxiv::Search::new(&page).unwrap().parameters();
        assert_eq!(parameters[0].1, format!(r#"cat:{native} AND (all:"beam")"#));
    }

    let cited = subject_route("d003", Feed::MostCited, &[Provider::OpenAlex]).unwrap();
    assert_eq!(
        cited,
        Route::OpenAlex(Some(OpenAlexFilter::Subfield("1702")))
    );
}

#[test]
fn disabled_and_unsupported_routes_do_not_broaden_scope() {
    let arxiv_only = [Provider::Arxiv];
    let openalex_only = [Provider::OpenAlex];
    let arxiv = subject_route("d003", Feed::Popular, &arxiv_only);
    assert_eq!(arxiv, Some(Route::Arxiv(Some("cs.AI"))));

    let openalex = subject_route("d003", Feed::Recent, &openalex_only);
    let ai = OpenAlexFilter::Subfield("1702");
    assert_eq!(openalex, Some(Route::OpenAlex(Some(ai))));

    assert_eq!(subject_route("d377", Feed::Recent, &[]), None);
    assert_eq!(subject_route("d010", Feed::Hot, &openalex_only), None);
    assert_eq!(subject_route("unmapped", Feed::Recent, &arxiv_only), None);

    let oncology = subject_route("d010", Feed::Recent, &openalex_only).unwrap();
    let today = OffsetDateTime::now_utc().date();
    let hot = Query::for_feed(oncology, "", Feed::Hot, PublicationWindow::Any, today);
    assert!(hot.is_none());
}

#[test]
fn cancelling_an_idle_client_leaves_discovery_and_inbox_empty() {
    let directory = tempfile::tempdir().unwrap();
    let cache = PdfCache::new(directory.path().to_owned());
    let client = Client::start(Some(cache)).unwrap();

    client
        .submit(Request {
            generation: 1,
            query: None,
        })
        .unwrap();

    assert!(client.try_completion().is_none());
    assert!(client.arxiv().try_coverage_completion().is_none());
}

#[test]
fn switching_providers_cancels_the_previous_search_and_dispatches_only_to_the_new_source() {
    // Observe the real queues without starting either network worker.
    let (arxiv, next_arxiv) = arxiv::Client::capture_requests();
    let (openalex, mut updates) = openalex::Client::capture_requests();
    let client = Client {
        sources: std::cell::Cell::default(),
        arxiv,
        openalex: Some(openalex),
    };

    let global = Request {
        generation: 1,
        query: Query::new(Route::OpenAlex(None), "botany"),
    };
    client.submit(global.clone()).unwrap();

    let cancellation = next_arxiv();
    assert_eq!(cancellation.generation, global.generation);
    assert!(cancellation.query.is_none());

    let dispatched = updates.borrow_and_update().clone().unwrap();
    assert_eq!(dispatched.generation, global.generation);
    assert_eq!(dispatched.query, global.query);

    let scoped = Request {
        generation: 2,
        query: Query::new(Route::Arxiv(Some("cs.AI")), "planning"),
    };
    client.submit(scoped.clone()).unwrap();

    assert!(updates.has_changed().unwrap());
    assert!(updates.borrow().is_none());

    let dispatched = next_arxiv();
    assert_eq!(dispatched.generation, scoped.generation);
    assert_eq!(dispatched.query, scoped.query);
}

#[test]
fn stopped_workers_report_the_failed_request_generation() {
    let (arxiv, _) = arxiv::Client::capture_requests();
    let (openalex, _) = openalex::Client::capture_requests();
    let client = Client {
        sources: std::cell::Cell::default(),
        arxiv,
        openalex: Some(openalex),
    };

    for (generation, route) in [(1, Route::Arxiv(None)), (2, Route::OpenAlex(None))] {
        let request = Request {
            generation,
            query: Query::new(route, "botany"),
        };

        let failed = client.submit(request).unwrap_err();
        assert_eq!(failed.generation, generation);
        assert_eq!(
            failed.result.unwrap_err(),
            DiscoveryError::Unavailable("Discovery worker stopped".into())
        );
    }
}

#[test]
fn disabling_a_provider_cancels_its_search_and_rejects_retries_before_dispatch() {
    let (arxiv, _) = arxiv::Client::capture_requests();
    let (openalex, mut updates) = openalex::Client::capture_requests();
    let client = Client {
        sources: std::cell::Cell::default(),
        arxiv,
        openalex: Some(openalex),
    };

    let request = Request {
        generation: 1,
        query: Query::new(Route::OpenAlex(None), "botany"),
    };
    client.submit(request.clone()).unwrap();
    assert!(updates.borrow_and_update().is_some());

    client.set_sources(Sources::ARXIV);
    assert!(updates.borrow_and_update().is_none());
    assert!(client.submit(request.clone()).is_err());
    assert!(!updates.has_changed().unwrap());

    client.set_sources(Sources::ALL);
    assert!(!updates.has_changed().unwrap());
    client.submit(request.clone()).unwrap();
    assert_eq!(updates.borrow().as_ref().unwrap().query, request.query);
}

#[test]
fn missing_verifier_rejects_the_request_instead_of_using_arxiv() {
    let client = Client::start(None).unwrap();
    let request = Request {
        generation: 1,
        query: Query::new(Route::OpenAlex(None), "botany"),
    };
    let failed = client.submit(request).unwrap_err();
    assert_eq!(failed.generation, 1);
    assert_eq!(
        failed.result.unwrap_err(),
        DiscoveryError::Unavailable("Discovery requires a PDF cache".into())
    );
}

#[test]
fn every_source_intersection_dispatches_only_the_expected_requests() {
    let choices = Sources::combinations();
    let cardiac = subject_route("d033", Feed::Recent, &[Provider::OpenAlex]).unwrap();
    let europe = Route::EuropePmc(Some("epmc:cardiology"));
    let doaj = Route::Doaj(Some("doaj:cardiology-and-cardiovascular-medicine"));

    for &enabled in &choices {
        for &selected in &choices {
            let active = enabled.intersect(selected);
            for provider in Provider::ALL {
                assert_eq!(
                    active.allows(provider),
                    enabled.allows(provider) && selected.allows(provider)
                );
            }
        }
    }

    // Each effective set has the same behavior regardless of which two user
    // selections produced it. Dispatch once per distinct set.
    for sources in choices {
        let allows = |provider| sources.allows(provider);
        let global = if allows(Provider::OpenAlex) {
            Some(Route::global())
        } else if allows(Provider::Arxiv) {
            Some(Route::Arxiv(None))
        } else if allows(Provider::EuropePmc) {
            Some(Route::EuropePmc(None))
        } else if allows(Provider::Doaj) {
            Some(Route::Doaj(None))
        } else {
            Repository::ALL
                .into_iter()
                .find(|&repo| allows(Provider::Repository(repo)))
                .map(|repo| Route::Repository(repo, None))
        };
        let scoped = if allows(Provider::OpenAlex) {
            Some(cardiac)
        } else if allows(Provider::EuropePmc) {
            Some(europe)
        } else if allows(Provider::Doaj) {
            Some(doaj)
        } else {
            allows(Provider::Repository(Repository::Hal)).then_some(Route::Repository(
                Repository::Hal,
                Some("hal:cardiology-and-cardiovascular-medicine"),
            ))
        };
        assert_eq!(sources.resolve(sources.global()), global);
        assert_eq!(sources.resolve(cardiac), scoped);
        assert_eq!(
            sources.resolve(doaj),
            allows(Provider::Doaj).then_some(doaj)
        );

        let (arxiv, next_arxiv) = arxiv::Client::capture_requests();
        let (external, mut updates) = openalex::Client::capture_requests();
        let arrivals = external.capture_arrivals();
        let client = Client {
            sources: std::cell::Cell::new(sources),
            arxiv,
            openalex: Some(external),
        };

        for route in [
            Route::global(),
            Route::Arxiv(None),
            Route::EuropePmc(None),
            Route::Repository(Repository::Hal, None),
            Route::Repository(Repository::PsyArxiv, None),
            Route::Repository(Repository::Osti, None),
            Route::Repository(Repository::WorldBank, None),
            Route::Repository(Repository::Elife, None),
            Route::Repository(Repository::Usgs, None),
            cardiac,
            europe,
            doaj,
            Route::Doaj(None),
        ] {
            let query = Query::new(route, "heart").unwrap();
            let request = Request {
                generation: 1,
                query: Some(query),
            };
            let result = client.submit(request);
            if !allows(route.provider()) {
                assert!(result.is_err());
                assert!(!updates.has_changed().unwrap());
                continue;
            }

            result.unwrap();
            let legacy = next_arxiv().query;
            let dispatched = updates
                .borrow_and_update()
                .clone()
                .and_then(|request| request.query);
            assert_ne!(legacy.is_some(), dispatched.is_some());
            assert_eq!(legacy.or(dispatched).unwrap().route(), route);
        }

        let today = OffsetDateTime::now_utc().date();
        for filter in [
            ArrivalFilter::EuropePmc("epmc:cardiology"),
            ArrivalFilter::Doaj("doaj:cardiology-and-cardiovascular-medicine"),
            ArrivalFilter::Repository(Repository::Hal, "hal:materials-science"),
            ArrivalFilter::Repository(Repository::PsyArxiv, "psyarxiv:clinical-psychology"),
            ArrivalFilter::Repository(Repository::Osti, "osti:materials-science"),
            ArrivalFilter::Repository(Repository::WorldBank, "worldbank:development"),
            ArrivalFilter::Repository(Repository::Elife, "elife:neuroscience"),
            ArrivalFilter::Repository(Repository::Usgs, "usgs:water-science-and-technology"),
            ArrivalFilter::OpenAlex(OpenAlexFilter::Field("17")),
        ] {
            let result = client.submit_arrivals(ArrivalRequest {
                include_without_pdf: false,
                generation: 1,
                filter,
                from: today,
                through: today,
                start: 0,
                known: Default::default(),
                continuation: false,
                previous_sample: Default::default(),
                checkpoint: None,
            });
            assert_eq!(result.is_ok(), allows(filter.provider()));
            if result.is_ok() {
                assert_eq!(arrivals.borrow().as_ref().unwrap().filter, filter);
            } else {
                assert!(
                    arrivals
                        .borrow()
                        .as_ref()
                        .is_none_or(|request| request.filter != filter)
                );
            }
        }
    }
}

#[test]
fn every_persistable_source_choice_round_trips_by_name() {
    for sources in Sources::combinations() {
        if sources == Sources::UNAVAILABLE {
            continue;
        }
        let value = serde_json::to_string(&sources).unwrap();
        assert_eq!(serde_json::from_str::<Sources>(&value).unwrap(), sources);
    }
    for invalid in [
        "",
        "hal_hal",
        "arxiv_",
        "psyarxiv_extra",
        "europe_pmc_osti_",
        "other",
        "all_usgs",
    ] {
        assert!(Sources::try_from(invalid.to_string()).is_err(), "{invalid}");
    }
}
