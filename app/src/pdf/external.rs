// Location URLs come from publishers and repositories. Check each redirect before
// connecting and pin the approved addresses so a second DNS lookup cannot change them.
use std::{
    collections::HashMap,
    fs,
    io::{self, Write},
    net::{IpAddr, Ipv4Addr},
    process::Stdio,
    sync::Arc,
    time::Duration,
};

use reqwest::{Client, Url, header::LOCATION, redirect::Policy, retry};
use tempfile::NamedTempFile;

use super::{
    PDF_USER_AGENT, PdfCache, PreviewPdf, page_bounds_script, parse_page_dimensions, pdf_digest,
};
use crate::{paper::PaperId, provider::Repository};

const PMC_CLOUD: &str = "pmc-oa-opendata.s3.amazonaws.com";
const MAX_DISCOVERY_PAGES: usize = 1_000;
const VALIDATION_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_REDIRECTS: usize = 3;
const HTTPS_PORT: u16 = 443;
const TRANSFER_TIMEOUT: Duration = Duration::from_secs(8);
pub(crate) const MAX_PDF_BYTES: usize = 32 * 1024 * 1024;
const PDF_HEADER: &[u8] = b"%PDF-";

pub(crate) fn external_url(source: &str) -> Option<Url> {
    // OpenAlex locations and redirect targets cannot enter the archive
    // outside the rate-limited Europe PMC article workflow.
    let url = public_url(source)?;
    let domain = url.domain()?.trim_end_matches('.');
    let path = percent_encoding::percent_decode_str(url.path()).decode_utf8_lossy();
    if is_pmc_bucket(domain, &path)
        || domain == "api.archives-ouvertes.fr"
        || domain == "api.hal.science"
        || Repository::file_host(domain) == Some(Repository::PsyArxiv)
        || (domain == "www.ebi.ac.uk" && path.starts_with("/europepmc/"))
    {
        return None;
    }

    Some(url)
}

// S3 supports both regional bucket hosts and paths beginning with the bucket.
fn is_pmc_bucket(domain: &str, path: &str) -> bool {
    const BUCKET: &str = "pmc-oa-opendata";
    let Some(host) = domain.strip_suffix(".amazonaws.com") else {
        return false;
    };

    let (first, rest) = host.split_once('.').unwrap_or((host, ""));
    if first == BUCKET {
        return rest.starts_with("s3");
    }

    first.starts_with("s3") && path.split('/').find(|part| !part.is_empty()) == Some(BUCKET)
}

pub(crate) fn publisher_url(source: &str) -> Option<Url> {
    let url = external_url(source)?;
    let host = url.domain()?.trim_end_matches('.');
    let excluded = [
        "arxiv.org",
        "europepmc.org",
        "ebi.ac.uk",
        "ncbi.nlm.nih.gov",
        "unpaywall.org",
        "huggingface.co",
    ];
    if excluded.iter().any(|domain| {
        host == *domain
            || host
                .strip_suffix(domain)
                .is_some_and(|prefix| prefix.ends_with('.'))
    }) {
        return None;
    }

    Some(url)
}

fn public_url(source: &str) -> Option<Url> {
    let mut url = Url::parse(source).ok()?;
    let domain = url.domain()?.trim_end_matches('.');
    if url.scheme() != "https"
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || !domain.contains('.')
        || domain == "shs-conferences.org"
        || domain.ends_with(".shs-conferences.org")
        || domain == "doaj.org"
        || domain.ends_with(".doaj.org")
        || domain == "openalex.org"
        || domain.ends_with(".openalex.org")
        || domain.ends_with(".local")
        || url
            .query_pairs()
            .any(|(key, _)| key.eq_ignore_ascii_case("api_key"))
    {
        return None;
    }

    url.set_fragment(None);
    Some(url)
}

