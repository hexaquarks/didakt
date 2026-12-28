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
