use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    iter,
    sync::LazyLock,
};

use crate::{
    catalog::{Catalog, RepositoryScope, Subject},
    discovery::{Feed, OpenAlexFilter, Provider, Route},
};

use super::Taxonomy;

pub(crate) struct BrowseTree {
    nodes: Vec<BrowseNode>,
    by_id: HashMap<&'static str, usize>,
    by_code: HashMap<String, usize>,
    branches: HashSet<usize>,
    tree_order: Vec<usize>,
}

pub(crate) struct BrowseNode {
    pub id: &'static str,
    pub code: &'static str,
    pub name: &'static str,
    pub parent: Option<usize>,
    pub arxiv: &'static [&'static str],
    scope: Scope,
    openalex_name: Option<&'static str>,
    terms: String,
}

enum Scope {
    Subject(&'static Subject),
    Topic(OpenAlexFilter),
}

impl BrowseNode {
    // A Browse alias may cover several independent subscriptions. Store the
    // exact native key, even when the row normally displays a shorter code.
    pub fn subscription_key(&self, route: Route) -> Option<&'static str> {
        match route {
            Route::Arxiv(Some(code)) if self.arxiv.contains(&code) => Some(code),
            Route::OpenAlex(Some(filter)) if self.openalex_filter() == Some(filter) => {
                self.openalex_subscription()
            }
            Route::Repository(_, Some(key))
                if self
                    .repositories()
                    .iter()
                    .any(|scope| scope.route() == route) =>
            {
                Some(key)
            }
            Route::Doaj(Some(key)) if self.doaj_subscription() == Some(key) => Some(key),
            Route::EuropePmc(Some(key)) if self.europe_subscription() == Some(key) => Some(key),
            _ => None,
        }
    }

