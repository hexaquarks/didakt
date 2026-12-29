use std::collections::HashMap;

use super::{Catalog, OpenAlexFilter, Repository, RepositoryScope, Subject, Topic};

const MISSING: &str = "-";

pub(super) fn bundled() -> Catalog {
    let mut subjects: Vec<_> = include_str!("../../../data/catalog/subjects.tsv")
        .lines()
        .skip(1)
        .map(subject)
        .collect();

    for row in include_str!("../../../data/catalog/europe-pmc.tsv")
        .lines()
        .skip(1)
    {
        let [id, key, terms] = columns(row);
        let target = subjects
            .iter_mut()
            .find(|subject| subject.id == id)
            .expect("visible biomedical subject");
        target.europe_pmc = Some(key);
        target.europe_terms = terms.split('|').collect();
    }

    for row in include_str!("../../../data/catalog/repositories.tsv")
        .lines()
        .skip(1)
    {
        let [id, key, filters] = columns(row);
        let target = subjects
            .iter_mut()
            .find(|subject| subject.id == id)
            .expect("visible repository subject");

        target.repositories.push(RepositoryScope {
            repository: Repository::for_scope(key).expect("known repository"),
            key,
            filters: values(filters),
        });
    }

    for subject in &mut subjects {
        subject.repositories.sort_by_key(|scope| {
            Repository::ALL
                .iter()
                .position(|&repo| repo == scope.repository)
        });
    }

    for row in include_str!("../../../data/catalog/doaj.tsv")
        .lines()
        .skip(1)
    {
        let [id, key, codes, terms] = columns(row);
        let target = subjects
            .iter_mut()
            .find(|subject| subject.id == id)
            .expect("DOAJ subject");
        target.doaj = Some(key);
        target.doaj_codes = values(codes);
        if terms != MISSING {
            target.doaj_terms = terms.split('|').collect();
        }
    }

    for row in include_str!("../../../data/catalog/aliases.tsv")
        .lines()
        .skip(1)
    {
        let (alias, id) = row.split_once('\t').expect("catalog alias and subject ID");
        let target = subjects
            .iter_mut()
            .find(|subject| subject.id == id)
            .expect("visible alias target");
        target.aliases.push(alias);
    }

    Catalog {
        subjects,
        topics: topics(),
    }
}

fn values(cell: &'static str) -> Vec<&'static str> {
    if cell == MISSING {
        return Vec::new();
    }

    cell.split(',').collect()
}

fn subject(row: &'static str) -> Subject {
    let [id, parent, code, key, categories, related, name] = columns(row);
    let arxiv = values(categories);
    let aliases = arxiv
        .iter()
        .copied()
        .filter(|alias| !alias.eq_ignore_ascii_case(code))
        .collect();
    let openalex_key = (key != MISSING).then_some(key);

    Subject {
        id,
        parent: (parent != MISSING).then_some(parent),
        code,
        name,
        aliases,
        related: values(related),
        arxiv,
        repositories: Vec::new(),
        europe_pmc: None,
        doaj: None,
        doaj_codes: Vec::new(),
        doaj_terms: Vec::new(),
        europe_terms: Vec::new(),
        openalex_key,
        openalex: openalex_key.map(filter),
    }
}

fn topics() -> Vec<Topic> {
    let names: HashMap<_, _> = include_str!("../../../data/openalex-topics.tsv")
        .lines()
        .skip(1)
        .filter_map(|row| row.split_once('\t'))
        .collect();

    include_str!("../../../data/catalog/topics.tsv")
        .lines()
        .skip(1)
        .map(|row| {
            let [id, parent, code] = columns(row);
            Topic {
                id,
                parent,
                name: names[code],
                code,
                filter: filter(code),
            }
        })
        .collect()
}

fn columns<const N: usize>(row: &'static str) -> [&'static str; N] {
    let mut fields = row.split('\t');
    let columns = std::array::from_fn(|_| fields.next().expect("missing catalog column"));
    assert!(fields.next().is_none(), "extra catalog column in {row}");
    columns
}

fn filter(key: &'static str) -> OpenAlexFilter {
    let (level, id) = key.split_once(':').expect("OpenAlex level and ID");
    match level {
        "domain" => OpenAlexFilter::Domain(id),
        "field" => OpenAlexFilter::Field(id),
        "subfield" => OpenAlexFilter::Subfield(id),
        "topic" => OpenAlexFilter::Topic(id),
        _ => panic!("unknown OpenAlex level in {key}"),
    }
}
