use serde::{Deserialize, Serialize};

use super::{Feed, Provider, Route};
use crate::catalog::Catalog;

/// Settings always enables a provider. A screen can narrow that set to none.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Sources {
    #[serde(skip)]
    Unavailable,
    Arxiv,
    OpenAlex,
    #[serde(rename = "both")]
    ArxivOpenAlex,
    EuropePmc,
    ArxivEuropePmc,
    OpenAlexEuropePmc,
    ArxivOpenAlexEuropePmc,
    Doaj,
    ArxivDoaj,
    OpenAlexDoaj,
    ArxivOpenAlexDoaj,
    EuropePmcDoaj,
    ArxivEuropePmcDoaj,
    OpenAlexEuropePmcDoaj,
    #[default]
    All,
}

impl Sources {
    // Each variant discriminant is a provider bitmask and its index in SETS.
    const SETS: [Self; 16] = [
        Self::Unavailable,
        Self::Arxiv,
        Self::OpenAlex,
        Self::ArxivOpenAlex,
        Self::EuropePmc,
        Self::ArxivEuropePmc,
        Self::OpenAlexEuropePmc,
        Self::ArxivOpenAlexEuropePmc,
        Self::Doaj,
        Self::ArxivDoaj,
        Self::OpenAlexDoaj,
        Self::ArxivOpenAlexDoaj,
        Self::EuropePmcDoaj,
        Self::ArxivEuropePmcDoaj,
        Self::OpenAlexEuropePmcDoaj,
        Self::All,
    ];

    fn mask(provider: Provider) -> usize {
        match provider {
            Provider::Arxiv => 1,
            Provider::OpenAlex => 2,
            Provider::EuropePmc => 4,
            Provider::Doaj => 8,
        }
    }

    pub(crate) fn intersect(self, enabled: Self) -> Self {
        Self::SETS[self as usize & enabled as usize]
    }

    pub(crate) fn allows(self, provider: Provider) -> bool {
        self as usize & Self::mask(provider) != 0
    }

    pub(crate) fn toggle(self, provider: Provider) -> Option<Self> {
        let updated = Self::SETS[self as usize ^ Self::mask(provider)];
        (updated != Self::Unavailable).then_some(updated)
    }

    pub(crate) fn global(self) -> Route {
        if self.allows(Provider::OpenAlex) {
            Route::global()
        } else if self == Self::Doaj {
            Route::Doaj(None)
        } else if self.allows(Provider::EuropePmc) && !self.allows(Provider::Arxiv) {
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

        // A native journal search never designates a different provider.
        // Only the shared catalog's primary route can select a journal scope.
        if matches!(
            route,
            Route::Doaj(_)
                | Route::EuropePmc(_)
                | Route::OpenAlex(Some(super::OpenAlexFilter::Topic(_)))
        ) {
            return None;
        }

        let subject = Catalog::bundled().by_route(route)?;
        subject.route_with(Feed::Recent, |provider| {
            matches!(provider, Provider::EuropePmc | Provider::Doaj) && self.allows(provider)
        })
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
