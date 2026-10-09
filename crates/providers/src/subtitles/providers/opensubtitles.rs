//! OpenSubtitles provider.
//!
//! Request/response shape follows the public OpenSubtitles.com REST v1
//! convention (`GET {base}/subtitles`, `POST {base}/download`) and the
//! canonical episode form (`parent_imdb_id`/`parent_tmdb_id` +
//! `season_number`/`episode_number`). Search, preview and download were
//! manually validated against the live service (happy path), and the shape is
//! cross-checked against the reference implementation in `subliminal`'s
//! `opensubtitlescom` provider. Edge fields (error codes, quota tuning) may
//! still need confirmation — see `docs/metadata-provider.md`.
//!
//! Tests exercise our own request construction against a mock; the live shape
//! is a human confirmation pass.

use async_trait::async_trait;
use serde::Deserialize;

use super::super::error::SubtitleProviderError;
use super::super::traits::SubtitleProvider;
use super::super::types::{SubtitleCandidate, SubtitleQuery};
use crate::http_client::{build_http_client, build_untrusted_download_client, HttpClient};
use crate::traits::RateLimit;

/// Default OpenSubtitles REST base URL.
const DEFAULT_BASE_URL: &str = "https://api.opensubtitles.com/api/v1";

/// Max bytes we will accept for one downloaded subtitle file (10 MiB) — a
/// subtitle file is text; anything larger is a hostile or broken payload.
const MAX_DOWNLOAD_BYTES: usize = 10 * 1024 * 1024;

/// OpenSubtitles provider.
#[derive(Clone)]
pub struct OpenSubtitlesProvider {
    /// API client (search / download-link). Normal transport.
    client: HttpClient,
    /// Untrusted file-fetch client (redirects disabled, no proxy) — used only
    /// for the provider-supplied download link.
    download_client: HttpClient,
    base_url: String,
    api_key: String,
    user_agent: String,
    /// Test-only escape hatch for the SSRF guard (wiremock on loopback).
    allow_private_hosts: bool,
}

impl OpenSubtitlesProvider {
    /// Build a provider with the default base URL.
    pub fn new(api_key: impl Into<String>) -> Result<Self, SubtitleProviderError> {
        Ok(Self {
            client: build_http_client()
                .map_err(|e| SubtitleProviderError::ProviderFailure(e.to_string()))?,
            // Untrusted link fetch: redirects disabled + no proxy (SSRF).
            download_client: build_untrusted_download_client()
                .map_err(|e| SubtitleProviderError::ProviderFailure(e.to_string()))?,
            base_url: DEFAULT_BASE_URL.to_owned(),
            api_key: api_key.into(),
            user_agent: "Mariner v0.1.0".to_owned(),
            allow_private_hosts: false,
        })
    }

    /// Override the base URL (tests / self-hosted compatible endpoints).
    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into().trim_end_matches('/').to_owned();
        self
    }

    /// Allow loopback/private download hosts (tests only).
    #[cfg(any(test, feature = "test-utils"))]
    pub fn allow_private_hosts(mut self) -> Self {
        self.allow_private_hosts = true;
        self
    }
}

