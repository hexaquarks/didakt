pub(crate) mod europe;
pub(crate) mod psyarxiv;
pub(crate) mod repository;

use std::{io, time::Duration};

use reqwest::{header::HeaderMap, redirect::Policy, retry};
use time::{OffsetDateTime, format_description::well_known::Rfc2822};

pub(crate) const API_TIMEOUT: Duration = Duration::from_secs(10);
pub(crate) const MAX_RESPONSE_BYTES: usize = 8 * 1024 * 1024;
pub(crate) const UNAVAILABLE: &str = "Could not reach the paper index.";

pub(crate) fn index_client() -> io::Result<reqwest::Client> {
    reqwest::Client::builder()
        .user_agent(concat!("Didakt/", env!("CARGO_PKG_VERSION")))
        .redirect(Policy::none())
        .retry(retry::never())
        .timeout(API_TIMEOUT)
        .build()
        .map_err(io::Error::other)
}

pub(crate) fn retry_after(headers: &HeaderMap) -> Option<Duration> {
    let value = headers.get("retry-after")?.to_str().ok()?;
    if let Ok(seconds) = value.parse() {
        return Some(Duration::from_secs(seconds));
    }

    let date = OffsetDateTime::parse(value, &Rfc2822).ok()?;
    (date - OffsetDateTime::now_utc()).try_into().ok()
}
