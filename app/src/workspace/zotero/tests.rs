use std::fs;

use super::*;
use crate::paper_files::{external_edition, file_stem};
use crate::projects::ProjectCommand;

pub(super) const PDF: &[u8] = include_bytes!("../../../tests/fixtures/continuous-pages.pdf");
const SECOND_PDF: &[u8] = include_bytes!("../../../tests/fixtures/physical-pages.pdf");

pub(super) fn rdf(body: &str) -> String {
    format!(
        r##"<rdf:RDF
        xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"
        xmlns:z="http://www.zotero.org/namespaces/export#"
        xmlns:dc="http://purl.org/dc/elements/1.1/"
        xmlns:dcterms="http://purl.org/dc/terms/"
        xmlns:bib="http://purl.org/net/biblio#"
        xmlns:foaf="http://xmlns.com/foaf/0.1/"
        xmlns:prism="http://prismstandard.org/namespaces/1.2/basic/"
        xmlns:link="http://purl.org/rss/1.0/modules/link/">
        {body}
    </rdf:RDF>"##
    )
}

pub(super) const ARTICLE: &str = r##"
    <bib:Article rdf:about="#item_1">
        <z:itemType>journalArticle</z:itemType>
        <dc:title>Σ and 光</dc:title>
        <dc:date>July 2024</dc:date>
        <bib:authors><rdf:Seq>
            <rdf:li><foaf:Person>
                <foaf:givenName>Ana</foaf:givenName>
                <foaf:surname>Şen</foaf:surname>
            </foaf:Person></rdf:li>
        </rdf:Seq></bib:authors>
        <dcterms:abstract>Light &amp; matter</dcterms:abstract>
        <dcterms:isPartOf rdf:resource="urn:issn:1234"/>
        <bib:pages>1–10</bib:pages>
        <link:link rdf:resource="#file"/>
        <dcterms:isReferencedBy rdf:resource="#note"/>
        <dc:subject>light</dc:subject>
        <dc:subject><z:AutomaticTag><rdf:value>微</rdf:value></z:AutomaticTag></dc:subject>
    </bib:Article>
    <bib:Journal rdf:about="urn:issn:1234">
        <dc:title>Optics</dc:title>
        <dc:identifier>DOI 10.1234/light</dc:identifier>
        <prism:volume>19</prism:volume>
    </bib:Journal>
    <z:Attachment rdf:about="#file">
        <z:path rdf:resource="files/42/one%20copy.pdf"/>
    </z:Attachment>
    <bib:Memo rdf:about="#note">
        <rdf:value>&lt;p&gt;Read &lt;b&gt;again&lt;/b&gt;&lt;/p&gt;</rdf:value>
    </bib:Memo>
    <z:Collection rdf:about="#parent">
        <dc:title>Physics</dc:title>
        <dcterms:hasPart rdf:resource="#child"/>
    </z:Collection>
    <z:Collection rdf:about="#child">
        <dc:title>Photons</dc:title>
        <dcterms:hasPart rdf:resource="#item_1"/>
    </z:Collection>"##;

pub(super) const BOOK: &str = r##"<bib:Book rdf:about="#book">
    <z:itemType>book</z:itemType>
    <dc:title>Reference</dc:title>
</bib:Book>"##;

struct Profile {
    root: tempfile::TempDir,
    library: Library,
    cache: PdfCache,
    notes: PaperNotes,
    research: ResearchStore,
}

impl Profile {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let library = root.path().join("library");
        let pdf = root.path().join("pdf");
        fs::create_dir_all(root.path().join("files/42")).unwrap();

        Self {
            root,
            notes: PaperNotes::with_profile(&library, &pdf),
            cache: PdfCache::new(pdf),
            library: Library::new(library.clone()),
            research: ResearchStore::new(library),
        }
    }

    fn stores(&self) -> Stores<'_> {
        Stores {
            library: &self.library,
            cache: &self.cache,
            notes: &self.notes,
            research: &self.research,
        }
    }

    fn source(&self) -> PathBuf {
        self.root.path().join("files/42/one copy.pdf")
    }

    fn review(&self, body: &str) -> Plan {
        let path = self.root.path().join("Library.rdf");
        fs::write(&path, rdf(body)).unwrap();
        self.stores().review(&path, &Progress::default()).unwrap()
    }

    fn import(&self, body: &str) -> Report {
        self.stores()
            .import(self.review(body), &Progress::default())
    }
}

#[test]
fn review_reads_the_export_graph_without_writing_the_profile() {
    let profile = Profile::new();
    fs::write(profile.source(), PDF).unwrap();
    let plan = profile.review(&format!("{ARTICLE}{BOOK}"));
    assert!(plan.notices.lines.is_empty(), "{:?}", plan.notices.lines);
    assert_eq!(plan.editions.len(), 2);
    assert_eq!(plan.collections[1].name, "Physics / Photons");
    assert_eq!(plan.collections[1].members, [0]);

    let edition = &plan.editions[0];
    let paper = &edition.paper;
    assert_eq!(paper.title, "Σ and 光");
    assert_eq!(paper.authors, ["Ana Şen"]);
    assert_eq!(paper.published_at.unwrap().year(), 2024);
    assert_eq!(paper.summary, "Light & matter");
    assert_eq!(&*edition.notes, "Read again\n\nTags: light, 微");

    let details = paper.publication.as_ref().unwrap();
    assert_eq!(details.venue.as_deref(), Some("Optics"));
    assert_eq!(details.doi.as_deref(), Some("10.1234/light"));
    assert_eq!(details.volume.as_deref(), Some("19"));
    assert_eq!(details.last_page.as_deref(), Some("10"));
    assert!(edition.id.has_pdf());
    assert!(!plan.editions[1].id.has_pdf());

    for copy in &plan.editions {
        let stem = file_stem(&copy.id).unwrap();
        assert_eq!(external_edition(&stem).as_ref(), Some(&copy.id));
    }
    assert!(external_edition("zotero-../oops").is_none());
    assert!(external_edition("zotero-1234").is_none());
    assert!(!profile.library.directory().exists());
    assert!(!profile.cache.directory().exists());
}

