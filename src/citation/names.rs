use super::{CitationStyle, Record};

pub(super) struct Author {
    pub family: String,
    given: String,
    organization: bool,
}

impl Author {
    pub fn parse(name: String, europe_pmc: bool) -> Self {
        // Providers supply display strings, not structured person names.
        let organization = name.split_whitespace().any(|part| {
            matches!(
                part.trim_matches([',', '.']).to_ascii_lowercase().as_str(),
                "collaboration"
                    | "group"
                    | "consortium"
                    | "organization"
                    | "organisation"
                    | "team"
                    | "institute"
                    | "university"
                    | "committee"
                    | "society"
                    | "association"
                    | "agency"
                    | "foundation"
                    | "laboratory"
                    | "network"
                    | "council"
                    | "and"
                    | "&"
            )
        });

        let (family, given) = if organization {
            (name.as_str(), "")
        } else if let Some((family, given)) = name.split_once(',') {
            (family.trim(), given.trim())
        } else {
            // Europe PMC authorString uses family names followed by compact initials.
            if europe_pmc
                && let Some((family, initials)) = name.trim_end_matches('.').rsplit_once(' ')
                && initials.chars().all(char::is_uppercase)
            {
                return Self {
                    family: family.into(),
                    given: initials
                        .chars()
                        .map(|c| format!("{c}."))
                        .collect::<Vec<_>>()
                        .join(" "),
                    organization,
                };
            }

            let words = name.split_whitespace().collect::<Vec<_>>();
            let mut family_start = words.len().saturating_sub(1);
            while family_start > 1
                && matches!(
                    words.get(family_start - 1).copied(),
                    Some(
                        "van"
                            | "von"
                            | "de"
                            | "den"
                            | "der"
                            | "da"
                            | "del"
                            | "la"
                            | "di"
                            | "du"
                            | "dos"
                            | "al"
                    )
                )
            {
                family_start -= 1;
            }
            let (given, family) = words.split_at(family_start);
            return Self {
                family: family.join(" "),
                given: given.join(" "),
                organization,
            };
        };

        Self {
            family: family.into(),
            given: given.into(),
            organization,
        }
    }

    pub fn incomplete(&self) -> bool {
        !self.organization && (self.given.is_empty() || self.family.is_empty())
    }

    pub fn inverted(&self) -> String {
        if self.given.is_empty() {
            self.family.clone()
        } else {
            format!("{}, {}", self.family, self.given)
        }
    }

    pub fn bibtex(&self) -> String {
        let name = super::bibtex::escape(&self.inverted());
        if self.organization || self.given.is_empty() {
            format!("{{{name}}}")
        } else {
            name
        }
    }

    fn display(&self, style: CitationStyle, first: bool) -> String {
        if self.given.is_empty() {
            return self.family.clone();
        }
        let initials = self
            .given
            .split_whitespace()
            .map(|part| {
                part.split('-')
                    .filter_map(|word| word.chars().next())
                    .map(|letter| format!("{letter}."))
                    .collect::<Vec<_>>()
                    .join("-")
            })
            .collect::<Vec<_>>()
            .join(" ");

        match style {
            CitationStyle::Apa7 => format!("{}, {initials}", self.family),
            CitationStyle::Ieee => format!("{initials} {}", self.family),
            _ if first => self.inverted(),
            _ => format!("{} {}", self.given, self.family),
        }
    }
}

impl Record<'_> {
    pub(super) fn byline(&self, style: CitationStyle) -> String {
        let names: Vec<_> = self
            .authors
            .iter()
            .enumerate()
            .map(|(i, author)| author.display(style, i == 0))
            .collect();
        let Some((last, others)) = names.split_last() else {
            return self.title_or_id();
        };

        match style {
            _ if others.is_empty() => last.clone(),
            CitationStyle::Ieee if names.len() > 6 => format!("{} et al.", names[0]),
            CitationStyle::Apa7 if names.len() > 20 => {
                format!("{}, … {last}", names[..19].join(", "))
            }
            CitationStyle::Apa7 => format!("{}, & {last}", others.join(", ")),
            CitationStyle::Ieee if names.len() == 2 => format!("{} and {last}", names[0]),
            CitationStyle::Chicago if names.len() > 6 => {
                format!("{}, et al.", names[..3].join(", "))
            }
            _ => format!("{}, and {last}", others.join(", ")),
        }
    }
}
