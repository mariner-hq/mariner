//! TV-only fallback. Endpoints used: `/search/shows?q=`, `/shows/{id}`,
//! `/shows/{id}/{seasons,episodes,cast,images}`, and `/shows/{id}/akas`;
//! response examples and limits: <https://www.tvmaze.com/api>.

use std::{
    collections::{BTreeMap, HashSet},
    sync::Arc,
    time::Duration,
};

use async_trait::async_trait;
use mariner_types::LibraryType;
use serde::{Deserialize, de::DeserializeOwned};

use crate::{
    HttpClient, MatchProvider, ProviderAlternateTitle, ProviderCastMember, ProviderEpisode,
    ProviderError, ProviderGenre, ProviderImage, ProviderMediaType, ProviderMetadata,
    ProviderPacerRegistry, ProviderRemoteId, ProviderSearchResult, ProviderSeason, RateLimit,
    RateLimiter, build_http_client,
};

const NAME: &str = "tvmaze";
const LIMIT: RateLimit = RateLimit {
    requests: 20,
    window: Duration::from_secs(10),
    source: "https://www.tvmaze.com/api#rate-limiting",
};
const USER_AGENT: &str = concat!(
    "Mariner/",
    env!("CARGO_PKG_VERSION"),
    " (TV metadata; https://github.com/mariner-hq/mariner)"
);

pub struct TvmazeProvider {
    client: HttpClient,
    base: String,
    pacer: Arc<RateLimiter>,
}

impl TvmazeProvider {
    #[cfg(feature = "test-utils")]
    pub fn for_test_server(base: String) -> Self {
        Self {
            base,
            client: crate::http_client::build_test_http_client(),
            pacer: Arc::new(RateLimiter::new(&LIMIT)),
        }
    }

    pub fn new(pacers: &ProviderPacerRegistry) -> Result<Self, ProviderError> {
        Ok(Self {
            client: build_http_client()?,
            base: "https://api.tvmaze.com".into(),
            pacer: pacers.register(NAME, &LIMIT),
        })
    }

    async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T, ProviderError> {
        self.pacer.acquire().await;
        let failure = |e: reqwest::Error| ProviderError::ProviderFailure(format!("TVmaze: {e}"));
        let response = self
            .client
            .get(format!("{}{path}", self.base))
            .header(reqwest::header::USER_AGENT, USER_AGENT)
            .send()
            .await
            .map_err(failure)?;
        match response.status() {
            reqwest::StatusCode::NOT_FOUND => Err(ProviderError::NotFound(path.into())),
            reqwest::StatusCode::TOO_MANY_REQUESTS => Err(ProviderError::RateLimited(NAME.into())),
            _ => response
                .error_for_status()
                .map_err(failure)?
                .json()
                .await
                .map_err(failure),
        }
    }

    // Each supplement request is paced by `get`. Propagate 429 so the gateway
    // cools down.
    async fn extras<T: DeserializeOwned>(
        &self,
        id: u64,
        resource: &str,
        replacement: bool,
    ) -> Result<Vec<T>, ProviderError> {
        match self.get(&format!("/shows/{id}/{resource}")).await {
            Err(error @ ProviderError::RateLimited(_)) => Err(error),
            Err(error) if replacement => Err(error),
            Err(error) => {
                tracing::warn!(id, resource, %error, "TVmaze show supplement unavailable");
                Ok(Vec::new())
            }
            Ok(rows) => Ok(rows),
        }
    }
}