#[test]
fn repeat_preserves_progress_saved_metadata_notes_and_cached_copy() {
    let profile = Profile::new();
    fs::write(profile.source(), PDF).unwrap();
    let report = profile.import(ARTICLE);
    assert_eq!(
        (report.saved, report.notes, report.projects, report.failed),
        (1, 1, 2, 0)
    );

    let saved = profile.library.load().unwrap();
    let id = &saved.entries()[0].paper.id;
    let position = ReadingPosition {
        page: 2,
        ..ReadingPosition::default()
    };
    profile.library.update_position(id, position).unwrap();
    let note = profile.notes.path(id).unwrap();
    fs::write(&note, "My edits").unwrap();
    let before = profile.library.load().unwrap();

    let changed = ARTICLE
        .replace("#item_1", "#item_77")
        .replace("Light &amp; matter", "Revision");
    let again = profile.import(&changed);
    assert_eq!(
        (
            again.saved,
            again.existing,
            again.kept_projects,
            again.failed
        ),
        (0, 1, 2, 0)
    );
    assert!(
        again
            .notices
            .lines
            .iter()
            .any(|s| s.contains("Kept existing notes"))
    );
    assert_eq!(profile.library.load().unwrap().entries(), before.entries());
    assert_eq!(fs::read_to_string(note).unwrap(), "My edits");
    assert_eq!(fs::read(profile.source()).unwrap(), PDF);

    let cache = profile.cache.cached_path(id).unwrap();
    assert_eq!(profile.cache.open(id, "").unwrap().path(), cache);
    fs::remove_file(&cache).unwrap();
    assert!(profile.cache.open(id, "").is_err());
    assert_eq!(profile.import(ARTICLE).failed, 0);
    assert_eq!(fs::read(cache).unwrap(), PDF);
}

#[test]
fn failed_copy_defers_its_project_and_retry_completes_the_membership() {
    let profile = Profile::new();
    fs::write(profile.source(), PDF).unwrap();
    let export = format!("{ARTICLE}{BOOK}");
    let plan = profile.review(&export);
    let id = plan.editions[0].id.clone();
    fs::write(profile.source(), SECOND_PDF).unwrap();

    let result = profile.stores().import(plan, &Progress::default());
    assert_eq!((result.saved, result.projects, result.failed), (1, 1, 2));
    assert!(!profile.cache.cached_path(&id).unwrap().exists());
    assert_eq!(profile.research.load_projects().unwrap().records().len(), 1);

    fs::write(profile.source(), PDF).unwrap();
    let retry = profile.import(&export);
    assert_eq!(
        (retry.saved, retry.existing, retry.projects, retry.failed),
        (1, 1, 1, 0)
    );
    let projects = profile.research.load_projects().unwrap();
    let child = projects
        .records()
        .iter()
        .find(|p| p.name() == "Physics / Photons")
        .unwrap();
    assert_eq!(child.papers(), &[id]);

    profile
        .research
        .apply_project(ProjectCommand::Archive(child.id()))
        .unwrap();
    assert_eq!(profile.import(&export).failed, 1);
    assert!(
        profile
            .research
            .load_projects()
            .unwrap()
            .get(child.id())
            .unwrap()
            .is_archived()
    );
}

#[test]
fn distinct_pdf_editions_share_a_work_and_duplicates_do_not_multiply() {
    let profile = Profile::new();
    fs::write(profile.source(), PDF).unwrap();
    fs::write(profile.root.path().join("files/second.pdf"), SECOND_PDF).unwrap();
    let links = r##"<link:link rdf:resource="#second"/>"##;
    let second = r##"<z:Attachment rdf:about="#second"><z:path rdf:resource="files/second.pdf"/></z:Attachment>"##;
    let body = ARTICLE.replace("</bib:Article>", &format!("{links}</bib:Article>{second}"));
    let duplicate = BOOK.replace("#book", "#other");
    let export = format!("{body}{BOOK}{duplicate}");
    let plan = profile.review(&export);
    assert_eq!(plan.editions.len(), 3);
    assert_eq!(plan.collections[1].members, [0, 1]);
    assert_ne!(plan.editions[0].id, plan.editions[1].id);
    assert_eq!(plan.editions[0].id.work_id(), plan.editions[1].id.work_id());
    assert!(plan.notices.lines.iter().any(|s| s.contains("Duplicate")));
    assert_eq!(profile.import(&export).saved, 3);
    assert_eq!(profile.import(&export).existing, 3);
}

