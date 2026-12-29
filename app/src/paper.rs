use std::{collections::HashSet, fmt, num::NonZeroU32};

use reqwest::Url;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::discovery::{Provider, Repository};

// Untagged keeps the existing arXiv record and every embedded reference intact.
#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum PaperId {
    Zotero {
        zotero_id: String,
        pdf_digest: Option<String>,
    },
    Record {
        record_id: String,
    },
    ArxivRecord {
        submission: String,
        version: NonZeroU32,
    },
    Arxiv {
        arxiv_id: String,
        version: NonZeroU32,
    },
    EuropePmc {
        pmcid: String,
        version: NonZeroU32,
        pdf_digest: String,
    },
    Doaj {
        doaj_id: String,
        pdf_digest: String,
    },
    Repository {
        repository_id: String,
        version: Option<NonZeroU32>,
        pdf_digest: String,
    },
    OpenAlex {
        openalex_id: String,
        pdf_digest: String,
    },
}

pub(crate) fn valid_doaj_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

impl PaperId {
    pub(crate) fn record(key: &str) -> Option<Self> {
        if Repository::identify(key).is_some() {
            return Some(Self::Record {
                record_id: key.to_owned(),
            });
        }

        let digits = key
            .strip_prefix('W')
            .or_else(|| key.strip_prefix("PMC"))
            .or_else(|| key.strip_prefix("MED"))?;
        let number = digits.parse::<std::num::NonZeroU64>().ok()?;
        (number.to_string() == digits).then(|| Self::Record {
            record_id: key.to_owned(),
        })
    }

    pub(crate) fn zotero(work: &str, digest: Option<&str>) -> Option<Self> {
        for hash in [Some(work), digest].into_iter().flatten() {
            if blake3::Hash::from_hex(hash).ok()?.to_hex().as_str() != hash {
                return None;
            }
        }

        Some(Self::Zotero {
            zotero_id: work.to_owned(),
            pdf_digest: digest.map(str::to_owned),
        })
    }

    pub fn has_pdf(&self) -> bool {
        !matches!(
            self,
            Self::Record { .. }
                | Self::ArxivRecord { .. }
                | Self::Zotero {
                    pdf_digest: None,
                    ..
                }
        )
    }

    pub(crate) fn pdf_digest(&self) -> Option<&str> {
        match self {
            Self::Zotero { pdf_digest, .. } => pdf_digest.as_deref(),
            Self::OpenAlex { pdf_digest, .. }
            | Self::EuropePmc { pdf_digest, .. }
            | Self::Doaj { pdf_digest, .. }
            | Self::Repository { pdf_digest, .. } => Some(pdf_digest),
            Self::Arxiv { .. } | Self::ArxivRecord { .. } | Self::Record { .. } => None,
        }
    }

    /// Supply the arXiv identifier without its version suffix, including the archive prefix for legacy IDs.
    pub fn new(arxiv_id: impl Into<String>, version: NonZeroU32) -> Self {
        Self::Arxiv {
            arxiv_id: arxiv_id.into(),
            version,
        }
    }

    // A work can have several copies with different pagination.
    pub(crate) fn openalex(work: &str, digest: &str) -> Option<Self> {
        let number = work
            .strip_prefix('W')?
            .parse::<std::num::NonZeroU64>()
            .ok()?;
        let hash = blake3::Hash::from_hex(digest).ok()?;

        if format!("W{number}") != work || hash.to_hex().as_str() != digest {
            return None;
        }

        Some(Self::OpenAlex {
            openalex_id: work.to_owned(),
            pdf_digest: digest.to_owned(),
        })
    }

    pub(crate) fn doaj(work: &str, digest: &str) -> Option<Self> {
        let hash = blake3::Hash::from_hex(digest).ok()?;
        if !valid_doaj_id(work) || hash.to_hex().as_str() != digest {
            return None;
        }

        Some(Self::Doaj {
            doaj_id: work.to_owned(),
            pdf_digest: digest.to_owned(),
        })
    }

    pub(crate) fn europe_pmc(pmcid: &str, version: NonZeroU32, digest: &str) -> Option<Self> {
        let number = pmcid
            .strip_prefix("PMC")?
            .parse::<std::num::NonZeroU64>()
            .ok()?;
        let hash = blake3::Hash::from_hex(digest).ok()?;
        if format!("PMC{number}") != pmcid || hash.to_hex().as_str() != digest {
            return None;
        }

        Some(Self::EuropePmc {
            pmcid: pmcid.to_owned(),
            version,
            pdf_digest: digest.to_owned(),
        })
    }

