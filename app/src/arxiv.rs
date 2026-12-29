mod announcements;
mod atom;
mod client;
mod coverage;
mod identifier;
mod query;
mod ranking;

pub use self::atom::{FeedError, SearchPage, parse_feed, parse_search_page};
pub use self::client::Client;
pub use self::coverage::{CoverageCompletion, CoverageRequest, CoverageResult};
pub(crate) use self::identifier::valid_arxiv_id;
pub(crate) use self::query::RANKING_SAMPLE_SIZE;
pub use self::query::Search;