#[test]
fn project_repeats_preserve_member_order_across_reversed_and_fileless_exports() {
    let profile = Profile::new();
    fs::write(profile.source(), PDF).unwrap();
    fs::write(profile.root.path().join("files/second.pdf"), SECOND_PDF).unwrap();
    let first = r##"<link:link rdf:resource="#file"/>"##;
    let second = r##"<link:link rdf:resource="#second"/>"##;
    let attachment = r##"<z:Attachment rdf:about="#second"><z:path rdf:resource="files/second.pdf"/></z:Attachment>"##;
    let original = ARTICLE.replace(first, &format!("{first}{second}"));
    assert_eq!(
        profile.import(&format!("{original}{attachment}")).projects,
        2
    );
    let before = profile.research.load_projects().unwrap();

    let reversed = ARTICLE.replace(first, &format!("{second}{first}"));
    let fileless = ARTICLE.replace(first, "");
    for export in [format!("{reversed}{attachment}"), fileless.clone()] {
        let plan = profile.review(&export);
        assert_eq!((plan.matching_projects, plan.conflicts), (2, 0));
        let report = profile.stores().import(plan, &Progress::default());
        assert_eq!((report.kept_projects, report.failed), (2, 0));
        let after = profile.research.load_projects().unwrap();
        for project in before.records() {
            let saved = after.get(project.id()).unwrap();
            assert_eq!(saved.papers(), project.papers());
        }
    }

    let child = before
        .records()
        .iter()
        .find(|p| !p.papers().is_empty())
        .unwrap();
    let cache = profile.cache.cached_path(&child.papers()[0]).unwrap();
    let original = fs::read(&cache).unwrap();
    fs::remove_file(&cache).unwrap();
    let renamed = fileless.replace("Photons", "Two copies");
    let incomplete = profile.review(&renamed);
    assert_eq!(incomplete.editions.len(), 1);
    assert_eq!(incomplete.collections.len(), 1);
    assert_eq!(profile.import(&renamed).projects, 0);

    fs::write(cache, original).unwrap();
    assert_eq!(profile.import(&renamed).projects, 1);
}

#[test]
fn missing_unsafe_or_invalid_attachments_never_escape_or_create_cache_files() {
    let profile = Profile::new();
    fs::write(profile.root.path().join("private.pdf"), PDF).unwrap();
    fs::write(profile.source(), b"%PDF-broken").unwrap();
    for path in [
        "files/no.pdf",
        "files/%FF.pdf",
        "files/42/one%20copy.pdf/nested.pdf",
        "files/42/one%20copy.pdf",
        "files/../private.pdf",
        "files/%2E%2E/private.pdf",
        "files/%2fprivate.pdf",
        "files/C:%5Cfoo.pdf",
        "https://example.com/a.pdf",
        "/private.pdf",
    ] {
        let plan = profile.review(&ARTICLE.replace("files/42/one%20copy.pdf", path));
        assert!(!plan.editions[0].id.has_pdf(), "{path}");
        assert!(plan.notices.lines.iter().any(|s| s.contains("Skipped PDF")));
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let target = profile.root.path().join("private.pdf");
        fs::remove_file(profile.source()).unwrap();
        symlink(&target, profile.source()).unwrap();
        assert!(!profile.review(ARTICLE).editions[0].id.has_pdf());
    }

    #[cfg(any(unix, windows))]
    {
        let target = profile.root.path().join("private.pdf");
        fs::remove_file(profile.source()).unwrap();
        fs::hard_link(&target, profile.source()).unwrap();
        assert!(!profile.review(ARTICLE).editions[0].id.has_pdf());
    }
    assert_eq!(profile.import(ARTICLE).saved, 1);
    assert!(!profile.cache.directory().exists());
}

#[test]
fn malformed_or_ambiguous_input_and_cancelled_review_do_not_write() {
    let profile = Profile::new();
    let path = profile.root.path().join("bad.rdf");
    for input in [
        b"\xff\xfe".to_vec(),
        b"<rdf>".to_vec(),
        b"<html/>".to_vec(),
        rdf("").into_bytes(),
        rdf(&format!("{BOOK}{BOOK}")).into_bytes(),
        format!("<!DOCTYPE rdf:RDF [<!ENTITY test 'value'>]>{}", rdf(BOOK)).into_bytes(),
    ] {
        fs::write(&path, input).unwrap();
        assert!(
            profile
                .stores()
                .review(&path, &Progress::default())
                .is_err()
        );
    }

    let plan = profile.review(BOOK);
    let progress = Progress::default();
    progress.stopped.store(true, Ordering::Relaxed);
    assert!(profile.stores().review(&path, &progress).is_err());
    let report = profile.stores().import(plan, &progress);
    assert!(report.stopped);
    assert!(!profile.library.directory().exists());
}

#[test]
fn invalid_scalar_references_fail_before_review_without_rejecting_literal_text() {
    let profile = Profile::new();
    let path = profile.root.path().join("invalid.rdf");
    for invalid in ["&#xD800;", "&#55296;", "&#x110000;"] {
        fs::write(&path, rdf(&BOOK.replace("Reference", invalid))).unwrap();
        let result = profile.stores().review(&path, &Progress::default());
        assert!(result.is_err());
    }
    assert!(!profile.library.directory().exists());

    let title = "� &#xFFFD; &#x1F4DA; <![CDATA[&#xD800;]]>";
    let valid = BOOK.replace("Reference", title);
    let plan = profile.review(&format!("<!-- &#55296; -->{valid}"));
    assert_eq!(plan.editions[0].paper.title, "� � 📚 &#xD800;");
}