#[async_trait]
impl SubtitleProvider for OpenSubtitlesProvider {
    fn name(&self) -> &'static str {
        "opensubtitles"
    }

    fn rate_limit(&self) -> Option<RateLimit> {
        // Conservative default; the real quota is per-key and unverified.
        Some(RateLimit {
            requests: 20,
            window: std::time::Duration::from_secs(60),
            source: "OpenSubtitles default pace (unverified)",
        })
    }

    async fn search(
        &self,
        query: &SubtitleQuery,
    ) -> Result<Vec<SubtitleCandidate>, SubtitleProviderError> {
        let mut req = self
            .client
            .get(format!("{}/subtitles", self.base_url))
            .header("Api-Key", &self.api_key)
            .header("User-Agent", &self.user_agent)
            .header("Accept", "application/json");

        if !query.languages.is_empty() {
            req = req.query(&[("languages", query.languages.join(","))]);
        }
        // An episode searches its parent series: the show ids ride in
        // `parent_imdb_id`/`parent_tmdb_id` alongside season/episode, whereas
        // a movie uses `imdb_id`/`tmdb_id`. Prefer authoritative ids over a
        // free-text query — only fall back to the title (the show title for an
        // episode, set by the core anchor resolution) when no id is known. The
        // file hash is deliberately NOT sent: it is a strict filter, so a file
        // OpenSubtitles has never seen returns almost nothing.
        let is_episode = query.season.is_some() || query.episode.is_some();
        let imdb_param = if is_episode {
            "parent_imdb_id"
        } else {
            "imdb_id"
        };
        let tmdb_param = if is_episode {
            "parent_tmdb_id"
        } else {
            "tmdb_id"
        };
        if let Some(v) = &query.imdb_id {
            req = req.query(&[(imdb_param, sanitize_os_id(v))]);
        } else if let Some(v) = &query.tmdb_id {
            req = req.query(&[(tmdb_param, sanitize_os_id(v))]);
        } else if let Some(v) = &query.title {
            req = req.query(&[("query", v.as_str())]);
        }
        if let Some(v) = query.year {
            req = req.query(&[("year", v.to_string())]);
        }
        if let Some(v) = query.season {
            req = req.query(&[("season_number", v.to_string())]);
        }
        if let Some(v) = query.episode {
            req = req.query(&[("episode_number", v.to_string())]);
        }
        // Best-match ordering: most-downloaded first (the Jellyfin default).
        req = req.query(&[("order_by", "download_count"), ("order", "desc")]);

        let resp = req.send().await.map_err(map_reqwest)?;
        let status = resp.status();
        if status.as_u16() == 401 || status.as_u16() == 403 {
            return Err(SubtitleProviderError::InvalidCredentials(
                "OpenSubtitles rejected the API key".into(),
            ));
        }
        if status.as_u16() == 429 {
            return Err(SubtitleProviderError::RateLimited(
                "OpenSubtitles quota exceeded".into(),
            ));
        }
        if !status.is_success() {
            return Err(SubtitleProviderError::ProviderFailure(format!(
                "OpenSubtitles search returned {status}"
            )));
        }

        let body: SearchResponse = resp
            .json()
            .await
            .map_err(|e| SubtitleProviderError::ProviderFailure(format!("bad search body: {e}")))?;
        if body.data.is_empty() {
            return Err(SubtitleProviderError::NotFound("no subtitles".into()));
        }
        Ok(body
            .data
            .into_iter()
            .filter_map(parse_search_item)
            .collect())
    }

    async fn download(
        &self,
        candidate: &SubtitleCandidate,
    ) -> Result<Vec<u8>, SubtitleProviderError> {
        let file_id: i64 = candidate
            .provider_file_id
            .parse()
            .map_err(|_| SubtitleProviderError::ProviderFailure("non-numeric file id".into()))?;

        let resp = self
            .client
            .post(format!("{}/download", self.base_url))
            .header("Api-Key", &self.api_key)
            .header("User-Agent", &self.user_agent)
            .header("Accept", "application/json")
            .json(&serde_json::json!({ "file_id": file_id }))
            .send()
            .await
            .map_err(map_reqwest)?;
        let status = resp.status();
        if !status.is_success() {
            return Err(SubtitleProviderError::ProviderFailure(format!(
                "OpenSubtitles download returned {status}"
            )));
        }
        let body: DownloadResponse = resp.json().await.map_err(|e| {
            SubtitleProviderError::ProviderFailure(format!("bad download body: {e}"))
        })?;

        let link = body
            .link
            .filter(|l| !l.is_empty())
            .ok_or_else(|| SubtitleProviderError::NotFound("no download link".into()))?;
        if !is_safe_download_url(&link, self.allow_private_hosts) {
            return Err(SubtitleProviderError::ProviderFailure(
                "download link rejected by SSRF guard".into(),
            ));
        }

        let file = self
            .download_client
            .get(&link)
            .header("User-Agent", &self.user_agent)
            .send()
            .await
            .map_err(map_reqwest)?;
        if !file.status().is_success() {
            return Err(SubtitleProviderError::ProviderFailure(format!(
                "subtitle file returned {}",
                file.status()
            )));
        }
        if let Some(len) = file.content_length() {
            if len as usize > MAX_DOWNLOAD_BYTES {
                return Err(SubtitleProviderError::ProviderFailure(
                    "subtitle file exceeds size cap".into(),
                ));
            }
        }
        let bytes = file.bytes().await.map_err(|e| {
            SubtitleProviderError::ProviderFailure(format!("body read failed: {e}"))
        })?;
        if bytes.len() > MAX_DOWNLOAD_BYTES {
            return Err(SubtitleProviderError::ProviderFailure(
                "subtitle file exceeds size cap".into(),
            ));
        }
        Ok(bytes.to_vec())
    }
}

fn map_reqwest(e: reqwest::Error) -> SubtitleProviderError {
    // Drop the URL from the error Display — provider URLs may carry credentials
    // or be sensitive; never let them reach a log sink.
    SubtitleProviderError::ProviderFailure(e.without_url().to_string())
}

/// Normalize an IMDb/TMDb id to the numeric form OpenSubtitles expects: no
/// `tt` prefix, no leading zeros (`tt0903747` → `0903747` → `903747`).
fn sanitize_os_id(value: &str) -> String {
    let stripped = value.trim_start_matches("tt").trim_start_matches('0');
    if stripped.is_empty() {
        "0".to_owned()
    } else {
        stripped.to_owned()
    }
}

