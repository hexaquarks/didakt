use std::num::NonZeroU32;

use reqwest::Url;

pub(crate) const PREPRINTS: &str = "https://www.psyarxiv.org/api/v1/preprints";

pub(crate) fn version_url(native: &str, version: NonZeroU32) -> Url {
    Url::parse(&format!("{PREPRINTS}/{native}/versions/{version}")).unwrap()
}

// A listing alone does not establish that this exact version is still public.
pub(crate) fn available(bytes: &[u8], native: &str, version: NonZeroU32, url: &Url) -> bool {
    let Ok(details) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        return false;
    };
    details["id"] == native
        && details["version"] == version.get()
        && details["state"] == "published"
        && details["withdrawnAt"].is_null()
        && details["purgedAt"].is_null()
        && details["filesAvailable"] == true
        && details["fileUrl"] == url.path()
}