#[test]
fn incomplete_collections_and_cycles_cannot_create_misleading_projects() {
    let profile = Profile::new();
    let missing = ARTICLE.replace("rdf:resource=\"#item_1\"", "rdf:resource=\"#missing\"");
    assert_eq!(profile.review(&missing).collections.len(), 1);
    let cycle = ARTICLE.replace("rdf:resource=\"#item_1\"", "rdf:resource=\"#parent\"");
    assert!(profile.review(&cycle).collections.is_empty());
}

#[test]
fn cached_conflict_preserves_highlights_and_both_pdf_files() {
    let profile = Profile::new();
    fs::write(profile.source(), PDF).unwrap();
    assert_eq!(profile.import(ARTICLE).saved, 1);

    let saved = profile.library.load().unwrap();
    let id = &saved.entries()[0].paper.id;
    let cache = profile.cache.cached_path(id).unwrap();
    let highlights = profile.library.directory().join("highlights");
    fs::create_dir_all(&highlights).unwrap();
    let path = highlights.join(format!("{}.json", file_stem(id).unwrap()));
    fs::write(&path, "Local highlights").unwrap();
    fs::write(&cache, SECOND_PDF).unwrap();

    let result = profile.import(ARTICLE);
    assert!(result.failed > 0);
    assert!(result.notices.lines[0].contains("Saved PDF differs"));
    assert_eq!(fs::read(&cache).unwrap(), SECOND_PDF);
    assert_eq!(fs::read(profile.source()).unwrap(), PDF);
    assert_eq!(fs::read_to_string(path).unwrap(), "Local highlights");
    assert_eq!(profile.library.load().unwrap().entries(), saved.entries());
}

#[test]
fn notes_failure_can_be_retried_after_the_paper_has_been_saved() {
    let profile = Profile::new();
    fs::create_dir_all(profile.library.directory()).unwrap();
    fs::write(profile.notes.directory(), "Not a directory").unwrap();
    let first = profile.import(ARTICLE);
    assert_eq!((first.saved, first.notes, first.failed), (1, 0, 1));
    assert_eq!(
        fs::read_to_string(profile.notes.directory()).unwrap(),
        "Not a directory"
    );

    fs::remove_file(profile.notes.directory()).unwrap();
    let retry = profile.import(ARTICLE);
    assert_eq!((retry.existing, retry.notes, retry.failed), (1, 1, 0));
    assert_eq!(profile.notes.list().unwrap().len(), 1);
}

#[test]
fn zotero_notebook_sources_require_the_exact_pdf_edition() {
    use crate::workspace::notebook_sources::{SourceLink, extract};

    let profile = Profile::new();
    fs::write(profile.source(), PDF).unwrap();
    let plan = profile.review(&format!("{ARTICLE}{BOOK}"));
    let source = SourceLink::new(plan.editions[0].id.clone(), None).unwrap();
    assert_eq!(extract(&source.markdown_link()), [source]);
    assert!(SourceLink::new(plan.editions[1].id.clone(), None).is_none());
}

#[test]
fn large_review_keeps_useful_unicode_records_and_bounds_warnings() {
    let profile = Profile::new();
    let mut export = String::new();
    for n in 0..2_500 {
        export.push_str(
            &BOOK
                .replace("#book", &format!("#item_{n}"))
                .replace("Reference", &format!("📚 本 {n}")),
        );
        export.push_str("<bib:Article><z:itemType>article</z:itemType></bib:Article>");
    }

    let plan = profile.review(&export);
    assert_eq!(plan.editions.len(), 2_500);
    assert_eq!(plan.editions[2499].paper.title, "📚 本 2499");
    assert_eq!(plan.notices.lines.len(), 500);
    assert_eq!(plan.notices.omitted, 2_000);
    assert!(!profile.library.directory().exists());
}

#[test]
fn publication_fields_distinguish_articles_and_do_not_depend_on_export_ids() {
    let profile = Profile::new();
    let first = ARTICLE.replace("DOI 10.1234/light", "ISBN 9780226458083");
    let second = first
        .replace("#item_1", "#item_2")
        .replace("#parent", "#other-parent")
        .replace("#child", "#other-child")
        .replace("#note", "#other-note")
        .replace("#file", "#other-file")
        .replace("urn:issn:1234", "urn:issn:5678")
        .replace("Optics", "Mechanics")
        .replace("Physics", "Dynamics")
        .replace("again", "later");
    let plan = profile.review(&format!("{first}{second}"));
    assert_eq!(plan.editions.len(), 2);
    assert_ne!(plan.editions[0].id, plan.editions[1].id);
    assert_ne!(plan.editions[0].notes, plan.editions[1].notes);
    assert_eq!(plan.collections[1].members, [0]);
    assert_eq!(plan.collections[3].members, [1]);

    let report = profile.stores().import(plan, &Progress::default());
    assert_eq!((report.saved, report.notes, report.projects), (2, 2, 4));
    let subset = second.replace("#item_2", "urn:isbn:9780226458083");
    let retry = profile.import(&subset);
    assert_eq!((retry.saved, retry.existing, retry.notes), (0, 1, 0));
}

