use std::collections::{HashMap, HashSet};
use std::io;

use roxmltree::{Document, Node, NodeId, ParsingOptions};
use time::{Date, OffsetDateTime};

use crate::paper::{Paper, PaperId, Publication};

use super::Notices;

const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
const Z: &str = "http://www.zotero.org/namespaces/export#";
const BIB: &str = "http://purl.org/net/biblio#";
const DC: &str = "http://purl.org/dc/elements/1.1/";
const TERMS: &str = "http://purl.org/dc/terms/";
const LINK: &str = "http://purl.org/rss/1.0/modules/link/";
const FOAF: &str = "http://xmlns.com/foaf/0.1/";
const PRISM: &str = "http://prismstandard.org/namespaces/1.2/basic/";

type Element<'a> = Node<'a, 'a>;

pub(super) struct Export {
    pub items: Vec<Item>,
    pub collections: Vec<Collection>,
}

pub(super) struct Item {
    pub paper: Paper,
    pub notes: String,
    pub attachments: Vec<String>,
}

pub(super) struct Collection {
    pub name: String,
    pub members: Vec<usize>,
}

pub(super) fn parse(xml: &str, notices: &mut Notices) -> io::Result<Export> {
    let options = ParsingOptions {
        nodes_limit: 1_500_000,
        allow_dtd: false,
        ..ParsingOptions::default()
    };
    let doc = Document::parse_with_options(xml, options)
        .map_err(|e| io::Error::other(format!("Invalid Zotero RDF at {}", e.pos())))?;
    validate_references(xml)?;
    let root = doc.root_element();
    if !root.has_tag_name((RDF, "RDF")) {
        return Err(io::Error::other("Expected a Zotero RDF export"));
    }

    let mut resources = HashMap::new();
    for node in root.children().filter(Node::is_element) {
        if let Some(key) = node.attribute((RDF, "about"))
            && resources.insert(key, node).is_some()
        {
            return Err(io::Error::other(
                "Ambiguous RDF export with repeated item IDs",
            ));
        }
    }

    let mut graph = Graph {
        resources,
        used: HashSet::new(),
    };
    let mut indexes = HashMap::new();
    let mut items = Vec::new();
    for node in root.children().filter(Node::is_element) {
        if is_child(node) || node.has_tag_name((Z, "Collection")) {
            continue;
        }

        let Some(kind) = field(node, Z, "itemType") else {
            continue;
        };
        let Some(title) = field(node, DC, "title").or_else(|| field(node, Z, "displayTitle"))
        else {
            notices.push(format!("Skipped untitled {kind}"));
            continue;
        };

        let (publication, identifier) = graph.publication(node, notices);
        let paper = metadata(node, title, &kind, publication, &identifier);
        let item = graph.item(node, paper, notices);
        indexes.insert(node.id(), items.len());
        items.push(item);
    }

    for node in root.children().filter(Node::is_element) {
        if !is_child(node) {
            if !node.has_tag_name((Z, "Collection"))
                && !graph.used.contains(&node.id())
                && text(node, Z, "itemType").is_none()
            {
                notices.push("Skipped a record without Zotero item type");
            }
            continue;
        }

        if !graph.used.contains(&node.id()) {
            let kind = if node.has_tag_name((BIB, "Memo")) {
                "note"
            } else {
                "attachment"
            };
            let name = field(node, DC, "title")
                .or_else(|| node.attribute((RDF, "about")).map(str::to_owned))
                .unwrap_or_default();
            notices.item(&name, &format!("Skipped standalone {kind}"));
        }
    }

    let collections = graph.collections(root, &indexes, notices);
    if items.is_empty() && collections.is_empty() {
        return Err(io::Error::other(
            "No titled Zotero items or collections found",
        ));
    }
    Ok(Export { items, collections })
}