    pub(crate) fn repository(
        work: &str,
        version: Option<NonZeroU32>,
        digest: &str,
    ) -> Option<Self> {
        let (repo, _) = Repository::identify(work)?;
        if version.is_some() != repo.versioned() {
            return None;
        }
        if blake3::Hash::from_hex(digest).ok()?.to_hex().as_str() != digest {
            return None;
        }

        Some(Self::Repository {
            repository_id: work.to_owned(),
            version,
            pdf_digest: digest.to_owned(),
        })
    }

    pub(crate) fn provider(&self) -> Option<Provider> {
        Some(match self {
            Self::Zotero { .. } => return None,
            Self::Arxiv { .. } | Self::ArxivRecord { .. } => Provider::Arxiv,
            Self::OpenAlex { .. } => Provider::OpenAlex,
            Self::Doaj { .. } => Provider::Doaj,
            Self::EuropePmc { .. } => Provider::EuropePmc,
            Self::Record { .. } | Self::Repository { .. } => {
                let work = self.work_id();
                if let Some((repo, _)) = Repository::identify(work) {
                    Provider::Repository(repo)
                } else if work.starts_with('W') {
                    Provider::OpenAlex
                } else {
                    Provider::EuropePmc
                }
            }
        })
    }

    pub(crate) fn archive_url(&self) -> Option<String> {
        let Self::EuropePmc {
            pmcid,
            version,
            pdf_digest,
        } = self
        else {
            return None;
        };
        Self::europe_pmc(pmcid, *version, pdf_digest)?;
        let edition = format!("{pmcid}.{version}");
        Some(format!(
            "https://pmc-oa-opendata.s3.amazonaws.com/{edition}/{edition}.pdf"
        ))
    }

    pub fn work_id(&self) -> &str {
        match self {
            Self::Zotero { zotero_id, .. } => zotero_id,
            Self::Record { record_id } => record_id,
            Self::ArxivRecord { submission, .. } => submission,
            Self::Arxiv { arxiv_id, .. } => arxiv_id,
            Self::EuropePmc { pmcid, .. } => pmcid,
            Self::Repository { repository_id, .. } => repository_id,
            Self::Doaj { doaj_id, .. } => doaj_id,
            Self::OpenAlex { openalex_id, .. } => openalex_id,
        }
    }

    pub fn version(&self) -> Option<NonZeroU32> {
        match self {
            Self::ArxivRecord { version, .. } | Self::Arxiv { version, .. } => Some(*version),
            Self::Zotero { .. }
            | Self::Record { .. }
            | Self::OpenAlex { .. }
            | Self::EuropePmc { .. }
            | Self::Doaj { .. }
            | Self::Repository { .. } => None,
        }
    }

    pub(crate) fn repository_edition(work: &str, digest: &str) -> Option<Self> {
        let (key, version) = match work.split_once('.') {
            Some((key, number)) => (key, Some(number.parse().ok()?)),
            None => (work, None),
        };
        Self::repository(key, version, digest)
    }

    // Local fingerprints identify saved files, not bibliographic sources.
    pub(crate) fn public_id(&self) -> Option<String> {
        match self {
            Self::Zotero { .. } => None,
            _ => Some(self.to_string()),
        }
    }

    pub(crate) fn edition_hint(&self) -> String {
        match self {
            Self::Zotero {
                zotero_id,
                pdf_digest: Some(digest),
            } => format!("PDF {zotero_id:.4}-{digest:.6}"),
            Self::Zotero {
                zotero_id,
                pdf_digest: None,
            } => format!("Record {zotero_id:.8}"),
            _ => self.to_string(),
        }
    }

    pub(crate) fn label(&self) -> String {
        if let Some((repo, native)) = Repository::identify(self.work_id()) {
            let name = repo.name();
            if let Self::Repository {
                version,
                pdf_digest,
                ..
            } = self
            {
                let suffix = version.map_or_else(String::new, |v| format!("v{v}"));
                return format!("{name} {native}{suffix}@{pdf_digest:.8}");
            }

            return format!("{name} {native}");
        }
        match self.provider() {
            Some(provider) => format!("{} {self}", provider.name()),
            None => "Paper".to_owned(),
        }
    }

