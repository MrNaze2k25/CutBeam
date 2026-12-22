//! Machine lists shared on the web, and links to look for settings.

use crate::profiles::{Catalog, ProfileError};
use std::time::Duration;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

const MAX_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum OnlineError {
    #[error("the address must start with https://")]
    NotHttps,
    #[error("the list could not be downloaded: {0}")]
    Download(String),
    #[error(transparent)]
    Profile(#[from] ProfileError),
}

/// Client for web requests that end within `timeout`.
pub fn web_agent(timeout: Duration, https_only: bool) -> ureq::Agent {
    // The system does the encryption, with the certificates it trusts.
    let tls = TlsConfig::builder()
        .provider(TlsProvider::NativeTls)
        .root_certs(RootCerts::PlatformVerifier)
        .build();
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_global(Some(timeout))
        .https_only(https_only)
        .tls_config(tls)
        .build()
        .into()
}

/// Downloads and checks a machine list. Waits up to 20 seconds, so call it from
/// a background thread.
pub fn fetch_catalog(url: &str) -> Result<Catalog, OnlineError> {
    if !url.starts_with("https://") {
        return Err(OnlineError::NotHttps);
    }
    let fail = |e: ureq::Error| OnlineError::Download(e.to_string());
    let agent = web_agent(Duration::from_secs(20), true);
    let mut response = agent.get(url).call().map_err(fail)?;
    let text = response
        .body_mut()
        .with_config()
        .limit(MAX_BYTES)
        .read_to_string()
        .map_err(fail)?;
    Ok(Catalog::from_json(&text)?)
}

/// Address of a web search about a machine and, if given, a material.
pub fn search_url(machine: &str, material: &str) -> String {
    let words = format!("{machine} laser settings {material}");
    let mut url = String::from("https://duckduckgo.com/?q=");
    for byte in words.trim().bytes() {
        match byte {
            b' ' => url.push('+'),
            b if b.is_ascii_alphanumeric() || b"-_.".contains(&b) => url.push(char::from(b)),
            b => url.push_str(&format!("%{b:02X}")),
        }
    }
    url
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_http_is_refused() {
        assert!(matches!(
            fetch_catalog("http://example.org/list.json"),
            Err(OnlineError::NotHttps)
        ));
    }

    /// Needs the network: `cargo test -- --ignored`.
    #[test]
    #[ignore = "needs the network"]
    fn https_works() {
        // A real page that is not a machine list.
        let result = fetch_catalog("https://example.org/");
        assert!(matches!(result, Err(OnlineError::Profile(_))), "{result:?}");
    }

    #[test]
    fn search_words_are_escaped() {
        assert_eq!(
            search_url("Sculpfun S9", "bouleau & é"),
            "https://duckduckgo.com/?q=Sculpfun+S9+laser+settings+bouleau+%26+%C3%A9"
        );
    }
}
