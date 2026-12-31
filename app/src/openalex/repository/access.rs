use std::{
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use reqwest::{StatusCode, header::HeaderMap};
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
        let retry = crate::openalex::retry_after(headers);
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

#[cfg(test)]
mod tests {
    use super::*;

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
