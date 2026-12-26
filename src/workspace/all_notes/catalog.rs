use std::{
    collections::{BTreeSet, HashMap, HashSet},
    fs, io,
    path::Path,
};

use pulldown_cmark::{Event, LinkType, Parser, Tag, TagEnd};
use time::{OffsetDateTime, UtcOffset};
use unicode_segmentation::UnicodeSegmentation;

use crate::{
    discovery::Provider,
    paper::{Paper, PaperId},
    paper_notes::PaperNotes,
    projects::{Project, ProjectId, Projects},
    taxonomy::BrowseTree,
    workspace::{activity, notebook_store, research::ResearchStore},
};

#[derive(Default)]
pub(in crate::workspace) struct Catalog {
    pub(super) notes: Vec<Entry>,
    pub(super) projects: Projects,
    pub(super) warning: Option<String>,
}

pub(super) struct Entry {
    pub title: String,
    pub source: Source,
    pub words: usize,
    pub added: Option<OffsetDateTime>,
    pub modified: OffsetDateTime,
    pub text: String,
    pub(super) references: Option<super::excerpt::ReferenceExcerpt>,
    searchable: String,
    subjects: BTreeSet<&'static str>,
}

#[derive(PartialEq)]
pub(super) enum Source {
    Paper(Box<Paper>),
    Notebook(ProjectId),
}

pub(super) struct ProjectFilter<'a> {
    id: ProjectId,
    papers: HashSet<&'a PaperId>,
}

impl<'a> ProjectFilter<'a> {
    pub(super) fn new(project: &'a Project) -> Self {
        Self {
            id: project.id(),
            papers: project.papers().iter().collect(),
        }
    }
}

#[derive(Default, Clone, Copy, PartialEq)]
pub(super) enum Kind {
    #[default]
    All,
    Paper,
    Notebook,
}

impl Kind {
    pub fn next(self) -> Self {
        match self {
            Self::All => Self::Paper,
            Self::Paper => Self::Notebook,
            Self::Notebook => Self::All,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All types",
            Self::Paper => "Paper notes",
            Self::Notebook => "Notebooks",
        }
    }
}

pub(super) fn local(at: OffsetDateTime) -> OffsetDateTime {
    let offset = UtcOffset::local_offset_at(at).unwrap_or(UtcOffset::UTC);
    at.checked_to_offset(offset).unwrap_or(at)
}

