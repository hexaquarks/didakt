mod query;
mod sources;

pub(crate) use query::MAX_RESULTS;
pub use query::{PublicationWindow, Query};
pub(crate) use sources::Sources;

use crate::paper::Paper;

#[derive(Clone, Debug)]
pub struct Request {
    pub generation: u64,
    pub query: Option<Query>,
}

#[derive(Debug)]
pub struct Completion {
    pub generation: u64,
    pub result: Result<FeedResults, DiscoveryError>,
}

/// Only a provider outage may change the route. Quota, validation and query
/// failures must reach the reader without another provider request.
#[derive(Debug, PartialEq, Eq)]
pub enum DiscoveryError {
    Unavailable(String),
    Failed(String),
}

impl DiscoveryError {
    pub(crate) fn http(status: reqwest::StatusCode, message: String) -> Self {
        if status.is_server_error() || status == reqwest::StatusCode::REQUEST_TIMEOUT {
            Self::Unavailable(message)
        } else {
            Self::Failed(message)
        }
    }

    pub(crate) fn transport(error: &reqwest::Error, message: String) -> Self {
        if error.is_connect() || error.is_timeout() {
            Self::Unavailable(message)
        } else {
            Self::Failed(message)
        }
    }

    pub(crate) fn into_message(self) -> String {
        match self {
            Self::Unavailable(message) | Self::Failed(message) => message,
        }
    }
}

impl From<&str> for DiscoveryError {
    fn from(message: &str) -> Self {
        Self::Failed(message.to_owned())
    }
}

#[derive(Debug)]
pub enum FeedResults {
    // Every row in this batch is visible. PDF retries can still update those rows.
    RowsReady,
    CheckingPdf { rank: usize, paper: Box<Paper> },
    // A verified copy can be shown while other candidates are still in flight.
    Readable { rank: usize, paper: Box<Paper> },
    Skipped { next: Option<usize> },
    Verified { next: Option<usize> },
    Papers(Vec<Paper>),
    // A full page can still be the last when the total is an exact multiple of the limit.
    LastPage(Vec<Paper>),
    Announcements(Vec<Paper>),
    ScoresUnavailable,
    NoRankedMatches,
}