// roxmltree substitutes U+FFFD for non-scalar numeric references. Check
// the original spelling after parsing, before it can change an item's identity.
fn validate_references(mut xml: &str) -> io::Result<()> {
    if !xml.contains("&#") {
        return Ok(());
    }

    while let Some(index) = xml.find(['<', '&']) {
        let token = &xml[index..];
        let terminator = if token.starts_with("<![CDATA[") {
            Some("]]>")
        } else if token.starts_with("<!--") {
            Some("-->")
        } else if token.starts_with("<?") {
            Some("?>")
        } else {
            None
        };

        if let Some(end) = terminator {
            xml = token.split_once(end).map_or("", |(_, rest)| rest);
            continue;
        }

        xml = &token[1..];
        if let Some(reference) = token.strip_prefix("&#")
            && let Some((digits, rest)) = reference.split_once(';')
        {
            let (value, radix) = digits
                .strip_prefix('x')
                .map_or((digits, 10), |hex| (hex, 16));
            if u32::from_str_radix(value, radix)
                .ok()
                .and_then(char::from_u32)
                .is_none()
            {
                return Err(io::Error::other(
                    "Invalid Unicode character reference in Zotero RDF",
                ));
            }
            xml = rest;
        }
    }
    Ok(())
}

fn is_child(node: Element<'_>) -> bool {
    node.has_tag_name((Z, "Attachment")) || node.has_tag_name((BIB, "Memo"))
}

struct Graph<'a> {
    resources: HashMap<&'a str, Element<'a>>,
    used: HashSet<NodeId>,
}