    fn doaj_subscription(&self) -> Option<&'static str> {
        match self.scope {
            Scope::Subject(subject) => subject.doaj,
            Scope::Topic(_) => None,
        }
    }

    fn repositories(&self) -> &'static [RepositoryScope] {
        match self.scope {
            Scope::Subject(subject) => &subject.repositories,
            Scope::Topic(_) => &[],
        }
    }

    fn europe_subscription(&self) -> Option<&'static str> {
        match self.scope {
            Scope::Subject(subject) => subject.europe_pmc,
            Scope::Topic(_) => None,
        }
    }

    pub fn subscription_keys(&self) -> impl Iterator<Item = &'static str> {
        self.arxiv.iter().copied().chain(self.external_keys())
    }

    fn external_keys(&self) -> impl Iterator<Item = &'static str> {
        self.openalex_subscription()
            .into_iter()
            .chain(self.europe_subscription())
            .chain(self.repositories().iter().map(|scope| scope.key))
            .chain(self.doaj_subscription())
    }

    pub(crate) fn openalex_subscription(&self) -> Option<&'static str> {
        match self.scope {
            Scope::Subject(subject) if !self.domain() => subject.openalex_key,
            _ => None,
        }
    }

    fn openalex_filter(&self) -> Option<OpenAlexFilter> {
        match self.scope {
            Scope::Subject(subject) => subject.openalex,
            Scope::Topic(filter) => Some(filter),
        }
    }

    pub fn domain(&self) -> bool {
        matches!(self.openalex_filter(), Some(OpenAlexFilter::Domain(_)))
    }

    pub fn field(&self) -> bool {
        matches!(self.openalex_filter(), Some(OpenAlexFilter::Field(_)))
    }

    pub fn folded(&self) -> bool {
        matches!(self.scope, Scope::Topic(_))
    }

    // Native aliases may select a different provider scope on the same row.
    pub fn display_codes(&self) -> impl Iterator<Item = &'static str> {
        let aliases = match self.scope {
            Scope::Subject(subject) => subject.aliases.as_slice(),
            Scope::Topic(_) => &[],
        };

        let previous = aliases
            .iter()
            .copied()
            .filter(|code| !self.arxiv.contains(code));
        iter::once(self.code).chain(previous)
    }

    pub fn matches_display_code(&self, key: &str) -> bool {
        self.display_codes()
            .any(|code| code.eq_ignore_ascii_case(key))
    }

    pub fn scope_code(&self, native: Option<Route>) -> &'static str {
        if native == self.route(Feed::Recent) {
            return self.code;
        }

        match (&self.scope, native) {
            (
                _,
                Some(
                    Route::Arxiv(Some(code))
                    | Route::EuropePmc(Some(code))
                    | Route::Doaj(Some(code))
                    | Route::Repository(_, Some(code)),
                ),
            ) => code,
            (Scope::Subject(subject), Some(Route::OpenAlex(_))) => {
                subject.openalex_key.unwrap_or(self.code)
            }
            _ => self.code,
        }
    }

    // Favorites store the native scope key. Only the rendered label should
    // substitute a field code and distinguish a second provider on the row.
    pub fn display_scope_code(
        &self,
        native: Option<Route>,
        also_shown: impl Fn(&str) -> bool,
    ) -> Cow<'static, str> {
        if let Some(route @ (Route::Doaj(_) | Route::EuropePmc(_) | Route::Repository(..))) = native
        {
            if self
                .subscription_keys()
                .any(|key| Some(key) != self.subscription_key(route) && also_shown(key))
            {
                return format!("{} {}", self.code, route.provider().name()).into();
            }

            return self.code.into();
        }

        if matches!(native, Some(Route::OpenAlex(_))) && !self.arxiv.is_empty() {
            return format!("{} OpenAlex", self.code).into();
        }

        self.scope_code(native).into()
    }

    pub fn scope_name(&self, native: Option<Route>) -> &'static str {
        // Native field names can duplicate their parent domain's title.
        if self.field() || self.domain() {
            return self.name;
        }

        if matches!(native, Some(Route::OpenAlex(_))) {
            return self.openalex_name.unwrap_or(self.name);
        }

        self.name
    }

    // Native keys can specify a different request from the shared row's default.
    pub fn native_route(&self, key: &str) -> Option<Route> {
        match self.scope {
            Scope::Subject(subject) => {
                if let Some(code) = subject.doaj
                    && code.eq_ignore_ascii_case(key)
                {
                    return Some(Route::Doaj(Some(code)));
                }
                if let Some(scope) = subject
                    .repositories
                    .iter()
                    .find(|scope| scope.key.eq_ignore_ascii_case(key))
                {
                    return Some(scope.route());
                }

                if let Some(code) = subject.europe_pmc
                    && code.eq_ignore_ascii_case(key)
                {
                    return Some(Route::EuropePmc(Some(code)));
                }

                if subject
                    .openalex_key
                    .is_some_and(|code| code.eq_ignore_ascii_case(key))
                {
                    return Some(Route::OpenAlex(subject.openalex));
                }

                self.arxiv
                    .iter()
                    .copied()
                    .find(|code| code.eq_ignore_ascii_case(key))
                    .map(|code| Route::Arxiv(Some(code)))
            }
            Scope::Topic(filter) => Some(Route::OpenAlex(Some(filter))),
        }
    }

    pub fn route(&self, feed: Feed) -> Option<Route> {
        match self.scope {
            Scope::Subject(subject) => subject.route(feed),
            Scope::Topic(filter) if Provider::OpenAlex.supports(feed) => {
                Some(Route::OpenAlex(Some(filter)))
            }
            Scope::Topic(_) => None,
        }
    }
}