#[async_trait]
impl MatchProvider for TvmazeProvider {
    fn name(&self) -> &'static str {
        NAME
    }

    fn rate_limit(&self) -> Option<RateLimit> {
        Some(LIMIT)
    }

    fn self_paced(&self) -> bool {
        true
    }

    async fn search(
        &self,
        query: &str,
        library_type: &LibraryType,
    ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
        if *library_type != LibraryType::Tv {
            return Err(ProviderError::NotFound(
                "TVmaze only supports TV shows".into(),
            ));
        }
        let hits: Vec<Hit> = self
            .get(&format!("/search/shows?q={}", super::urlencoding(query)))
            .await?;
        Ok(hits
            .into_iter()
            .map(|Hit { show }| ProviderSearchResult {
                provider_id: show.id.to_string(),
                title: show.name,
                year: year(&show.premiered),
                media_type: ProviderMediaType::Tv,
                poster_url: show.image.and_then(Image::url),
            })
            .collect())
    }

    async fn fetch_alternate_titles(
        &self,
        provider_id: &str,
        _library_type: &LibraryType,
        _language: &str,
    ) -> Result<Vec<ProviderAlternateTitle>, ProviderError> {
        let id = provider_id
            .parse::<u64>()
            .map_err(|_| ProviderError::NotFound(provider_id.into()))?;
        let akas: Vec<Aka> = match self.get(&format!("/shows/{id}/akas")).await {
            Ok(rows) => rows,
            Err(ProviderError::NotFound(_)) => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        Ok(akas
            .into_iter()
            .filter_map(|aka| {
                let title = aka.name.trim();
                if title.is_empty() {
                    return None;
                }
                let language = aka
                    .country
                    .and_then(|c| c.code)
                    .as_deref()
                    .and_then(mariner_types::country_supported_language)
                    .map(str::to_owned);
                Some(ProviderAlternateTitle {
                    language,
                    title: title.to_owned(),
                })
            })
            .collect())
    }

    async fn fetch_details(&self, provider_id: &str) -> Result<ProviderMetadata, ProviderError> {
        self.details(provider_id, false).await
    }

    async fn fetch_replacement(
        &self,
        provider_id: &str,
        _language: &str,
    ) -> Result<ProviderMetadata, ProviderError> {
        self.details(provider_id, true).await
    }
}