#[test]
fn fileless_export_reuses_the_saved_pdf_for_a_new_project() {
    let profile = Profile::new();
    fs::write(profile.source(), PDF).unwrap();
    assert_eq!(profile.import(ARTICLE).saved, 1);
    let before = profile.library.load().unwrap();

    fs::remove_file(profile.source()).unwrap();
    let second = ARTICLE.replace("Photons", "Further reading");
    let plan = profile.review(&second);
    assert_eq!(plan.existing, 1);
    assert_eq!(plan.matching_projects, 1);
    assert_eq!(plan.editions[0].id, before.entries()[0].paper.id);
    assert!(
        plan.notices
            .lines
            .iter()
            .any(|s| s.contains("Restore files/42/one copy.pdf"))
    );

    let result = profile.stores().import(plan, &Progress::default());
    assert_eq!(
        (
            result.saved,
            result.existing,
            result.projects,
            result.failed
        ),
        (0, 1, 1, 0)
    );
    assert_eq!(profile.library.load().unwrap().entries(), before.entries());
    let projects = profile.research.load_projects().unwrap();
    let added = projects
        .records()
        .iter()
        .find(|p| p.name() == "Physics / Further reading")
        .unwrap();
    assert_eq!(added.papers(), &[before.entries()[0].paper.id.clone()]);
}

#[test]
fn review_distinguishes_conflicts_and_reports_a_pdf_removed_before_confirmation() {
    let profile = Profile::new();
    fs::write(profile.source(), PDF).unwrap();
    let plan = profile.review(ARTICLE);
    fs::remove_file(profile.source()).unwrap();
    let result = profile.stores().import(plan, &Progress::default());
    assert!(
        result
            .notices
            .lines
            .iter()
            .any(|s| s.contains("Restore files/42/one copy.pdf"))
    );

    fs::write(profile.source(), PDF).unwrap();
    assert_eq!(profile.import(ARTICLE).failed, 0);
    let conflict = profile.review(&ARTICLE.replace("Σ and 光", "Different paper"));
    assert_eq!((conflict.matching_projects, conflict.conflicts), (1, 1));
    assert!(
        conflict
            .notices
            .lines
            .iter()
            .any(|s| s.contains("Physics / Photons"))
    );
}

#[test]
fn busy_library_fails_promptly_without_pending_writes_and_can_be_retried() {
    let profile = Profile::new();
    fs::write(profile.source(), PDF).unwrap();
    let plan = profile.review(ARTICLE);
    let lock = profile.library.lock_writes().unwrap();
    let report = profile.stores().import(plan, &Progress::default());
    assert_eq!((report.saved, report.projects, report.failed), (0, 0, 1));
    assert!(report.notices.lines[0].contains("busy"));
    drop(lock);

    assert!(profile.library.load().unwrap().entries().is_empty());
    assert!(!profile.cache.directory().exists());
    assert_eq!(profile.import(ARTICLE).saved, 1);
}

#[test]
fn private_manuscript_survives_offline_reopen_queue_and_repeat_without_identifiers() {
    use crate::workspace::research::QueueCommand;

    let profile = Profile::new();
    let manuscript = ARTICLE
        .replace("journalArticle", "manuscript")
        .replace("Σ and 光", "Unpublished field notes")
        .replace("<dc:identifier>DOI 10.1234/light</dc:identifier>", "");
    fs::write(profile.source(), PDF).unwrap();
    let report = profile.import(&manuscript);
    assert_eq!(
        (report.saved, report.projects, report.notes, report.failed),
        (1, 2, 1, 0)
    );

    let library = Library::new(profile.library.directory().to_owned());
    let saved = library.load().unwrap();
    let paper = &saved.entries()[0].paper;
    assert_eq!(paper.title, "Unpublished field notes");
    assert!(paper.id.source_url().is_empty());
    assert!(paper.publication.as_ref().unwrap().doi.is_none());
    assert_eq!(
        profile.notes.read(&paper.id).unwrap().unwrap(),
        "Read again\n\nTags: light, 微"
    );

    let research = ResearchStore::new(library.directory().to_owned());
    research
        .apply_queue(QueueCommand::Add {
            id: paper.id.clone(),
            queued_at: time::OffsetDateTime::now_utc(),
            opened_at: None,
        })
        .unwrap();
    let again = profile.import(&manuscript);
    assert_eq!(
        (
            again.saved,
            again.existing,
            again.notes,
            again.kept_projects
        ),
        (0, 1, 0, 2)
    );
    let queue = research.load_queue().unwrap();
    assert_eq!(queue.up_next().len(), 1);
    assert_eq!(queue.up_next()[0].id, paper.id);

    fs::remove_file(profile.source()).unwrap();
    let cache = PdfCache::new(profile.cache.directory().to_owned());
    let document = cache.open(&paper.id, "").unwrap();
    assert_eq!(fs::read(document.path()).unwrap(), PDF);
}