impl BrowseTree {
    pub fn bundled() -> &'static Self {
        static TREE: LazyLock<BrowseTree> = LazyLock::new(BrowseTree::load);
        &TREE
    }

    fn load() -> Self {
        let catalog = Catalog::bundled();
        let mut nodes = Vec::new();
        let mut by_id = HashMap::new();
        let mut by_code = HashMap::new();
        let mut children = HashMap::<_, Vec<usize>>::new();
        let native_names = native_labels();

        for subject in catalog.subjects() {
            let index = nodes.len();
            // The catalog keeps native domain ancestry for routing. Browse starts at fields.
            let parent = match subject.openalex {
                Some(OpenAlexFilter::Field(_)) => None,
                _ => subject.parent.map(|id| by_id[id]),
            };
            by_id.insert(subject.id, index);

            let mut terms = vec![subject.name];
            for code in iter::once(subject.code)
                .chain(subject.aliases.iter().copied())
                .chain(subject.openalex_key)
                .chain(subject.europe_pmc)
                .chain(subject.repositories.iter().map(|scope| scope.key))
                .chain(subject.doaj)
            {
                if Some(code) != subject.openalex_key
                    && Some(code) != subject.doaj
                    && !subject.repositories.iter().any(|scope| scope.key == code)
                {
                    terms.push(code);
                }

                if let Some(&name) = native_names.get(code) {
                    terms.push(name);
                }

                by_code.insert(code.to_lowercase(), index);
            }

            let node = BrowseNode {
                id: subject.id,
                code: subject.code,
                name: subject.name,
                parent,
                arxiv: &subject.arxiv,
                scope: Scope::Subject(subject),
                openalex_name: subject.openalex_key.map(|key| native_names[key]),
                terms: terms.join(" ").to_lowercase(),
            };
            if !node.domain() {
                children.entry(parent).or_default().push(index);
            }
            nodes.push(node);
        }

        // Keep folded topics addressable for saved scopes and Favorites.
        for topic in catalog.topics() {
            let index = nodes.len();
            by_id.insert(topic.id, index);
            by_code.insert(topic.code.to_lowercase(), index);

            nodes.push(BrowseNode {
                id: topic.id,
                code: topic.code,
                name: topic.name,
                parent: Some(by_id[topic.parent]),
                arxiv: &[],
                scope: Scope::Topic(topic.filter),
                openalex_name: Some(topic.name),
                terms: [topic.name, topic.code, topic.id].join(" ").to_lowercase(),
            });
        }

        let branches = children.keys().filter_map(|&parent| parent).collect();
        let tree_order = ordered_branches(&nodes, children);

        Self {
            nodes,
            by_id,
            by_code,
            branches,
            tree_order,
        }
    }

    pub fn external_subscriptions(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.tree_order
            .iter()
            .flat_map(|&index| self.node(index).external_keys())
    }

    pub fn tree_indices(&self) -> impl Iterator<Item = usize> + '_ {
        self.tree_order.iter().copied()
    }

    pub fn first_root(&self) -> Option<usize> {
        self.tree_order.first().copied()
    }

    pub fn node(&self, index: usize) -> &BrowseNode {
        &self.nodes[index]
    }

    pub fn lookup(&self, code: &str) -> Option<&BrowseNode> {
        self.index(code).map(|index| self.node(index))
    }

    /// Use the catalog spelling for a paper tag. Preserve distinct native
    /// categories on shared arXiv rows so stat.ML never becomes cs.LG.
    pub fn paper_tag(&self, key: &str) -> Option<&'static str> {
        let node = self.lookup(key)?;
        if let Some(route @ Route::Arxiv(_)) = node.native_route(key) {
            return Some(node.scope_code(Some(route)));
        }

        // Earlier display codes still identify the same tag, even on shared rows.
        if !node.folded() && node.matches_display_code(key) {
            return Some(node.code);
        }

        // A folded topic has a catalog subject, but no compact code of its own.
        let subject = if node.folded() {
            self.node(node.parent?)
        } else {
            node
        };

        let Scope::Subject(entry) = subject.scope else {
            return None;
        };

        // Some shared rows cover distinct native scopes. Their arXiv tag
        // would misrepresent a paper matched only by the OpenAlex scope.
        if !entry.arxiv.is_empty() && !entry.interchangeable() && entry.openalex.is_some() {
            return None;
        }

        Some(entry.code)
    }

    pub fn index(&self, key: &str) -> Option<usize> {
        self.by_id
            .get(key)
            .or_else(|| self.by_code.get(&key.to_lowercase()))
            .copied()
    }

    pub fn ancestors(&self, index: usize) -> impl Iterator<Item = usize> {
        iter::successors(self.node(index).parent, |&parent| self.node(parent).parent)
    }

    pub fn has_children(&self, index: usize) -> bool {
        self.branches.contains(&index)
    }

    pub fn visible(&self, expanded: &HashSet<usize>, filter: &str) -> Vec<usize> {
        if filter.trim().is_empty() {
            return self
                .tree_order
                .iter()
                .copied()
                .filter(|&index| {
                    self.ancestors(index)
                        .all(|parent| expanded.contains(&parent))
                })
                .collect();
        }

        self.filtered(filter, |_| true)
    }

    pub(crate) fn filtered(&self, filter: &str, eligible: impl Fn(usize) -> bool) -> Vec<usize> {
        let term = filter.to_lowercase();
        let words: Vec<_> = term.split_whitespace().collect();
        let mut included = HashSet::new();
        for &index in &self.tree_order {
            if self.matches(index, &words) && eligible(index) {
                included.insert(index);
                included.extend(self.ancestors(index));
            }
        }

        self.tree_order
            .iter()
            .copied()
            .filter(|index| included.contains(index))
            .collect()
    }

    pub fn matches(&self, index: usize, words: &[&str]) -> bool {
        let node = self.node(index);

        // A native slug can be the prefix of another subject's key.
        if let [key] = words
            && key.starts_with("doaj:")
            && let Some(exact) = self.by_code.get(*key)
        {
            return index == *exact;
        }

        // A full provider key selects a native scope. Its numeric fragments aren't subject names.
        // A complete native key selects its scope without making fragments of
        // identifiers searchable as ordinary subject names.
        if let [key] = words
            && !node.folded()
            && node.native_route(key).is_some()
        {
            return true;
        }

        words.iter().all(|word| node.terms.contains(word))
    }

    // Exact names and aliases focus their own row without reordering the path.
    pub fn preferred_match(&self, rows: &[usize], filter: &str) -> Option<usize> {
        let term = filter.trim().to_lowercase();
        if let Some(index) = self.index(&term)
            && rows.contains(&index)
        {
            return Some(index);
        }

        let words: Vec<_> = term.split_whitespace().collect();
        let mut first = None;
        for &index in rows {
            let node = self.node(index);
            if node.name.eq_ignore_ascii_case(&term) {
                return Some(index);
            }

            if first.is_none() && self.matches(index, &words) {
                first = Some(index);
            }
        }

        first
    }
}

