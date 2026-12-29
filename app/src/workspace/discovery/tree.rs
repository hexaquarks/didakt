use std::{borrow::Cow, collections::HashSet, path::Path};

use crossterm::event::KeyCode;

use crate::{
    discovery::{Feed, Route, Sources},
    taxonomy::{BrowseNode, BrowseTree, Taxonomy},
};

use super::favorites::{Favorites, Star};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum CategoryList {
    #[default]
    All,
    Favorites,
}

impl CategoryList {
    pub(super) fn other(self) -> Self {
        match self {
            Self::All => Self::Favorites,
            Self::Favorites => Self::All,
        }
    }
}

// All groups related scopes on one node. Favorites can show several
// independently followed destinations for that same node.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct SubjectRow {
    pub index: usize,
    pub favorite: Option<Route>,
}

impl SubjectRow {
    pub(super) fn catalog(index: usize) -> Self {
        Self {
            index,
            favorite: None,
        }
    }
}

pub(super) struct SubjectTree {
    pub(super) sources: Sources,
    branches: HashSet<usize>,
    taxonomy: &'static BrowseTree,
    pub(super) native_route: Option<Route>,
    expanded: HashSet<usize>,
    pub(super) favorites: Favorites,
    last_browsed_favorite: Option<&'static str>,
    all_cursor: Option<SubjectRow>,
    pub(super) list: CategoryList,
    pub(super) filter: String,
    pub(super) cursor: Option<SubjectRow>,
}

pub(super) struct Origin {
    native_route: Option<Route>,
    expanded: HashSet<usize>,
    all_cursor: Option<SubjectRow>,
    list: CategoryList,
    filter: String,
    cursor: Option<SubjectRow>,
}

impl Default for SubjectTree {
    fn default() -> Self {
        let taxonomy = BrowseTree::bundled();

        Self {
            taxonomy,
            sources: Sources::ALL,
            branches: HashSet::new(),
            native_route: None,
            expanded: HashSet::new(),
            favorites: Favorites::default(),
            last_browsed_favorite: None,
            all_cursor: None,
            list: CategoryList::All,
            filter: String::new(),
            cursor: taxonomy.first_root().map(SubjectRow::catalog),
        }
    }
}

impl SubjectTree {
    pub(super) fn origin(&self) -> Origin {
        Origin {
            native_route: self.native_route,
            expanded: self.expanded.clone(),
            all_cursor: self.all_cursor,
            list: self.list,
            filter: self.filter.clone(),
            cursor: self.cursor,
        }
    }

    pub(super) fn restore(&mut self, origin: Origin) {
        self.native_route = origin.native_route;
        self.expanded = origin.expanded;
        self.all_cursor = origin.all_cursor;
        self.list = origin.list;
        self.filter = origin.filter;

        // Favorites can change while this visit is suspended.
        let visible = self.visible(&self.filter);
        self.cursor = origin
            .cursor
            .filter(|index| visible.contains(index))
            .or_else(|| visible.first().copied());
    }

    pub(super) fn with_profile(library: &Path) -> Self {
        Self {
            favorites: Favorites::with_profile(library),
            ..Self::default()
        }
    }

    pub(super) fn node(&self, index: usize) -> &BrowseNode {
        self.taxonomy.node(index)
    }

    pub(super) fn ancestor_names(&self, index: usize) -> Vec<&'static str> {
        let mut names: Vec<_> = self
            .taxonomy
            .ancestors(index)
            .map(|parent| {
                let row = SubjectRow::catalog(parent);
                let route = self.available_route_for_filter(row, "");
                self.node(parent).scope_name(route)
            })
            .collect();