impl TvmazeProvider {
    async fn details(
        &self,
        provider_id: &str,
        replacement: bool,
    ) -> Result<ProviderMetadata, ProviderError> {
        let id = provider_id
            .parse::<u64>()
            .map_err(|_| ProviderError::NotFound(provider_id.into()))?;
        // https://www.tvmaze.com/api#embedding and
        // https://api.tvmaze.com/shows/526?embed=seasons
        // A second season index catches a whole season omitted from both lists.
        let embed = if replacement { "?embed=seasons" } else { "" };
        let show: Show = self.get(&format!("/shows/{id}{embed}")).await?;
        if replacement && show.id != id {
            return Err(ProviderError::ProviderFailure(
                "mismatched TVmaze show id".into(),
            ));
        }
        let rows = self.extras::<Season>(id, "seasons", replacement).await?;
        // https://www.tvmaze.com/api#show-episode-list excludes specials by default.
        let resource = if replacement {
            "episodes?specials=1"
        } else {
            "episodes"
        };
        let episodes = self.extras::<Episode>(id, resource, replacement).await?;
        if replacement {
            self.verify_inventory(&rows, &episodes, show.embedded)
                .await?;
        }
        let seasons = seasons(rows, episodes, replacement);
        let cast = self
            .extras::<Credit>(id, "cast", replacement)
            .await?
            .into_iter()
            .enumerate()
            .map(|(order, credit)| ProviderCastMember {
                provider_id: Some(credit.person.id.to_string()),
                name: credit.person.name,
                character: credit.character.map(|c| c.name),
                order: Some(order as i64),
                image_url: credit.person.image.and_then(Image::url),
                remote_ids: vec![],

                translations: vec![],
            })
            .collect();
        let mut artwork = self.extras::<Artwork>(id, "images", replacement).await?;
        artwork.sort_by_key(|image| !image.main);
        let images: Vec<_> = artwork
            .into_iter()
            .filter_map(Artwork::into_image)
            .collect();
        let poster_url = show.image.and_then(Image::url).or_else(|| {
            images
                .iter()
                .find(|i| i.image_type.as_deref() == Some("poster"))
                .map(|i| i.url.to_owned())
        });
        let mut remote_ids = Vec::new();
        if let Some(externals) = show.externals {
            if let Some(id) = externals.thetvdb {
                remote_ids.push(ProviderRemoteId {
                    source: "tvdb".into(),
                    id: id.to_string(),
                });
            }
            if let Some(id) = externals.imdb.filter(|id| !id.is_empty()) {
                remote_ids.push(ProviderRemoteId {
                    source: "imdb".into(),
                    id,
                });
            }
        }
        Ok(ProviderMetadata {
            provider: NAME.into(),
            provider_id: show.id.to_string(),
            media_type: ProviderMediaType::Tv,
            title: show.name,
            year: year(&show.premiered),
            release_date: show.premiered.clone(),
            first_aired: show.premiered,
            last_aired: show.ended,
            status: show.status,
            overview: overview(show.summary),
            runtime: show.runtime,
            average_runtime: show.average_runtime,
            vote_average: show.rating.and_then(|r| r.average),
            genres: show
                .genres
                .into_iter()
                .map(|name| ProviderGenre {
                    name,
                    provider_id: None,
                    remote_ids: vec![],
                    canonical_key: None,
                })
                .collect(),
            remote_ids,
            poster_url,
            images,
            cast,
            seasons,
            title_language: Some("en".to_owned()),
            ..Default::default()
        })
    }
    // https://www.tvmaze.com/api#season-episode-list includes specials.
    // episodeOrder is an ordering hint, not an authoritative inventory.
    async fn verify_inventory(
        &self,
        seasons: &[Season],
        episodes: &[Episode],
        embedded: Option<Embedded>,
    ) -> Result<(), ProviderError> {
        let invalid =
            || ProviderError::ProviderFailure("ambiguous TVmaze episode inventory".into());
        let mut parents = BTreeMap::new();
        let mut inventory = crate::inventory::Inventory::new(NAME);
        for season in seasons {
            inventory
                .season(season.number, Some(&season.id.to_string()), &[])
                .map_err(|_| invalid())?;
            parents.insert(season.number, Vec::new());
        }
        for ep in episodes {
            if ep.number.is_none() && !ep.is_special() {
                return Err(invalid());
            }
            inventory
                .episode(ep.season, ep.number, Some(&ep.id.to_string()), &[])
                .map_err(|_| invalid())?;
            parents.get_mut(&ep.season).ok_or_else(invalid)?.push(ep);
        }
        let embedded = embedded.and_then(|e| e.seasons).ok_or_else(invalid)?;
        let mut index: HashSet<_> = seasons.iter().map(|s| (s.id, s.number)).collect();
        if embedded.len() != index.len()
            || embedded.iter().any(|s| !index.remove(&(s.id, s.number)))
        {
            return Err(ProviderError::ProviderFailure(
                "contradictory TVmaze season index".into(),
            ));
        }
        // Even an exact order match can hide a truncated list. Verify every
        // season while still in paced preparation, before writer admission.
        for season in seasons {
            let rows = &parents[&season.number];
            let independent: Vec<Episode> = self
                .get(&format!("/seasons/{}/episodes", season.id))
                .await?;
            let mut expected: HashSet<_> = rows.iter().map(|ep| ep.identity()).collect();
            if independent.len() != expected.len()
                || independent
                    .iter()
                    .any(|ep| !expected.remove(&ep.identity()))
            {
                return Err(ProviderError::ProviderFailure(
                    "contradictory TVmaze season inventory".into(),
                ));
            }
        }
        Ok(())
    }
}

fn year(date: &Option<String>) -> Option<i64> {
    date.as_deref()?.get(..4)?.parse().ok()
}

