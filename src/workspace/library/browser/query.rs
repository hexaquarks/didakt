use crate::paper::Paper;

pub(super) struct SearchRow {
    pub(super) index: usize,
    title: String,
    identifier: String,
    authors: Vec<String>,
    year: Option<String>,
}

impl SearchRow {
    pub(super) fn new(index: usize, paper: &Paper) -> Self {
        Self {
            index,
            title: paper.title.to_lowercase(),
            identifier: paper.id.edition_hint().to_lowercase(),
            authors: paper
                .authors
                .iter()
                .map(|name| name.to_lowercase())
                .collect(),
            year: paper.published_at.map(|date| date.year().to_string()),
        }
    }

    pub(super) fn matches(&self, terms: &[Term<'_>]) -> bool {
        terms.iter().all(|term| match term.field {
            Field::Plain => {
                self.title.contains(term.text)
                    || self.identifier.contains(term.text)
                    || self.has_author(term.text)
            }
            Field::Author => self.has_author(term.text),
            Field::Title => self.title.contains(term.text),
            Field::Year => self.year.as_deref() == Some(term.text),
        })
    }

    fn has_author(&self, text: &str) -> bool {
        self.authors.iter().any(|name| name.contains(text))
    }
}

pub(super) struct Term<'a> {
    field: Field,
    text: &'a str,
}

enum Field {
    Plain,
    Author,
    Title,
    Year,
}

pub(super) fn parse(query: &str) -> Vec<Term<'_>> {
    let mut terms = Vec::new();
    let mut remaining = query.trim_start();

    while !remaining.is_empty() {
        let (field, value) = if let Some(value) = remaining.strip_prefix("author:") {
            (Field::Author, value)
        } else if let Some(value) = remaining.strip_prefix("title:") {
            (Field::Title, value)
        } else if let Some(value) = remaining.strip_prefix("year:") {
            (Field::Year, value)
        } else {
            (Field::Plain, remaining)
        };

        let (text, rest) = match field {
            Field::Plain => split_word(value),
            _ => field_value(value),
        };

        if !text.is_empty() {
            terms.push(Term { field, text });
        }
        remaining = rest.trim_start();
    }

    terms
}

fn split_word(text: &str) -> (&str, &str) {
    text.split_once(char::is_whitespace).unwrap_or((text, ""))
}

fn field_value(text: &str) -> (&str, &str) {
    let Some(quoted) = text.strip_prefix('"') else {
        return split_word(text);
    };

    // Preview an unfinished phrase as the user types the closing quote.
    let (value, rest) = quoted.split_once('"').unwrap_or((quoted, ""));
    (value.trim(), rest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paper::PaperId;

    #[test]
    fn same_title_editions_are_searchable_by_their_displayed_codes() {
        let editions = ["a", "b"].map(|digit| Paper {
            id: PaperId::zotero(&"c".repeat(64), Some(&digit.repeat(64))).unwrap(),
            title: "Private field notes".into(),
            authors: Vec::new(),
            summary: String::new(),
            categories: Vec::new(),
            pdf_url: String::new(),
            pdf_check_failed: false,
            published_at: None,
            publication: None,
        });

        for (index, paper) in editions.iter().enumerate() {
            let row = SearchRow::new(index, paper);
            let label = paper.id.edition_hint().to_lowercase();
            let other = editions[1 - index].id.edition_hint().to_lowercase();
            let (_, code) = label.split_once(' ').unwrap();

            assert!(row.matches(&parse("private field notes")));
            assert!(row.matches(&parse(code)));
            assert!(row.matches(&parse(&label)));
            assert!(!row.matches(&parse(&other)));
        }
    }
}
