use time::{Date, OffsetDateTime};

use super::Route;

pub(crate) const MAX_RESULTS: usize = 25;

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

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum PublicationWindow {
    #[default]
    Any,
    Week,
    Month,
}

impl PublicationWindow {
    pub(crate) fn next(self) -> Self {
        match self {
            Self::Any => Self::Week,
            Self::Week => Self::Month,
            Self::Month => Self::Any,
        }
    }

    pub(crate) fn days(self) -> Option<i64> {
        match self {
            Self::Any => None,
            Self::Week => Some(7),
            Self::Month => Some(30),
        }
    }

    pub(crate) fn label(self) -> String {
        match self.days() {
            Some(days) => format!("Last {days} days"),
            None => "Any date".to_owned(),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Query {
    pub(crate) include_without_pdf: bool,
    pub(crate) start: usize,
    // Only the outgoing request carries the viewport hint. It never enters a provider URL.
    pub(crate) verification_target: Option<usize>,
    primary: Route,
    alternate: Option<Route>,
    pub(crate) terms: Vec<String>,
    pub(crate) feed: Feed,
    pub(crate) today: Date,
    pub(crate) window: PublicationWindow,
}

// Pasted API syntax must not change the selected scope.
fn search_terms(text: &str) -> impl Iterator<Item = &str> {
    text.split(|character: char| character.is_whitespace() || matches!(character, '"' | '\\'))
        .filter(|term| !term.is_empty())
}

impl Query {
    pub(crate) fn has_keywords(text: &str) -> bool {
        search_terms(text).next().is_some()
    }

    pub fn new(route: Route, text: &str) -> Option<Self> {
        let feed = if Self::has_keywords(text) && route.provider().supports(Feed::BestMatch) {
            Feed::BestMatch
        } else {
            Feed::Recent
        };

        Self::for_feed(
            route,
            text,
            feed,
            PublicationWindow::Any,
            OffsetDateTime::now_utc().date(),
        )
    }

    pub(crate) fn for_feed(
        route: Route,
        text: &str,
        feed: Feed,
        window: PublicationWindow,
        today: Date,
    ) -> Option<Self> {
        let terms: Vec<_> = search_terms(text).map(str::to_owned).collect();
        if !route.provider().supports(feed) || (feed == Feed::BestMatch && terms.is_empty()) {
            return None;
        }

        let window = if feed.is_trending() {
            if !matches!(route, Route::Arxiv(Some(_))) {
                return None;
            }

            PublicationWindow::Any
        } else {
            window
        };

        if matches!(
            route,
            Route::Arxiv(None)
                | Route::OpenAlex(None)
                | Route::EuropePmc(None)
                | Route::Repository(_, None)
        ) && terms.is_empty()
            && feed == Feed::Recent
            && window == PublicationWindow::Any
        {
            return None;
        }

        Some(Self {
            include_without_pdf: false,
            start: 0,
            verification_target: None,
            primary: route,
            alternate: None,
            terms,
            feed,
            today,
            window,
        })
    }

    pub fn route(&self) -> Route {
        self.alternate.unwrap_or(self.primary)
    }

    pub(crate) fn recover(&mut self, sources: super::Sources) -> bool {
        if self.start != 0 || self.alternate.is_some() {
            return false;
        }

        self.alternate = sources.alternate(self.primary, self.feed);
        self.alternate.is_some()
    }

    // Reselecting the current subject keeps its recovered pages. Cache keys,
    // in contrast, must still distinguish the two native routes.
    pub(crate) fn matches_selection(&self, selection: &Self) -> bool {
        self.include_without_pdf == selection.include_without_pdf
            && self.primary == selection.primary
            && self.terms == selection.terms
            && self.feed == selection.feed
            && self.today == selection.today
            && self.window == selection.window
    }

    pub fn terms(&self) -> &[String] {
        &self.terms
    }

    pub(crate) fn page(&self, start: usize) -> Self {
        Self {
            start,
            ..self.clone()
        }
    }

    pub(crate) fn is_regular(&self) -> bool {
        !self.feed.is_trending()
    }

    pub(crate) fn announcement_category(&self) -> Option<&str> {
        if self.start == 0
            && self.feed == Feed::Recent
            && self.terms.is_empty()
            && self.window == PublicationWindow::Any
            && let Route::Arxiv(category) = self.route()
        {
            return category;
        }

        None
    }
}