fn before_url(token: &str) -> &str {
    // Bare URLs can share a whitespace-delimited token with prose, as in See(https://…).
    let prefix = match token.split_once("://") {
        Some((scheme, _)) => scheme
            .trim_end_matches(|c: char| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')),
        None => token,
    };

    if let Some((before, _)) = prefix.split_once("www.")
        && !before.ends_with(char::is_alphanumeric)
    {
        return before;
    }

    prefix
}

fn token_words(mut token: &str) -> usize {
    let mut count = 0;
    while !token.is_empty() {
        let prose = before_url(token);
        count += prose.unicode_words().count();
        if prose.len() == token.len() {
            break;
        }

        // Resume after an enclosing delimiter, ignoring balanced pairs in the URL itself.
        let (open, close) = match prose.chars().next_back() {
            Some('(') => ('(', ')'),
            Some('[') => ('[', ']'),
            Some('{') => ('{', '}'),
            Some('‘') => ('‘', '’'),
            Some('“') => ('“', '”'),
            Some('"') => ('"', '"'),
            _ => break,
        };
        let url = &token[prose.len()..];
        let mut depth = 1;
        let end = url.find(|c| {
            if c == close {
                depth -= 1;
            } else if c == open {
                depth += 1;
            }
            depth == 0
        });
        let Some(end) = end else {
            break;
        };
        token = &url[end + close.len_utf8()..];
    }

    count
}

fn word_count(markdown: &str) -> usize {
    // Join inline formatting fragments before splitting words (e.g. astro**physics**).
    let mut visible = String::new();
    let mut autolink = false;
    for event in Parser::new_ext(markdown, crate::markdown::parser_options()) {
        match event {
            Event::Start(Tag::Link {
                link_type: LinkType::Autolink,
                ..
            }) => {
                autolink = true;
                visible.push(' ');
            }
            Event::End(TagEnd::Link) => autolink = false,
            Event::Text(_) if autolink => {}
            Event::Text(text)
            | Event::Code(text)
            | Event::InlineMath(text)
            | Event::DisplayMath(text) => {
                visible.push_str(&text);
            }
            Event::SoftBreak
            | Event::HardBreak
            | Event::Rule
            | Event::End(
                TagEnd::Paragraph
                | TagEnd::Heading(_)
                | TagEnd::Item
                | TagEnd::CodeBlock
                | TagEnd::TableCell,
            ) => {
                visible.push(' ');
            }
            _ => {}
        }
    }

    visible.split_whitespace().map(token_words).sum()
}

impl Entry {
    fn new(title: String, source: Source, modified: OffsetDateTime, text: String) -> Self {
        let searchable = format!("{title}\n{text}").to_lowercase();

        Self {
            title,
            source,
            words: word_count(&text),
            added: None,
            modified: local(modified),
            references: super::excerpt::ReferenceExcerpt::parse(&text),
            text,
            searchable,
            subjects: BTreeSet::new(),
        }
    }

    fn notebook(library: &Path, project: &Project) -> io::Result<Option<Self>> {
        let path = notebook_store::path(library, project.id());
        let Some(markdown) = notebook_store::load(&path)? else {
            return Ok(None);
        };

        // Transfer markers are bookkeeping, never part of search results or excerpts.
        let text = notebook_store::visible_markdown(&markdown);
        if text.trim().is_empty() {
            return Ok(None);
        }

        let modified = fs::metadata(path)?.modified()?.into();
        Ok(Some(Self::new(
            project.name().to_owned(),
            Source::Notebook(project.id()),
            modified,
            text,
        )))
    }

    pub fn matches(
        &self,
        query: &str,
        kind: Kind,
        project: Option<&ProjectFilter<'_>>,
        subjects: Option<&BTreeSet<String>>,
    ) -> bool {
        if let Some(selected) = subjects
            && !self.subjects.iter().any(|key| selected.contains(*key))
        {
            return false;
        }

        if !self.searchable.contains(query) {
            return false;
        }

        match &self.source {
            Source::Paper(paper) => {
                kind != Kind::Notebook
                    && project.is_none_or(|project| project.papers.contains(&paper.id))
            }
            Source::Notebook(id) => {
                kind != Kind::Paper && project.is_none_or(|project| project.id == *id)
            }
        }
    }
}

fn paper_subjects(categories: &[String]) -> BTreeSet<&'static str> {
    let tree = BrowseTree::bundled();
    let mut subjects = BTreeSet::new();

    for category in categories {
        let Some(index) = tree.index(category) else {
            continue;
        };
        let node = tree.node(index);

        // Shared Browse rows can represent distinct subscriptions. Only inherit
        // broader fields across providers, never another key on the same row.
        let Some(route) = node.native_route(category) else {
            continue;
        };
        subjects.extend(node.subscription_key(route));

        for parent in tree.ancestors(index) {
            let ancestor = tree.node(parent);
            if ancestor.field() || route.provider() == Provider::OpenAlex {
                subjects.extend(ancestor.openalex_subscription());
            }
        }
    }

    subjects
}

impl Catalog {
    // Imported notes may have no metadata sidecar. Only use the exact saved edition.
    pub(super) fn resolve_papers(&mut self, saved: &crate::library::SavedPapers) {
        let papers: HashMap<_, _> = saved
            .entries()
            .iter()
            .map(|entry| (&entry.paper.id, &entry.paper))
            .collect();

        let mut by_id = HashMap::new();
        for entry in &mut self.notes {
            let Source::Paper(paper) = &mut entry.source else {
                continue;
            };

            if paper.title == paper.id.to_string()
                && let Some(saved) = papers.get(&paper.id)
            {
                paper.as_mut().clone_from(*saved);
                entry.title.clone_from(&paper.title);
                entry
                    .searchable
                    .push_str(&format!("\n{}", paper.title.to_lowercase()));
            }

            let metadata = papers
                .get(&paper.id)
                .filter(|_| paper.categories.is_empty());
            let categories = metadata.map_or(&paper.categories, |saved| &saved.categories);
            entry.subjects = paper_subjects(categories);
            by_id.insert(paper.id.clone(), entry.subjects.clone());
        }

        // Include project members without notes as well as detached notes
        // whose metadata is no longer in the library.
        self.resolve_notebooks(&papers, &by_id);
    }