#[test]
fn saved_byline_and_references_show_publication_data_without_import_ids() {
    use crate::citation::{CitationStyle, format_ris, format_set};
    use crate::workspace::library::row::saved_publication_line;

    let profile = Profile::new();
    fs::write(profile.source(), PDF).unwrap();
    assert_eq!(profile.import(&format!("{ARTICLE}{BOOK}")).saved, 2);
    let saved = profile.library.load().unwrap();
    for entry in saved.entries() {
        let paper = &entry.paper;
        let id = paper.id.to_string();
        for width in [18, 42, 120] {
            let (line, overflow) = saved_publication_line(paper, width);
            assert!(overflow.is_none());
            assert!(!line.to_string().contains("Zotero"));
            assert!(!line.to_string().contains(&id));
        }

        let ris = format_ris(&[paper]);
        assert!(ris.contains(&paper.title));
        assert!(!ris.contains("Zotero"));
        assert!(!ris.contains(&id));
        if paper.id.has_pdf() {
            assert!(ris.contains("DO  - 10.1234/light"));
            assert!(ris.contains("AU  - Şen, Ana"));
        }
        for style in CitationStyle::ALL {
            let citation = format_set(&[paper], style);
            assert!(citation.contains(&paper.title));
            assert!(!citation.contains("Zotero"));
            assert!(!citation.contains(&id));
        }
    }
}

#[test]
fn matching_doi_does_not_overwrite_a_discovered_edition_or_its_notes() {
    let profile = Profile::new();
    fs::write(profile.source(), PDF).unwrap();
    let mut discovered = (*profile.review(ARTICLE).editions[0].paper).clone();
    discovered.id = PaperId::new("2501.01234", std::num::NonZeroU32::MIN);
    let id = discovered.id.clone();
    let saved = profile.library.ensure_saved(discovered).unwrap();
    let path = profile.notes.path(&id).unwrap();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, "Personal notes").unwrap();

    let plan = profile.review(ARTICLE);
    assert!(
        plan.notices
            .lines
            .iter()
            .any(|line| line.contains("Same DOI"))
    );
    let result = profile.stores().import(plan, &Progress::default());
    assert_eq!((result.saved, result.failed), (1, 0));
    assert_eq!(profile.import(ARTICLE).existing, 1);
    let library = profile.library.load().unwrap();
    assert_eq!(library.entries().len(), 2);
    assert_eq!(library.record(&id), Some(&saved));
    assert_eq!(fs::read_to_string(path).unwrap(), "Personal notes");
}

#[test]
fn replaced_pdf_after_review_is_rejected_then_a_fresh_review_uses_the_new_bytes() {
    let profile = Profile::new();
    fs::write(profile.source(), PDF).unwrap();
    let plan = profile.review(ARTICLE);
    let original = plan.editions[0].id.clone();
    fs::write(profile.source(), SECOND_PDF).unwrap();
    let report = profile.stores().import(plan, &Progress::default());
    assert!(report.failed > 0);
    assert_eq!((report.saved, report.notes), (0, 0));
    assert!(!profile.cache.cached_path(&original).unwrap().exists());
    assert!(profile.library.load().unwrap().entries().is_empty());

    let retry = profile.import(ARTICLE);
    assert_eq!((retry.saved, retry.failed), (1, 0));
    let saved = profile.library.load().unwrap();
    let id = &saved.entries()[0].paper.id;
    assert_ne!(id, &original);
    assert_eq!(
        fs::read(profile.cache.cached_path(id).unwrap()).unwrap(),
        SECOND_PDF
    );
}

#[test]
fn restoring_a_missing_pdf_previews_a_separate_edition_and_preserves_project_and_note() {
    let profile = Profile::new();
    let initial = profile.import(ARTICLE);
    assert_eq!((initial.saved, initial.notes, initial.projects), (1, 1, 2));
    let before = profile.library.load().unwrap();
    let metadata = &before.entries()[0].paper.id;
    assert!(!metadata.has_pdf());
    let note = profile.notes.path(metadata).unwrap();
    fs::write(&note, "Edited locally").unwrap();

    fs::write(profile.source(), PDF).unwrap();
    let plan = profile.review(ARTICLE);
    assert_eq!((plan.existing, plan.conflicts), (0, 1));
    assert!(
        plan.notices
            .lines
            .iter()
            .any(|line| line.contains("New PDF edition"))
    );
    let pdf = plan.editions[0].id.clone();
    let result = profile.stores().import(plan, &Progress::default());
    assert_eq!(
        (result.saved, result.kept_projects, result.failed),
        (1, 1, 1)
    );

    let saved = profile.library.load().unwrap();
    assert_eq!(saved.readable_copy(metadata).unwrap().id, pdf);
    assert_eq!(fs::read_to_string(note).unwrap(), "Edited locally");
    let projects = profile.research.load_projects().unwrap();
    let child = projects
        .records()
        .iter()
        .find(|p| p.name() == "Physics / Photons")
        .unwrap();
    assert_eq!(child.papers(), std::slice::from_ref(metadata));
    let retry = profile.import(ARTICLE);
    assert_eq!((retry.saved, retry.existing, retry.notes), (0, 1, 0));
    assert_eq!(profile.library.load().unwrap().entries().len(), 2);
}