impl<'a> Graph<'a> {
    fn target(&self, link: Element<'a>) -> Option<Element<'a>> {
        match link.attribute((RDF, "resource")) {
            Some(id) => self.resources.get(id).copied(),
            None => link.first_element_child(),
        }
    }

    fn item(&mut self, node: Element<'a>, paper: Paper, notices: &mut Notices) -> Item {
        let mut tags = item_tags(node);
        let mut notes = Vec::new();
        let mut attachments = Vec::new();
        for link in node.children().filter(|child| {
            child.has_tag_name((LINK, "link")) || child.has_tag_name((TERMS, "isReferencedBy"))
        }) {
            let Some(child) = self.target(link).filter(|child| is_child(*child)) else {
                notices.item(&paper.title, "Missing note or attachment reference");
                continue;
            };
            if !self.used.insert(child.id()) {
                notices.item(&paper.title, "Skipped repeated note or attachment");
                continue;
            }

            tags.extend(item_tags(child));
            if child.has_tag_name((BIB, "Memo")) {
                if let Some(raw) = text(child, RDF, "value") {
                    notes.push(note_text(raw, &paper.title, notices));
                } else {
                    notices.item(&paper.title, "Skipped empty note");
                }
                continue;
            }

            if let Some(raw) = text(child, DC, "description") {
                notes.push(note_text(raw, &paper.title, notices));
            }
            let path = child
                .children()
                .find(|n| n.has_tag_name((Z, "path")))
                .and_then(|n| n.attribute((RDF, "resource")));
            match path {
                Some(path) if path.to_ascii_lowercase().ends_with(".pdf") => {
                    attachments.push(path.to_owned())
                }
                Some(_) => notices.item(&paper.title, "Skipped non-PDF attachment"),
                None => notices.item(
                    &paper.title,
                    "No local attachment. Export with files in Zotero",
                ),
            }
        }

        if !tags.is_empty() {
            notes.push(format!("Tags: {}", tags.join(", ")));
        }

        Item {
            paper,
            notes: notes.join("\n\n"),
            attachments,
        }
    }

    fn publication(&mut self, node: Element<'a>, notices: &mut Notices) -> (Publication, String) {
        let mut container = node;
        for _ in 0..2 {
            let Some(parent) = container
                .children()
                .find(|n| n.has_tag_name((TERMS, "isPartOf")))
                .and_then(|link| self.target(link))
                .filter(|parent| parent.tag_name().namespace() == Some(BIB))
            else {
                break;
            };
            // Zotero writes a distinct container for each item, even for
            // journals with the same ISSN. Never reuse another article’s DOI.
            if !self.used.insert(parent.id()) {
                notices.push("Skipped shared publication details");
                break;
            }
            container = parent;
            if !container.has_tag_name((BIB, "Part")) {
                break;
            }
        }

        let identifiers = node
            .children()
            .chain(container.children())
            .filter(|n| n.has_tag_name((DC, "identifier")))
            .filter_map(|n| match n.first_element_child() {
                Some(uri) if uri.has_tag_name((TERMS, "URI")) => text(uri, RDF, "value"),
                Some(_) => None,
                None => n.text().map(str::trim),
            });
        let doi = identifiers.clone().find_map(|value| {
            crate::citation::doi_identifier(value.strip_prefix("DOI ").unwrap_or(value))
        });
        let identifier = identifiers
            .filter(|value| !value.is_empty() && !value.starts_with("ISSN "))
            .find(|value| value.starts_with("ISBN ") || value.contains("://"))
            .unwrap_or_default()
            .to_owned();

        let pages = field(node, BIB, "pages");
        let (first_page, last_page) = match pages.as_deref().and_then(|s| s.split_once(['-', '–']))
        {
            Some((first, last)) => (Some(clean(first)), Some(clean(last))),
            None => (pages, None),
        };
        let publication = Publication {
            doi,
            venue: (container != node)
                .then(|| field(container, DC, "title"))
                .flatten(),
            volume: field(container, PRISM, "volume"),
            issue: field(container, PRISM, "number"),
            first_page,
            last_page,
            ..Publication::default()
        };
        (publication, identifier)
    }

    fn collections(
        &self,
        root: Element<'a>,
        items: &HashMap<NodeId, usize>,
        notices: &mut Notices,
    ) -> Vec<Collection> {
        let nodes: Vec<_> = root
            .children()
            .filter(|n| n.has_tag_name((Z, "Collection")))
            .collect();
        let mut parents = HashMap::new();
        let mut members = HashMap::new();
        for node in &nodes {
            let mut papers = Vec::new();
            let mut complete = true;
            for link in node
                .children()
                .filter(|n| n.has_tag_name((TERMS, "hasPart")))
            {
                let Some(target) = self.target(link) else {
                    complete = false;
                    continue;
                };
                if target.has_tag_name((Z, "Collection")) {
                    if parents.insert(target.id(), *node).is_some() {
                        notices.push("Collection has multiple parents. Using the last path");
                    }
                } else if let Some(index) = items.get(&target.id()) {
                    papers.push(*index);
                } else {
                    complete = false;
                }
            }
            if complete {
                members.insert(node.id(), papers);
            }
        }

        let mut collections = Vec::new();
        for node in nodes {
            let Some(name) = collection_path(node, &parents) else {
                notices.push("Skipped unnamed, cyclic or oversized collection path");
                continue;
            };
            if let Some(members) = members.remove(&node.id()) {
                collections.push(Collection { name, members });
            } else {
                notices.item(
                    &name,
                    "Skipped collection with missing or unsupported members",
                );
            }
        }
        collections
    }
}

fn collection_path<'a>(
    mut node: Element<'a>,
    parents: &HashMap<NodeId, Element<'a>>,
) -> Option<String> {
    let mut path = Vec::new();
    let mut bytes = 0;
    loop {
        let title = text(node, DC, "title")?;
        bytes += title.len();
        if path.len() >= 64 || bytes > 1024 {
            return None;
        }
        let title = clean(title);
        if title.is_empty() {
            return None;
        }
        path.push(title);
        let Some(parent) = parents.get(&node.id()) else {
            break;
        };
        node = *parent;
    }
    path.reverse();
    Some(path.join(" / "))
}

fn clean(value: &str) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace(char::is_control, "")
}