fn public_address(ip: Ipv4Addr) -> bool {
    // Exclude IANA special-use blocks without stable std predicates, including
    // shared carrier space, benchmarking, protocol assignments and reserved space.
    let special = matches!(
        ip.octets(),
        [0 | 240..=255, ..]
            | [100, 64..=127, ..]
            | [198, 18..=19, ..]
            | [192, 0, 0, _]
            | [192, 88, 99, _]
    );

    !special
        && !ip.is_private()
        && !ip.is_loopback()
        && !ip.is_link_local()
        && !ip.is_multicast()
        && !ip.is_documentation()
}

fn unavailable() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "No accessible external PDF")
}

fn publisher_paused() -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, unavailable())
}

async fn request(url: Url) -> io::Result<reqwest::Response> {
    let domain = url.domain().ok_or_else(unavailable)?;
    let addresses = tokio::net::lookup_host((domain, HTTPS_PORT))
        .await?
        .filter(|address| matches!(address.ip(), IpAddr::V4(ip) if public_address(ip)))
        .collect::<Vec<_>>();
    if addresses.is_empty() {
        return Err(unavailable());
    }

    let client = Client::builder()
        .user_agent(PDF_USER_AGENT)
        .no_proxy()
        .redirect(Policy::none())
        .retry(retry::never())
        .resolve_to_addrs(domain, &addresses)
        .build()
        .map_err(|_| unavailable())?;

    client.get(url).send().await.map_err(super::download_error)
}

#[derive(Debug)]
pub(crate) struct ArchiveRestriction(pub Option<Duration>);

impl std::fmt::Display for ArchiveRestriction {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Archive access restricted")
    }
}

impl std::error::Error for ArchiveRestriction {}

#[derive(Debug, Default)]
pub(super) struct Publishers {
    hosts: std::sync::Mutex<HashMap<String, Arc<tokio::sync::Mutex<Host>>>>,
}

#[derive(Debug, Default)]
struct Host {
    next: Option<tokio::time::Instant>,
    retry: Option<tokio::time::Instant>,
}

impl Host {
    fn restrict(&mut self, delay: Option<Duration>) {
        let now = tokio::time::Instant::now();
        let default = Duration::from_secs(900);
        let delay = delay.filter(|value| !value.is_zero()).unwrap_or(default);
        self.retry = Some(now.checked_add(delay).unwrap_or(now + default));
    }
}

impl Publishers {
    fn host(&self, domain: &str) -> io::Result<Arc<tokio::sync::Mutex<Host>>> {
        let mut hosts = self.hosts.lock().map_err(|_| unavailable())?;
        if hosts.len() >= 256 {
            let now = tokio::time::Instant::now();
            hosts.retain(|_, host| {
                Arc::strong_count(host) > 1
                    || host.try_lock().map_or(true, |state| {
                        state.next > Some(now) || state.retry > Some(now)
                    })
            });
            if hosts.len() >= 256 && !hosts.contains_key(domain) {
                return Err(unavailable());
            }
        }

        Ok(hosts.entry(domain.to_owned()).or_default().clone())
    }

    async fn reserve(&self, url: &Url) -> io::Result<tokio::sync::OwnedMutexGuard<Host>> {
        let host = self.host(url.domain().ok_or_else(unavailable)?.trim_end_matches('.'))?;
        let mut state = host.lock_owned().await;
        if state.retry > Some(tokio::time::Instant::now()) {
            return Err(publisher_paused());
        }
        if let Some(next) = state.next {
            tokio::time::sleep_until(next).await;
        }

        state.next = Some(tokio::time::Instant::now() + Duration::from_millis(500));
        Ok(state)
    }
}

fn check_response(
    cache: &PdfCache,
    repository: Option<Repository>,
    publisher: Option<&mut Host>,
    status: reqwest::StatusCode,
    headers: &reqwest::header::HeaderMap,
) -> io::Result<()> {
    // Indirect copies share both limits. Record both pauses before rejecting the response.
    if let Some(repo) = repository {
        cache.repositories.gate(repo).observe(status, headers);
    }

    if let Some(host) = publisher {
        let delay = crate::provider_access::retry_after(headers);
        if matches!(status.as_u16(), 401 | 403 | 429 | 451 | 503) || delay.is_some() {
            host.restrict(delay);
            if status.is_server_error() || status == reqwest::StatusCode::TOO_MANY_REQUESTS {
                return Err(publisher_paused());
            }
            return Err(unavailable());
        }
    }

    if let Some(repo) = repository {
        let gate = cache.repositories.gate(repo);
        gate.available(repo)
            .map_err(|error| gate.download_error(error))?;
    }
    Ok(())
}

