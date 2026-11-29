//! SubDL provider.
//!
//! Request/response shape from the official SubDL API docs
//! (<https://subdl.com/api-doc>): `GET {base}/subtitles` with `api_key` plus a
//! search term (`imdb_id`/`tmdb_id`/`film_name`), `type=movie|tv`, and
//! `season_number`/`episode_number` for episodes; `unpack=1` returns the
//! individual files inside season packs. Downloads come from `dl.subdl.com`
//! (raw file paths when unpacked, otherwise a single-file ZIP).
//!
//! Free keys are limited to 2,000 requests/day (docs); the pace below is
//! deliberately conservative.

use async_trait::async_trait;
use serde::Deserialize;

use super::super::error::SubtitleProviderError;
use super::super::traits::SubtitleProvider;
use super::super::types::{SubtitleCandidate, SubtitleQuery};
use super::archive::first_file_from_zip;
use crate::http_client::{HttpClient, build_http_client, build_untrusted_download_client};
use crate::traits::RateLimit;

/// Default SubDL REST base URL.
const DEFAULT_BASE_URL: &str = "https://api.subdl.com/api/v1";

/// SubDL download host (raw files and ZIPs).
const DOWNLOAD_BASE_URL: &str = "https://dl.subdl.com";

/// SubDL provider.
#[derive(Clone)]
pub struct SubdlProvider {
    client: HttpClient,
    download_client: HttpClient,
    base_url: String,
    download_base_url: String,
    api_key: String,
    user_agent: String,
}

impl SubdlProvider {
    /// Build a provider with the default base URL.
    pub fn new(api_key: impl Into<String>) -> Result<Self, SubtitleProviderError> {
        Ok(Self {
            client: build_http_client()
                .map_err(|e| SubtitleProviderError::ProviderFailure(e.to_string()))?,
            download_client: build_untrusted_download_client()
                .map_err(|e| SubtitleProviderError::ProviderFailure(e.to_string()))?,
            base_url: DEFAULT_BASE_URL.to_owned(),
            download_base_url: DOWNLOAD_BASE_URL.to_owned(),
            api_key: api_key.into(),
            user_agent: "Mariner v0.1.0".to_owned(),
        })
    }

    /// Override the REST base URL (tests / compatible endpoints).
    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into().trim_end_matches('/').to_owned();
        self
    }

    /// Override the download host (tests only — production uses SubDL's fixed
    /// `dl.subdl.com`; only the REST base is operator-configurable).
    #[cfg(any(test, feature = "test-utils"))]
    pub fn with_download_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.download_base_url = base_url.into().trim_end_matches('/').to_owned();
        self
    }
}

