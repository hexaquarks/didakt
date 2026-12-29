use std::io;

use crate::paper::PaperId;

pub(crate) fn file_stem(id: &PaperId) -> io::Result<String> {
    if let PaperId::Zotero {
        zotero_id,
        pdf_digest,
    } = id
    {
        PaperId::zotero(zotero_id, pdf_digest.as_deref())
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Invalid Zotero edition"))?;

        return Ok(match pdf_digest {
            Some(digest) => format!("zotero-{zotero_id}-{digest}"),
            None => format!("zotero-{zotero_id}"),
        });
    }

    if let PaperId::Record { record_id } = id {
        PaperId::record(record_id)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Invalid record"))?;
        return Ok(format!("record-{record_id}"));
    }

    if let PaperId::Repository {
        repository_id,
        version,
        pdf_digest,
    } = id
    {
        PaperId::repository(repository_id, *version, pdf_digest).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "Invalid repository edition")
        })?;

        let suffix = version.map_or_else(String::new, |v| format!(".{v}"));
        return Ok(format!("repository-{repository_id}{suffix}-{pdf_digest}"));
    }

    if let PaperId::EuropePmc {
        pmcid,
        version,
        pdf_digest,
    } = id
    {
        PaperId::europe_pmc(pmcid, *version, pdf_digest).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "Invalid Europe PMC edition")
        })?;

        return Ok(format!("europe-pmc-{pmcid}.{version}-{pdf_digest}"));
    }

    if let PaperId::Doaj {
        doaj_id,
        pdf_digest,
    } = id
    {
        PaperId::doaj(doaj_id, pdf_digest)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Invalid DOAJ edition"))?;

        return Ok(format!("doaj-{doaj_id}-{pdf_digest}"));
    }

    if let PaperId::OpenAlex {
        openalex_id,
        pdf_digest,
    } = id
    {
        PaperId::openalex(openalex_id, pdf_digest).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "Invalid OpenAlex edition")
        })?;

        return Ok(format!("openalex-{openalex_id}-{pdf_digest}"));
    }

    let valid = id.work_id().split('/').all(|part| {
        part.starts_with(|character: char| character.is_ascii_alphanumeric())
            && part
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-'))
    });

    if !valid {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("Invalid arXiv identifier: {}", id.work_id()),
        ));
    }

    // Legacy IDs contain an archive separator. An underscore can't occur in the input.
    let stem = id.to_string().replace('/', "_");
    if id.has_pdf() {
        Ok(stem)
    } else {
        Ok(format!("record-arxiv-{stem}"))
    }
}

// Notes and cached arrivals share the same exact edition filename.
pub(crate) fn external_edition(stem: &str) -> Option<PaperId> {
    let id = if let Some(local) = stem.strip_prefix("zotero-") {
        let (work, digest) = match local.split_once('-') {
            Some((work, digest)) => (work, Some(digest)),
            None => (local, None),
        };
        PaperId::zotero(work, digest)?
    } else if let Some(submission) = stem.strip_prefix("record-arxiv-") {
        let (name, version) = submission.rsplit_once('v')?;
        PaperId::ArxivRecord {
            submission: name.replace('_', "/"),
            version: version.parse().ok()?,
        }
    } else if let Some(record) = stem.strip_prefix("record-") {
        PaperId::record(record)?
    } else if let Some(edition) = stem.strip_prefix("repository-") {
        let (work, digest) = edition.rsplit_once('-')?;
        PaperId::repository_edition(work, digest)?
    } else if let Some(edition) = stem.strip_prefix("doaj-") {
        let (work, digest) = edition.split_once('-')?;
        PaperId::doaj(work, digest)?
    } else if let Some(edition) = stem.strip_prefix("openalex-") {
        let (work, digest) = edition.split_once('-')?;
        PaperId::openalex(work, digest)?
    } else {
        let edition = stem.strip_prefix("europe-pmc-")?;
        let (work, digest) = edition.split_once('-')?;
        let (pmcid, version) = work.split_once('.')?;
        PaperId::europe_pmc(pmcid, version.parse().ok()?, digest)?
    };

    (file_stem(&id).ok()? == stem).then_some(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::num::NonZeroU32;

    #[test]
    fn repository_editions_and_records_round_trip_as_distinct_files() {
        let version = NonZeroU32::new(2);
        let digest = "a".repeat(64);

        for (work, revision) in [
            ("HAL-halshs-03721216", version),
            ("PSY-4gtzd", version),
            ("OSTI-12345678", None),
            ("WB-123456789012345678", None),
            ("ELIFE-83365", version),
            ("USGS-sir20265022", None),
        ] {
            let id = PaperId::repository(work, revision, &digest).unwrap();
            let record = PaperId::record(work).unwrap();
            assert_eq!(id.provider(), record.provider());
            assert_eq!(id.work_id(), record.work_id());
            assert_ne!(id, record);

            for item in [record, id] {
                let stem = file_stem(&item).unwrap();
                assert_eq!(external_edition(&stem).as_ref(), Some(&item));
                let json = serde_json::to_string(&item).unwrap();
                assert_eq!(serde_json::from_str::<PaperId>(&json).unwrap(), item);
            }

            let wrong = if revision.is_some() { None } else { version };
            assert!(PaperId::repository(work, wrong, &digest).is_none());
        }
    }

    #[test]
    fn invalid_deposit_identifiers_cannot_name_an_edition_or_a_file() {
        for work in [
            "HAL-../hal-37",
            "HAL-hal-37v2",
            "PSY-4GTZD",
            "OSTI-0012",
            "ELIFE-../83365",
            "WB-123",
            "USGS-sir2026/5022",
            "OTHER-1234",
        ] {
            assert!(PaperId::record(work).is_none(), "{work}");
            let id = PaperId::Repository {
                repository_id: work.into(),
                version: None,
                pdf_digest: "b".repeat(64),
            };
            assert!(file_stem(&id).is_err());
        }

        let digest = "c".repeat(64);
        let ambiguous = format!("repository-HAL-hal-37.02-{digest}");
        assert!(external_edition(&ambiguous).is_none());
    }
}