    pub(crate) fn source_url(&self) -> String {
        if let Some(Provider::Repository(repo)) = self.provider()
            && let Some((_, native)) = Repository::identify(self.work_id())
        {
            return match (repo, self) {
                (
                    Repository::Hal,
                    Self::Repository {
                        version: Some(version),
                        ..
                    },
                ) => format!("https://hal.science/{native}v{version}"),
                (Repository::Hal, _) => format!("https://hal.science/{native}"),
                (
                    Repository::PsyArxiv,
                    Self::Repository {
                        version: Some(version),
                        ..
                    },
                ) => format!("https://www.psyarxiv.org/preprint/{native}/v{version}.pdf"),
                (Repository::PsyArxiv, _) => format!("https://www.psyarxiv.org/preprint/{native}"),
                (Repository::Osti, _) => format!("https://www.osti.gov/biblio/{native}"),
                (
                    Repository::Elife,
                    Self::Repository {
                        version: Some(version),
                        ..
                    },
                ) => format!("https://elifesciences.org/articles/{native}v{version}"),
                (Repository::Usgs, _) => format!("https://pubs.usgs.gov/publication/{native}"),
                (Repository::Elife, _) => format!("https://elifesciences.org/articles/{native}"),
                (Repository::WorldBank, _) => {
                    format!("https://documents.worldbank.org/curated/en/{native}")
                }
            };
        }

        match self {
            Self::Zotero { .. } => String::new(),
            Self::Arxiv { .. } | Self::ArxivRecord { .. } => {
                format!("https://arxiv.org/abs/{self}")
            }
            Self::EuropePmc { pmcid, version, .. } => {
                format!("https://pmc.ncbi.nlm.nih.gov/articles/{pmcid}.{version}/")
            }
            Self::Repository { .. } => String::new(),
            Self::Doaj { doaj_id, .. } => format!("https://doaj.org/article/{doaj_id}"),
            Self::OpenAlex { openalex_id, .. } => format!("https://openalex.org/{openalex_id}"),
            Self::Record { record_id } => {
                if record_id.starts_with('W') {
                    format!("https://openalex.org/{record_id}")
                } else if let Some(id) = record_id.strip_prefix("MED") {
                    format!("https://europepmc.org/article/MED/{id}")
                } else {
                    format!("https://europepmc.org/article/PMC/{record_id}")
                }
            }
        }
    }

    pub(crate) fn fallback_url(&self) -> String {
        match self {
            Self::Arxiv { .. } => format!("https://arxiv.org{}", self.pdf_path()),
            Self::ArxivRecord { .. }
            | Self::Zotero { .. }
            | Self::Record { .. }
            | Self::OpenAlex { .. }
            | Self::Repository { .. }
            | Self::Doaj { .. }
            | Self::EuropePmc { .. } => String::new(),
        }
    }

    pub(crate) fn pdf_path(&self) -> String {
        format!("/pdf/{self}")
    }

    pub(crate) fn matches_pdf_url(&self, url: &Url) -> bool {
        let path = url.path().strip_suffix(".pdf").unwrap_or(url.path());

        matches!(url.scheme(), "http" | "https") && path == self.pdf_path()
    }

    pub(crate) fn pin_arxiv_pdf_url(&self, mut url: Url) -> Url {
        let official_host = matches!(
            url.host_str(),
            Some("arxiv.org" | "www.arxiv.org" | "export.arxiv.org")
        );

        if official_host {
            // Atom can advertise a bare link or a different version.
            let _ = url.set_scheme("https");
            url.set_path(&self.pdf_path());
        }

        // A mirror query can select different bytes even when the path names the right edition.
        if self.matches_pdf_url(&url) {
            url.set_query(None);
            url.set_fragment(None);
        }

        url
    }
}

