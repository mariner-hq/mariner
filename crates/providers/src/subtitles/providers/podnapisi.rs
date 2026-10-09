//! Podnapisi provider.
//!
//! Shape confirmed against the reference implementation in `subliminal`'s
//! `podnapisi` provider: `GET {base}/subtitles/search/advanced` with
//! `keywords`, `language`, `seasons`/`episodes` + `movie_type` for episodes,
//! and `year`; downloads are single-file ZIPs at
//! `GET {base}/subtitles/{id}/download?container=zip`.
//!
//! ⚠️ Podnapisi's own API docs were unreachable when this was written and its
//! TLS configuration is historically non-standard (the reference client mounts
//! a lower security level). The endpoint is **unverified against the live
//! service** — a live-key confirmation pass is required before enabling it.

use async_trait::async_trait;
use serde::Deserialize;

use super::super::error::SubtitleProviderError;
use super::super::traits::SubtitleProvider;
use super::super::types::{SubtitleCandidate, SubtitleQuery};
use super::archive::first_file_from_zip;
use crate::http_client::{build_http_client, build_untrusted_download_client, HttpClient};
use crate::traits::RateLimit;

/// Default Podnapisi base URL.
const DEFAULT_BASE_URL: &str = "https://www.podnapisi.net";

/// Max bytes accepted for one downloaded subtitle file (10 MiB).
const MAX_DOWNLOAD_BYTES: usize = 10 * 1024 * 1024;

/// Podnapisi provider.
#[derive(Clone)]
pub struct PodnapisiProvider {
    client: HttpClient,
    /// Untrusted file-fetch client (redirects disabled, no proxy).
    download_client: HttpClient,
    base_url: String,
    user_agent: String,
}

impl PodnapisiProvider {
    /// Build a provider with the default base URL.
    pub fn new() -> Result<Self, SubtitleProviderError> {
        Ok(Self {
            client: build_http_client()
                .map_err(|e| SubtitleProviderError::ProviderFailure(e.to_string()))?,
            download_client: build_untrusted_download_client()
                .map_err(|e| SubtitleProviderError::ProviderFailure(e.to_string()))?,
            base_url: DEFAULT_BASE_URL.to_owned(),
            user_agent: "Mariner v0.1.0".to_owned(),
        })
    }

    /// Override the base URL (tests / compatible endpoints).
    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into().trim_end_matches('/').to_owned();
        self
    }
}

#[async_trait]
impl SubtitleProvider for PodnapisiProvider {
    fn name(&self) -> &'static str {
        "podnapisi"
    }

    fn rate_limit(&self) -> Option<RateLimit> {
        Some(RateLimit {
            requests: 20,
            window: std::time::Duration::from_secs(60),
            source: "Podnapisi default pace (unverified)",
        })
    }

    async fn search(
        &self,
        query: &SubtitleQuery,
    ) -> Result<Vec<SubtitleCandidate>, SubtitleProviderError> {
        let is_episode = query.season.is_some() || query.episode.is_some();
        let Some(keyword) = query.title.as_deref() else {
            return Err(SubtitleProviderError::NotFound(
                "Podnapisi search needs a title".into(),
            ));
        };
        let mut req = self
            .client
            .get(format!("{}/subtitles/search/advanced", self.base_url))
            .header("User-Agent", &self.user_agent)
            .header("Accept", "application/json")
            .query(&[("keywords", keyword)]);
        if let Some(language) = query.languages.first() {
            req = req.query(&[("language", language.as_str())]);
        }
        if let Some(year) = query.year {
            req = req.query(&[("year", year.to_string())]);
        }
        if is_episode {
            if let Some(season) = query.season {
                req = req.query(&[("seasons", season.to_string())]);
            }
            if let Some(episode) = query.episode {
                req = req.query(&[("episodes", episode.to_string())]);
            }
            req = req
                .query(&[("movie_type", "tv-series")])
                .query(&[("movie_type", "mini-series")]);
        } else {
            req = req.query(&[("movie_type", "movie")]);
        }

        let resp = req.send().await.map_err(map_reqwest)?;
        let status = resp.status();
        if status.as_u16() == 429 {
            return Err(SubtitleProviderError::RateLimited(
                "Podnapisi rate limited".into(),
            ));
        }
        if !status.is_success() {
            return Err(SubtitleProviderError::ProviderFailure(format!(
                "Podnapisi search returned {status}"
            )));
        }
        let body: SearchResponse = resp
            .json()
            .await
            .map_err(|e| SubtitleProviderError::ProviderFailure(format!("bad search body: {e}")))?;
        let candidates: Vec<SubtitleCandidate> =
            body.data.into_iter().map(candidate_from_entry).collect();
        if candidates.is_empty() {
            return Err(SubtitleProviderError::NotFound("no subtitles".into()));
        }
        Ok(candidates)
    }

    async fn download(
        &self,
        candidate: &SubtitleCandidate,
    ) -> Result<Vec<u8>, SubtitleProviderError> {
        // The id is a short opaque token; validate it is a safe path segment
        // before interpolating it into the fixed download URL.
        let id = candidate.provider_file_id.as_str();
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            return Err(SubtitleProviderError::ProviderFailure(
                "unexpected Podnapisi subtitle id".into(),
            ));
        }
        let resp = self
            .download_client
            .get(format!("{}/subtitles/{id}/download", self.base_url))
            .query(&[("container", "zip")])
            .header("User-Agent", &self.user_agent)
            .send()
            .await
            .map_err(map_reqwest)?;
        if !resp.status().is_success() {
            return Err(SubtitleProviderError::ProviderFailure(format!(
                "Podnapisi file returned {}",
                resp.status()
            )));
        }
        if let Some(len) = resp.content_length() {
            if len as usize > MAX_DOWNLOAD_BYTES {
                return Err(SubtitleProviderError::ProviderFailure(
                    "subtitle file exceeds size cap".into(),
                ));
            }
        }
        let bytes = resp.bytes().await.map_err(map_reqwest)?;
        if bytes.len() > MAX_DOWNLOAD_BYTES {
            return Err(SubtitleProviderError::ProviderFailure(
                "subtitle file exceeds size cap".into(),
            ));
        }
        // Inflate on the blocking pool — the ZIP body is CPU-bound. `Bytes` is
        // `Send + 'static` and derefs to `[u8]`, so no copy is needed.
        tokio::task::spawn_blocking(move || first_file_from_zip(&bytes))
            .await
            .map_err(|e| SubtitleProviderError::ProviderFailure(e.to_string()))?
            .map_err(SubtitleProviderError::ProviderFailure)
    }
}

