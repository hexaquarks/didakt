use super::{Author, Kind, Record};

pub(super) fn escape(value: &str) -> String {
    let mut text = String::new();
    for ch in value.chars() {
        match ch {
            '\\' => text.push_str(r"\textbackslash{}"),
            '~' => text.push_str(r"\textasciitilde{}"),
            '^' => text.push_str(r"\textasciicircum{}"),
            // BibTeX counts literal braces even after a backslash.
            '{' => text.push_str(r"\textbraceleft{}"),
            '}' => text.push_str(r"\textbraceright{}"),
            '$' | '&' | '#' | '%' | '_' => {
                text.push('\\');
                text.push(ch);
            }
            _ => text.push(ch),
        }
    }
    text
}

impl Record<'_> {
    pub(super) fn key(&self) -> String {
        let author = self.authors.first().map_or("anon", |name| &name.family);
        let year = self
            .year
            .map_or_else(|| "nd".into(), |year| year.to_string());
        let word = self.title.split_whitespace().next().unwrap_or("paper");
        let key: String = format!("{author}{year}{word}")
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect();
        key.to_ascii_lowercase()
    }

    pub(super) fn bibtex(&self, key: &str) -> String {
        let entry = match self.kind {
            Kind::Article => "article",
            Kind::Proceedings => "inproceedings",
            _ => "misc",
        };

        let mut fields = Vec::new();
        if !self.authors.is_empty() {
            let authors = self
                .authors
                .iter()
                .map(Author::bibtex)
                .collect::<Vec<_>>()
                .join(" and ");
            fields.push(format!("  author = {{{authors}}}"));
        }
        if !self.title.is_empty() {
            fields.push(format!("  title = {{{{{}}}}}", escape(&self.title)));
        }

        let mut add = |name: &str, value: &str| {
            fields.push(format!("  {name} = {{{}}}", escape(value)));
        };
        if let Some(year) = self.year {
            add("year", &year.to_string());
        }

        if self.kind == Kind::Preprint {
            add("archivePrefix", "arXiv");
            add("eprint", &self.id.to_string());
        } else {
            if let Some(venue) = &self.venue {
                let field = if self.kind == Kind::Proceedings {
                    "booktitle"
                } else {
                    "journal"
                };
                add(field, venue);
            }
            if let Some(volume) = &self.volume {
                add("volume", volume);
            }
            if let Some(issue) = &self.issue {
                add("number", issue);
            }
            if let Some(pages) = &self.pages {
                add("pages", &pages.replace('–', "--"));
            }
            if let Some(doi) = &self.doi {
                add("doi", doi);
            }
        }

        add("url", &self.id.source_url());
        format!("@{entry}{{{key},\n{}\n}}", fields.join(",\n"))
    }
}