async fn fetch(
    cache: &PdfCache,
    mut url: Url,
    file: &mut NamedTempFile,
    publishers: Option<&Publishers>,
    redirect: fn(&str) -> Option<Url>,
    pinned: Option<Repository>,
) -> io::Result<()> {
    for _ in 0..=MAX_REDIRECTS {
        let repository = url.domain().and_then(Repository::file_host);
        let _permit = match repository {
            Some(repo) => {
                let gate = cache.repositories.gate(repo);
                let permit = gate
                    .reserve(repo)
                    .await
                    .map_err(|error| gate.download_error(error))?;
                Some(permit)
            }
            None => None,
        };
        let mut publisher = match publishers {
            Some(publishers) => Some(publishers.reserve(&url).await?),
            None => None,
        };
        let mut response = request(url).await?;
        check_response(
            cache,
            repository,
            publisher.as_deref_mut(),
            response.status(),
            response.headers(),
        )?;
        drop(publisher);

        if response.url().host_str() == Some(PMC_CLOUD)
            && (response.status().is_redirection()
                || matches!(response.status().as_u16(), 401 | 403 | 429 | 503))
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                ArchiveRestriction(crate::provider_access::retry_after(response.headers())),
            ));
        }

        if response.status().is_redirection() {
            let target = response
                .headers()
                .get(LOCATION)
                .and_then(|value| value.to_str().ok())
                .and_then(|path| response.url().join(path).ok())
                .ok_or_else(unavailable)?;
            url = if let Some(repo) = pinned {
                // Portals may change hosts, but never the requested edition.
                repository_redirect(repo, response.url(), target.as_str())
                    .ok_or_else(unavailable)?
            } else {
                redirect(target.as_str()).ok_or_else(unavailable)?
            };
            continue;
        }

        if let Err(error) = response.error_for_status_ref() {
            return Err(super::download_error(error));
        }

        if !response.status().is_success()
            || response
                .content_length()
                .is_some_and(|size| size > MAX_PDF_BYTES as u64)
        {
            return Err(unavailable());
        }

        let mut received = 0;
        while let Some(chunk) = response.chunk().await.map_err(super::download_error)? {
            if chunk.len() > MAX_PDF_BYTES - received {
                return Err(unavailable());
            }

            // Many nominal PDFs are HTML consent pages with a successful status.
            if received < PDF_HEADER.len() {
                let expected = &PDF_HEADER[received..];
                let length = chunk.len().min(expected.len());
                if chunk[..length] != expected[..length] {
                    return Err(unavailable());
                }
            }

            file.write_all(&chunk)?;
            received += chunk.len();
        }

        return Ok(());
    }

    Err(unavailable())
}

fn repository_redirect(repo: Repository, from: &Url, source: &str) -> Option<Url> {
    let url = public_url(source)?;
    if !repo.permits_host(&url) || url.path() != from.path() || url.query() != from.query() {
        return None;
    }
    Some(url)
}

impl PdfCache {
    pub(crate) async fn stage_repository(
        &self,
        work: &str,
        version: Option<std::num::NonZeroU32>,
        source: &str,
    ) -> io::Result<NamedTempFile> {
        let (repo, native) = Repository::identify(work).ok_or_else(unavailable)?;
        let url = public_url(source)
            .filter(|url| repo.permits_file(native, version, url))
            .ok_or_else(unavailable)?;
        self.stage_url(url, None, external_url, Some(repo)).await
    }

    pub(crate) async fn stage_external(&self, source: &str) -> io::Result<NamedTempFile> {
        let url = external_url(source).ok_or_else(unavailable)?;
        self.stage_url(url, Some(&self.publishers), external_url, None)
            .await
    }

