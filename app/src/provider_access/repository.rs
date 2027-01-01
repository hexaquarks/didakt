use std::{
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use reqwest::{StatusCode, Url, header::HeaderMap};
use tokio::{
    sync::{Mutex as Schedule, Semaphore, SemaphorePermit},
    time::Instant,
};

use crate::{
    provider::{Provider, Repository},
    search::{DiscoveryError, Sources},
};

/// Browse, Following, reader downloads and indirect archive links share a
/// schedule. A pause applies to the whole repository, not just one endpoint.
#[derive(Debug, Default)]
pub(crate) struct Access {
    gates: [Gate; Repository::ALL.len()],
}

impl Access {
    pub(crate) fn configure(&self, sources: Sources) {
        for repo in Repository::ALL {
            let enabled = sources.allows(Provider::Repository(repo));
            self.gate(repo).enabled.store(enabled, Ordering::Release);
        }
    }

    pub(crate) fn paused(&self) -> Sources {
        let now = Instant::now();
        let mut sources = Sources::UNAVAILABLE;
        for repo in Repository::ALL {
            if self.gate(repo).paused_at(now) {
                sources = sources.including(Provider::Repository(repo));
            }
        }
        sources
    }

    pub(crate) fn gate(&self, repo: Repository) -> &Gate {
        &self.gates[repo as usize]
    }
}

#[derive(Debug)]
pub(crate) struct Gate {
    enabled: AtomicBool,
    paused: Mutex<Option<Instant>>,
    next: Schedule<Instant>,
    transfers: Semaphore,
}

const PAUSE: Duration = Duration::from_secs(60);
// Polite local pacing, independent of any service-reported retry interval.
const INTERVAL: Duration = Duration::from_millis(500);

impl Default for Gate {
    fn default() -> Self {
        Self {
            enabled: AtomicBool::new(true),
            paused: Mutex::new(None),
            next: Schedule::new(Instant::now()),
            transfers: Semaphore::new(2),
        }
    }
}

impl Gate {
    fn paused_at(&self, now: Instant) -> bool {
        self.paused.lock().unwrap().is_some_and(|until| until > now)
    }

    pub(crate) fn download_error(&self, error: DiscoveryError) -> std::io::Error {
        use std::io::ErrorKind;

        let kind = if !self.enabled.load(Ordering::Acquire) {
            ErrorKind::PermissionDenied
        } else if self.paused_at(Instant::now()) {
            ErrorKind::WouldBlock
        } else if matches!(error, DiscoveryError::Unavailable(_)) {
            ErrorKind::ConnectionAborted
        } else {
            ErrorKind::InvalidInput
        };

        std::io::Error::new(kind, error.into_message())
    }

    pub(crate) fn available(&self, repo: Repository) -> Result<(), DiscoveryError> {
        let name = repo.name();
        if !self.enabled.load(Ordering::Acquire) {
            return Err(DiscoveryError::Failed(format!("{name} is disabled.")));
        }

        if self.paused_at(Instant::now()) {
            return Err(DiscoveryError::Failed(format!(
                "{name} paused requests. Try again later."
            )));
        }

        Ok(())
    }

    pub(crate) async fn reserve(
        &self,
        repo: Repository,
    ) -> Result<SemaphorePermit<'_>, DiscoveryError> {
        self.available(repo)?;
        let mut next = self.next.lock().await;
        tokio::time::sleep_until(*next).await;
        let permit = self
            .transfers
            .acquire()
            .await
            .expect("open repository queue");
        self.available(repo)?;
        *next = Instant::now() + INTERVAL;
        Ok(permit)
    }

    pub(crate) fn observe(&self, status: StatusCode, headers: &HeaderMap) {
        let retry = super::retry_after(headers);
        if retry.is_some() || matches!(status.as_u16(), 401 | 403 | 429 | 451 | 503) {
            self.pause(retry);
        }
    }

    pub(crate) fn pause(&self, retry: Option<Duration>) {
        let now = Instant::now();
        let delay = retry.unwrap_or(PAUSE).max(PAUSE);
        let until = now.checked_add(delay).unwrap_or(now + PAUSE);
        let mut paused = self.paused.lock().unwrap();
        *paused = Some(paused.map_or(until, |previous| previous.max(until)));
    }
}

pub(crate) const INVALID: &str = "Could not read repository results.";

pub(crate) struct Response {
    pub bytes: Vec<u8>,
    pub total: Option<usize>,
}