    fn resolve_notebooks(
        &mut self,
        papers: &HashMap<&PaperId, &Paper>,
        by_id: &HashMap<PaperId, BTreeSet<&'static str>>,
    ) {
        for entry in &mut self.notes {
            let Source::Notebook(id) = entry.source else {
                continue;
            };
            let Some(project) = self.projects.get(id) else {
                continue;
            };

            for member in project.papers() {
                if let Some(subjects) = by_id.get(member) {
                    entry.subjects.extend(subjects);
                } else if let Some(paper) = papers.get(member) {
                    entry.subjects.extend(paper_subjects(&paper.categories));
                }
            }
        }
    }

    pub(in crate::workspace) fn load(
        library: &Path,
        papers: &PaperNotes,
        research: &ResearchStore,
    ) -> Self {
        let mut catalog = Catalog::default();
        let mut warnings = Vec::new();
        match papers.list_with_warnings() {
            Ok((notes, issues)) => {
                warnings.extend(issues);
                for note in notes {
                    catalog.notes.push(Entry::new(
                        note.paper.title.clone(),
                        Source::Paper(Box::new(note.paper)),
                        note.modified_at,
                        note.markdown,
                    ));
                }
            }
            Err(error) => warnings.push(format!("Could not load paper notes. {error}")),
        }

        match research.load_projects() {
            Ok(projects) => catalog.projects = projects,
            Err(error) => warnings.push(format!("Could not load projects. {error}")),
        }
        for project in catalog.projects.records() {
            match Entry::notebook(library, project) {
                Ok(Some(entry)) => catalog.notes.push(entry),
                Ok(None) => {}
                Err(error) => warnings.push(format!("Could not read {}. {error}", project.name())),
            }
        }

        let additions = activity::document_additions(library);
        for entry in &mut catalog.notes {
            let target = match &entry.source {
                Source::Paper(paper) => activity::Target::Note(paper.id.clone()),
                Source::Notebook(id) => activity::Target::Notebook(*id),
            };
            entry.added = additions.get(&target).copied().map(local);
        }

        catalog.warning = warnings.first().map(|first| {
            if warnings.len() > 1 {
                format!("{} warnings. {first}", warnings.len())
            } else {
                first.clone()
            }
        });
        catalog
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::{projects::ProjectCommand, theme};

    fn notebook(text: String) -> Entry {
        let project = Projects::default()
            .apply(ProjectCommand::Create {
                name: "Survey".into(),
                papers: vec![],
            })
            .unwrap();

        Entry::new(
            "Survey".into(),
            Source::Notebook(project),
            OffsetDateTime::UNIX_EPOCH,
            text,
        )
    }

    #[test]
    fn all_notes_preserves_prose_around_enclosed_urls() {
        assert_eq!(word_count("See(https://example.org)today"), 2);
        assert_eq!(word_count("See(www.example.org)today"), 2);
        assert_eq!(word_count("See(https://example.org/a_(b)/c)today"), 2);
        assert_eq!(word_count("See“https://example.org”today"), 2);
        assert_eq!(word_count("(www.a.org)and(https://b.org)then"), 2);
        assert_eq!(word_count("(https://a.org)and(https://b.org)then"), 2);
    }

    #[test]
    fn all_notes_excludes_urls_beside_punctuation_without_losing_prose() {
        let linked = "[Kepler](didakt://arxiv/2501.01234/v1)’s orbit";
        assert_eq!(word_count(linked), 2);
        assert_eq!(word_count("Kepler’s orbit"), 2);

        assert_eq!(word_count("See(https://example.org) today"), 2);
        assert_eq!(word_count("See(www.example.org) today"), 2);
        assert_eq!(word_count("Read (www.example.com) now"), 2);
        assert_eq!(word_count("See:<https://example.org> today"), 2);
        assert_eq!(word_count("Review [this](https://example.org) now"), 3);
    }

    #[test]
    fn all_notes_counts_visible_words_in_formatted_notes() {
        let entry = notebook(
            concat!(
                "# **Survey**\n\n",
                "- [x] [One](didakt://arxiv/2610.90001/v1?p=7) ",
                "[Two](didakt://arxiv/2610.90001/v1?p=8) ",
                "[Three](didakt://arxiv/2610.90001/v2) ",
                "[Four](didakt://arxiv/2610.90002/v1)\n\n",
                "astro**physics** [source](https://example.com) <https://example.org>\n\n",
                "<!-- didakt-transfer:00000000-0000-0000-0000-000000000000 -->",
            )
            .into(),
        );

        assert_eq!(entry.words, 7);
    }

    #[test]
    fn all_notes_searches_hidden_destinations_but_only_highlights_visible_matches() {
        let destination = "didakt://arxiv/2610.90001/v1?p=7";
        let query = "?p=7";

        for (body, expected) in [
            (format!("[Orbit]({destination})"), "Overview"),
            ("Orbit ?p=7".to_owned(), "Orbit ?p=7"),
            (format!("[Orbit][ref]\n\n[ref]: {destination}"), "Overview"),
            (
                format!("[ref]:\n  {destination}\n\n[Orbit][ref]"),
                "Overview",
            ),
        ] {
            let entry = notebook(format!("Overview\n\n{body}"));

            assert!(entry.matches(query, Kind::All, None, None));
            let excerpt = entry.excerpt(query, 40);
            assert_eq!(excerpt.to_string(), expected);
            if expected == "Overview" {
                assert_eq!(excerpt.style, theme::muted());
            } else {
                assert!(excerpt.spans.iter().any(|span| {
                    span.content == query && span.style.fg == Some(theme::ATTENTION)
                }));
            }

            let label = entry.excerpt("orbit", 8);
            assert!(label.width() <= 8);
            assert!(label.spans.iter().any(|span| {
                span.content == "Orbit" && span.style.fg == Some(theme::ATTENTION)
            }));
        }
    }

    #[test]
    fn all_notes_keeps_literal_link_hits_with_and_without_reference_definitions() {
        let link = "[Orbit](didakt://arxiv/2610.90001/v1?p=7)";
        for literal in [
            format!("`{link}`"),
            format!(r"\{link}"),
            format!("~~{link}~~"),
        ] {
            for definition in ["", "\n\n[ref]: https://example.org"] {
                let entry = notebook(format!("Overview\n\n{literal}{definition}"));
                let excerpt = entry.excerpt("?p=7", 60);
                assert!(excerpt.to_string().contains(link));
                assert!(excerpt.spans.iter().any(|span| {
                    span.content == "?p=7" && span.style.fg == Some(theme::ATTENTION)
                }));
            }
        }
    }

    #[test]
    fn all_notes_keeps_visible_task_and_external_link_hits_with_reference_definitions() {
        for (line, query) in [
            ("- [x] Reviewed", "[x]"),
            ("- [ ] Pending", "[ ]"),
            ("[Manual](https://example.org/path?view=7)", "?view=7"),
        ] {
            for definition in ["", "\n\n[ref]: https://example.org"] {
                let entry = notebook(format!("Overview\n\n{line}{definition}"));
                let excerpt = entry.excerpt(query, 24);
                assert!(excerpt.width() <= 24);
                assert!(excerpt.spans.iter().any(|span| {
                    span.content == query && span.style.fg == Some(theme::ATTENTION)
                }));
            }
        }
    }

    #[test]
    fn all_notes_does_not_reparse_reference_labels_as_active_sources() {
        let literal = "[Orbit](didakt://arxiv/2610.90001/v1?p=7)";
        let destination = "didakt://arxiv/2610.90001/v1?p=8";
        for label in [
            format!("`{literal}`"),
            literal.replace("[Orbit]", r"\[Orbit\]"),
        ] {
            let entry = notebook(format!(
                "Overview\n\n[{label}][ref] and [Survey]({destination})\n\n[ref]: {destination}"
            ));

            let excerpt = entry.excerpt("?p=7", 80);
            assert!(excerpt.to_string().contains(literal));
            assert!(
                excerpt.spans.iter().any(|span| {
                    span.content == "?p=7" && span.style.fg == Some(theme::ATTENTION)
                })
            );
            assert_eq!(entry.excerpt("?p=8", 80).to_string(), "Overview");
            assert!(entry.excerpt("survey", 80).to_string().contains("Survey"));
        }
    }

    #[test]
    fn all_notes_inherits_fields_without_merging_provider_subscriptions() {
        let arxiv = paper_subjects(&["cs.AI".into()]);
        assert_eq!(arxiv, BTreeSet::from(["cs.AI", "field:17"]));

        let openalex = paper_subjects(&["subfield:1702".into()]);
        assert_eq!(openalex, BTreeSet::from(["subfield:1702", "field:17"]));

        let topic = paper_subjects(&["topic:T11727".into()]);
        assert!(topic.contains("subfield:1703"));
        assert!(topic.contains("field:17"));

        assert!(paper_subjects(&["future.XY".into()]).is_empty());
    }
}
