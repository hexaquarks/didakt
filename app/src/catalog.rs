use std::sync::LazyLock;

use crate::discovery::{Feed, OpenAlexFilter, Provider, Repository, Route};

mod load;
#[cfg(test)]
mod tests;

pub struct Catalog {
    subjects: Vec<Subject>,
    topics: Vec<Topic>,
}

#[derive(Debug)]
pub struct Subject {
    pub id: &'static str,
    pub parent: Option<&'static str>,
    pub code: &'static str,
    pub name: &'static str,
    pub aliases: Vec<&'static str>,
    pub related: Vec<&'static str>,
    pub arxiv: Vec<&'static str>,
    pub repositories: Vec<RepositoryScope>,
    pub europe_pmc: Option<&'static str>,
    pub doaj: Option<&'static str>,
    pub doaj_codes: Vec<&'static str>,
    pub doaj_terms: Vec<&'static str>,
    pub europe_terms: Vec<&'static str>,
    pub openalex_key: Option<&'static str>,
    pub openalex: Option<OpenAlexFilter>,
}

#[derive(Debug)]
pub struct RepositoryScope {
    pub repository: Repository,
    pub key: &'static str,
    pub filters: Vec<&'static str>,
}

impl RepositoryScope {
    pub fn route(&self) -> Route {
        Route::Repository(self.repository, Some(self.key))
    }
}

#[derive(Debug)]
pub struct Topic {
    pub id: &'static str,
    pub parent: &'static str,
    pub name: &'static str,
    pub code: &'static str,
    pub filter: OpenAlexFilter,
}

impl Catalog {
    pub fn bundled() -> &'static Self {
        static BUNDLED: LazyLock<Catalog> = LazyLock::new(load::bundled);
        &BUNDLED
    }

    pub fn subjects(&self) -> &[Subject] {
        &self.subjects
    }

    pub fn topics(&self) -> &[Topic] {
        &self.topics
    }

    fn visible(&self, id: &str) -> Option<&Subject> {
        self.subjects.iter().find(|subject| subject.id == id)
    }

    pub fn topic_by_id(&self, id: &str) -> Option<&Topic> {
        self.topics.iter().find(|topic| topic.id == id)
    }

    /// Locate the visible row. Use topic_by_id to retain a folded topic's exact filter.
    pub fn by_id(&self, id: &str) -> Option<&Subject> {
        self.visible(id).or_else(|| {
            let topic = self.topic_by_id(id)?;
            self.visible(topic.parent)
        })
    }

    pub fn by_code(&self, code: &str) -> Option<&Subject> {
        if let Some((level, _)) = code.split_once(':')
            && level.eq_ignore_ascii_case("topic")
        {
            let topic = self
                .topics
                .iter()
                .find(|topic| topic.code.eq_ignore_ascii_case(code))?;
            return self.visible(topic.parent);
        }

        self.subjects.iter().find(|subject| {
            subject.code.eq_ignore_ascii_case(code)
                || subject
                    .doaj
                    .is_some_and(|key| key.eq_ignore_ascii_case(code))
                || subject
                    .repositories
                    .iter()
                    .any(|scope| scope.key.eq_ignore_ascii_case(code))
                || subject
                    .europe_pmc
                    .is_some_and(|key| key.eq_ignore_ascii_case(code))
                || subject
                    .aliases
                    .iter()
                    .any(|alias| alias.eq_ignore_ascii_case(code))
                || subject
                    .openalex_key
                    .is_some_and(|key| key.eq_ignore_ascii_case(code))
        })
    }

    /// Locate the tree row for history. Replay the original route to preserve secondary
    /// arXiv categories and folded topics.
    pub fn by_route(&self, route: Route) -> Option<&Subject> {
        match route {
            Route::Arxiv(Some(code)) => self
                .subjects
                .iter()
                .find(|subject| subject.arxiv.contains(&code)),
            Route::OpenAlex(Some(filter @ OpenAlexFilter::Topic(_))) => {
                let topic = self.topics.iter().find(|topic| topic.filter == filter)?;
                self.visible(topic.parent)
            }
            Route::OpenAlex(Some(filter)) => self
                .subjects
                .iter()
                .find(|subject| subject.openalex == Some(filter)),
            Route::EuropePmc(Some(key)) => self
                .subjects
                .iter()
                .find(|subject| subject.europe_pmc == Some(key)),
            Route::Doaj(Some(key)) => self
                .subjects
                .iter()
                .find(|subject| subject.doaj == Some(key)),
            Route::Repository(_, Some(_)) => self.subjects.iter().find(|subject| {
                subject
                    .repositories
                    .iter()
                    .any(|scope| scope.route() == route)
            }),
            Route::Arxiv(None)
            | Route::OpenAlex(None)
            | Route::EuropePmc(None)
            | Route::Doaj(None)
            | Route::Repository(_, None) => None,
        }
    }

    /// A folded topic never inherits its parent's alternate.
    pub fn alternate(&self, route: Route, feed: Feed) -> Option<Route> {
        if matches!(
            route,
            Route::EuropePmc(_)
                | Route::Doaj(_)
                | Route::Repository(..)
                | Route::OpenAlex(Some(OpenAlexFilter::Topic(_)))
        ) || !route.provider().supports(feed)
        {
            return None;
        }

        let subject = self.by_route(route)?;
        if !subject.interchangeable() {
            return None;
        }

        // A keyword scope is selectable independently, never an automatic equivalent.
        subject.route_with(feed, |provider| {
            provider != route.provider() && matches!(provider, Provider::Arxiv | Provider::OpenAlex)
        })
    }
}

impl Subject {
    pub fn route(&self, feed: Feed) -> Option<Route> {
        self.route_with(feed, |_| true)
    }

    /// Test eligibility before choosing a single request, including when a source is down.
    pub fn route_with(&self, feed: Feed, available: impl Fn(Provider) -> bool) -> Option<Route> {
        if let Some(&first) = self.arxiv.first()
            && Provider::Arxiv.supports(feed)
            && available(Provider::Arxiv)
        {
            // Prefer the familiar native spelling for cross-listed subjects.
            let code = if self.arxiv.contains(&self.code) {
                self.code
            } else {
                first
            };
            return Some(Route::Arxiv(Some(code)));
        }

        if let Some(filter) = self.openalex
            && (self.arxiv.is_empty() || self.interchangeable())
            && Provider::OpenAlex.supports(feed)
            && available(Provider::OpenAlex)
        {
            return Some(Route::OpenAlex(Some(filter)));
        }

        if let Some(key) = self.europe_pmc
            && Provider::EuropePmc.supports(feed)
            && available(Provider::EuropePmc)
        {
            return Some(Route::EuropePmc(Some(key)));
        }

        if let Some(key) = self.doaj
            && Provider::Doaj.supports(feed)
            && available(Provider::Doaj)
        {
            return Some(Route::Doaj(Some(key)));
        }

        self.repositories
            .iter()
            .map(RepositoryScope::route)
            .find(|route| route.provider().supports(feed) && available(route.provider()))
    }

    pub(crate) fn interchangeable(&self) -> bool {
        // Hardware and Architecture includes cloud computing. Biological Physics extends
        // beyond molecular biophysics, and control engineering covers only part of Systems
        // and Control. Keep these and unreviewed pairs available only by direct lookup.
        matches!(
            self.id,
            "d003" // Artificial Intelligence
                | "d141" // Computer Vision and Pattern Recognition
                | "d143" // Human-Computer Interaction
                | "d145" // Signal Processing
                | "d152" // Geophysics
                | "d206" // Mathematical Physics
                | "d208" // Numerical Analysis
        )
    }
}