pub(crate) async fn fetch_metadata(
    access: &Access,
    http: &reqwest::Client,
    repo: Repository,
    url: Url,
) -> Result<Option<Response>, DiscoveryError> {
    let gate = access.gate(repo);
    let _permit = gate.reserve(repo).await?;

    let mut request = http.get(url);
    if repo == Repository::Osti {
        request = request.header(reqwest::header::ACCEPT, "application/json");
    }

    let mut response = request
        .send()
        .await
        .map_err(|error| DiscoveryError::transport(&error, super::UNAVAILABLE.into()))?;

    gate.observe(response.status(), response.headers());
    gate.available(repo)?;

    let status = response.status();
    if matches!(status.as_u16(), 404 | 410) {
        return Ok(None);
    }
    if !status.is_success() {
        return Err(DiscoveryError::http(
            status,
            format!("{} returned HTTP {status}.", repo.name()),
        ));
    }

    // OSTI reports the total only in a header.
    let total = response
        .headers()
        .get("x-total-count")
        .and_then(|value| value.to_str().ok()?.parse().ok());
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| INVALID)? {
        if chunk.len() > super::MAX_RESPONSE_BYTES - bytes.len() {
            return Err("Repository response exceeds the size limit.".into());
        }
        bytes.extend_from_slice(&chunk);
    }

    Ok(Some(Response { bytes, total }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_timeout_allows_fallback_but_an_invalid_request_does_not() {
        // Keep the connection open without serving a response.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let http = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_millis(100))
            .build()
            .unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let access = Access::default();

        let timeout = runtime.block_on(fetch_metadata(&access, &http, Repository::Hal, endpoint));
        assert!(matches!(timeout, Err(DiscoveryError::Unavailable(_))));

        let invalid = Url::parse("file:///metadata").unwrap();
        let rejected = runtime.block_on(fetch_metadata(&access, &http, Repository::Elife, invalid));
        assert!(matches!(rejected, Err(DiscoveryError::Failed(_))));
    }

    #[test]
    fn only_repository_outages_trigger_preview_retries() {
        let gate = Gate::default();
        let outage = gate.download_error(DiscoveryError::Unavailable("offline".into()));
        let rejected = gate.download_error(DiscoveryError::Failed("invalid edition".into()));

        assert!(crate::pdf::temporary_failure(&outage));
        assert!(!crate::pdf::temporary_failure(&rejected));
    }

    #[test]
    fn the_longest_provider_pause_applies_to_all_its_requests_and_expires() {
        let access = Access::default();
        let repo = Repository::Hal;
        let gate = access.gate(repo);
        let now = Instant::now();
        gate.pause(Some(Duration::from_secs(900)));
        gate.pause(None);
        assert!(gate.paused_at(now + Duration::from_secs(899)));
        assert!(!gate.paused_at(now + Duration::from_secs(901)));
        assert_eq!(access.paused(), Sources::only(Provider::Repository(repo)));
        assert!(
            access
                .gate(Repository::Osti)
                .available(Repository::Osti)
                .is_ok()
        );

        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        assert!(runtime.block_on(gate.reserve(repo)).is_err());
        *gate.paused.lock().unwrap() = Some(now);
        assert!(runtime.block_on(gate.reserve(repo)).is_ok());
        assert_eq!(access.paused(), Sources::UNAVAILABLE);
    }

    #[test]
    fn cancelling_a_waiter_releases_the_schedule_and_disabled_sources_do_not_start() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        runtime.block_on(async {
            let access = Access::default();
            let repo = Repository::WorldBank;
            let gate = access.gate(repo);
            *gate.next.lock().await = Instant::now() + Duration::from_secs(300);
            let timeout = tokio::time::timeout(Duration::from_millis(1), gate.reserve(repo));
            assert!(timeout.await.is_err());
            assert_eq!(gate.transfers.available_permits(), 2);

            let mut schedule = gate.next.try_lock().unwrap();
            *schedule = Instant::now();
            let waiting = std::pin::pin!(gate.reserve(repo));
            let ready = std::pin::pin!(std::future::ready(()));
            let futures_util::future::Either::Right(((), waiting)) =
                futures_util::future::select(waiting, ready).await
            else {
                panic!("the existing schedule was bypassed");
            };

            access.configure(Sources::ARXIV);
            drop(schedule);
            assert!(waiting.await.is_err());
            assert_eq!(gate.transfers.available_permits(), 2);
        });
    }
}
