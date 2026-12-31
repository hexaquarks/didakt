use std::{
    sync::{
        Mutex as PauseLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use tokio::{
    sync::{Mutex, Semaphore, SemaphorePermit},
    time::Instant,
};

use crate::search::DiscoveryError;

pub(crate) const SEARCH: &str = "https://www.ebi.ac.uk/europepmc/webservices/rest/search";
pub(crate) const ARCHIVE: &str = "https://pmc-oa-opendata.s3.amazonaws.com/";
// Local pacing limits. Search and article storage are separate services.
const SEARCH_INTERVAL: Duration = Duration::from_secs(3);
const ARCHIVE_INTERVAL: Duration = Duration::from_millis(100);
pub(crate) const MAX_TRANSFERS: usize = 2;
const PAUSE: Duration = Duration::from_secs(900);
const PAUSED: &str = "Europe PMC access paused. Try again later.";

// Shared across the discovery runtime and the reader and thumbnail threads.
#[derive(Debug)]
pub(crate) struct EuropeAccess {
    enabled: AtomicBool,
    next_search: Mutex<Instant>,
    next_archive: Mutex<Instant>,
    transfers: Semaphore,
    paused: PauseLock<Option<Instant>>,
}

impl Default for EuropeAccess {
    fn default() -> Self {
        Self {
            enabled: AtomicBool::new(true),
            next_search: Mutex::new(Instant::now()),
            next_archive: Mutex::new(Instant::now()),
            transfers: Semaphore::new(MAX_TRANSFERS),
            paused: PauseLock::default(),
        }
    }
}

impl EuropeAccess {
    pub(crate) fn set_enabled(&self, enabled: bool) {
        self.enabled.store(enabled, Ordering::Release);
    }

    pub(crate) fn enabled(&self) -> bool {
        self.enabled.load(Ordering::Acquire)
    }

    pub(crate) fn available(&self) -> Result<(), DiscoveryError> {
        if !self.enabled() {
            return Err("Europe PMC is disabled.".into());
        }

        if self
            .paused
            .lock()
            .unwrap()
            .is_some_and(|until| until > Instant::now())
        {
            return Err(PAUSED.into());
        }
        Ok(())
    }

    pub(crate) fn pause(&self, retry: Option<Duration>) -> DiscoveryError {
        let now = Instant::now();
        let delay = retry.unwrap_or(PAUSE).max(PAUSE);
        let until = now.checked_add(delay).unwrap_or(now + PAUSE);
        let mut paused = self.paused.lock().unwrap();
        *paused = Some(paused.map_or(until, |existing| existing.max(until)));

        PAUSED.into()
    }

    pub(crate) async fn reserve(&self, url: &str) -> Result<SemaphorePermit<'_>, DiscoveryError> {
        let (schedule, interval) = if url.starts_with(ARCHIVE) {
            (&self.next_archive, ARCHIVE_INTERVAL)
        } else {
            (&self.next_search, SEARCH_INTERVAL)
        };

        // Wait for the host before claiming a shared transfer slot. A queued
        // search must not delay downloads for the current results.
        self.available()?;
        let mut next = schedule.lock().await;
        tokio::time::sleep_until(*next).await;
        let permit = self
            .transfers
            .acquire()
            .await
            .expect("open Europe PMC queue");
        self.available()?;
        *next = Instant::now() + interval;

        Ok(permit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archive_transfers_overlap_without_consuming_the_search_interval() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();

        runtime.block_on(async {
            let access = EuropeAccess::default();
            drop(access.reserve(SEARCH).await.unwrap());
            let next_search = *access.next_search.lock().await;

            let first = access.reserve(ARCHIVE).await.unwrap();
            let next_archive = *access.next_archive.lock().await;
            let second = access.reserve(ARCHIVE).await.unwrap();
            assert!(Instant::now() >= next_archive);
            assert_eq!(access.transfers.available_permits(), 0);

            drop((first, second));
            drop(access.reserve(ARCHIVE).await.unwrap());
            assert_eq!(*access.next_search.lock().await, next_search);
            assert!(Instant::now() < next_search);
        });
    }

    #[test]
    fn restrictions_stop_queued_work_until_retry_after() {
        let archive = EuropeAccess::default();
        archive.pause(Some(Duration::from_secs(3600)));
        archive.pause(None);
        assert!(archive.available().is_err());
        assert!(archive.paused.lock().unwrap().unwrap() > Instant::now() + PAUSE);
        *archive.paused.lock().unwrap() = Some(Instant::now());
        assert!(archive.available().is_ok());
    }
}
