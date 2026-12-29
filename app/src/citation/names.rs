use super::{CitationStyle, Record};

pub(super) struct Author {
    pub family: String,
    given: String,
    organization: bool,
    suffix: Option<String>,
}

fn is_suffix(word: &str) -> bool {
    matches!(word, "Jr." | "Jr" | "Sr." | "Sr" | "II" | "III" | "IV")
}

fn europe_pmc_initials(name: &str) -> Option<(&str, &str, Option<&str>)> {
    let (base, raw_last) = name.rsplit_once(' ')?;
    let last = raw_last.trim_end_matches('.');
    let uppercase = |word: &str| word.chars().all(char::is_uppercase);

    // A Roman numeral can itself be initials. Only split a suffix after initials.
    if is_suffix(last)
        && let Some((family, initials)) = base.rsplit_once(' ')
        && uppercase(initials)
    {
        let suffix = if is_suffix(raw_last) { raw_last } else { last };
        return Some((family, initials, Some(suffix)));
    }

    (!last.is_empty() && uppercase(last)).then_some((base, last, None))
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

        if organization {
            return Self {
                family: name,
                given: String::new(),
                organization,
                suffix: None,
            };
        }

        if europe_pmc
            && !name.contains(',')
            && let Some((family, initials, suffix)) = europe_pmc_initials(&name)
        {
            return Self {
                family: family.into(),
                given: initials
                    .chars()
                    .map(|c| format!("{c}."))
                    .collect::<Vec<_>>()
                    .join(" "),
                organization,
                suffix: suffix.map(str::to_owned),
            };
        }

        // Handle both "René Smith, Jr." and inverted "Smith, Jr., René".
        let mut suffix = None;
        let mut person = name.as_str();
        if let Some((base, last)) = name.rsplit_once(' ')
            && is_suffix(last)
        {
            person = base.trim_end_matches(',');
            suffix = Some(last.to_owned());
        }

        let (family, given) = if let Some((family, given)) = person.split_once(',') {
            let mut given = given.trim();
            if let Some((middle, rest)) = given.split_once(',')
                && is_suffix(middle.trim())
            {
                suffix = Some(middle.trim().to_owned());
                given = rest.trim();
            }
            (family.trim(), given)
        } else {
            let words = person.split_whitespace().collect::<Vec<_>>();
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
                suffix,
            };
        };

        Self {
            family: family.into(),
            given: given.into(),
            organization,
            suffix,
        }
    }

    pub fn incomplete(&self) -> bool {
        !self.organization && (self.given.is_empty() || self.family.is_empty())
    }

    fn family_with_suffix(&self) -> String {
        match &self.suffix {
            Some(suffix) => format!("{} {suffix}", self.family),
            None => self.family.clone(),
        }
    }

    pub fn ris(&self) -> String {
        let family = self.family_with_suffix();
        if self.given.is_empty() {
            return family;
        }

        format!("{family}, {}", self.given)
    }

    pub fn bibtex(&self) -> String {
        let name = match &self.suffix {
            _ if self.given.is_empty() => self.family_with_suffix(),
            Some(suffix) => format!("{}, {suffix}, {}", self.family, self.given),
            None => format!("{}, {}", self.family, self.given),
        };
        let name = super::bibtex::escape(&name);
        if self.organization || self.given.is_empty() {
            format!("{{{name}}}")
        } else {
            name
        }
    }

    fn display(&self, style: CitationStyle, first: bool) -> String {
        if self.given.is_empty() {
            return self.family_with_suffix();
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

        let mut name = match style {
            CitationStyle::Apa7 => format!("{}, {initials}", self.family),
            CitationStyle::Ieee => format!("{initials} {}", self.family),
            _ if first => format!("{}, {}", self.family, self.given),
            _ => format!("{} {}", self.given, self.family),
        };
        if let Some(suffix) = &self.suffix {
            let inverted =
                style == CitationStyle::Apa7 || (style == CitationStyle::Chicago && first);
            name.push_str(if inverted { ", " } else { " " });
            name.push_str(suffix);
        }
        name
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