impl fmt::Display for PaperId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ArxivRecord {
                submission,
                version,
            } => write!(formatter, "{submission}v{version}"),
            Self::Zotero {
                zotero_id,
                pdf_digest,
            } => {
                write!(formatter, "Z{zotero_id:.8}")?;
                if let Some(digest) = pdf_digest {
                    write!(formatter, "@{digest:.8}")?;
                }
                Ok(())
            }
            Self::Record { record_id } => formatter.write_str(record_id),
            Self::Arxiv { arxiv_id, version } => write!(formatter, "{arxiv_id}v{version}"),
            Self::Repository {
                repository_id,
                version,
                pdf_digest,
            } => {
                formatter.write_str(repository_id)?;
                if let Some(version) = version {
                    write!(formatter, "v{version}")?;
                }
                write!(formatter, "@{pdf_digest:.8}")
            }
            Self::EuropePmc {
                pmcid,
                version,
                pdf_digest,
            } => {
                write!(formatter, "{pmcid}.{version}@{pdf_digest:.8}")
            }
            Self::Doaj {
                doaj_id,
                pdf_digest,
            } => write!(formatter, "{doaj_id}@{pdf_digest:.8}"),
            Self::OpenAlex {
                openalex_id,
                pdf_digest,
            } => {
                write!(formatter, "{openalex_id}@{pdf_digest:.8}")
            }
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Paper {
    pub id: PaperId,
    pub title: String,
    pub authors: Vec<String>,
    pub summary: String,
    pub categories: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub pdf_url: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pdf_check_failed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub published_at: Option<OffsetDateTime>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub publication: Option<Box<Publication>>,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct Publication {
    // Counts describe this index response and change independently of saved editions.
    #[serde(skip)]
    pub cited_by_count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub medline_id: Option<String>,
    // Repository feeds use the release day. A journal citation may predate it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub journal_year: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub report_number: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub indexed_at: Option<OffsetDateTime>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub year: Option<i32>,
    pub doi: Option<String>,
    pub venue: Option<String>,
    pub volume: Option<String>,
    pub issue: Option<String>,
    pub first_page: Option<String>,
    pub last_page: Option<String>,
}

impl Publication {
    pub(crate) fn into_details(mut self) -> Option<Box<Self>> {
        if let Some(doi) = &mut self.doi
            && let Some(identifier) = doi.strip_prefix("https://doi.org/")
        {
            *doi = identifier.to_owned();
        }

        (self != Self::default()).then(|| Box::new(self))
    }
}

impl Paper {
    pub(crate) fn repeated_titles<'a>(papers: impl Iterator<Item = &'a Paper>) -> HashSet<String> {
        let mut seen = HashSet::new();
        let mut repeated = HashSet::new();
        for paper in papers {
            if !seen.insert(&paper.title) {
                repeated.insert(paper.title.clone());
            }
        }
        repeated
    }

    pub(crate) fn identifier_prefix(&self, repeated: bool) -> String {
        if repeated {
            return format!("{}  ", self.id.edition_hint());
        }

        self.id
            .public_id()
            .map(|id| format!("{id}  "))
            .unwrap_or_default()
    }

    pub(crate) fn publication_year(&self) -> Option<i32> {
        self.publication
            .as_ref()
            .and_then(|info| info.journal_year)
            .or_else(|| self.published_at.map(|date| date.year()))
            .or_else(|| self.publication.as_ref()?.year)
    }

    pub(crate) fn discovery_time(&self) -> Option<OffsetDateTime> {
        self.published_at
            .or_else(|| self.publication.as_ref()?.indexed_at)
    }

    // A PMC edition can arrive after the original MED record was saved.
    // Keep the archive identifier and digest intact for page-specific state.
    pub(crate) fn medline_id(&self) -> Option<&str> {
        if !self.id.work_id().starts_with("PMC") {
            return None;
        }

        let key = self.publication.as_ref()?.medline_id.as_deref()?;
        key.starts_with("MED").then_some(key)
    }

    pub(crate) fn fill_missing_publication(&mut self, fallback: Option<Box<Publication>>) {
        let Some(fallback) = fallback else {
            return;
        };
        let Some(current) = &mut self.publication else {
            self.publication = Some(fallback);
            return;
        };

        current.journal_year = current.journal_year.or(fallback.journal_year);
        for (field, value) in [
            (&mut current.medline_id, fallback.medline_id),
            (&mut current.report_number, fallback.report_number),
            (&mut current.doi, fallback.doi),
            (&mut current.venue, fallback.venue),
            (&mut current.volume, fallback.volume),
            (&mut current.issue, fallback.issue),
            (&mut current.first_page, fallback.first_page),
            (&mut current.last_page, fallback.last_page),
        ] {
            if field.as_ref().is_none_or(|text| text.trim().is_empty()) {
                *field = value;
            }
        }
    }

    pub(crate) fn with_exact_pdf_url(mut self) -> Self {
        if !matches!(self.id, PaperId::Arxiv { .. }) {
            return self;
        }

        let pinned = Url::parse(&self.pdf_url)
            .ok()
            .map(|url| self.id.pin_arxiv_pdf_url(url))
            .filter(|url| self.id.matches_pdf_url(url));

        // A snapshot may carry an old URL. Its edition still supplies an exact arXiv URL.
        self.pdf_url = pinned
            .map(String::from)
            .unwrap_or_else(|| format!("https://arxiv.org{}", self.id.pdf_path()));
        self
    }
}