    pub(crate) async fn stage_reserved_article(&self, source: &str) -> io::Result<NamedTempFile> {
        let url = public_url(source)
            .filter(|url| url.domain() == Some(PMC_CLOUD))
            .ok_or_else(unavailable)?;
        self.stage_url(url, None, external_url, None).await
    }

    pub(crate) async fn stage_publisher(&self, source: &str) -> io::Result<NamedTempFile> {
        let url = publisher_url(source).ok_or_else(unavailable)?;
        self.stage_url(url, Some(&self.publishers), publisher_url, None)
            .await
    }

    async fn stage_url(
        &self,
        url: Url,
        publishers: Option<&Publishers>,
        redirect: fn(&str) -> Option<Url>,
        pinned: Option<Repository>,
    ) -> io::Result<NamedTempFile> {
        fs::create_dir_all(self.directory())?;
        let mut staged = NamedTempFile::new_in(self.directory())?;
        tokio::time::timeout(
            TRANSFER_TIMEOUT,
            fetch(self, url, &mut staged, publishers, redirect, pinned),
        )
        .await??;

        Ok(staged)
    }

    pub(crate) async fn accept_external(
        &self,
        work: &str,
        staged: NamedTempFile,
    ) -> io::Result<PaperId> {
        self.accept_copy(work, None, staged).await
    }

    pub(crate) async fn accept_copy(
        &self,
        work: &str,
        version: Option<std::num::NonZeroU32>,
        staged: NamedTempFile,
    ) -> io::Result<PaperId> {
        // A superseded subject drops this future. Stop MuPDF along with the
        // transfer so one damaged document cannot hold up the next subject.
        let script = page_bounds_script()?;
        let mut command = tokio::process::Command::new("mutool");
        command
            .kill_on_drop(true)
            .arg("run")
            .arg(script.path())
            .arg(staged.path())
            .arg(MAX_DISCOVERY_PAGES.to_string());
        let doaj = crate::paper::valid_doaj_id(work);
        if doaj || version.is_some() || Repository::identify(work).is_some() {
            command.arg("readable");
        }
        let child = command
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(super::mutool_error)?;

        let output = tokio::time::timeout(VALIDATION_TIMEOUT, child.wait_with_output()).await??;
        parse_page_dimensions(output)?;

        let digest = pdf_digest(staged.path())?;
        let id = match version {
            Some(version) if work.starts_with("PMC") => PaperId::europe_pmc(work, version, &digest),
            _ if Repository::identify(work).is_some() => {
                PaperId::repository(work, version, &digest)
            }
            None if doaj => PaperId::doaj(work, &digest),
            None => PaperId::openalex(work, &digest),
            Some(_) => None,
        }
        .ok_or_else(unavailable)?;

        let preview = PreviewPdf::Staged(Arc::new(staged.into_temp_path()));
        self.keep_preview(id.clone(), preview);
        Ok(id)
    }
}

pub(crate) fn check_edition(id: &PaperId, path: &std::path::Path) -> io::Result<()> {
    check_edition_digest(id, || pdf_digest(path))
}

