use super::{CitationStyle, Kind, Record};

fn sentence(text: &str) -> String {
    if text.ends_with(['.', '?', '!']) {
        text.to_owned()
    } else {
        format!("{text}.")
    }
}

// Keep mixed-case scientific terms and acronyms as supplied.
fn headline(title: &str) -> String {
    let words: Vec<_> = title.split_whitespace().collect();
    let mut start = true;
    let mut heading = Vec::new();
    for (index, word) in words.iter().enumerate() {
        let minor = matches!(
            *word,
            "a" | "an"
                | "the"
                | "and"
                | "but"
                | "or"
                | "nor"
                | "for"
                | "to"
                | "in"
                | "of"
                | "on"
                | "at"
                | "by"
                | "with"
                | "from"
                | "as"
        );
        let mut text = word.to_string();
        if (start || index + 1 == words.len() || !minor)
            && !word.contains(char::is_uppercase)
            && let Some(first) = word.chars().next()
        {
            text.replace_range(..first.len_utf8(), &first.to_uppercase().to_string());
        }
        heading.push(text);
        start = word.ends_with(':');
    }
    heading.join(" ")
}

impl Record<'_> {
    fn date_with_suffix(&self, extra: &str) -> String {
        let join = if self.year.is_none() && !extra.is_empty() {
            "-"
        } else {
            ""
        };
        format!("{}{join}{extra}", self.date())
    }

    fn locator(&self) -> String {
        if self.kind == Kind::Preprint {
            return format!(
                "{}. {}",
                self.id.provider().expect("preprint source").name(),
                self.id.source_url()
            );
        }

        self.doi.as_ref().map_or_else(
            || self.id.source_url(),
            |doi| {
                let path = doi.replace('#', "%23").replace('?', "%3F");
                format!("https://doi.org/{path}")
            },
        )
    }

    pub(super) fn apa(&self, extra: &str) -> String {
        let author = sentence(&self.byline(CitationStyle::Apa7));
        let date = self.date_with_suffix(extra);
        let mut parts = vec![format!("{author} ({date}).")];

        if !self.authors.is_empty() && !self.title.is_empty() {
            let title = if self.kind == Kind::Preprint {
                format!("{} [Preprint]", self.title)
            } else {
                self.title.clone()
            };
            parts.push(sentence(&title));
        }

        if self.kind != Kind::Preprint {
            let mut source = Vec::new();
            if let Some(venue) = &self.venue {
                source.push(venue.clone());
            }
            if let Some(number) = &self.report_number {
                source.push(number.clone());
            }
            let mut volume = self.volume.clone().unwrap_or_default();
            if let Some(issue) = &self.issue {
                volume.push_str(&format!("({issue})"));
            }
            if !volume.is_empty() {
                source.push(volume);
            }
            if let Some(pages) = &self.pages {
                source.push(pages.clone());
            }
            if !source.is_empty() {
                parts.push(sentence(&source.join(", ")));
            }
        }

        let locator = self.locator();
        if !locator.is_empty() {
            parts.push(locator);
        }
        parts.join(" ")
    }

    pub(super) fn ieee(&self, number: usize) -> String {
        let mut parts = Vec::new();
        if !self.authors.is_empty() {
            parts.push(self.byline(CitationStyle::Ieee));
        }
        if !self.title.is_empty() {
            parts.push(format!("“{},”", self.title.trim_end_matches(['.', ','])));
        }

        if self.kind == Kind::Preprint {
            if self.id.version().is_some() {
                parts.push(format!("arXiv:{}", self.id));
            } else {
                parts.push(self.locator());
            }
        } else {
            if let Some(venue) = &self.venue {
                if self.kind == Kind::Proceedings {
                    parts.push(format!("in {venue}"));
                } else {
                    parts.push(venue.clone());
                }
            }
            if let Some(volume) = &self.volume {
                parts.push(format!("vol. {volume}"));
            }
            if let Some(number) = &self.report_number {
                parts.push(format!("Rep. {number}"));
            }
            if let Some(issue) = &self.issue {
                parts.push(format!("no. {issue}"));
            }
            if let Some(pages) = &self.pages {
                let prefix = if pages.contains('–') { "pp." } else { "p." };
                parts.push(format!("{prefix} {pages}"));
            }
        }

        parts.push(self.date());
        if self.kind != Kind::Preprint
            && let Some(doi) = &self.doi
        {
            parts.push(format!("doi: {doi}"));
        }

        let mut text = format!("[{number}]");
        for part in parts {
            if !text.ends_with([']', '”']) {
                text.push(',');
            }
            text.push(' ');
            text.push_str(&part);
        }
        let mut text = sentence(&text);
        if self.doi.is_none() && self.kind != Kind::Preprint && !self.id.source_url().is_empty() {
            text.push_str(&format!(" [Online]. Available: {}", self.id.source_url()));
        }
        text
    }

    pub(super) fn chicago(&self, extra: &str) -> String {
        let author = sentence(&self.byline(CitationStyle::Chicago));
        let mut parts = vec![author, sentence(&self.date_with_suffix(extra))];
        if !self.authors.is_empty() && !self.title.is_empty() {
            parts.push(format!("“{}”", sentence(&headline(&self.title))));
        }

        if self.kind != Kind::Preprint {
            let mut source = self.venue.clone().unwrap_or_default();
            if let Some(number) = &self.report_number {
                source.push_str(&format!(" {number}"));
            }
            if let Some(volume) = &self.volume {
                source.push_str(&format!(" {volume}"));
            }
            if let Some(issue) = &self.issue {
                source.push_str(&format!(" ({issue})"));
            }
            if let Some(pages) = &self.pages {
                if !source.trim().is_empty() {
                    source.push_str(": ");
                }
                source.push_str(pages);
            }
            if !source.trim().is_empty() {
                parts.push(sentence(source.trim()));
            }
        }

        let locator = self.locator();
        if !locator.is_empty() {
            parts.push(locator);
        }
        parts.join(" ")
    }
}