fn native_labels() -> HashMap<&'static str, &'static str> {
    let mut native_names: HashMap<_, _> = Taxonomy::bundled()
        .nodes()
        .iter()
        .map(|node| (node.code, node.name))
        .collect();

    native_names.extend(
        include_str!("../../data/openalex-topics.tsv")
            .lines()
            .filter_map(|row| row.split_once('\t')),
    );

    native_names
}

fn ordered_branches(
    nodes: &[BrowseNode],
    mut children: HashMap<Option<usize>, Vec<usize>>,
) -> Vec<usize> {
    let mut tree_order = Vec::new();
    let mut pending = Vec::from([None]);
    while let Some(parent) = pending.pop() {
        if let Some(index) = parent {
            tree_order.push(index);
        }

        if let Some(mut siblings) = children.remove(&parent) {
            siblings.sort_by_cached_key(|&index| nodes[index].name.to_lowercase());
            pending.extend(siblings.into_iter().rev().map(Some));
        }
    }

    tree_order
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn biomedical_labels_only_qualify_duplicate_subscriptions() {
        let key = "epmc:aging";
        let node = BrowseTree::bundled().lookup(key).unwrap();
        let route = Route::EuropePmc(Some(key));
        let other = node.openalex_subscription().unwrap();

        assert_eq!(node.scope_code(Some(route)), key);
        assert_eq!(node.scope_name(Some(route)), "Aging");
        assert_eq!(
            crate::taxonomy::subscription_details(key, &[key]).0,
            "mol.AGI"
        );
        assert_eq!(
            crate::taxonomy::subscription_details(key, &[other, key]).0,
            "mol.AGI Europe PMC"
        );
    }

    #[test]
    fn local_codes_keep_native_routes_and_searchable_display_labels() {
        let tree = BrowseTree::bundled();
        let subjects = [
            ("eess.SP", "cs.SP"),
            ("eess.AS", "cs.AS"),
            ("q-bio.MN", "mol.MN"),
            ("stat.TH", "math.TS"),
            ("nlin.AO", "phys.ASO"),
            ("q-fin.GN", "econ.GF"),
            ("hep-ex", "hep.EX"),
            ("hep-lat", "hep.LAT"),
            ("hep-ph", "hep.PH"),
            ("hep-th", "hep.TH"),
            ("nucl-ex", "nucl.EX"),
            ("nucl-th", "nucl.TH"),
            ("gr-qc", "gr.QC"),
            ("quant-ph", "quant.PH"),
            ("math-ph", "math.PH"),
        ];

        for (native, label) in subjects {
            let index = tree.index(native).unwrap();
            let node = tree.node(index);
            let route = Route::Arxiv(Some(native));

            assert_eq!(node.code, label);
            assert_eq!(node.route(Feed::Recent), Some(route));
            assert_eq!(node.subscription_key(route), Some(native));
            assert_eq!(
                crate::taxonomy::subscription_details(native, &[native]).0,
                label
            );
            assert_eq!(crate::taxonomy::subscription_label(native), label);
            assert_eq!(crate::taxonomy::subscription_route(label), None);

            for query in [native, label] {
                let rows = tree.visible(&HashSet::new(), query);
                assert_eq!(tree.preferred_match(&rows, query), Some(index));
                assert_eq!(tree.paper_tag(query), Some(label));
            }
        }
    }

    #[test]
    fn paper_tags_keep_exact_categories_and_use_only_known_catalog_mappings() {
        let tree = BrowseTree::bundled();
        for (key, expected) in [
            ("subfield:1703", "cs.CTM"),
            ("subfield:2614", "math.TCS"),
            ("topic:T11727", "cs.CTM"),
            ("d2062", "cs.CTM"),
            ("field:17", "cs"),
            ("subfield:1702", "cs.AI"),
            ("cs.CC", "cs.CC"),
            ("astro-ph.GA", "astro.GA"),
            ("math.GeoTop", "math.GEO"),
            ("phys.BIO", "mol.BP"),
            ("physics.bio-ph", "mol.BP"),
            ("physics.chem-ph", "chem.CP"),
            ("physics.geo-ph", "geo.GPH"),
            ("subfield:1908", "geo.GPH"),
            ("geo.GEO", "geo.GEO"),
            ("mol.BIO", "mol.BIO"),
            ("math.MP", "math.MP"),
            ("q-bio.BM", "mol.BM"),
            ("stat.ML", "stat.ML"),
            ("cs.LG", "cs.LG"),
            ("cs.SY", "cs.SY"),
            ("physics.acc-ph", "phys.ACC"),
            ("cs.AR", "cs.AR"),
        ] {
            assert_eq!(tree.paper_tag(key), Some(expected), "{key}");
        }

        for key in [
            "subfield:1708",
            "subfield:1304",
            "topic:T10540",
            "subfield:2207",
            "topic:unknown",
            "field:999",
            "comp.CTM",
            "cs.Fixture",
            "Computational Theory and Mathematics",
        ] {
            assert_eq!(tree.paper_tag(key), None, "{key}");
        }
    }

    #[test]
    fn every_browsable_code_and_alias_selects_its_own_row() {
        let tree = BrowseTree::bundled();

        for subject in Catalog::bundled().subjects() {
            let index = tree.index(subject.id).unwrap();
            if tree.node(index).domain() {
                continue;
            }

            for code in iter::once(&subject.code).chain(&subject.aliases) {
                let rows = tree.visible(&HashSet::new(), code);
                assert_eq!(tree.preferred_match(&rows, code), Some(index), "{code}");
            }
        }
    }

    #[test]
    fn expanded_tree_reaches_every_non_domain_subject_once() {
        let tree = BrowseTree::bundled();
        let visible = tree.visible(&tree.branches, "");
        let mut codes = HashSet::new();
        let mut visited = HashSet::new();

        for index in visible {
            let node = tree.node(index);
            assert!(codes.insert(node.code.to_lowercase()));
            assert!(node.parent.is_none_or(|parent| visited.contains(&parent)));
            assert!(tree.ancestors(index).count() < 3);
            assert_eq!(node.parent.is_none(), node.field());
            assert!(!node.domain());
            assert!(!node.folded());
            visited.insert(index);
        }

        assert_eq!(visited.len(), 415);
        let roots = tree.visible(&HashSet::new(), "");
        assert_eq!(roots.len(), 26);
        assert!(
            roots
                .iter()
                .map(|&index| tree.node(index).name.to_lowercase())
                .is_sorted()
        );

        for subject in Catalog::bundled().subjects() {
            let index = tree.index(subject.id).unwrap();
            let node = tree.node(index);
            assert_eq!(visited.contains(&index), !node.domain());
            if node.field() {
                let domain = tree.index(subject.parent.unwrap()).unwrap();
                assert!(tree.node(domain).domain());
                let full_name = node.openalex_name.unwrap();
                assert!(tree.visible(&HashSet::new(), full_name).contains(&index));
            }
        }
    }

    #[test]
    fn folded_topics_keep_their_native_filter_label_and_visible_parent() {
        let tree = BrowseTree::bundled();
        for topic in Catalog::bundled().topics() {
            let index = tree.index(topic.id).unwrap();
            let node = tree.node(index);

            assert_eq!(tree.index(topic.code), Some(index));
            assert_eq!(node.name, topic.name);
            assert_eq!(node.parent, tree.index(topic.parent));
            assert_eq!(
                node.route(Feed::Recent),
                Some(Route::OpenAlex(Some(topic.filter)))
            );
            assert_eq!(node.route(Feed::Hot), None);
        }
    }

    #[test]
    fn native_labels_and_codes_find_the_same_row_without_merging_related_scopes() {
        let tree = BrowseTree::bundled();
        let search = |term| tree.visible(&HashSet::new(), term);
        for (term, id) in [
            ("Hardware and Architecture", "d142"),
            ("Control and Systems Engineering", "d170"),
            ("Social Sciences", "d260"),
        ] {
            assert!(search(term).contains(&tree.index(id).unwrap()), "{term}");
        }

        for alias in ["phys.ACC", "physics.acc-ph", "PHYS.ACC"] {
            let index = *search(alias).last().unwrap();
            assert_eq!(tree.node(index).id, "d377");
            assert_eq!(
                tree.node(index).route(Feed::Recent),
                Some(Route::Arxiv(Some("physics.acc-ph")))
            );
        }

        let cancer = search("mol.CR");
        assert_eq!(tree.node(*cancer.last().unwrap()).code, "mol.CR");
        assert!(!cancer.contains(&tree.index("med.ONC").unwrap()));
    }

    #[test]
    fn filtered_paths_are_complete_ordered_subsets_of_the_ordinary_tree() {
        let tree = BrowseTree::bundled();
        let folded = HashSet::new();
        let ordinary = tree.visible(&tree.branches, "");

        for &index in &ordinary {
            let node = tree.node(index);
            for term in [node.name, node.code] {
                let rows = tree.visible(&folded, term);
                assert!(rows.contains(&index), "{term}");

                let included: HashSet<_> = rows.iter().copied().collect();
                let expected: Vec<_> = ordinary
                    .iter()
                    .copied()
                    .filter(|row| included.contains(row))
                    .collect();
                assert_eq!(rows, expected, "{term}");

                for row in rows {
                    assert!(
                        tree.ancestors(row).all(|parent| included.contains(&parent)),
                        "{term}"
                    );
                }
            }
        }

        let path = ["cs", "cs.AI", "cs.LG"].map(|code| tree.index(code).unwrap());
        for term in ["Machine Learning", "cs.LG", "stat.ML"] {
            assert_eq!(tree.visible(&folded, term), path);
        }

        for term in ["T13608", "domain:2", "d004", "1708", "phySci", "zznothing"] {
            assert!(tree.visible(&folded, term).is_empty(), "{term}");
        }
    }
}