        names.reverse();
        names
    }

    pub(super) fn subject_label(&self, index: usize) -> Cow<'static, str> {
        let node = self.node(index);
        let route = self.native_route.or_else(|| node.route(Feed::Recent));
        if let Some(Route::Arxiv(Some(code))) = route
            && node.arxiv.len() > 1
        {
            return Taxonomy::bundled().subject_label(code);
        }

        Cow::Borrowed(node.scope_name(self.native_route))
    }

    pub(super) fn index(&self, key: &str) -> Option<usize> {
        self.taxonomy.index(key)
    }

    pub(super) fn set_sources(&mut self, sources: Sources) {
        self.sources = sources;
        self.branches.clear();

        // Only the unfiltered hierarchy is stable across searches. Exact aliases
        // can address a different provider on the same row.
        if sources != Sources::ALL {
            for index in self.taxonomy.tree_indices() {
                let route = self.node(index).route(Feed::Recent);
                if route.and_then(|route| sources.resolve(route)).is_some() {
                    self.branches.extend(self.taxonomy.ancestors(index));
                }
            }
        }

        let visible = self.visible(&self.filter);
        if self.cursor.is_none_or(|index| !visible.contains(&index)) {
            self.cursor = visible.first().copied();
        }
    }

    pub(super) fn available_route(&self, row: SubjectRow) -> Option<Route> {
        self.available_route_for_filter(row, &self.filter)
    }

    pub(super) fn available_route_for_filter(
        &self,
        row: SubjectRow,
        filter: &str,
    ) -> Option<Route> {
        // A full native key is a request for that provider, even on a shared row.
        let node = self.node(row.index);
        let term = filter.trim();
        if !term.is_empty()
            && !node.matches_display_code(term)
            && let Some(route) = node.native_route(term)
            && !self.sources.allows(route.provider())
        {
            return None;
        }

        let route = self
            .route_for_filter(row, filter)
            .or_else(|| self.node(row.index).route(Feed::Recent))?;
        self.sources.resolve(route)
    }

    pub(super) fn has_children(&self, index: usize) -> bool {
        if self.sources != Sources::ALL {
            return self.branches.contains(&index);
        }

        self.taxonomy.has_children(index)
    }

    pub(super) fn matches_filter(&self, index: usize, words: &[&str]) -> bool {
        self.taxonomy.matches(index, words)
    }

    pub(super) fn depth(&self, index: usize) -> usize {
        self.taxonomy.ancestors(index).count()
    }

    pub(super) fn is_expanded(&self, index: usize) -> bool {
        self.expanded.contains(&index)
    }

    pub(super) fn visible(&self, filter: &str) -> Vec<SubjectRow> {
        if self.list == CategoryList::All {
            let enabled = |index| {
                self.available_route_for_filter(SubjectRow::catalog(index), filter)
                    .is_some()
            };
            let rows = if self.sources == Sources::ALL {
                self.taxonomy.visible(&self.expanded, filter)
            } else if filter.trim().is_empty() {
                let mut rows = self.taxonomy.visible(&self.expanded, "");
                rows.retain(|&index| self.branches.contains(&index) || enabled(index));
                rows
            } else {
                // Build paths from reachable matches only. Another available
                // child of a disabled match's parent cannot stand in for it.
                self.taxonomy.filtered(filter, |index| {
                    enabled(index)
                        || (self.branches.contains(&index)
                            && self.node(index).native_route(filter.trim()).is_none())
                })
            };

            return rows.into_iter().map(SubjectRow::catalog).collect();
        }

        let mut rows = self.favorite_rows(filter);
        if self.sources != Sources::ALL {
            // A paused subscription must not appear as a second copy of its equivalent.
            rows.retain(|&row| {
                row.favorite
                    .is_none_or(|route| self.sources.allows(route.provider()))
                    && self.favorite_for_filter(row, filter) == Some(true)
            });
        }

        rows
    }

    fn favorite_rows(&self, filter: &str) -> Vec<SubjectRow> {
        let term = filter.trim().to_lowercase();
        let words: Vec<_> = term.split_whitespace().collect();
        let mut rows = Vec::new();

        // Include historical shortcuts outside the ordinary field tree.
        for id in self.favorites.starred_ids() {
            let Some(index) = self.index(id) else {
                continue;
            };
            if !self.taxonomy.matches(index, &words) {
                continue;
            }

            let node = self.node(index);
            // Only a native key selects a specific route. Shared display codes
            // match every saved route for the subject, just like its name.
            if node.native_route(&term).is_some() {
                let row = SubjectRow::catalog(index);
                if let Some(route) = self.available_route_for_filter(row, filter) {
                    rows.push(SubjectRow {
                        index,
                        favorite: Some(route),
                    });
                }
            } else {
                let followed = node.subscription_keys().filter(|key| self.follows(key));
                let mut routes = followed.filter_map(|key| node.native_route(key)).peekable();
                if routes.peek().is_none() {
                    rows.push(SubjectRow::catalog(index));
                }
                rows.extend(routes.map(|route| SubjectRow {
                    index,
                    favorite: Some(route),
                }));
            }
        }

        // Keep the previous startup order for imported arXiv shortcuts.
        let official = Taxonomy::bundled().nodes();
        rows.sort_by_cached_key(|row| {
            let rank = match row.favorite {
                Some(Route::Arxiv(Some(code))) => {
                    official.iter().position(|entry| entry.code == code)
                }
                _ => None,
            };
            (rank.unwrap_or(official.len()), self.node(row.index).name)
        });

        rows
    }

    fn preferred_match(&self, visible: &[SubjectRow]) -> Option<SubjectRow> {
        let indices: Vec<_> = visible.iter().map(|row| row.index).collect();
        let index = self.taxonomy.preferred_match(&indices, &self.filter)?;

        // A display code such as math.PH can cover several saved shortcuts.
        // Prefer its usual destination only when that row is actually present.
        let node = self.node(index);
        if node.matches_display_code(self.filter.trim()) {
            let primary = SubjectRow {
                index,
                favorite: node.route(Feed::Recent),
            };
            if visible.contains(&primary) {
                return Some(primary);
            }
        }

        visible.iter().copied().find(|row| row.index == index)
    }

    // Following keeps the original arXiv codes and order, including cross-lists.
    pub(super) fn followed_codes(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.favorites.followed_codes()
    }

    pub(super) fn follows(&self, code: &str) -> bool {
        self.favorites.follows(code)
    }

    fn saved_route(&self, index: usize) -> Option<Route> {
        let node = self.node(index);
        let key = self.favorites.starred_route_key(node.id)?;
        node.native_route(key)
    }

    pub(super) fn requested_route(&self, row: SubjectRow) -> Option<Route> {
        self.route_for_filter(row, &self.filter)
    }

    pub(super) fn route_for_filter(&self, row: SubjectRow, filter: &str) -> Option<Route> {
        if row.favorite.is_some() {
            return row.favorite;
        }

        let index = row.index;
        let filter = filter.trim();
        let node = self.node(index);
        if let Some(route) = node.native_route(filter) {
            return Some(route);
        }

        if node.matches_display_code(filter) {
            // Keep the primary route after clearing an exact display-code search,
            // even when the first saved shortcut points to another provider.
            return node.route(Feed::Recent);
        }

        // A sidebar visit selects an exact route. Other rows and ordinary
        // name searches use their saved destination, even in All.
        if self.list == CategoryList::All
            && filter.is_empty()
            && let Some(route) = self.native_route
            && node.subscription_key(route).is_some()
            && self.sources.resolve(route).is_some()
        {
            return Some(route);
        }

        // A paused shortcut must not hide a shared catalog row. Favorites
        // and exact aliases above still keep their original destination.
        self.saved_route(index)
            .filter(|&route| self.sources.resolve(route).is_some())
    }

    fn star_for_route(&self, index: usize, route: Option<Route>) -> Star {
        let node = self.node(index);
        let native_key = route
            .filter(|route| Some(*route) != node.route(Feed::Recent))
            .map(|route| node.scope_code(Some(route)));

        Star {
            id: node.id,
            native_key,
        }
    }

    pub(super) fn is_favorite(&self, row: SubjectRow) -> bool {
        self.favorite_for_filter(row, &self.filter).unwrap_or(false)
    }

    pub(super) fn favorite_for_filter(&self, row: SubjectRow, filter: &str) -> Option<bool> {
        let route = self.available_route_for_filter(row, filter)?;
        let star = self.star_for_route(row.index, Some(route));
        Some(self.favorites.starred(star))
    }

    fn saved_scope(&self, key: &str) -> bool {
        let Some(index) = self.index(key) else {
            return false;
        };

        let route = self.node(index).native_route(key);
        self.favorites.starred(self.star_for_route(index, route))
    }

    pub(super) fn remember_browsed_subject(&mut self, index: usize) {
        let key = self.node(index).scope_code(self.native_route);
        if self.saved_scope(key) {
            self.last_browsed_favorite = Some(key);
        }
    }

    pub(super) fn preferred_favorite(&self) -> Option<&'static str> {
        self.last_browsed_favorite.or_else(|| {
            let row = *self.favorite_rows("").first()?;
            Some(self.node(row.index).scope_code(row.favorite))
        })
    }

    pub(super) fn favorites_error(&self) -> Option<&'static str> {
        self.favorites.error
    }

    pub(super) fn take_follow_change(&mut self) -> Option<String> {
        self.favorites.changes.pop_front()
    }

    pub(super) fn show_list(&mut self, list: CategoryList) {
        if list == self.list {
            return;
        }

        if list == CategoryList::Favorites {
            self.all_cursor = self.cursor;
            self.cursor = self.cursor.map(|row| {
                let favorite = self.available_route(row);
                SubjectRow {
                    index: row.index,
                    favorite,
                }
            });
        } else {
            self.cursor = self.all_cursor.take();
        }

        self.list = list;
        let visible = self.visible(&self.filter);
        if self.cursor.is_none_or(|index| !visible.contains(&index)) {
            self.cursor = self.preferred_match(&visible);
        }
    }

    pub(super) fn toggle_favorite(&mut self, row: SubjectRow) {
        let Some(route) = self.available_route(row) else {
            return;
        };

        let star = self.star_for_route(row.index, Some(route));
        self.update_favorites(|favorites| favorites.toggle(star));
    }

    pub(super) fn poll_favorites(&mut self) -> bool {
        let mut changed = false;

        while let Some(result) = self.favorites.take_result() {
            self.update_favorites(|favorites| favorites.apply_result(result));
            changed = true;
        }

        changed
    }

    fn update_favorites(&mut self, update: impl FnOnce(&mut Favorites)) {
        let previous_position = self
            .cursor
            .filter(|_| self.list == CategoryList::Favorites)
            .and_then(|cursor| {
                self.visible(&self.filter)
                    .iter()
                    .position(|&index| index == cursor)
            });
        update(&mut self.favorites);

        if self
            .last_browsed_favorite
            .is_some_and(|key| !self.saved_scope(key))
        {
            self.last_browsed_favorite = None;
        }

        if self.list != CategoryList::Favorites {
            return;
        }

        let visible = self.visible(&self.filter);
        if self.cursor.is_none_or(|cursor| !visible.contains(&cursor)) {
            let position = previous_position.unwrap_or_default();
            self.cursor = visible.get(position).or_else(|| visible.last()).copied();
        }
    }

    pub(super) fn set_filter(&mut self, filter: String) {
        let filter = filter.trim();
        if self.list == CategoryList::Favorites && self.filter != filter {
            self.all_cursor = None;
        }

        self.filter = filter.to_owned();
        let visible = self.visible(&self.filter);

        if self.filter.is_empty() {
            self.cursor = self.cursor.and_then(|row| {
                if visible.contains(&row) {
                    return Some(row);
                }

                if self.list == CategoryList::Favorites {
                    return visible
                        .iter()
                        .copied()
                        .find(|saved| saved.index == row.index);
                }

                self.taxonomy
                    .ancestors(row.index)
                    .map(SubjectRow::catalog)
                    .find(|ancestor| visible.contains(ancestor))
            });
        } else {
            self.cursor = self.preferred_match(&visible);
        }

        self.cursor = self.cursor.or_else(|| visible.first().copied());
    }

    pub(super) fn reveal_subject(&mut self, index: usize) {
        // Historical scopes remain active in Papers without introducing hidden rows in All.
        if self.node(index).domain() || self.node(index).folded() {
            let visible = self.visible("");
            if self.cursor.is_none_or(|cursor| !visible.contains(&cursor)) {
                self.cursor = visible.first().copied();
            }
            return;
        }

        self.expanded.extend(self.taxonomy.ancestors(index));
        self.cursor = Some(SubjectRow::catalog(index));
    }

    pub(super) fn open_filtered_branch(&mut self) -> Option<usize> {
        let row = self.cursor?;
        if self.filter.is_empty()
            || self.available_route(row).is_some()
            || !self.has_children(row.index)
        {
            return None;
        }

        // A provider can offer the children but no papers for the parent itself.
        self.filter.clear();
        self.expanded.extend(self.taxonomy.ancestors(row.index));
        self.expanded.insert(row.index);
        self.visible("").iter().position(|&item| item == row)
    }

    pub(super) fn toggle_branch(&mut self, index: usize) {
        if self.filter.is_empty() && self.has_children(index) && !self.expanded.remove(&index) {
            self.expanded.insert(index);
        }
    }

    pub(super) fn handle_key(&mut self, key: KeyCode) -> Option<SubjectRow> {
        match key {
            KeyCode::Up | KeyCode::Char('k') => self.move_cursor(false),
            KeyCode::Down | KeyCode::Char('j') => self.move_cursor(true),
            KeyCode::Home => self.cursor = self.visible(&self.filter).first().copied(),
            KeyCode::End => self.cursor = self.visible(&self.filter).last().copied(),
            KeyCode::Left | KeyCode::Char('h')
                if self.list == CategoryList::All && self.filter.is_empty() =>
            {
                self.collapse_or_go_to_parent();
            }
            KeyCode::Right | KeyCode::Char('l') => {
                if let Some(SubjectRow { index, .. }) = self.cursor
                    && self.list == CategoryList::All
                    && self.filter.is_empty()
                    && self.has_children(index)
                {
                    self.expanded.insert(index);
                }
            }
            KeyCode::Enter => {
                let row = self.cursor?;
                let index = row.index;
                if self.available_route(row).is_some() {
                    return Some(row);
                }

                self.toggle_branch(index);
            }
            _ => {}
        }

        None
    }

    fn move_cursor(&mut self, down: bool) {
        let visible = self.visible(&self.filter);
        let position = self
            .cursor
            .and_then(|index| visible.iter().position(|&row| row == index));

        self.cursor = match (position, down) {
            (None, true) => visible.first().copied(),
            (Some(position), true) => visible.get(position + 1).copied().or(self.cursor),
            (Some(position), false) => Some(visible[position.saturating_sub(1)]),
            (None, false) => visible.first().copied(),
        };
    }

    fn collapse_or_go_to_parent(&mut self) {
        let Some(SubjectRow { index, .. }) = self.cursor else {
            return;
        };

        if self.expanded.remove(&index) {
            return;
        }

        self.cursor = self
            .node(index)
            .parent
            .map(SubjectRow::catalog)
            .or(self.cursor);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_visible_subject_has_an_independent_round_trip_subscription() {
        use crate::taxonomy::subscription_route;

        const VISIBLE_SUBJECTS: usize = 415;

        let mut tree = SubjectTree::default();
        tree.expanded
            .extend(0..crate::catalog::Catalog::bundled().subjects().len());
        let rows = tree.visible("");
        assert_eq!(rows.len(), VISIBLE_SUBJECTS);

        for &row in &rows {
            tree.toggle_favorite(row);

            let key = tree
                .take_follow_change()
                .expect("subscription for visible row");
            assert_eq!(
                subscription_route(&key),
                tree.node(row.index).route(Feed::Recent)
            );
            assert_eq!(tree.index(&key), Some(row.index));
            assert!(tree.follows(&key));
            assert!(tree.is_favorite(row));
        }

        assert_eq!(tree.followed_codes().count(), rows.len());
        for index in rows {
            tree.toggle_favorite(index);
        }
        assert_eq!(tree.followed_codes().count(), 0);
    }

    #[test]
    fn starring_an_equivalent_route_preserves_the_paused_subscription() {
        let mut tree = SubjectTree::default();
        tree.set_filter("cs.AI".into());
        let index = tree.cursor.unwrap();
        tree.toggle_favorite(index);
        assert_eq!(tree.take_follow_change().as_deref(), Some("cs.AI"));

        tree.set_sources(Sources::OPEN_ALEX);
        assert!(!tree.is_favorite(index));
        tree.toggle_favorite(index);
        assert!(tree.is_favorite(index));
        assert_eq!(tree.take_follow_change().as_deref(), Some("subfield:1702"));

        tree.show_list(CategoryList::Favorites);
        for filter in ["", "cs.AI", "artificial intelligence"] {
            let rows = tree.visible(filter);
            assert_eq!(rows.len(), 1, "{filter}");
            assert_eq!(rows[0].favorite, tree.available_route(index));
        }

        tree.set_sources(Sources::ALL);
        assert_eq!(tree.visible("").len(), 2);
        assert!(tree.follows("cs.AI"));
        assert!(tree.follows("subfield:1702"));
    }

    #[test]
    fn a_paused_europe_favorite_keeps_the_shared_subject_searchable() {
        let mut tree = SubjectTree::default();
        tree.set_sources(Sources::EUROPE_PMC);
        tree.set_filter("mol.GN".into());
        let genomics = tree.cursor.unwrap();
        tree.toggle_favorite(genomics);
        assert!(tree.follows("epmc:genomics"));

        tree.set_sources(Sources::ARXIV);
        tree.set_filter("Genomics".into());
        assert!(tree.visible("Genomics").contains(&genomics));
        assert_eq!(
            tree.available_route(genomics),
            Some(Route::Arxiv(Some("q-bio.GN")))
        );
        assert!(!tree.is_favorite(genomics));

        tree.show_list(CategoryList::Favorites);
        assert!(tree.visible("").is_empty());
        tree.set_sources(Sources::EUROPE_PMC);
        assert_eq!(tree.visible("").len(), 1);
        assert!(tree.follows("epmc:genomics"));
    }

    #[test]
    fn paused_doaj_key_cannot_select_a_different_provider_or_inherit_its_star() {
        let mut tree = SubjectTree::default();
        tree.set_sources(Sources::only(crate::discovery::Provider::Doaj));
        tree.set_filter("doaj:genomics".into());
        let row = tree.cursor.unwrap();
        tree.toggle_favorite(row);
        assert!(tree.follows("doaj:genomics"));

        tree.set_sources(Sources::EUROPE_PMC);
        assert_eq!(tree.available_route(row), None);
        tree.set_filter("Genomics".into());
        assert_eq!(
            tree.available_route(row),
            Some(Route::EuropePmc(Some("epmc:genomics")))
        );
        assert!(!tree.is_favorite(row));
        tree.show_list(CategoryList::Favorites);
        assert!(tree.visible("").is_empty());
        tree.set_sources(Sources::only(crate::discovery::Provider::Doaj));
        assert_eq!(tree.visible("").len(), 1);
        assert!(tree.follows("doaj:genomics"));
    }

    #[test]
    fn doaj_native_filter_does_not_include_a_different_scope_with_the_same_prefix() {
        let mut tree = SubjectTree::default();
        tree.set_sources(Sources::only(crate::discovery::Provider::Doaj));
        let key = "doaj:linguistics";
        let other = tree
            .index("doaj:linguistics-and-language-social-sciences")
            .unwrap();
        let matches = tree.visible(key);
        assert!(matches.iter().any(|row| Some(row.index) == tree.index(key)));
        assert!(!matches.iter().any(|row| row.index == other));
        assert!(
            tree.visible("linguistics")
                .iter()
                .any(|row| row.index == other)
        );
    }

    #[test]
    fn doaj_alone_reaches_every_mapped_subject_by_its_shared_code() {
        let mut tree = SubjectTree::default();
        tree.set_sources(Sources::only(crate::discovery::Provider::Doaj));

        for subject in crate::catalog::Catalog::bundled().subjects() {
            let Some(key) = subject.doaj else {
                continue;
            };

            tree.set_filter(subject.code.into());
            let row = tree.cursor.expect(subject.code);
            assert_eq!(tree.node(row.index).id, subject.id);
            assert_eq!(tree.available_route(row), Some(Route::Doaj(Some(key))));
        }
    }

    #[test]
    fn repository_subjects_are_reachable_by_shared_label_and_exact_key() {
        use crate::discovery::{Provider, Repository};

        let mut tree = SubjectTree::default();
        for repo in Repository::ALL {
            tree.set_sources(Sources::only(Provider::Repository(repo)));
            for subject in crate::catalog::Catalog::bundled().subjects() {
                let Some(scope) = subject
                    .repositories
                    .iter()
                    .find(|scope| scope.repository == repo)
                else {
                    continue;
                };
                for filter in [subject.code, scope.key] {
                    tree.set_filter(filter.into());
                    let row = tree.cursor.expect(filter);
                    assert_eq!(tree.node(row.index).id, subject.id, "{filter}");
                    assert_eq!(tree.available_route(row), Some(scope.route()), "{filter}");
                }
            }
        }
    }

    #[test]
    fn repository_filters_drop_paths_with_no_enabled_match() {
        use crate::discovery::{Provider, Repository};

        let mut tree = SubjectTree::default();
        tree.set_sources(Sources::only(Provider::Repository(Repository::Hal)));
        assert!(tree.visible("subfield:3304").is_empty());
        assert!(tree.visible("psyarxiv:education").is_empty());
        assert!(!tree.visible("Education").is_empty());
        assert!(!tree.visible("soc.EDU").is_empty());
    }

    #[test]
    fn repository_filter_excludes_unrelated_folded_favorites() {
        let mut tree = SubjectTree::default();
        let topic = SubjectRow::catalog(tree.index("d422").unwrap());
        tree.toggle_favorite(topic);
        tree.show_list(CategoryList::Favorites);
        assert_eq!(tree.visible("T11958").len(), 1);
        assert!(tree.visible("hal:education").is_empty());
    }

    #[test]
    fn europe_alone_reaches_every_mapped_subject_by_its_shared_code() {
        let mut tree = SubjectTree::default();
        tree.set_sources(Sources::EUROPE_PMC);

        for subject in crate::catalog::Catalog::bundled().subjects() {
            let Some(key) = subject.europe_pmc else {
                continue;
            };

            tree.set_filter(subject.code.into());
            let row = tree.cursor.expect(subject.code);
            assert_eq!(tree.node(row.index).id, subject.id);
            assert_eq!(tree.available_route(row), Some(Route::EuropePmc(Some(key))));
        }
    }

    #[test]
    fn favorites_preview_and_apply_the_same_route_with_one_provider() {
        let mut tree = SubjectTree::default();
        tree.set_sources(Sources::ARXIV);
        tree.set_filter("stat.ML".into());
        let learning = tree.cursor.unwrap();
        tree.toggle_favorite(learning);
        tree.show_list(CategoryList::Favorites);

        for (key, starred) in [("cs.LG", false), ("stat.ML", true)] {
            let preview = tree.visible(key);
            tree.set_filter(key.into());
            assert_eq!(preview.first().copied(), tree.cursor);
            assert_eq!(tree.cursor.is_some(), starred);
        }

        let row = tree.cursor.unwrap();
        assert_eq!(row.index, learning.index);
        assert_eq!(row.favorite, Some(Route::Arxiv(Some("stat.ML"))));
    }

    #[test]
    fn ordinary_tree_uses_the_saved_route_until_an_exact_alias_is_selected() {
        let mut tree = SubjectTree::default();
        tree.set_filter("stat.ML".into());
        let row = tree.cursor.unwrap();
        tree.toggle_favorite(row);

        tree.set_filter(String::new());
        tree.reveal_subject(row.index);
        assert_eq!(
            tree.requested_route(row),
            Some(Route::Arxiv(Some("stat.ML")))
        );
        assert!(tree.is_favorite(row));

        tree.set_filter("cs.LG".into());
        assert_eq!(tree.cursor, Some(row));
        assert_eq!(tree.requested_route(row), Some(Route::Arxiv(Some("cs.LG"))));
        assert!(!tree.is_favorite(row));
    }

    #[test]
    fn opposite_routes_can_be_added_and_removed_without_losing_the_originals() {
        let library = tempfile::tempdir().unwrap();
        let mut tree = SubjectTree::with_profile(library.path());

        for key in ["field:17", "subfield:1702", "stat.ML"] {
            tree.set_filter(key.to_owned());
            tree.toggle_favorite(tree.cursor.unwrap());
        }
        drop(tree);

        let mut tree = SubjectTree::with_profile(library.path());
        assert_eq!(tree.followed_codes().count(), 3);
        assert!(tree.follows("subfield:1702"));
        assert!(tree.follows("stat.ML"));

        for key in ["cs.AI", "cs.LG"] {
            tree.set_filter(key.to_owned());
            let index = tree.cursor.unwrap();
            assert!(!tree.is_favorite(index));
            tree.toggle_favorite(index);
        }
        drop(tree);

        let mut tree = SubjectTree::with_profile(library.path());
        assert_eq!(tree.followed_codes().count(), 5);
        assert_eq!(tree.favorite_rows("").len(), 5);

        for key in ["cs.AI", "cs.LG"] {
            tree.set_filter(key.to_owned());
            assert!(tree.is_favorite(tree.cursor.unwrap()));
            tree.toggle_favorite(tree.cursor.unwrap());
        }
        drop(tree);

        let tree = SubjectTree::with_profile(library.path());
        assert_eq!(tree.followed_codes().count(), 3);

        for key in ["subfield:1702", "stat.ML", "field:17"] {
            assert!(tree.follows(key));
        }
    }

    #[test]
    fn restored_domain_stays_reachable_without_becoming_a_field() {
        let mut tree = SubjectTree::default();
        let domain = SubjectRow::catalog(tree.index("phySci").unwrap());
        tree.toggle_favorite(domain);
        tree.reveal_subject(domain.index);

        assert!(tree.filter.is_empty());
        assert!(!tree.visible("").contains(&domain));
        assert!(tree.node(tree.cursor.unwrap().index).field());
        assert!(tree.take_follow_change().is_none());

        tree.show_list(CategoryList::Favorites);
        let saved = tree.origin();
        assert_eq!(tree.visible(""), [domain]);

        tree.show_list(CategoryList::All);
        tree.restore(saved);
        assert_eq!(tree.cursor, Some(domain));
        assert_eq!(tree.visible(&tree.filter)[0], domain);
    }

    #[test]
    fn restarring_a_secondary_category_retains_the_original_subscription() {
        let mut tree = SubjectTree {
            native_route: Some(Route::Arxiv(Some("stat.ML"))),
            ..SubjectTree::default()
        };
        let index = SubjectRow::catalog(tree.index("stat.ML").unwrap());

        tree.toggle_favorite(index);
        tree.toggle_favorite(index);
        assert!(!tree.is_favorite(index));

        tree.toggle_favorite(index);
        assert_eq!(tree.followed_codes().collect::<Vec<_>>(), ["stat.ML"]);
    }

    #[test]
    fn changing_the_filter_in_favorites_focuses_the_match_in_all() {
        let mut tree = SubjectTree::default();
        tree.reveal_subject(tree.index("cs.AI").unwrap());
        tree.toggle_favorite(SubjectRow::catalog(tree.index("cs.LG").unwrap()));

        tree.show_list(CategoryList::Favorites);
        tree.set_filter("stat.ML".into());
        tree.show_list(CategoryList::All);

        let chosen = tree.handle_key(KeyCode::Enter).unwrap();
        assert_eq!(
            tree.requested_route(chosen),
            Some(Route::Arxiv(Some("stat.ML")))
        );
    }

    #[test]
    fn shared_codes_keep_the_saved_provider_when_all_sources_return() {
        for (code, name, key, subfield) in [
            (
                "mol.CR",
                "Cancer Research",
                "epmc:cancer-research",
                "subfield:1306",
            ),
            ("med.ONC", "Oncology", "epmc:oncology", "subfield:2730"),
            (
                "mol.CR",
                "Cancer Research",
                "doaj:cancer-research",
                "subfield:1306",
            ),
            (
                "bio",
                "Agriculture & Biology",
                "doaj:agriculture-biology",
                "field:11",
            ),
        ] {
            let route = crate::taxonomy::subscription_route(key).unwrap();
            let mut tree = SubjectTree::default();
            let only = if matches!(route, Route::Doaj(_)) {
                Sources::only(crate::discovery::Provider::Doaj)
            } else {
                Sources::EUROPE_PMC
            };
            tree.set_sources(only);
            tree.set_filter(code.into());
            tree.toggle_favorite(tree.cursor.unwrap());
            tree.show_list(CategoryList::Favorites);
            let saved = tree.cursor.unwrap();
            assert_eq!(saved.favorite, Some(route));

            tree.set_sources(Sources::ALL);
            assert_eq!(tree.cursor, Some(saved));
            assert!(tree.is_favorite(saved));
            assert_eq!(tree.visible(code), tree.visible(name));

            tree.show_list(CategoryList::All);
            tree.set_sources(Sources::OPEN_ALEX);
            tree.set_filter(code.into());
            let available = tree.cursor.unwrap();
            assert!(!tree.is_favorite(available));
            assert_eq!(
                tree.available_route(available),
                tree.node(available.index).native_route(subfield)
            );
            tree.set_sources(Sources::ALL);
            tree.set_filter(subfield.into());
            tree.toggle_favorite(tree.cursor.unwrap());
            tree.show_list(CategoryList::Favorites);
            let openalex = tree.cursor.unwrap();

            assert_eq!(tree.visible(code), [openalex, saved]);
            assert_eq!(tree.visible(name), [openalex, saved]);
            assert_eq!(tree.visible(key), [saved]);
            assert_eq!(tree.visible(subfield), [openalex]);

            tree.set_filter(code.into());
            tree.toggle_favorite(saved);
            assert_eq!(tree.visible(code), [openalex]);
            assert!(tree.follows(subfield));
            assert!(!tree.follows(key));
        }
    }

    #[test]
    fn earlier_display_codes_select_the_same_route_as_current_codes_in_favorites() {
        for (subfield, old, current, native) in [
            ("subfield:1304", "phys.BIO", "mol.BP", "physics.bio-ph"),
            ("subfield:1908", "phys.GEO", "geo.GPH", "physics.geo-ph"),
        ] {
            let mut tree = SubjectTree::default();
            tree.set_filter(subfield.into());
            let index = tree.index(subfield).unwrap();
            tree.toggle_favorite(SubjectRow::catalog(index));
            tree.show_list(CategoryList::Favorites);

            let saved = tree.node(index).native_route(subfield);
            for key in [old, &old.to_uppercase(), current, "", subfield] {
                tree.set_filter(key.into());
                let row = tree.cursor.unwrap();
                assert_eq!(row.index, index);
                assert_eq!(tree.requested_route(row), saved);
                assert!(tree.is_favorite(row));
            }

            tree.set_filter(native.into());
            let row = tree.cursor.unwrap();
            assert_eq!(tree.requested_route(row), Some(Route::Arxiv(Some(native))));
            assert!(!tree.is_favorite(row));
        }
    }

    #[test]
    fn exact_native_filters_override_prior_selections_in_favorites() {
        let mut tree = SubjectTree::default();
        for code in ["cs.LG", "cs.AR"] {
            tree.toggle_favorite(SubjectRow::catalog(tree.index(code).unwrap()));
        }
        tree.show_list(CategoryList::Favorites);
        tree.native_route = Some(Route::Arxiv(Some("cs.LG")));

        tree.set_filter("stat.ML".into());
        let learning = tree.cursor.unwrap();
        assert_eq!(
            tree.requested_route(learning),
            Some(Route::Arxiv(Some("stat.ML")))
        );

        tree.set_filter("subfield:1708".into());
        let hardware = tree.cursor.unwrap();
        let filter = crate::discovery::OpenAlexFilter::Subfield("1708");
        assert_eq!(
            tree.requested_route(hardware),
            Some(Route::OpenAlex(Some(filter)))
        );
    }
}