fn text<'a>(node: Element<'a>, ns: &str, name: &str) -> Option<&'a str> {
    node.children()
        .find(|n| n.has_tag_name((ns, name)))?
        .text()
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn field(node: Element<'_>, ns: &str, name: &str) -> Option<String> {
    text(node, ns, name).map(clean).filter(|s| !s.is_empty())
}

fn item_tags(node: Element<'_>) -> Vec<String> {
    node.children()
        .filter(|n| n.has_tag_name((DC, "subject")))
        .filter_map(|n| match n.first_element_child() {
            Some(tag) if tag.has_tag_name((Z, "AutomaticTag")) => field(tag, RDF, "value"),
            None => n.text().map(clean),
            _ => None,
        })
        .filter(|s| !s.is_empty())
        .collect()
}

fn note_text(raw: &str, title: &str, notices: &mut Notices) -> String {
    if !raw.contains('<') {
        return raw.lines().map(clean).collect::<Vec<_>>().join("\n");
    }

    let html = format!(
        "<note>{}</note>",
        raw.replace("&nbsp;", " ").replace("<br>", "<br/>")
    );
    let Ok(doc) = Document::parse(&html) else {
        notices.item(title, "Kept unrecognized note markup as text");
        return raw.lines().map(clean).collect::<Vec<_>>().join("\n");
    };
    let mut lines = String::new();
    for node in doc.descendants() {
        if node.is_text() {
            lines.push_str(node.text().unwrap_or_default());
        } else if node.is_element()
            && matches!(
                node.tag_name().name(),
                "p" | "br" | "li" | "div" | "tr" | "h1" | "h2" | "h3"
            )
        {
            lines.push('\n');
        } else if node.has_tag_name("img") {
            notices.item(title, "Skipped embedded note image");
        }
    }
    lines
        .trim()
        .lines()
        .map(clean)
        .collect::<Vec<_>>()
        .join("\n")
}

fn metadata(
    node: Element<'_>,
    title: String,
    kind: &str,
    publication: Publication,
    identifier: &str,
) -> Paper {
    let authors = node
        .children()
        .filter(|n| n.has_tag_name((BIB, "authors")))
        .flat_map(|authors| {
            authors
                .descendants()
                .filter(|n| n.has_tag_name((FOAF, "Person")))
        })
        .map(|person| {
            [
                field(person, FOAF, "givenName"),
                field(person, FOAF, "surname"),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" ")
        })
        .filter(|name| !name.is_empty())
        .collect::<Vec<_>>();

    let date = field(node, DC, "date").unwrap_or_default();
    let published_at = year(&date);

    // Zotero can assign a shared ISBN or URL to a different rdf:about on
    // each export. Use the fields on the item and its publication instead.
    let mut key = blake3::Hasher::new();
    for part in [
        kind,
        &title,
        &date,
        publication.doi.as_deref().unwrap_or(identifier),
        publication.venue.as_deref().unwrap_or_default(),
        publication.volume.as_deref().unwrap_or_default(),
        publication.issue.as_deref().unwrap_or_default(),
        publication.first_page.as_deref().unwrap_or_default(),
        publication.last_page.as_deref().unwrap_or_default(),
    ]
    .into_iter()
    .chain(authors.iter().map(String::as_str))
    {
        key.update(part.to_lowercase().as_bytes());
        key.update(&[0]);
    }
    Paper {
        id: PaperId::Zotero {
            zotero_id: key.finalize().to_string(),
            pdf_digest: None,
        },
        title,
        authors,
        summary: field(node, TERMS, "abstract").unwrap_or_default(),
        categories: Vec::new(),
        pdf_url: String::new(),
        pdf_check_failed: false,
        published_at,
        publication: publication.into_details(),
    }
}

fn year(date: &str) -> Option<OffsetDateTime> {
    let year = date
        .split(|ch: char| !ch.is_ascii_digit())
        .find(|part| part.len() == 4)?
        .parse()
        .ok()?;
    Some(
        Date::from_ordinal_date(year, 1)
            .ok()?
            .midnight()
            .assume_utc(),
    )
}
