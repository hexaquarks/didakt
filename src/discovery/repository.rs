use std::num::NonZeroU32;

use reqwest::Url;

/// Sources with first-party files and native subject filters.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Repository {
    Hal,
    PsyArxiv,
    Osti,
    WorldBank,
    Elife,
    Usgs,
}

impl Repository {
    pub(crate) const ALL: [Self; 6] = [
        Self::Hal,
        Self::PsyArxiv,
        Self::Osti,
        Self::WorldBank,
        Self::Elife,
        Self::Usgs,
    ];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Hal => "HAL",
            Self::PsyArxiv => "PsyArXiv",
            Self::Osti => "OSTI",
            Self::WorldBank => "World Bank",
            Self::Elife => "eLife",
            Self::Usgs => "USGS",
        }
    }

    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Hal => "hal",
            Self::PsyArxiv => "psyarxiv",
            Self::Osti => "osti",
            Self::WorldBank => "worldbank",
            Self::Elife => "elife",
            Self::Usgs => "usgs",
        }
    }

    pub(crate) fn for_scope(key: &str) -> Option<Self> {
        let (prefix, _) = key.split_once(':')?;
        Self::ALL.into_iter().find(|repo| repo.key() == prefix)
    }
}

impl Repository {
    pub(crate) fn work_key(self, native: &str) -> Option<String> {
        let prefix = match self {
            Self::Hal => "HAL",
            Self::PsyArxiv => "PSY",
            Self::Osti => "OSTI",
            Self::WorldBank => "WB",
            Self::Elife => "ELIFE",
            Self::Usgs => "USGS",
        };
        let key = format!("{prefix}-{native}");
        Self::identify(&key)?;
        Some(key)
    }

    pub(crate) fn identify(work: &str) -> Option<(Self, &str)> {
        let (prefix, id) = work.split_once('-')?;
        let valid = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit();
        match prefix {
            "HAL" => {
                let (archive, number) = id.rsplit_once('-')?;
                if !(1..=32).contains(&archive.len())
                    || !archive.bytes().all(valid)
                    || !(1..=16).contains(&number.len())
                    || !number.bytes().all(|b| b.is_ascii_digit())
                {
                    return None;
                }
                Some((Self::Hal, id))
            }
            "PSY" if (5..=16).contains(&id.len()) && id.bytes().all(valid) => {
                Some((Self::PsyArxiv, id))
            }
            "OSTI"
                if (1..=16).contains(&id.len())
                    && !id.starts_with('0')
                    && id.bytes().all(|b| b.is_ascii_digit()) =>
            {
                Some((Self::Osti, id))
            }
            "USGS"
                if id.strip_prefix("sir").is_some_and(|number| {
                    number.len() == 8 && number.bytes().all(|b| b.is_ascii_digit())
                }) =>
            {
                Some((Self::Usgs, id))
            }
            "ELIFE" if (5..=8).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit()) => {
                Some((Self::Elife, id))
            }
            "WB" if id.len() == 18 && id.bytes().all(|b| b.is_ascii_digit()) => {
                Some((Self::WorldBank, id))
            }
            _ => None,
        }
    }
}

impl Repository {
    pub(crate) fn file_host(host: &str) -> Option<Self> {
        let host = host.trim_end_matches('.');
        if host == "hal.science" || host.ends_with(".hal.science") {
            Some(Self::Hal)
        } else if host == "psyarxiv.org" || host.ends_with(".psyarxiv.org") {
            Some(Self::PsyArxiv)
        } else if host == "osti.gov" || host.ends_with(".osti.gov") {
            Some(Self::Osti)
        } else if host == "worldbank.org" || host.ends_with(".worldbank.org") {
            Some(Self::WorldBank)
        } else if host == "elifesciences.org" || host.ends_with(".elifesciences.org") {
            Some(Self::Elife)
        } else if host == "pubs.usgs.gov" {
            Some(Self::Usgs)
        } else {
            None
        }
    }

    pub(crate) fn versioned(self) -> bool {
        matches!(self, Self::Hal | Self::PsyArxiv | Self::Elife)
    }

    pub(crate) fn file_path(self, native: &str, version: Option<NonZeroU32>) -> Option<String> {
        match (self, version) {
            (Self::Hal, Some(version)) => Some(format!("/{native}v{version}/document")),
            (Self::PsyArxiv, Some(version)) => Some(format!("/preprint/{native}/v{version}.pdf")),
            (Self::Usgs, None) => {
                let number = native.strip_prefix("sir")?;
                let year = number.get(..4)?;
                let report = number.get(4..)?;
                Some(format!("/sir/{year}/{report}/{native}.pdf"))
            }
            (Self::Elife, Some(version)) => {
                Some(format!("/articles/{native}/elife-{native}-v{version}.pdf"))
            }
            (Self::Osti, None) => Some(format!("/servlets/purl/{native}")),
            _ => None,
        }
    }

    pub(crate) fn permits_file(self, native: &str, version: Option<NonZeroU32>, url: &Url) -> bool {
        if url.scheme() != "https"
            || url.port().is_some()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || !self.permits_host(url)
        {
            return false;
        }

        if self == Self::WorldBank {
            if version.is_some() {
                return false;
            }
            let folder = format!("/curated/en/{native}/pdf/");
            let Some(file) = url
                .path()
                .strip_prefix(&folder)
                .and_then(|name| name.strip_suffix(".pdf"))
            else {
                return false;
            };
            return !file.is_empty()
                && file
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'));
        }
        self.file_path(native, version).as_deref() == Some(url.path())
    }

    pub(crate) fn permits_host(self, url: &Url) -> bool {
        let Some(host) = url.domain() else {
            return false;
        };
        match self {
            Self::Hal => {
                Self::file_host(host) == Some(Self::Hal)
                    && host.trim_end_matches('.') != "api.hal.science"
            }
            Self::PsyArxiv => host == "www.psyarxiv.org",
            Self::Osti => host == "www.osti.gov",
            Self::Usgs => host == "pubs.usgs.gov",
            Self::Elife => host == "cdn.elifesciences.org",
            Self::WorldBank => {
                matches!(host, "documents.worldbank.org" | "documents1.worldbank.org")
            }
        }
    }
}