fn map_reqwest(e: reqwest::Error) -> SubtitleProviderError {
    // Drop the URL from the error Display — never let provider URLs reach logs.
    SubtitleProviderError::ProviderFailure(e.without_url().to_string())
}

fn candidate_from_entry(entry: SearchEntry) -> SubtitleCandidate {
    let mut release_name = entry.releases.first().cloned();
    if release_name.is_none() {
        release_name = entry.custom_releases.first().cloned();
    }
    SearchEntry::into_candidate(entry, release_name)
}

impl SearchEntry {
    fn into_candidate(self, release_name: Option<String>) -> SubtitleCandidate {
        let hearing_impaired = self.flags.iter().any(|f| f == "hearing_impaired");
        let forced = self.flags.iter().any(|f| f == "forced");
        SubtitleCandidate {
            provider: "podnapisi".to_owned(),
            provider_file_id: self.id,
            language: Some(self.language.to_ascii_lowercase()),
            format: None,
            title: Some(self.movie.title.clone()),
            release_name,
            hearing_impaired,
            forced,
            downloads: None,
            fps: None,
            uploader: None,
            year: self.movie.year,
        }
    }
}

#[derive(Deserialize)]
struct SearchResponse {
    #[serde(default)]
    data: Vec<SearchEntry>,
}

#[derive(Deserialize)]
struct SearchEntry {
    #[serde(default)]
    id: String,
    #[serde(default)]
    language: String,
    #[serde(default)]
    flags: Vec<String>,
    #[serde(default)]
    releases: Vec<String>,
    #[serde(default)]
    custom_releases: Vec<String>,
    #[serde(default)]
    movie: MovieInfo,
}

#[derive(Deserialize, Default)]
struct MovieInfo {
    #[serde(default)]
    title: String,
    #[serde(default)]
    year: Option<i64>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_entries_into_candidates() {
        let body: SearchResponse = serde_json::from_value(serde_json::json!({
            "data": [{
                "id": "abc123",
                "language": "en",
                "flags": ["hearing_impaired"],
                "releases": ["Brooklyn.Nine-Nine.S02E05.1080p"],
                "custom_releases": [],
                "movie": {"title": "Brooklyn Nine-Nine", "year": 2013}
            }]
        }))
        .expect("parse");
        let candidates: Vec<_> = body.data.into_iter().map(candidate_from_entry).collect();
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].provider, "podnapisi");
        assert_eq!(candidates[0].provider_file_id, "abc123");
        assert_eq!(candidates[0].language.as_deref(), Some("en"));
        assert!(candidates[0].hearing_impaired);
        assert_eq!(candidates[0].year, Some(2013));
        assert_eq!(
            candidates[0].release_name.as_deref(),
            Some("Brooklyn.Nine-Nine.S02E05.1080p")
        );
    }

    #[tokio::test]
    async fn searches_and_unzips_a_download() {
        use std::io::Write;
        use wiremock::matchers::{method, path, query_param};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        // A single-entry ZIP, as Podnapisi serves.
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut buf);
            writer
                .start_file("sub.srt", zip::write::SimpleFileOptions::default())
                .expect("start file");
            writer
                .write_all(b"1\n00:00:01,000 --> 00:00:03,000\npodnapisi\n\n")
                .expect("write");
            writer.finish().expect("finish zip");
        }
        let payload = buf.into_inner();

        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/subtitles/search/advanced"))
            .and(query_param("keywords", "Brooklyn Nine-Nine"))
            .and(query_param("seasons", "2"))
            .and(query_param("episodes", "5"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "data": [{
                    "id": "abc123",
                    "language": "en",
                    "flags": [],
                    "releases": ["Brooklyn.Nine-Nine.S02E05.1080p"],
                    "movie": {"title": "Brooklyn Nine-Nine", "year": 2013}
                }]
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/subtitles/abc123/download"))
            .and(query_param("container", "zip"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(payload))
            .mount(&server)
            .await;

        let provider = PodnapisiProvider::new()
            .expect("provider")
            .with_base_url(server.uri());
        let query = SubtitleQuery {
            title: Some("Brooklyn Nine-Nine".to_owned()),
            season: Some(2),
            episode: Some(5),
            ..Default::default()
        };
        let candidates = provider.search(&query).await.expect("search");
        assert_eq!(candidates.len(), 1);
        let bytes = provider.download(&candidates[0]).await.expect("download");
        assert!(String::from_utf8_lossy(&bytes).contains("podnapisi"));
    }
}