pub(super) fn check_edition_digest(
    id: &PaperId,
    digest: impl FnOnce() -> io::Result<String>,
) -> io::Result<()> {
    if let Some(expected) = id.pdf_digest()
        && digest()? != expected
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "This PDF differs from the recorded edition",
        ));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doaj_publisher_capacity_preserves_active_and_restricted_hosts() {
        let publishers = Publishers::default();
        let active = publishers.host("active.example").unwrap();
        for index in 0..255 {
            let host = publishers.host(&format!("{index}.example")).unwrap();
            host.blocking_lock().restrict(None);
        }

        assert!(publishers.host("new.example").is_err());
        assert!(Arc::ptr_eq(
            &active,
            &publishers.host("active.example").unwrap()
        ));

        drop(active);
        assert!(publishers.host("new.example").is_ok());
        let restricted = publishers.host("0.example").unwrap();
        assert!(restricted.blocking_lock().retry.is_some());
    }

    #[test]
    fn indirect_repository_throttling_pauses_both_routes_only_for_that_source() {
        let directory = tempfile::tempdir().unwrap();
        let cache = PdfCache::new(directory.path().to_owned());
        let mut publisher = Host::default();
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert(reqwest::header::RETRY_AFTER, "600".parse().unwrap());
        let before = tokio::time::Instant::now();

        let result = check_response(
            &cache,
            Some(Repository::Hal),
            Some(&mut publisher),
            reqwest::StatusCode::TOO_MANY_REQUESTS,
            &headers,
        );

        assert!(result.is_err());
        assert!(publisher.retry.unwrap() >= before + Duration::from_secs(600));
        let hal = cache.repositories.gate(Repository::Hal);
        assert!(hal.available(Repository::Hal).is_err());
        let osti = cache.repositories.gate(Repository::Osti);
        assert!(osti.available(Repository::Osti).is_ok());
    }

    #[test]
    fn doaj_restricted_publisher_leaves_no_staged_copy() {
        let directory = tempfile::tempdir().unwrap();
        let cache = PdfCache::new(directory.path().to_owned());
        let host = cache.publishers.host("journal.example").unwrap();
        host.blocking_lock().restrict(None);

        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let result = runtime.block_on(cache.stage_publisher("https://journal.example./paper.pdf"));
        assert_eq!(result.unwrap_err().to_string(), unavailable().to_string());
        assert!(directory.path().read_dir().unwrap().next().is_none());
        assert!(publisher_url("https://export.arxiv.org/paper.pdf").is_none());
    }

    #[test]
    fn repository_redirects_preserve_the_trusted_host_family_and_edition() {
        let hal = Url::parse("https://hal.science/halshs-03721216v1/document").unwrap();
        let portal = "https://shs.hal.science/halshs-03721216v1/document";
        assert!(repository_redirect(Repository::Hal, &hal, portal).is_some());

        for url in [
            "https://hal.science/halshs-03721216v2/document",
            "https://hal.science/halshs-03721216v1/document?file=2",
            "https://hal.science.example.org/halshs-03721216v1/document",
            "https://api.hal.science./halshs-03721216v1/document",
            "https://www.osti.gov/halshs-03721216v1/document",
        ] {
            assert!(
                repository_redirect(Repository::Hal, &hal, url).is_none(),
                "{url}"
            );
        }

        let path = "/curated/en/123456789012345678/pdf/report.pdf";
        let bank = Url::parse(&format!("https://documents.worldbank.org{path}")).unwrap();
        let mirror = format!("https://documents1.worldbank.org{path}");
        assert!(repository_redirect(Repository::WorldBank, &bank, &mirror).is_some());
        let other = mirror.replace("report.pdf", "other.pdf");
        assert!(repository_redirect(Repository::WorldBank, &bank, &other).is_none());
    }

    #[test]
    fn edition_repairs_apply_source_rules_before_writing_to_the_cache() {
        // A file in place of the cache directory stops allowed URLs before DNS.
        let blocked = NamedTempFile::new().unwrap();
        let cache_error = fs::create_dir_all(blocked.path()).unwrap_err().kind();
        let cache = PdfCache::new(blocked.path().to_owned());
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();

        let digest = "a".repeat(64);
        let doaj = PaperId::doaj("0123456789abcdef0123456789abcdef", &digest).unwrap();
        let work = PaperId::openalex("W42", &digest).unwrap();
        let article = PaperId::europe_pmc("PMC42", std::num::NonZeroU32::MIN, &digest).unwrap();
        let repair = |id: &PaperId, url: &str| {
            runtime
                .block_on(cache.stage_edition(id, url))
                .unwrap_err()
                .kind()
        };

        let preprint = "https://arxiv.org/pdf/2501.01234";
        assert_eq!(repair(&doaj, preprint), io::ErrorKind::InvalidInput);
        assert_eq!(repair(&work, preprint), cache_error);

        let archive = article.archive_url().unwrap();
        assert_eq!(repair(&article, &archive), cache_error);
        assert!(cache.europe.available().is_ok());
    }

    #[test]
    fn indirect_copies_and_reader_repairs_respect_repository_access() {
        let directory = tempfile::tempdir().unwrap();
        let cache = PdfCache::new(directory.path().to_owned());
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();

        for url in [
            "https://www.psyarxiv.org/preprint/4gtzd/v1.pdf",
            "https://psyarxiv.org./preprint/4gtzd/v1.pdf",
            "https://api.hal.science/search",
            "https://api.archives-ouvertes.fr/search",
        ] {
            assert!(external_url(url).is_none());
        }

        cache.repositories.gate(Repository::Hal).pause(None);
        let file = "https://hal.science/hal-03721216v1/document";
        let denied = runtime.block_on(cache.stage_external(file)).unwrap_err();
        assert_eq!(denied.kind(), io::ErrorKind::WouldBlock);
        cache
            .repositories
            .configure(crate::discovery::Sources::UNAVAILABLE);
        let disabled = runtime.block_on(cache.stage_external(file)).unwrap_err();
        assert_eq!(disabled.kind(), io::ErrorKind::PermissionDenied);
        cache
            .repositories
            .configure(crate::discovery::Sources::only(
                crate::discovery::Provider::Repository(Repository::PsyArxiv),
            ));

        let version = std::num::NonZeroU32::new(1);
        let id = PaperId::repository("PSY-4gtzd", version, &"a".repeat(64)).unwrap();
        let wrong = "https://www.psyarxiv.org/preprint/4gtzd/v2.pdf";
        let repair = cache.stage_edition(&id, wrong);
        let error = runtime.block_on(repair).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);

        cache.repositories.gate(Repository::PsyArxiv).pause(None);
        let file = "https://www.psyarxiv.org/preprint/4gtzd/v1.pdf";
        let repair = cache.stage_edition(&id, file);
        let error = runtime.block_on(repair).unwrap_err();
        assert!(error.to_string().contains("PsyArXiv paused"));
    }

    #[test]
    fn saved_repository_files_reopen_offline_and_reject_changed_bytes() {
        let directory = tempfile::tempdir().unwrap();
        let cache = PdfCache::new(directory.path().to_owned());
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let mut file = NamedTempFile::new_in(directory.path()).unwrap();
        file.write_all(include_bytes!("../../tests/fixtures/pixel-smoke.pdf"))
            .unwrap();
        let version = std::num::NonZeroU32::new(2);
        let id = runtime
            .block_on(cache.accept_copy("HAL-hal-12345678", version, file))
            .unwrap();
        cache.open(&id, "").unwrap();
        drop(cache);

        let restored = PdfCache::new(directory.path().to_owned());
        restored
            .repositories
            .configure(crate::discovery::Sources::UNAVAILABLE);
        restored.open(&id, "").unwrap();
        let path = restored.cached_path(&id).unwrap();
        let mut changed = fs::OpenOptions::new().append(true).open(path).unwrap();
        changed.write_all(b"\n").unwrap();
        assert!(restored.open(&id, "").is_err());
    }

    #[test]
    fn openalex_locations_and_redirects_cannot_bypass_the_archive_gate() {
        let publisher = Url::parse("https://example.org/paper.pdf").unwrap();
        let article = "https://pmc-oa-opendata.s3.amazonaws.com/PMC1.1/PMC1.1.pdf";
        let redirect = publisher
            .join("//pmc-oa-opendata.s3.amazonaws.com./PMC1.1/PMC1.1.pdf")
            .unwrap();

        assert!(public_url(article).is_some());
        for location in [
            article,
            redirect.as_str(),
            "https://s3.amazonaws.com/pmc-oa-opendata/article.pdf",
            "https://s3.us-east-1.amazonaws.com/pmc%2Doa-opendata/article.pdf",
            "https://pmc-oa-opendata.s3.us-east-1.amazonaws.com/article.pdf",
            "https://pmc-oa-opendata.s3-us-east-1.amazonaws.com/article.pdf",
        ] {
            assert!(external_url(location).is_none(), "{location}");
            let target = publisher.join(location).unwrap();
            assert!(external_url(target.as_str()).is_none());
        }

        assert!(external_url("https://s3.amazonaws.com/other/article.pdf").is_some());
        assert!(external_url("https://www.ebi.ac.uk/europepmc/webservices/rest/search").is_none());
    }

    #[test]
    fn only_public_https_locations_can_supply_a_copy() {
        for url in [
            "http://example.org/file",
            "https://content.openalex.org/works/W123.pdf",
            "https://user@example.org/file",
            "https://host.local/file",
            "https://localhost/file",
            "https://example.org:8443/file",
            "https://example.org/file?api_key=redacted",
            "https://127.0.0.1/file",
            "https://[::1]/file",
        ] {
            assert!(external_url(url).is_none(), "{url}");
        }

        for address in [
            "127.0.0.1",
            "10.1.2.3",
            "169.254.169.254",
            "100.64.1.1",
            "192.168.0.1",
        ] {
            assert!(!public_address(address.parse().unwrap()));
        }
        assert!(external_url("https://arxiv.org/pdf/2501.12345").is_some());
    }

    #[test]
    fn external_links_and_redirects_never_enter_doaj() {
        for target in ["doaj.org", "doaj.org.", "www.doaj.org", "api.doaj.org."] {
            let url = format!("https://{target}/article/1");
            assert!(external_url(&url).is_none());
            assert!(publisher_url(&url).is_none());
        }
        assert!(external_url("https://publisher.example/paper.pdf").is_some());
    }

    #[test]
    fn publisher_limits_are_shared_by_host_and_survive_missing_or_zero_delays() {
        let publishers = Publishers::default();
        let host = publishers.host("restricted.example").unwrap();
        for delay in [
            None,
            Some(Duration::ZERO),
            Some(Duration::MAX),
            Some(Duration::from_secs(3000)),
        ] {
            let now = tokio::time::Instant::now();
            host.blocking_lock().restrict(delay);
            let shared = publishers.host("restricted.example").unwrap();
            let until = shared.blocking_lock().retry.unwrap();
            let minimum = if delay == Some(Duration::from_secs(3000)) {
                3000
            } else {
                900
            };
            assert!(until >= now + Duration::from_secs(minimum));
            let other = publishers.host("other.example").unwrap();
            assert!(other.blocking_lock().retry.is_none());
        }
    }

    #[test]
    fn doaj_saved_editions_remain_distinct_even_for_one_trailing_byte() {
        let directory = tempfile::tempdir().unwrap();
        let cache = PdfCache::new(directory.path().to_owned());
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let work = "0123456789abcdef0123456789abcdef";
        let verify = |bytes: &[u8]| {
            let mut file = NamedTempFile::new_in(directory.path()).unwrap();
            file.write_all(bytes).unwrap();
            runtime.block_on(cache.accept_copy(work, None, file))
        };

        assert!(verify(include_bytes!("../../tests/fixtures/graphics-pages.pdf")).is_err());
        let mut bytes = include_bytes!("../../tests/fixtures/pixel-smoke.pdf").to_vec();
        let original = verify(&bytes).unwrap();
        cache.open(&original, "").unwrap();
        bytes.push(b' ');
        let revised = verify(&bytes).unwrap();
        assert_ne!(original, revised);
        cache.open(&revised, "").unwrap();
        drop(cache);

        let reopened = PdfCache::new(directory.path().to_owned());
        reopened.open(&original, "").unwrap();
        reopened.open(&revised, "").unwrap();
        let original_path = reopened.cached_path(&original).unwrap();
        assert_ne!(original_path, reopened.cached_path(&revised).unwrap());
        fs::write(original_path, bytes).unwrap();
        assert!(reopened.open(&original, "").is_err());
        reopened.open(&revised, "").unwrap();
    }

    #[test]
    fn archive_accepts_readable_text_and_pins_the_exact_copy_across_restarts() {
        let directory = tempfile::tempdir().unwrap();
        let cache = PdfCache::new(directory.path().to_owned());
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let verify = |bytes: &[u8]| {
            let mut file = NamedTempFile::new_in(directory.path()).unwrap();
            file.write_all(bytes).unwrap();
            runtime.block_on(cache.accept_copy("PMC123", std::num::NonZeroU32::new(2), file))
        };
        assert!(verify(include_bytes!("../../tests/fixtures/graphics-pages.pdf")).is_err());
        let id = verify(include_bytes!("../../tests/fixtures/pixel-smoke.pdf")).unwrap();
        let wrong = "https://pmc-oa-opendata.s3.amazonaws.com/PMC123.1/PMC123.1.pdf";
        assert!(cache.stage_download(&id, wrong).is_err());
        cache.open(&id, "").unwrap();
        drop(cache);

        let reopened = PdfCache::new(directory.path().to_owned());
        reopened.open(&id, "").unwrap();
        let path = reopened.cached_path(&id).unwrap();
        fs::write(
            path,
            include_bytes!("../../tests/fixtures/raster-retention.pdf"),
        )
        .unwrap();
        assert!(reopened.open(&id, "").is_err());
    }

    #[test]
    fn a_validated_copy_opens_offline_and_cannot_be_replaced_with_another_edition() {
        let directory = tempfile::tempdir().unwrap();
        let cache = PdfCache::new(directory.path().to_owned());
        let mut staged = NamedTempFile::new_in(directory.path()).unwrap();
        staged
            .write_all(include_bytes!("../../tests/fixtures/physical-pages.pdf"))
            .unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let id = runtime
            .block_on(cache.accept_external("W123", staged))
            .unwrap();

        cache.open(&id, "").unwrap();
        let path = cache.cached_path(&id).unwrap();
        fs::write(
            path,
            include_bytes!("../../tests/fixtures/raster-retention.pdf"),
        )
        .unwrap();
        assert!(cache.open(&id, "").is_err());
    }

    #[test]
    fn repository_repair_rejects_wrong_editions_and_respects_pauses_before_transfer() {
        use std::num::NonZeroU32;

        let directory = tempfile::tempdir().unwrap();
        let cache = PdfCache::new(directory.path().to_owned());
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();

        let version = NonZeroU32::new(2);
        cache.repositories.gate(Repository::Hal).pause(None);
        cache.repositories.gate(Repository::PsyArxiv).pause(None);

        let url = "https://hal.science/hal-12345678v2/document";
        let digest = "a".repeat(64);
        let hal = PaperId::repository("HAL-hal-12345678", version, &digest).unwrap();
        let repair = cache.stage_edition(&hal, url);
        assert_eq!(
            runtime.block_on(repair).unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );

        let wrong = cache.stage_repository("HAL-hal-12345678", NonZeroU32::new(1), url);
        assert_eq!(
            runtime.block_on(wrong).unwrap_err().to_string(),
            unavailable().to_string()
        );

        let preprint = "https://www.psyarxiv.org/preprint/abcd3/v2.pdf";
        let psy = PaperId::repository("PSY-abcd3", version, &digest).unwrap();
        let repair = cache.stage_edition(&psy, preprint);
        assert!(
            runtime
                .block_on(repair)
                .unwrap_err()
                .to_string()
                .contains("paused")
        );
        assert!(directory.path().read_dir().unwrap().next().is_none());
    }

    #[test]
    fn repository_success_does_not_clear_an_existing_pause_or_restrict_a_publisher() {
        let directory = tempfile::tempdir().unwrap();
        let cache = PdfCache::new(directory.path().to_owned());
        let mut host = Host::default();
        let headers = reqwest::header::HeaderMap::new();
        let check = |publisher| {
            check_response(
                &cache,
                Some(Repository::Hal),
                publisher,
                reqwest::StatusCode::OK,
                &headers,
            )
        };
        check(Some(&mut host)).unwrap();
        cache.repositories.gate(Repository::Hal).pause(None);
        assert_eq!(check(None).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert!(host.retry.is_none());
    }
}