/// Reject non-http(s), userinfo-bearing, or private/loopback download hosts
/// unless explicitly allowed (tests).
///
/// This inspects the URL's literal host only — DNS is not resolved here, so a
/// public hostname that resolves to a private address is not caught. The
/// client is redirect-disabled and no-proxy (see `new`), which closes the
/// redirect-based bypass; the residual DNS-rebinding surface is the provider's
/// own domain, trusted by configuration.
fn is_safe_download_url(raw: &str, allow_private: bool) -> bool {
    let Ok(url) = reqwest::Url::parse(raw) else {
        return false;
    };
    if url.scheme() != "https" && url.scheme() != "http" {
        return false;
    }
    if !url.username().is_empty() || url.password().is_some() {
        return false;
    }
    if allow_private {
        return true;
    }
    let Some(host) = url.host_str() else {
        return false;
    };
    // `host_str()` keeps the brackets on IPv6 literals; strip them before the
    // IpAddr parse so `[::1]`/`[fc00::1]` are checked, not treated as hostnames.
    let host = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        return !is_private_ip(ip);
    }
    // A hostname we cannot resolve cheaply — reject obvious localhost names.
    !matches!(host, "localhost" | "localhost.localdomain")
}

fn is_private_ip(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => is_private_v4(v4),
        std::net::IpAddr::V6(v6) => {
            // IPv4-mapped (::ffff:a.b.c.d) resolves to the embedded v4 address.
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_private_v4(v4);
            }
            let first = v6.segments()[0];
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (first & 0xfe00) == 0xfc00 // unique-local fc00::/7
                || (first & 0xffc0) == 0xfe80 // link-local fe80::/10
        }
    }
}

/// Private / reserved IPv4 ranges that must never be a download target.
fn is_private_v4(v4: std::net::Ipv4Addr) -> bool {
    let [a, b, ..] = v4.octets();
    v4.is_private()
        || v4.is_loopback()
        || v4.is_link_local()
        || v4.is_unspecified()
        || v4.is_broadcast()
        || v4.is_multicast()
        || a == 0
        || (a == 100 && (64..=127).contains(&b)) // CGNAT 100.64.0.0/10
        || (a == 169 && b == 254) // link-local 169.254.0.0/16
}

fn parse_search_item(item: SearchItem) -> Option<SubtitleCandidate> {
    let file_id = item.attributes.files.first()?.file_id?;
    let release = item.attributes.release.clone();
    Some(SubtitleCandidate {
        provider: "opensubtitles".to_owned(),
        provider_file_id: file_id.to_string(),
        language: item.attributes.language,
        format: None,
        title: release.clone(),
        release_name: release,
        hearing_impaired: item.attributes.hearing_impaired,
        forced: item.attributes.foreign_parts_only,
        downloads: item.attributes.download_count,
        fps: item.attributes.fps,
        uploader: item.attributes.uploader.and_then(|u| u.name()),
        year: item.attributes.feature_details.year,
    })
}

#[derive(Deserialize)]
struct SearchResponse {
    #[serde(default)]
    data: Vec<SearchItem>,
}

#[derive(Deserialize)]
struct SearchItem {
    #[serde(default)]
    attributes: Attributes,
}

#[derive(Deserialize, Default)]
struct Attributes {
    #[serde(default)]
    language: Option<String>,
    #[serde(default)]
    download_count: Option<i64>,
    #[serde(default)]
    release: Option<String>,
    #[serde(default)]
    hearing_impaired: bool,
    #[serde(default)]
    foreign_parts_only: bool,
    #[serde(default)]
    fps: Option<f64>,
    #[serde(default)]
    uploader: Option<Uploader>,
    #[serde(default)]
    feature_details: FeatureDetails,
    #[serde(default)]
    files: Vec<FileEntry>,
}

/// OpenSubtitles returns `uploader` as an object (with `name`) in v1; tolerate
/// a bare string too so a shape change does not drop every candidate.
#[derive(Deserialize)]
#[serde(untagged)]
enum Uploader {
    Name(String),
    Object { name: Option<String> },
}

impl Uploader {
    fn name(&self) -> Option<String> {
        match self {
            Uploader::Name(s) => Some(s.clone()),
            Uploader::Object { name } => name.clone(),
        }
    }
}

#[derive(Deserialize, Default)]
struct FeatureDetails {
    #[serde(default)]
    year: Option<i64>,
}

#[derive(Deserialize)]
struct FileEntry {
    file_id: Option<i64>,
}