fn overview(summary: Option<String>) -> Option<String> {
    let html = summary?;
    let decoded = quick_xml::escape::unescape(&html)
        .map(|text| text.into_owned())
        .unwrap_or(html);
    let mut plain = String::with_capacity(decoded.len());
    let mut tag = false;
    for c in decoded.chars() {
        match c {
            '<' => tag = true,
            '>' if tag => tag = false,
            _ if !tag => plain.push(c),
            _ => {}
        }
    }
    let text = plain.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

fn seasons(rows: Vec<Season>, episodes: Vec<Episode>, replacement: bool) -> Vec<ProviderSeason> {
    let mut by_number = BTreeMap::new();
    for row in rows {
        by_number.insert(
            row.number,
            ProviderSeason {
                season_number: row.number,
                // Preserve the scan hint, but do not present it as an exact
                // count to the replacement gateway after verification.
                episode_count: if replacement { None } else { row.episode_order },
                provider_id: Some(row.id.to_string()),
                name: row.name.filter(|name| !name.trim().is_empty()),
                overview: overview(row.summary),
                poster_url: row.image.and_then(Image::url),
                year: year(&row.premiere_date),
                air_date: row.premiere_date,
                ..Default::default()
            },
        );
    }
    for ep in episodes {
        let season = by_number
            .entry(ep.season)
            .or_insert_with(|| ProviderSeason {
                season_number: ep.season,
                ..Default::default()
            });
        let Some(number) = ep.number else {
            if ep.is_special() {
                season.unnumbered_special_ids.push(ep.id.to_string());
            }
            continue;
        };
        season.episodes.push(ProviderEpisode {
            season_number: ep.season,
            episode_number: number,
            provider_id: Some(ep.id.to_string()),
            name: ep.name,
            overview: overview(ep.summary),
            year: year(&ep.airdate),
            air_date: ep.airdate,
            runtime: ep.runtime,
            still_url: ep.image.and_then(Image::url),
            vote_average: ep.rating.and_then(|r| r.average),
            episode_type: ep.r#type,
            ..Default::default()
        });
    }
    by_number
        .into_values()
        .map(|mut season| {
            season
                .name
                .get_or_insert_with(|| format!("Season {}", season.season_number));
            season
        })
        .collect()
}

#[derive(Deserialize)]
struct Aka {
    name: String,
    #[serde(default)]
    country: Option<AkaCountry>,
}

#[derive(Deserialize)]
struct AkaCountry {
    #[serde(default)]
    code: Option<String>,
}

#[derive(Deserialize)]
struct Hit {
    show: Show,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Show {
    #[serde(rename = "_embedded")]
    embedded: Option<Embedded>,
    id: u64,
    name: String,
    premiered: Option<String>,
    ended: Option<String>,
    status: Option<String>,
    runtime: Option<i64>,
    average_runtime: Option<i64>,
    summary: Option<String>,
    image: Option<Image>,
    externals: Option<Externals>,
    rating: Option<Rating>,
    #[serde(default)]
    genres: Vec<String>,
}

#[derive(Deserialize)]
struct Embedded {
    seasons: Option<Vec<Season>>,
}

#[derive(Deserialize)]
struct Rating {
    average: Option<f64>,
}

#[derive(Deserialize)]
struct Externals {
    thetvdb: Option<u64>,
    imdb: Option<String>,
}

#[derive(Deserialize)]
struct Image {
    original: Option<String>,
    medium: Option<String>,
}

impl Image {
    fn url(self) -> Option<String> {
        self.original.or(self.medium)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Season {
    id: u64,
    number: i64,
    name: Option<String>,
    episode_order: Option<i64>,
    premiere_date: Option<String>,
    image: Option<Image>,
    summary: Option<String>,
}

#[derive(Deserialize)]
struct Episode {
    id: u64,
    name: Option<String>,
    season: i64,
    number: Option<i64>,
    airdate: Option<String>,
    runtime: Option<i64>,
    image: Option<Image>,
    summary: Option<String>,
    rating: Option<Rating>,
    r#type: Option<String>,
}

impl Episode {
    // https://api.tvmaze.com/shows/1292/episodes?specials=1 and
    // https://api.tvmaze.com/shows/526/episodes?specials=1
    fn is_special(&self) -> bool {
        matches!(
            self.r#type.as_deref(),
            Some("significant_special" | "insignificant_special")
        )
    }
    fn identity(&self) -> (u64, i64, Option<i64>, Option<&str>) {
        (self.id, self.season, self.number, self.r#type.as_deref())
    }
}

#[derive(Deserialize)]
struct Credit {
    person: Person,
    character: Option<Character>,
}
#[derive(Deserialize)]
struct Person {
    id: u64,
    name: String,
    image: Option<Image>,
}
#[derive(Deserialize)]
struct Character {
    name: String,
}

#[derive(Deserialize)]
struct Artwork {
    r#type: String,
    #[serde(default)]
    main: bool,
    resolutions: Resolutions,
}
#[derive(Deserialize)]
struct Resolutions {
    original: Option<Resolution>,
}
#[derive(Deserialize)]
struct Resolution {
    url: String,
    width: Option<i64>,
    height: Option<i64>,
}

impl Artwork {
    fn into_image(self) -> Option<ProviderImage> {
        let kind = match self.r#type.as_str() {
            "poster" => "poster",
            "background" => "backdrop",
            _ => return None,
        };
        let original = self.resolutions.original?;
        Some(ProviderImage {
            width: original.width,
            height: original.height,
            ..ProviderImage::new(original.url, kind)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Gateway, GatewayError};
    use serde_json::json;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{header, method, path, query_param},
    };

    async fn setup() -> (MockServer, TvmazeProvider, ProviderPacerRegistry) {
        let server = MockServer::start().await;
        let pacers = ProviderPacerRegistry::new();
        let mut provider = TvmazeProvider::new(&pacers).unwrap();
        provider.base = server.uri();
        provider.client = crate::http_client::build_test_http_client();
        (server, provider, pacers)
    }

    #[tokio::test]
    async fn search_encodes_title_and_rejects_non_tv_without_network() {
        let (server, provider, _) = setup().await;
        for lt in [LibraryType::Movie, LibraryType::Music] {
            assert!(matches!(
                provider.search("A & B", &lt).await,
                Err(ProviderError::NotFound(_))
            ));
        }
        assert!(server.received_requests().await.unwrap().is_empty());
        Mock::given(method("GET")).and(path("/search/shows"))
            .and(query_param("q", "A & B")).and(header("user-agent", USER_AGENT))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([
                {"show":{"id":1,"name":"A & B","premiered":"2013-06-24","image":{"original":"poster"}}},
                {"show":{"id":2,"name":"A","premiered":null,"image":null}}
            ]))).mount(&server).await;
        let hits = provider.search("A & B", &LibraryType::Tv).await.unwrap();
        assert_eq!(hits[0].provider_id, "1");
        assert_eq!(hits[0].year, Some(2013));
        assert_eq!(hits[0].poster_url.as_deref(), Some("poster"));
        assert_eq!(hits[1].year, None);
    }

    #[tokio::test]
    async fn show_details_join_episodes_by_number_and_harvest_ids_cast_and_artwork() {
        let (server, provider, pacers) = setup().await;
        assert!(Arc::ptr_eq(
            &provider.pacer,
            &pacers.get(provider.name()).unwrap()
        ));
        let limit = provider.rate_limit().unwrap();
        assert_eq!(
            (limit.requests, limit.window),
            (20, Duration::from_secs(10))
        );
        for (suffix, body) in [
            (
                "",
                json!({"id":1,"name":"Under the Dome","premiered":"2013-06-24",
                "summary":"<p><b>A</b> &amp; B</p>", "genres":["Drama"], "averageRuntime":60,
                "externals":{"thetvdb":264492,"imdb":"tt1553656"},"image":{"original":"poster"}}),
            ),
            (
                "/seasons",
                json!([{"id":2,"number":2,"name":"Second"},
                {"id":1,"number":1,"name":"","premiereDate":"2013-06-24","episodeOrder":13,"image":{"medium":"season"}}]),
            ),
            (
                "/episodes",
                json!([{"id":1,"season":1,"number":1,"name":"Pilot","airdate":"2013-06-24",
                "runtime":60,"image":{"original":"still"}},{"id":2,"season":1,"number":null}]),
            ),
            (
                "/cast",
                json!([{"person":{"id":1,"name":"Mike Vogel","image":{"original":"headshot"}},
                "character":{"name":"Dale"}}]),
            ),
            (
                "/images",
                json!([{"type":"poster","main":true,"resolutions":{"original":{"url":"poster"}}},
                {"type":"background","resolutions":{"original":{"url":"backdrop","width":1920,"height":1080}}}]),
            ),
        ] {
            Mock::given(path(format!("/shows/1{suffix}")))
                .and(method("GET"))
                .respond_with(ResponseTemplate::new(200).set_body_json(body))
                .expect(1)
                .mount(&server)
                .await;
        }
        let meta = provider.fetch_details("1").await.unwrap();
        assert_eq!(meta.title, "Under the Dome");
        assert_eq!(meta.overview.as_deref(), Some("A & B"));
        assert_eq!(meta.average_runtime, Some(60));
        assert_eq!(meta.poster_url.as_deref(), Some("poster"));
        assert_eq!(
            meta.remote_ids,
            [
                ProviderRemoteId {
                    source: "tvdb".into(),
                    id: "264492".into()
                },
                ProviderRemoteId {
                    source: "imdb".into(),
                    id: "tt1553656".into()
                },
            ]
        );
        assert_eq!(meta.seasons[0].name.as_deref(), Some("Season 1"));
        assert_eq!(meta.seasons[0].poster_url.as_deref(), Some("season"));
        assert_eq!(meta.seasons[0].episodes.len(), 1);
        assert_eq!(meta.seasons[0].episodes[0].name.as_deref(), Some("Pilot"));
        assert_eq!(
            meta.seasons[0].episodes[0].still_url.as_deref(),
            Some("still")
        );
        assert_eq!(meta.seasons[1].name.as_deref(), Some("Second"));
        assert_eq!(meta.cast[0].name, "Mike Vogel");
        assert_eq!(meta.cast[0].character.as_deref(), Some("Dale"));
        assert_eq!(meta.images[1].image_type.as_deref(), Some("backdrop"));
        assert_eq!(meta.images[1].width, Some(1920));
    }

    #[tokio::test]
    async fn missing_show_and_invalid_ids_do_not_fan_out() {
        let (server, provider, _) = setup().await;
        Mock::given(path("/shows/99"))
            .respond_with(ResponseTemplate::new(404))
            .mount(&server)
            .await;
        for id in ["99", "../1"] {
            assert!(matches!(
                provider.fetch_details(id).await,
                Err(ProviderError::NotFound(_))
            ));
        }
        assert_eq!(server.received_requests().await.unwrap().len(), 1);
    }

    #[test]
    fn overview_decodes_entities_before_stripping_markup() {
        assert_eq!(
            overview(Some("<p><b>A</b> &amp; B</p>".into())).as_deref(),
            Some("A & B")
        );
        assert_eq!(
            overview(Some("&lt;img src=x&gt;Hello &amp; bye".into())).as_deref(),
            Some("Hello & bye")
        );
        assert_eq!(overview(Some("   ".into())), None);
    }

    #[tokio::test]
    async fn replacement_includes_numbered_specials_without_inflating_regular_order() {
        for number in [Some(2), None] {
            let (server, provider, _) = setup().await;
            for (resource, body) in [
                (
                    "/shows/1",
                    json!({"id":1,"name":"Title","_embedded":{"seasons":[{"id":10,"number":1}]}}),
                ),
                (
                    "/shows/1/seasons",
                    json!([{"id":10,"number":1,"episodeOrder":1}]),
                ),
                ("/shows/1/cast", json!([])),
                ("/shows/1/images", json!([])),
            ] {
                Mock::given(path(resource))
                    .respond_with(ResponseTemplate::new(200).set_body_json(body))
                    .mount(&server)
                    .await;
            }
            let rows = json!([
                {"id":1,"season":1,"number":1,"type":"regular"},
                {"id":2,"season":1,"number":number,"type":"insignificant_special"}
            ]);
            Mock::given(path("/seasons/10/episodes"))
                .respond_with(ResponseTemplate::new(200).set_body_json(&rows))
                .expect(1)
                .mount(&server)
                .await;
            Mock::given(path("/shows/1/episodes"))
                .and(query_param("specials", "1"))
                .respond_with(ResponseTemplate::new(200).set_body_json(rows))
                .expect(1)
                .mount(&server)
                .await;
            let metadata = provider.fetch_replacement("1", "en").await.unwrap();
            if number.is_none() {
                assert_eq!(metadata.seasons[0].unnumbered_special_ids, ["2"]);
                assert_eq!(metadata.seasons[0].episodes.len(), 1);
            } else {
                assert_eq!(metadata.seasons[0].episodes.len(), 2);
                assert_eq!(
                    metadata.seasons[0].episodes[1].provider_id.as_deref(),
                    Some("2")
                );
            }
        }
    }

    #[tokio::test]
    async fn replacement_checks_raw_coordinates_before_grouping() {
        for (seasons, episodes) in [
            (
                json!([{"id":10,"number":1},{"id":11,"number":1}]),
                json!([]),
            ),
            (
                json!([{"id":10,"number":1}]),
                json!([{"id":2,"season":1,"number":null}]),
            ),
            (json!([]), json!([{"id":2,"season":1,"number":1}])),
        ] {
            let (server, provider, _) = setup().await;
            for (resource, body) in [
                ("/shows/1", json!({"id":1,"name":"Title"})),
                ("/shows/1/seasons", seasons),
                ("/shows/1/episodes", episodes),
            ] {
                Mock::given(path(resource))
                    .respond_with(ResponseTemplate::new(200).set_body_json(body))
                    .mount(&server)
                    .await;
            }
            let error = provider.fetch_replacement("1", "en").await.unwrap_err();
            assert!(error.to_string().contains("ambiguous TVmaze"), "{error}");
        }
    }

    #[tokio::test]
    async fn replacement_rejects_an_unavailable_episode_list() {
        let (server, provider, _) = setup().await;
        Mock::given(path("/shows/1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id":1,"name":"Title"})))
            .mount(&server)
            .await;
        Mock::given(path("/shows/1/seasons"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
            .mount(&server)
            .await;
        Mock::given(path("/shows/1/episodes"))
            .respond_with(ResponseTemplate::new(503))
            .mount(&server)
            .await;
        assert!(provider.fetch_replacement("1", "en").await.is_err());
        assert_eq!(server.received_requests().await.unwrap().len(), 3);
    }

    #[tokio::test]
    async fn rate_limit_on_supplement_stops_fan_out_and_cools_gateway() {
        let (server, provider, pacers) = setup().await;
        Mock::given(path("/shows/1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id":1,"name":"Title"})))
            .mount(&server)
            .await;
        Mock::given(path("/shows/1/seasons"))
            .respond_with(ResponseTemplate::new(429))
            .mount(&server)
            .await;
        let gateway = Gateway::new()
            .with_pacer_registry(pacers)
            .with_match_providers(LibraryType::Tv, vec![Arc::new(provider)]);
        for _ in 0..2 {
            assert_eq!(
                gateway
                    .fetch_provider_details(NAME, "1", &LibraryType::Tv)
                    .await,
                Err(GatewayError::Exhausted)
            );
        }
        assert_eq!(server.received_requests().await.unwrap().len(), 2);
    }
}