#[async_trait]
impl SubtitleProvider for SubdlProvider {
    fn name(&self) -> &'static str {
        "subdl"
    }

    fn rate_limit(&self) -> Option<RateLimit> {
        // Free tier: 2,000 requests/day (docs). 20/min stays well inside it.
        Some(RateLimit {
            requests: 20,
            window: std::time::Duration::from_secs(60),
            source: "SubDL free tier (2000/day)",
        })
    }

    async fn search(
        &self,
        query: &SubtitleQuery,
    ) -> Result<Vec<SubtitleCandidate>, SubtitleProviderError> {
        let is_episode = query.season.is_some() || query.episode.is_some();
        let mut req = self
            .client
            .get(format!("{}/subtitles", self.base_url))
            .header("User-Agent", &self.user_agent)
            .header("Accept", "application/json")
            .query(&[("api_key", self.api_key.as_str())])
            .query(&[("unpack", "1")])
            // `hi=1` includes the hearing-impaired flag and `releases=1` the
            // release list — without them SubDL omits the SDH tag (the API
            // docs gate both behind these flags).
            .query(&[("hi", "1")])
            .query(&[("releases", "1")])
            .query(&[("type", if is_episode { "tv" } else { "movie" })]);
        if !query.languages.is_empty() {
            let languages = query
                .languages
                .iter()
                .map(|l| l.to_ascii_uppercase())
                .collect::<Vec<_>>()
                .join(",");
            req = req.query(&[("languages", languages)]);
        }
        // Prefer ids (the show id for an episode) over free text.
        if let Some(v) = &query.imdb_id {
            req = req.query(&[("imdb_id", v.as_str())]);
        } else if let Some(v) = &query.tmdb_id {
            req = req.query(&[("tmdb_id", v.as_str())]);
        } else if let Some(v) = &query.title {
            req = req.query(&[("film_name", v.as_str())]);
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

        let resp = req.send().await.map_err(map_reqwest)?;
        let status = resp.status();
        if status.as_u16() == 401 || status.as_u16() == 403 {
            return Err(SubtitleProviderError::InvalidCredentials(
                "SubDL rejected the API key".into(),
            ));
        }
        if status.as_u16() == 429 {
            return Err(SubtitleProviderError::RateLimited(
                "SubDL quota exceeded".into(),
            ));
        }
        if !status.is_success() {
            return Err(SubtitleProviderError::ProviderFailure(format!(
                "SubDL search returned {status}"
            )));
        }
        let body: SearchResponse = resp
            .json()
            .await
            .map_err(|e| SubtitleProviderError::ProviderFailure(format!("bad search body: {e}")))?;
        if !body.status {
            return Err(SubtitleProviderError::ProviderFailure(
                body.error.unwrap_or_else(|| "SubDL search failed".into()),
            ));
        }
        let fallback_title = body.results.first().and_then(|r| r.name.clone());
        let candidates = candidates_from_response(body, fallback_title.as_deref());
        if candidates.is_empty() {
            return Err(SubtitleProviderError::NotFound("no subtitles".into()));
        }
        Ok(candidates)
    }

    async fn download(
        &self,
        candidate: &SubtitleCandidate,
    ) -> Result<Vec<u8>, SubtitleProviderError> {
        // `provider_file_id` is a relative download path served by SubDL. It is
        // validated to stay under `/subtitle/` so the request can only ever hit
        // the fixed download host (SSRF-safe: the host is not caller-supplied).
        let path = candidate.provider_file_id.as_str();
        if !path.starts_with("/subtitle/") || path.contains("..") {
            return Err(SubtitleProviderError::ProviderFailure(
                "unexpected SubDL download path".into(),
            ));
        }
        let info = self
            .download_client
            .get(format!("{}{path}", self.download_base_url))
            .query(&[("api_key", self.api_key.as_str())])
            .header("User-Agent", &self.user_agent)
            .send()
            .await
            .map_err(map_reqwest)?;
        if !info.status().is_success() {
            return Err(SubtitleProviderError::ProviderFailure(format!(
                "SubDL file returned {}",
                info.status()
            )));
        }
        let bytes = super::body::read_capped(info, super::body::MAX_SUBTITLE_BYTES).await?;
        if path.to_ascii_lowercase().ends_with(".zip") {
            // Inflate on the blocking pool — the ZIP body is CPU-bound.
            tokio::task::spawn_blocking(move || first_file_from_zip(&bytes))
                .await
                .map_err(|e| SubtitleProviderError::ProviderFailure(e.to_string()))?
                .map_err(SubtitleProviderError::ProviderFailure)
        } else {
            Ok(bytes)
        }
    }
}

fn map_reqwest(e: reqwest::Error) -> SubtitleProviderError {
    // `without_url` drops the request URL from the error's Display — the SubDL
    // key rides as the `api_key` query param, so an un-redacted transport error
    // would put the shared secret into the error string (and onward to logs).
    SubtitleProviderError::ProviderFailure(e.without_url().to_string())
}

fn candidates_from_response(
    body: SearchResponse,
    fallback_title: Option<&str>,
) -> Vec<SubtitleCandidate> {
    let mut out = Vec::new();
    for item in body.subtitles {
        let fps = item.fps;
        let label = item
            .release_name
            .clone()
            .or_else(|| item.name.clone())
            .or_else(|| fallback_title.map(str::to_owned));
        if item.unpack_files.is_empty() {
            if let Some(url) = item.url {
                out.push(SubtitleCandidate {
                    provider: "subdl".to_owned(),
                    provider_file_id: url,
                    language: None,
                    format: None,
                    title: label.clone(),
                    release_name: label,
                    hearing_impaired: false,
                    forced: false,
                    downloads: None,
                    fps,
                    uploader: None,
                    year: None,
                });
            }
            continue;
        }
        for file in item.unpack_files {
            let Some(url) = file.url else { continue };
            out.push(SubtitleCandidate {
                provider: "subdl".to_owned(),
                provider_file_id: url,
                language: file.language.map(|l| l.to_ascii_lowercase()),
                format: file.format,
                title: label.clone(),
                release_name: file.release_name.or_else(|| label.clone()),
                hearing_impaired: file.hi,
                forced: false,
                downloads: None,
                fps,
                uploader: None,
                year: None,
            });
        }
    }
    out
}

