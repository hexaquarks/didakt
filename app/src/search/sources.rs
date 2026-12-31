use serde::{Deserialize, Serialize};

use crate::catalog::Catalog;
use crate::provider::{Feed, OpenAlexFilter, Provider, Repository, Route};

/// Settings always enables a provider. A screen can narrow that set to none.
/// Persist names so the bit positions stay private to this process.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(try_from = "String", into = "String")]
pub(crate) struct Sources(u16);

impl Default for Sources {
    fn default() -> Self {
        Self::ALL
    }
}

impl Sources {
    pub(crate) const UNAVAILABLE: Self = Self(0);
    pub(crate) const ALL: Self = Self((1 << Provider::ALL.len()) - 1);
    pub(crate) const ARXIV: Self = Self(1);
    pub(crate) const OPEN_ALEX: Self = Self(2);
    pub(crate) const EUROPE_PMC: Self = Self(4);
    pub(crate) const ARXIV_OPEN_ALEX: Self = Self(Self::ARXIV.0 | Self::OPEN_ALEX.0);
    #[cfg(test)]
    pub(crate) const ARXIV_EUROPE_PMC: Self = Self(Self::ARXIV.0 | Self::EUROPE_PMC.0);

    #[cfg(test)]
    pub(crate) fn combinations() -> Vec<Self> {
        (0..=Self::ALL.0).map(Self).collect()
    }

    pub(crate) fn only(provider: Provider) -> Self {
        match provider {
            Provider::Arxiv => Self::ARXIV,
            Provider::OpenAlex => Self::OPEN_ALEX,
            Provider::EuropePmc => Self::EUROPE_PMC,
            Provider::Doaj => Self(8),
            Provider::Repository(repo) => Self(1 << (4 + repo as usize)),
        }
    }

    pub(crate) fn including(self, provider: Provider) -> Self {
        Self(self.0 | Self::only(provider).0)
    }

    pub(crate) fn intersect(self, enabled: Self) -> Self {
        Self(self.0 & enabled.0)
    }

    pub(crate) fn allows(self, provider: Provider) -> bool {
        self.intersect(Self::only(provider)) != Self::UNAVAILABLE
    }

    pub(crate) fn toggle(self, provider: Provider) -> Option<Self> {
        let updated = Self(self.0 ^ Self::only(provider).0);
        (updated != Self::UNAVAILABLE).then_some(updated)
    }

    pub(crate) fn global(self) -> Route {
        if self.allows(Provider::OpenAlex) {
            return Route::global();
        }
        if self.allows(Provider::Arxiv) {
            return Route::Arxiv(None);
        }
        if self.allows(Provider::EuropePmc) {
            return Route::EuropePmc(None);
        }

        if self.allows(Provider::Doaj) {
            return Route::Doaj(None);
        }

        Repository::ALL
            .into_iter()
            .find(|&repo| self.allows(Provider::Repository(repo)))
            .map(|repo| Route::Repository(repo, None))
            .unwrap_or_else(Route::global)
    }

    pub(crate) fn resolve(self, route: Route) -> Option<Route> {
        if self.allows(route.provider()) {
            return Some(route);
        }

        if let Some(alternate) = self.alternate(route, Feed::Recent) {
            return Some(alternate);
        }

        // A saved, native subscription and a folded topic never inherit a
        // different provider's scope. Only a shared row can change providers.
        if matches!(
            route,
            Route::OpenAlex(Some(OpenAlexFilter::Topic(_)))
                | Route::Doaj(_)
                | Route::EuropePmc(_)
                | Route::Repository(..)
        ) {
            return None;
        }

        Catalog::bundled()
            .by_route(route)?
            .route_with(Feed::Recent, |source| {
                matches!(
                    source,
                    Provider::Doaj | Provider::EuropePmc | Provider::Repository(_)
                ) && self.allows(source)
            })
    }

    pub(crate) fn alternate(self, route: Route, feed: Feed) -> Option<Route> {
        let alternate = Catalog::bundled().alternate(route, feed)?;
        self.allows(alternate.provider()).then_some(alternate)
    }

    pub(crate) fn tracks(self, subject: &str) -> bool {
        crate::taxonomy::subscription_route(subject)
            .is_some_and(|route| self.allows(route.provider()))
    }
}

fn setting_key(provider: Provider) -> &'static str {
    match provider {
        Provider::Arxiv => "arxiv",
        Provider::OpenAlex => "open_alex",
        Provider::EuropePmc => "europe_pmc",
        Provider::Doaj => "doaj",
        Provider::Repository(repo) => repo.key(),
    }
}

impl From<Sources> for String {
    fn from(value: Sources) -> Self {
        match value {
            Sources::ALL => "all".into(),
            Sources::ARXIV_OPEN_ALEX => "both".into(),
            _ => Provider::ALL
                .into_iter()
                .filter(|&provider| value.allows(provider))
                .map(setting_key)
                .collect::<Vec<_>>()
                .join("_"),
        }
    }
}

impl TryFrom<String> for Sources {
    type Error = &'static str;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        match value.as_str() {
            "all" => return Ok(Self::ALL),
            "both" => return Ok(Self::ARXIV_OPEN_ALEX),
            _ => {}
        }

        let mut selection = Self::UNAVAILABLE;
        let mut rest = value.as_str();
        for provider in Provider::ALL {
            if let Some(tail) = rest.strip_prefix(setting_key(provider)) {
                selection.0 |= Self::only(provider).0;
                rest = tail.strip_prefix('_').unwrap_or(tail);
            }
        }

        if selection == Self::UNAVAILABLE || String::from(selection) != value {
            return Err("unknown paper sources");
        }
        Ok(selection)
    }
}
