use std::{io, num::NonZeroU32};

use reqwest::Url;

use super::{ArchiveRestriction, PdfCache};
use crate::{
    paper::PaperId,
    provider::Repository,
    provider_access::{index_client, psyarxiv, repository::fetch_metadata},
    search::DiscoveryError,
};

impl PdfCache {
    pub(super) async fn stage_edition(
        &self,
        id: &PaperId,
        url: &str,
    ) -> io::Result<tempfile::NamedTempFile> {
        if let PaperId::Repository {
            repository_id,
            version,
            ..
        } = id
        {
            return self.restore_repository(repository_id, *version, url).await;
        }

        if matches!(id, PaperId::EuropePmc { .. }) {
            if id.archive_url().as_deref() != Some(url) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Wrong PMC article edition",
                ));
            }

            return self.stage_article(url).await.map_err(|error| {
                // The archive gate rejects either a disabled source or a temporary pause.
                let kind = if self.europe.enabled() {
                    io::ErrorKind::WouldBlock
                } else {
                    io::ErrorKind::PermissionDenied
                };
                io::Error::new(kind, error.into_message())
            })?;
        }

        if matches!(id, PaperId::Doaj { .. }) {
            return self.stage_publisher(url).await;
        }
        self.stage_external(url).await
    }

    pub(crate) async fn stage_article(
        &self,
        url: &str,
    ) -> Result<io::Result<tempfile::NamedTempFile>, DiscoveryError> {
        let reservation = self.europe.reserve(url).await?;
        let transfer = self.stage_reserved_article(url).await;
        if let Err(error) = &transfer
            && let Some(restriction) = error
                .get_ref()
                .and_then(|cause| cause.downcast_ref::<ArchiveRestriction>())
        {
            return Err(self.europe.pause(restriction.0));
        }
        drop(reservation);

        Ok(transfer)
    }

    // Repairing a missing file must respect the same withdrawal checks as discovery.
    async fn restore_repository(
        &self,
        work: &str,
        version: Option<NonZeroU32>,
        source: &str,
    ) -> io::Result<tempfile::NamedTempFile> {
        let invalid = || io::Error::new(io::ErrorKind::InvalidInput, "Invalid repository edition");
        let (repo, native) = Repository::identify(work).ok_or_else(invalid)?;

        if repo == Repository::PsyArxiv {
            let url = Url::parse(source)
                .ok()
                .filter(|url| repo.permits_file(native, version, url))
                .ok_or_else(invalid)?;

            let version = version.ok_or_else(invalid)?;
            let details = psyarxiv::version_url(native, version);
            let response = fetch_metadata(&self.repositories, &index_client()?, repo, details)
                .await
                .map_err(|error| self.repositories.gate(repo).download_error(error))?;

            let available = response
                .is_some_and(|body| psyarxiv::available(&body.bytes, native, version, &url));
            if !available {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    "This PsyArXiv version is unavailable.",
                ));
            }
        }

        self.stage_repository(work, version, source).await
    }
}
