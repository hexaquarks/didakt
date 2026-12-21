use serde::{Deserialize, Serialize};

use super::{Feed, Provider, Route};
use crate::catalog::Catalog;

/// Settings always enables a provider. A screen can narrow that set to none.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Sources {
    #[default]
    All,
    #[serde(rename = "both")]
    ArxivOpenAlex,
    ArxivEuropePmc,
    OpenAlexEuropePmc,
    EuropePmc,
    Arxiv,
    OpenAlex,
    // A saved explicit choice can be paused by Settings, but never saved as empty.
    #[serde(skip)]
    Unavailable,
}

impl Sources {
    fn select(includes: impl Fn(Provider) -> bool) -> Self {
        match (
            includes(Provider::Arxiv),
            includes(Provider::OpenAlex),
            includes(Provider::EuropePmc),
        ) {
            (true, true, true) => Self::All,
            (true, true, false) => Self::ArxivOpenAlex,
            (true, false, true) => Self::ArxivEuropePmc,
            (false, true, true) => Self::OpenAlexEuropePmc,
            (true, false, false) => Self::Arxiv,
            (false, true, false) => Self::OpenAlex,
            (false, false, true) => Self::EuropePmc,
            (false, false, false) => Self::Unavailable,
        }
    }

    pub(crate) fn intersect(self, enabled: Self) -> Self {
        Self::select(|provider| self.allows(provider) && enabled.allows(provider))
    }

    pub(crate) fn allows(self, provider: Provider) -> bool {
        match self {
            Self::All => true,
            Self::Unavailable => false,
            Self::Arxiv => provider == Provider::Arxiv,
            Self::OpenAlex => provider == Provider::OpenAlex,
            Self::EuropePmc => provider == Provider::EuropePmc,
            Self::ArxivOpenAlex => provider != Provider::EuropePmc,
            Self::ArxivEuropePmc => provider != Provider::OpenAlex,
            Self::OpenAlexEuropePmc => provider != Provider::Arxiv,
        }
    }

    pub(crate) fn toggle(self, provider: Provider) -> Option<Self> {
        let updated = Self::select(|source| self.allows(source) != (source == provider));
        (updated != Self::Unavailable).then_some(updated)
    }

    pub(crate) fn global(self) -> Route {
        if self.allows(Provider::OpenAlex) {
            Route::global()
        } else if self == Self::EuropePmc {
            Route::EuropePmc(None)
        } else {
            Route::Arxiv(None)
        }
    }

    pub(crate) fn resolve(self, route: Route) -> Option<Route> {
        if self.allows(route.provider()) {
            return Some(route);
        }

        if let Some(alternate) = self.alternate(route, Feed::Recent) {
            return Some(alternate);
        }

        if self.allows(Provider::EuropePmc)
            && let Some(key) = Catalog::bundled().by_route(route)?.europe_pmc
            && !matches!(
                route,
                Route::OpenAlex(Some(super::OpenAlexFilter::Topic(_)))
            )
        {
            return Some(Route::EuropePmc(Some(key)));
        }

        None
    }

    pub(crate) fn alternate(self, route: Route, feed: Feed) -> Option<Route> {
        let alternate = Catalog::bundled().alternate(route, feed)?;
        self.allows(alternate.provider()).then_some(alternate)
    }

    // Checkpoints and publication windows belong to the exact starred source.
    pub(crate) fn tracks(self, subject: &str) -> bool {
        crate::taxonomy::subscription_route(subject)
            .is_some_and(|route| self.allows(route.provider()))
    }
}