#[test]
fn corrected_metadata_and_changed_pagination_cannot_inherit_reader_progress() {
    let profile = Profile::new();
    fs::write(profile.source(), PDF).unwrap();
    assert_eq!(profile.import(ARTICLE).saved, 1);
    let first = profile.library.load().unwrap();
    let original = &first.entries()[0].paper.id;
    let position = ReadingPosition {
        page: 2,
        ..ReadingPosition::default()
    };
    profile.library.update_position(original, position).unwrap();

    let correction = ARTICLE.replace("Σ and 光", "Corrected title");
    let plan = profile.review(&correction);
    assert!(
        plan.notices
            .lines
            .iter()
            .any(|line| line.contains("Same DOI"))
    );
    assert_eq!(profile.import(&correction).saved, 1);

    fs::write(profile.source(), SECOND_PDF).unwrap();
    assert_eq!(profile.import(ARTICLE).saved, 1);
    let saved = profile.library.load().unwrap();
    assert_eq!(saved.entries().len(), 3);
    assert_eq!(saved.position(original), Some(position));
    for entry in saved
        .entries()
        .iter()
        .filter(|item| &item.paper.id != original)
    {
        assert_eq!(entry.position, ReadingPosition::default());
    }
    let repeated = Paper::repeated_titles(saved.entries().iter().map(|entry| &entry.paper));
    assert!(repeated.contains("Σ and 光"));
    assert!(!repeated.contains("Corrected title"));
    let hints: HashSet<_> = saved
        .entries()
        .iter()
        .filter(|entry| repeated.contains(&entry.paper.title))
        .map(|entry| entry.paper.identifier_prefix(true))
        .collect();
    assert_eq!(hints.len(), 2);
}

#[test]
fn mixed_library_retains_titled_items_without_doi_date_author_or_pdf() {
    let profile = Profile::new();
    let mut body = String::new();
    for kind in ["book", "thesis", "report", "patent", "dataset", "webpage"] {
        body.push_str(&format!(
            r#"<bib:Document><z:itemType>{kind}</z:itemType><dc:title>Private {kind}</dc:title></bib:Document>"#
        ));
    }
    let result = profile.import(&body);
    assert_eq!((result.saved, result.failed), (6, 0));
    let saved = profile.library.load().unwrap();
    assert_eq!(saved.entries().len(), 6);
    for record in saved.entries() {
        let paper = &record.paper;
        assert!(!paper.id.has_pdf());
        assert!(paper.authors.is_empty());
        assert!(paper.published_at.is_none());
        assert!(paper.identifier_prefix(false).is_empty());
        assert!(paper.id.source_url().is_empty());
    }
    assert_eq!(profile.import(&body).existing, 6);
}

#[test]
fn metadata_only_details_show_the_citation_and_availability_without_a_local_identifier() {
    use crate::workspace::paper_information::Dialog;
    use ratatui::{Terminal, backend::TestBackend};

    let profile = Profile::new();
    assert_eq!(profile.import(ARTICLE).saved, 1);
    let saved = profile.library.load().unwrap();
    let paper = &saved.entries()[0].paper;
    let dialog = Dialog::with_availability(paper, "No readable PDF");
    for width in [54, 110] {
        let mut terminal = Terminal::new(TestBackend::new(width, 30)).unwrap();
        terminal.draw(|frame| dialog.draw(frame, None)).unwrap();
        let text = terminal.backend().to_string();
        for expected in [
            "Ana Şen",
            "Optics",
            "10.1234/light",
            "2024",
            "No readable PDF",
        ] {
            assert!(text.contains(expected), "{text}");
        }
        assert!(!text.contains("Zotero"));
        assert!(!text.contains(&paper.id.to_string()));
    }
}

#[test]
fn identical_titles_remain_distinguishable_with_or_without_a_shared_pdf() {
    for with_pdf in [false, true] {
        let profile = Profile::new();
        if with_pdf {
            fs::write(profile.source(), PDF).unwrap();
        }
        let other = ARTICLE.replace("Şen", "Durand");
        assert_eq!(profile.import(ARTICLE).saved, 1);
        assert_eq!(profile.import(&other).saved, 1);

        let saved = profile.library.load().unwrap();
        let first = &saved.entries()[0].paper;
        let second = &saved.entries()[1].paper;
        assert_eq!(first.title, second.title);
        assert_eq!(first.id.has_pdf(), with_pdf);
        assert_eq!(second.id.has_pdf(), with_pdf);
        assert_ne!(
            first.identifier_prefix(true),
            second.identifier_prefix(true)
        );
        assert!(first.identifier_prefix(false).is_empty());
        assert!(second.identifier_prefix(false).is_empty());
    }
}

#[test]
fn active_project_takes_precedence_over_archived_namesakes_on_repeat() {
    let profile = Profile::new();
    assert_eq!(profile.import(ARTICLE).projects, 2);
    let original = profile.research.load_projects().unwrap();
    let parent = original
        .records()
        .iter()
        .find(|p| p.name() == "Physics")
        .unwrap();
    profile
        .research
        .apply_project(ProjectCommand::Archive(parent.id()))
        .unwrap();
    assert_eq!(profile.review(ARTICLE).conflicts, 1);

    profile
        .research
        .apply_project(ProjectCommand::Create {
            name: "Physics".into(),
            papers: Vec::new(),
        })
        .unwrap();
    let before = profile.research.load_projects().unwrap();
    let plan = profile.review(ARTICLE);
    assert_eq!((plan.matching_projects, plan.conflicts), (2, 0));
    let result = profile.stores().import(plan, &Progress::default());
    assert_eq!((result.kept_projects, result.failed), (2, 0));
    assert_eq!(
        serde_json::to_value(profile.research.load_projects().unwrap()).unwrap(),
        serde_json::to_value(before).unwrap()
    );
}

