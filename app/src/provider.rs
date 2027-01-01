mod repository;
pub use repository::Repository;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Feed {
    #[default]
    Recent,
    BestMatch,
    MostCited,
    Popular,
    Hot,
}

impl Feed {
    pub(crate) fn is_trending(self) -> bool {
        matches!(self, Self::Hot | Self::Popular)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Provider {
    Arxiv,
    OpenAlex,
    EuropePmc,
    Repository(Repository),
    Doaj,
}

impl Provider {
    pub(crate) const ALL: [Self; 4 + Repository::ALL.len()] = [
        Self::Arxiv,
        Self::OpenAlex,
        Self::EuropePmc,
        Self::Doaj,
        Self::Repository(Repository::Hal),
        Self::Repository(Repository::PsyArxiv),
        Self::Repository(Repository::Osti),
        Self::Repository(Repository::WorldBank),
        Self::Repository(Repository::Elife),
        Self::Repository(Repository::Usgs),
    ];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Arxiv => "arXiv",
            Self::OpenAlex => "OpenAlex",
            Self::EuropePmc => "Europe PMC",
            Self::Doaj => "DOAJ",
            Self::Repository(repo) => repo.name(),
        }
    }

    pub fn supports(self, feed: Feed) -> bool {
        match feed {
            Feed::Recent => true,
            Feed::BestMatch => self != Self::Repository(Repository::Usgs),
            Feed::MostCited => matches!(self, Self::OpenAlex | Self::EuropePmc),
            Feed::Hot | Feed::Popular => self == Self::Arxiv,
        }
    }

    pub(crate) fn verifies_pdfs(self) -> bool {
        self != Self::Arxiv
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OpenAlexFilter {
    Domain(&'static str),
    Field(&'static str),
    Subfield(&'static str),
    Topic(&'static str),
}

/// A missing native filter means a global search on the selected provider.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Route {
    Arxiv(Option<&'static str>),
    OpenAlex(Option<OpenAlexFilter>),
    Doaj(Option<&'static str>),
    EuropePmc(Option<&'static str>),
    Repository(Repository, Option<&'static str>),
}

impl Route {
    pub fn global() -> Self {
        Self::OpenAlex(None)
    }

    pub fn provider(self) -> Provider {
        match self {
            Self::Arxiv(_) => Provider::Arxiv,
            Self::OpenAlex(_) => Provider::OpenAlex,
            Self::Doaj(_) => Provider::Doaj,
            Self::EuropePmc(_) => Provider::EuropePmc,
            Self::Repository(repo, _) => Provider::Repository(repo),
        }
    }
}
