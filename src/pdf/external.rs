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
use crate::paper::PaperId;

const PMC_CLOUD: &str = "pmc-oa-opendata.s3.amazonaws.com";
const MAX_DISCOVERY_PAGES: usize = 1_000;
const VALIDATION_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_REDIRECTS: usize = 3;
const HTTPS_PORT: u16 = 443;
const TRANSFER_TIMEOUT: Duration = Duration::from_secs(8);
pub(super) const MAX_PDF_BYTES: usize = 32 * 1024 * 1024;
const PDF_HEADER: &[u8] = b"%PDF-";

pub(crate) fn external_url(source: &str) -> Option<Url> {
    // OpenAlex locations and redirect targets cannot enter the archive
    // outside the rate-limited Europe PMC article workflow.
    let url = public_url(source)?;
    let domain = url.domain()?.trim_end_matches('.');
    let path = percent_encoding::percent_decode_str(url.path()).decode_utf8_lossy();
    if is_pmc_bucket(domain, &path)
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
    io::Error::other("No accessible external PDF")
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

    client.get(url).send().await.map_err(|_| unavailable())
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

    async fn send(&self, url: Url) -> io::Result<reqwest::Response> {
        let host = self.host(url.domain().ok_or_else(unavailable)?.trim_end_matches('.'))?;
        let mut state = host.lock().await;
        if state.retry > Some(tokio::time::Instant::now()) {
            return Err(unavailable());
        }
        if let Some(next) = state.next {
            tokio::time::sleep_until(next).await;
        }

        state.next = Some(tokio::time::Instant::now() + Duration::from_millis(500));
        let response = request(url).await?;
        let delay = crate::openalex::retry_after(response.headers());
        if matches!(response.status().as_u16(), 401 | 403 | 429 | 451 | 503) || delay.is_some() {
            state.restrict(delay);
            return Err(unavailable());
        }

        Ok(response)
    }
}

async fn fetch(
    mut url: Url,
    file: &mut NamedTempFile,
    publishers: Option<&Publishers>,
    redirect: fn(&str) -> Option<Url>,
) -> io::Result<()> {
    for _ in 0..=MAX_REDIRECTS {
        let mut response = match publishers {
            Some(publishers) => publishers.send(url).await?,
            None => request(url).await?,
        };
        if response.url().host_str() == Some(PMC_CLOUD)
            && (response.status().is_redirection()
                || matches!(response.status().as_u16(), 401 | 403 | 429 | 503))
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                ArchiveRestriction(crate::openalex::retry_after(response.headers())),
            ));
        }

        if response.status().is_redirection() {
            let target = response
                .headers()
                .get(LOCATION)
                .and_then(|value| value.to_str().ok())
                .and_then(|path| response.url().join(path).ok())
                .ok_or_else(unavailable)?;
            url = redirect(target.as_str()).ok_or_else(unavailable)?;
            continue;
        }

        if !response.status().is_success()
            || response
                .content_length()
                .is_some_and(|size| size > MAX_PDF_BYTES as u64)
        {
            return Err(unavailable());
        }

        let mut received = 0;
        while let Some(chunk) = response.chunk().await.map_err(|_| unavailable())? {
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

impl PdfCache {
    pub(crate) async fn stage_external(&self, source: &str) -> io::Result<NamedTempFile> {
        let url = external_url(source).ok_or_else(unavailable)?;
        self.stage_url(url, Some(&self.publishers), external_url)
            .await
    }

    pub(crate) async fn stage_reserved_article(&self, source: &str) -> io::Result<NamedTempFile> {
        let url = public_url(source)
            .filter(|url| url.domain() == Some(PMC_CLOUD))
            .ok_or_else(unavailable)?;
        self.stage_url(url, None, external_url).await
    }

    pub(crate) async fn stage_publisher(&self, source: &str) -> io::Result<NamedTempFile> {
        let url = publisher_url(source).ok_or_else(unavailable)?;
        self.stage_url(url, Some(&self.publishers), publisher_url)
            .await
    }

    async fn stage_url(
        &self,
        url: Url,
        publishers: Option<&Publishers>,
        redirect: fn(&str) -> Option<Url>,
    ) -> io::Result<NamedTempFile> {
        fs::create_dir_all(self.directory())?;
        let mut staged = NamedTempFile::new_in(self.directory())?;
        tokio::time::timeout(
            TRANSFER_TIMEOUT,
            fetch(url, &mut staged, publishers, redirect),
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
        if version.is_some() || doaj {
            command.arg("readable");
        }
        let child = command
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;

        let output = tokio::time::timeout(VALIDATION_TIMEOUT, child.wait_with_output()).await??;
        parse_page_dimensions(output)?;

        let digest = pdf_digest(staged.path())?;
        let id = match version {
            Some(version) => PaperId::europe_pmc(work, version, &digest),
            None if doaj => PaperId::doaj(work, &digest),
            None => PaperId::openalex(work, &digest),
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
    if let PaperId::OpenAlex {
        pdf_digest: expected,
        ..
    }
    | PaperId::Zotero {
        pdf_digest: Some(expected),
        ..
    }
    | PaperId::Doaj {
        pdf_digest: expected,
        ..
    }
    | PaperId::EuropePmc {
        pdf_digest: expected,
        ..
    } = id
        && digest()? != *expected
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
}