#[test]
fn fileless_import_checks_cached_bytes_at_review_and_confirmation() {
    let profile = Profile::new();
    fs::write(profile.source(), PDF).unwrap();
    assert_eq!(profile.import(ARTICLE).saved, 1);
    fs::remove_file(profile.source()).unwrap();
    let export = ARTICLE.replace("Photons", "More light");
    let plan = profile.review(&export);
    let id = &plan.editions[0].id;
    let cache = profile.cache.cached_path(id).unwrap();
    let note = profile.notes.path(id).unwrap();
    fs::write(&note, "Local edits").unwrap();
    let before = profile.library.load().unwrap();

    fs::remove_file(&cache).unwrap();
    let result = profile.stores().import(plan, &Progress::default());
    assert_eq!((result.existing, result.projects, result.failed), (0, 0, 2));
    assert_eq!(profile.research.load_projects().unwrap().records().len(), 2);
    for replacement in [None, Some(SECOND_PDF)] {
        if let Some(bytes) = replacement {
            fs::write(&cache, bytes).unwrap();
        }
        let review = profile.review(&export);
        assert!(review.editions.is_empty());
        assert_eq!(review.collections.len(), 1);
        assert!(
            review
                .notices
                .lines
                .iter()
                .any(|line| line.contains("Saved PDF unavailable"))
        );
    }

    fs::write(&cache, PDF).unwrap();
    let retry = profile.import(&export);
    assert_eq!((retry.existing, retry.projects, retry.failed), (1, 1, 0));
    assert_eq!(profile.library.load().unwrap().entries(), before.entries());
    assert_eq!(fs::read_to_string(note).unwrap(), "Local edits");
}

#[test]
fn inline_notes_and_unavailable_attachments_are_accounted_for_once() {
    let profile = Profile::new();
    let body = r##"
        <bib:Book>
            <z:itemType>book</z:itemType>
            <dc:title>Private draft</dc:title>
            <link:link rdf:resource="#missing"/>
            <link:link rdf:resource="#web"/>
            <link:link rdf:resource="#web"/>
            <link:link><z:Attachment>
                <dc:description>Attachment note</dc:description>
                <z:path rdf:resource="files/1/site.html"/>
            </z:Attachment></link:link>
            <dcterms:isReferencedBy><bib:Memo/></dcterms:isReferencedBy>
            <dcterms:isReferencedBy><bib:Memo>
                <rdf:value>&lt;p&gt;Caption&lt;img/&gt;&lt;/p&gt;</rdf:value>
            </bib:Memo></dcterms:isReferencedBy>
            <dcterms:isReferencedBy><bib:Memo>
                <rdf:value>&lt;unfinished</rdf:value>
            </bib:Memo></dcterms:isReferencedBy>
        </bib:Book>
        <z:Attachment rdf:about="#web"/>
        <bib:Memo/>
        <bib:Book/>"##;

    let plan = profile.review(body);
    assert_eq!(plan.editions.len(), 1);
    let edition = &plan.editions[0];
    assert!(!edition.id.has_pdf());
    assert_eq!(&*edition.notes, "Attachment note\n\nCaption\n\n<unfinished");

    for reason in [
        "Missing note or attachment",
        "Skipped repeated",
        "No local attachment",
        "Skipped non-PDF",
        "Skipped empty note",
        "Skipped embedded note image",
        "Kept unrecognized note markup",
        "Skipped standalone note",
        "Skipped a record without Zotero item type",
    ] {
        let matches = plan
            .notices
            .lines
            .iter()
            .filter(|line| line.starts_with(reason));
        assert_eq!(matches.count(), 1, "{reason}");
    }
}

#[test]
fn shared_journal_does_not_assign_one_articles_doi_to_another() {
    let profile = Profile::new();
    let second = r##"<bib:Article>
        <z:itemType>journalArticle</z:itemType>
        <dc:title>Different paper</dc:title>
        <dc:identifier><dcterms:URI>
            <rdf:value>https://example.org/preprint</rdf:value>
        </dcterms:URI></dc:identifier>
        <dcterms:isPartOf rdf:resource="urn:issn:1234"/>
    </bib:Article>"##;
    let plan = profile.review(&format!("{ARTICLE}{second}"));
    assert_eq!(plan.editions.len(), 2);
    let publication = plan.editions[1].paper.publication.as_ref();
    assert!(publication.is_none_or(|details| details.doi.is_none()));
    assert!(
        plan.notices
            .lines
            .iter()
            .any(|line| line.contains("shared publication"))
    );
}

#[test]
fn empty_and_mislabeled_files_leave_the_record_available_without_a_pdf() {
    let profile = Profile::new();
    for (bytes, reason) in [("", "Empty PDF"), ("not a PDF", "Invalid PDF header")] {
        fs::write(profile.source(), bytes).unwrap();
        let plan = profile.review(ARTICLE);
        assert_eq!(plan.editions.len(), 1);
        assert!(!plan.editions[0].id.has_pdf());
        assert!(plan.notices.lines.iter().any(|line| line.contains(reason)));
    }
}