#[derive(Deserialize)]
struct SearchResponse {
    #[serde(default)]
    status: bool,
    #[serde(default)]
    results: Vec<ResultEntry>,
    #[serde(default)]
    subtitles: Vec<SubtitleEntry>,
    #[serde(default)]
    error: Option<String>,
}

#[derive(Deserialize)]
struct ResultEntry {
    #[serde(default)]
    name: Option<String>,
}

#[derive(Deserialize)]
struct SubtitleEntry {
    #[serde(default)]
    release_name: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    url: Option<String>,
    // SubDL documents `fps` as either a JSON number or a string ("23.976").
    #[serde(default, deserialize_with = "de_fps")]
    fps: Option<f64>,
    #[serde(default)]
    unpack_files: Vec<UnpackFile>,
}

/// Tolerate `fps` as a number or a numeric string (`"23.976"` or `null`).
fn de_fps<'de, D>(deserializer: D) -> Result<Option<f64>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Fps {
        Num(f64),
        Str(String),
    }
    Ok(match Option::<Fps>::deserialize(deserializer)? {
        Some(Fps::Num(n)) => Some(n),
        Some(Fps::Str(s)) => s.trim().parse().ok(),
        None => None,
    })
}

#[derive(Deserialize)]
struct UnpackFile {
    #[serde(default)]
    language: Option<String>,
    #[serde(default)]
    release_name: Option<String>,
    #[serde(default)]
    hi: bool,
    #[serde(default)]
    format: Option<String>,
    #[serde(default)]
    url: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_unpacked_files_into_candidates() {
        let body: SearchResponse = serde_json::from_value(serde_json::json!({
            "status": true,
            "results": [{"name": "Brooklyn Nine-Nine"}],
            "subtitles": [{
                "release_name": "Season Pack",
                "name": "Season.Pack.zip",
                "url": "/subtitle/3197651-3213944.zip",
                "fps": 23.976,
                "unpack_files": [{
                    "file_n_id": "file123",
                    "name": "Episode.One.srt",
                    "release_name": "Episode One",
                    "language": "EN",
                    "hi": true,
                    "format": "srt",
                    "url": "/subtitle/parent_n_id/file123"
                }]
            }]
        }))
        .expect("parse");
        let candidates = candidates_from_response(body, Some("Brooklyn Nine-Nine"));
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].provider, "subdl");
        assert_eq!(
            candidates[0].provider_file_id,
            "/subtitle/parent_n_id/file123"
        );
        assert_eq!(candidates[0].language.as_deref(), Some("en"));
        assert_eq!(candidates[0].format.as_deref(), Some("srt"));
        assert!(candidates[0].hearing_impaired);
        assert_eq!(candidates[0].fps, Some(23.976));
    }

    #[test]
    fn falls_back_to_the_pack_url_when_not_unpacked() {
        let body: SearchResponse = serde_json::from_value(serde_json::json!({
            "status": true,
            "subtitles": [{"release_name": "Movie.2010", "url": "/subtitle/1-2.zip"}]
        }))
        .expect("parse");
        let candidates = candidates_from_response(body, None);
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].provider_file_id, "/subtitle/1-2.zip");
    }

    #[tokio::test]
    async fn searches_tv_and_downloads_an_unpacked_file() {
        use wiremock::matchers::{method, path, query_param};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/subtitles"))
            .and(query_param("type", "tv"))
            .and(query_param("imdb_id", "tt0108731"))
            .and(query_param("season_number", "2"))
            .and(query_param("episode_number", "5"))
            .and(query_param("unpack", "1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "status": true,
                "subtitles": [{
                    "release_name": "Season Pack",
                    "url": "/subtitle/3197651-3213944.zip",
                    "unpack_files": [{
                        "language": "EN",
                        "hi": false,
                        "format": "srt",
                        "url": "/subtitle/parent_n_id/file123"
                    }]
                }]
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/subtitle/parent_n_id/file123"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_bytes(b"1\n00:00:01,000 --> 00:00:03,000\nsubdl\n\n".to_vec()),
            )
            .mount(&server)
            .await;

        let provider = SubdlProvider::new("test-key")
            .expect("provider")
            .with_base_url(server.uri())
            .with_download_base_url(server.uri());
        let query = SubtitleQuery {
            imdb_id: Some("tt0108731".to_owned()),
            season: Some(2),
            episode: Some(5),
            ..Default::default()
        };
        let candidates = provider.search(&query).await.expect("search");
        assert_eq!(candidates.len(), 1);
        let bytes = provider.download(&candidates[0]).await.expect("download");
        assert!(String::from_utf8_lossy(&bytes).contains("subdl"));
    }
}
