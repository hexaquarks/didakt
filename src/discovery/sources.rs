use serde::{Deserialize, Serialize};

use super::{Feed, Provider, Route};
use crate::catalog::Catalog;

/// Settings always enables a provider. A screen can narrow that set to none.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Sources {
    #[default]
    Both,
    Arxiv,
    OpenAlex,
    // A saved explicit choice can be paused by Settings, but never saved as empty.
    #[serde(skip)]
    Unavailable,
}

impl Sources {
    pub(crate) fn intersect(self, enabled: Self) -> Self {
        match self {
            Self::Both => enabled,
            Self::Arxiv if enabled.allows(Provider::Arxiv) => self,
            Self::OpenAlex if enabled.allows(Provider::OpenAlex) => self,
            _ => Self::Unavailable,
        }
    }

    pub(crate) fn allows(self, provider: Provider) -> bool {
        match self {
            Self::Both => true,
            Self::Unavailable => false,
            Self::Arxiv => provider == Provider::Arxiv,
            Self::OpenAlex => provider == Provider::OpenAlex,
        }
    }

    pub(crate) fn toggle(self, provider: Provider) -> Option<Self> {
        match (self, provider) {
            (Self::Both, Provider::Arxiv) => Some(Self::OpenAlex),
            (Self::Both, Provider::OpenAlex) => Some(Self::Arxiv),
            _ if !self.allows(provider) => Some(Self::Both),
            _ => None,
        }
    }

    pub(crate) fn global(self) -> Route {
        if self.allows(Provider::OpenAlex) {
            Route::global()
        } else {
            Route::Arxiv(None)
        }
    }

    pub(crate) fn resolve(self, route: Route) -> Option<Route> {
        if self.allows(route.provider()) {
            return Some(route);
        }

        self.alternate(route, Feed::Recent)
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
