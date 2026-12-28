use super::{Author, Kind, Record};

pub(super) fn escape(value: &str) -> String {
    escape_field(value, false)
}

fn escape_field(value: &str, allow_brace_pairs: bool) -> String {
    // Zotero reads \{ and \}, but BibTeX counts even escaped braces when parsing
    // fields. Reserve a closing brace for every opening brace we emit this way.
    let mut remaining_closes = value.matches('}').count();
    let mut depth = 0;
    let mut text = String::new();

    for ch in value.chars() {
        match ch {
            '\\' => text.push_str(r"\textbackslash{}"),
            '~' => text.push_str(r"\textasciitilde{}"),
            '^' => text.push_str(r"\textasciicircum{}"),
            '{' if allow_brace_pairs && depth < remaining_closes => {
                text.push_str(r"\{");
                depth += 1;
            }
            '}' if depth > 0 => {
                text.push_str(r"\}");
                depth -= 1;
                remaining_closes -= 1;
            }
            '{' => text.push_str(r"\textbraceleft{}"),
            '}' => {
                text.push_str(r"\textbraceright{}");
                remaining_closes -= 1;
            }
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
            Kind::Report => "techreport",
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
            let title = escape_field(&self.title, true);
            fields.push(format!("  title = {{{{{title}}}}}"));
        }

        let mut add = |name: &str, value: &str| {
            let is_venue = matches!(name, "journal" | "booktitle");
            let value = escape_field(value, is_venue);
            fields.push(format!("  {name} = {{{value}}}"));
        };
        if let Some(year) = self.year {
            add("year", &year.to_string());
        }

        if self.kind == Kind::Preprint && self.id.version().is_some() {
            add("archivePrefix", "arXiv");
            add("eprinttype", "arXiv");
            add("eprint", &self.id.to_string());
        } else {
            if self.kind == Kind::Preprint {
                add(
                    "archivePrefix",
                    self.id.provider().expect("preprint source").name(),
                );
            } else if let Some(venue) = &self.venue {
                let field = match self.kind {
                    Kind::Proceedings => "booktitle",
                    Kind::Report => "institution",
                    _ => "journal",
                };
                add(field, venue);
            }
            if let Some(number) = &self.report_number {
                add("number", number);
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

        let url = self.id.source_url();
        if !url.is_empty() {
            add("url", &url);
        }
        format!("@{entry}{{{key},\n{}\n}}", fields.join(",\n"))
    }
}