#[derive(Deserialize)]
struct DownloadResponse {
    #[serde(default)]
    link: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssrf_guard_rejects_private_and_non_https_without_flag() {
        assert!(is_safe_download_url("https://example.com/a.srt", false));
        assert!(!is_safe_download_url("http://127.0.0.1/a.srt", false));
        assert!(!is_safe_download_url("http://10.0.0.5/a.srt", false));
        assert!(!is_safe_download_url("file:///etc/passwd", false));
        assert!(!is_safe_download_url(
            "https://user:pass@example.com/a.srt",
            false
        ));
        // Loopback allowed only with the test flag.
        assert!(is_safe_download_url("http://127.0.0.1/a.srt", true));
    }

    #[test]
    fn ssrf_guard_covers_ipv6_and_reserved_v4_ranges() {
        // IPv6 loopback / unspecified / ULA / link-local / multicast.
        assert!(!is_safe_download_url("http://[::1]/a.srt", false));
        assert!(!is_safe_download_url("http://[::]/a.srt", false));
        assert!(!is_safe_download_url("http://[fc00::1]/a.srt", false));
        assert!(!is_safe_download_url("http://[fe80::1]/a.srt", false));
        assert!(!is_safe_download_url("http://[ff00::1]/a.srt", false));
        // IPv4-mapped IPv6 → the embedded v4 address decides.
        assert!(!is_safe_download_url(
            "http://[::ffff:127.0.0.1]/a.srt",
            false
        ));
        // Reserved v4 ranges.
        assert!(!is_safe_download_url("http://169.254.1.1/a.srt", false));
        assert!(!is_safe_download_url("http://100.64.0.1/a.srt", false));
        assert!(!is_safe_download_url("http://0.0.0.0/a.srt", false));
        // The url crate canonicalizes integer hosts to dotted v4.
        assert!(!is_safe_download_url("http://2130706433/a.srt", false));
    }

    #[test]
    fn sanitizes_os_ids() {
        assert_eq!(sanitize_os_id("tt0903747"), "903747");
        assert_eq!(sanitize_os_id("tt1375666"), "1375666");
        assert_eq!(sanitize_os_id("201"), "201");
        assert_eq!(sanitize_os_id("0"), "0");
    }

    #[tokio::test]
    async fn searches_episodes_with_parent_ids_and_season_episode() {
        use wiremock::matchers::{method, path, query_param};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/subtitles"))
            .and(query_param("parent_imdb_id", "903747"))
            .and(query_param("season_number", "2"))
            .and(query_param("episode_number", "5"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "data": [{
                    "attributes": {
                        "language": "en",
                        "download_count": 3,
                        "release": "Brooklyn.Nine-Nine.S02E05.1080p",
                        "files": [{"file_id": 42}]
                    }
                }]
            })))
            .mount(&server)
            .await;

        let provider = OpenSubtitlesProvider::new("test-key")
            .expect("provider")
            .with_base_url(server.uri());
        let query = SubtitleQuery {
            imdb_id: Some("tt0903747".to_owned()),
            season: Some(2),
            episode: Some(5),
            ..Default::default()
        };
        let results = provider.search(&query).await.expect("search");
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].provider_file_id, "42");
    }

    #[tokio::test]
    async fn downloads_the_link_returned_by_the_service() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        let link = format!("{}/file.srt", server.uri());
        let link_body = link.clone();
        Mock::given(method("POST"))
            .and(path("/download"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(serde_json::json!({ "link": link_body })),
            )
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/file.srt"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_bytes(b"1\n00:00:01,000 --> 00:00:03,000\nhi\n\n".to_vec()),
            )
            .mount(&server)
            .await;

        let provider = OpenSubtitlesProvider::new("test-key")
            .expect("provider")
            .with_base_url(server.uri())
            .allow_private_hosts();
        let candidate = SubtitleCandidate {
            provider: "opensubtitles".to_owned(),
            provider_file_id: "42".to_owned(),
            language: None,
            format: None,
            title: None,
            release_name: None,
            hearing_impaired: false,
            forced: false,
            downloads: None,
            fps: None,
            uploader: None,
            year: None,
        };
        let bytes = provider.download(&candidate).await.expect("download");
        assert!(String::from_utf8_lossy(&bytes).contains("hi"));
    }

    #[test]
    fn parses_a_search_item_into_a_candidate() {
        let item: SearchItem = serde_json::from_value(serde_json::json!({
            "attributes": {
                "language": "en",
                "download_count": 12,
                "release": "Movie.2010.1080p",
                "hearing_impaired": true,
                "foreign_parts_only": true,
                "files": [{"file_id": 42}]
            }
        }))
        .expect("parse");
        let candidate = parse_search_item(item).expect("candidate");
        assert_eq!(candidate.provider, "opensubtitles");
        assert_eq!(candidate.provider_file_id, "42");
        assert_eq!(candidate.language.as_deref(), Some("en"));
        assert!(candidate.hearing_impaired);
        assert!(candidate.forced);
    }
}
