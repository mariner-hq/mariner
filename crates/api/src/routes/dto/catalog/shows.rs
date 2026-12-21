use super::*;

/// Paginated wrapper for show lists.
#[derive(Debug, Serialize, ToSchema)]
pub struct PaginatedShowsResponse {
    pub shows: Vec<ShowResponse>,
    pub total: i64,
    pub offset: i64,
    pub limit: i64,
}

impl PaginatedShowsResponse {
    pub fn from_show_list(
        shows: &[mariner_core::TvShow],
        total: i64,
        offset: i64,
        limit: i64,
    ) -> Self {
        PaginatedShowsResponse {
            shows: shows.iter().map(ShowResponse::from_show).collect(),
            total,
            offset,
            limit,
        }
    }

    pub fn from_show_list_localized(
        shows: &[mariner_core::TvShow],
        translations: &std::collections::HashMap<
            mariner_core::ShowId,
            mariner_core::TranslationMap,
        >,
        locale: &str,
        total: i64,
        offset: i64,
        limit: i64,
    ) -> Self {
        PaginatedShowsResponse {
            shows: shows
                .iter()
                .map(|show| {
                    ShowResponse::from_show(show).localized(
                        translations.get(&show.id).unwrap_or(&Default::default()),
                        locale,
                    )
                })
                .collect(),
            total,
            offset,
            limit,
        }
    }
}

/// A show card as returned by listing endpoints: scalar show metadata only,
/// without episodes or aggregated credits. Detail reads use `ShowResponse`.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ShowSummaryResponse {
    pub id: String,
    pub library_id: String,
    pub title: String,
    pub provider_id: Option<String>,
    pub provider: Option<String>,
    /// True when any present episode still needs human review.
    pub needs_review: bool,
    pub poster_url: Option<String>,
    /// Landscape artwork — the poster stays the universal fallback.
    pub backdrop_url: Option<String>,
    pub overview: Option<String>,
    pub year: Option<i64>,
    pub content_rating: Option<String>,
    /// Broadcast status ("Ended", "Returning Series", …).
    pub status: Option<String>,
    /// Original language (BCP 47-ish code, e.g. "en").
    pub original_language: Option<String>,
    /// Country of origin.
    pub original_country: Option<String>,
    /// First broadcast network.
    pub original_network: Option<String>,
    /// Provider popularity/score signal.
    pub score: Option<f64>,
    /// Normalized Mariner quality score (0–100) aggregated across all sources.
    pub mariner_score: Option<f64>,
    /// Normalized Mariner attention score (0–100) aggregated across all sources.
    pub mariner_popularity: Option<f64>,
    /// First air date (unix seconds).
    pub first_aired: Option<i64>,
    /// Last air date (unix seconds).
    pub last_aired: Option<i64>,
    /// Next air date (unix seconds).
    pub next_aired: Option<i64>,
    /// Average episode runtime in minutes.
    pub average_runtime: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

impl ShowSummaryResponse {
    /// Build a show summary card from a domain show.
    pub fn from_show(show: &TvShow) -> Self {
        ShowSummaryResponse {
            id: show.id.to_string(),
            library_id: show.library_id.to_string(),
            title: show.title.clone(),
            provider_id: show.provider_id.clone(),
            provider: show.provider.clone(),
            needs_review: false,
            poster_url: show
                .poster_url
                .clone()
                .map(|_| format!("/api/v1/shows/{}/images/poster", show.id)),
            backdrop_url: show
                .backdrop_url
                .clone()
                .map(|_| format!("/api/v1/shows/{}/images/backdrop", show.id)),
            overview: show.overview.clone(),
            year: show.year,
            content_rating: show.content_rating.clone(),
            status: show.status.clone(),
            original_language: show.original_language.clone(),
            original_country: show.original_country.clone(),
            original_network: show.original_network.clone(),
            score: show.score,
            mariner_score: show.mariner_score,
            mariner_popularity: show.mariner_popularity,
            first_aired: show.first_aired,
            last_aired: show.last_aired,
            next_aired: show.next_aired,
            average_runtime: show.average_runtime,
            created_at: show.created_at,
            updated_at: show.updated_at,
        }
    }

    /// Apply localized display fields for the viewer's UI language.
    pub fn localized(mut self, translations: &mariner_core::TranslationMap, locale: &str) -> Self {
        use mariner_core::localized_value;
        if let Some(value) = localized_value(translations, "title", locale) {
            self.title = value.to_owned();
        }
        if let Some(value) = localized_value(translations, "overview", locale) {
            self.overview = Some(value.to_owned());
        }
        self
    }
}

/// A TV show as exposed over the API — includes episode count for UI badges.
#[derive(Debug, Serialize, ToSchema)]
pub struct ShowResponse {
    pub id: String,
    pub library_id: String,
    pub title: String,
    pub provider_id: Option<String>,
    pub provider: Option<String>,
    /// True when any present episode still needs human review.
    pub needs_review: bool,
    pub poster_url: Option<String>,
    /// Landscape artwork — the poster stays the universal fallback.
    pub backdrop_url: Option<String>,
    pub overview: Option<String>,
    pub year: Option<i64>,
    pub content_rating: Option<String>,
    /// Broadcast status ("Ended", "Returning Series", …).
    pub status: Option<String>,
    /// Original language (BCP 47-ish code, e.g. "en").
    pub original_language: Option<String>,
    /// Country of origin.
    pub original_country: Option<String>,
    /// First broadcast network.
    pub original_network: Option<String>,
    /// Provider popularity/score signal.
    pub score: Option<f64>,
    /// Normalized Mariner quality score (0–100) aggregated across all sources.
    pub mariner_score: Option<f64>,
    /// Normalized Mariner attention score (0–100) aggregated across all sources.
    pub mariner_popularity: Option<f64>,
    /// First air date (unix seconds).
    pub first_aired: Option<i64>,
    /// Last air date (unix seconds).
    pub last_aired: Option<i64>,
    /// Next air date (unix seconds).
    pub next_aired: Option<i64>,
    /// Average episode runtime in minutes.
    pub average_runtime: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// A TV season as exposed over the API.
#[derive(Debug, Serialize, ToSchema)]
pub struct SeasonResponse {
    pub id: String,
    pub show_id: String,
    pub season_number: i64,
    pub provider_id: Option<String>,
    /// True when any present episode still needs human review.
    pub needs_review: bool,
    pub poster_url: Option<String>,
    /// Landscape artwork — usually inherits the show's backdrop in the UI.
    pub backdrop_url: Option<String>,
    pub overview: Option<String>,
    pub name: Option<String>,
    /// Release year of the season, when known.
    pub year: Option<i64>,
    /// Season premiere date (unix seconds).
    pub air_date: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// A show with its seasons attached — the show-detail response. `cast`/`crew`
/// are aggregated across every episode (deduped by person; crew by person+job)
/// — a read-only rollup of the episode credits, no show-level cast tables.
#[derive(Debug, Serialize, ToSchema)]
pub struct ShowDetailResponse {
    pub show: ShowResponse,
    #[schema(required)]
    pub seasons: Vec<SeasonResponse>,
    /// Cast across all episodes, ordered by episode-appearance count.
    #[schema(required)]
    pub cast: Vec<CastSummary>,
    /// Crew across all episodes, ordered by episode-appearance count.
    #[schema(required)]
    pub crew: Vec<CrewSummary>,
    /// Show-level trailers.
    #[schema(required)]
    pub trailers: Vec<TrailerSummary>,
    /// Companies aggregated from the show's episodes (distinct).
    #[schema(required)]
    pub companies: Vec<CompanySummary>,
    /// Genres aggregated from the show's episodes (distinct).
    #[schema(required)]
    pub genres: Vec<GenreSummary>,
}

/// Lightweight show reference for embedding in season detail.
#[derive(Debug, Serialize, ToSchema)]
pub struct ShowSummary {
    pub id: String,
    pub title: String,
}

/// A season with its parent show attached — the season-detail response.
/// `cast`/`crew` are the season's episode rollup (same aggregation as the
/// show-detail response, scoped to this season's episodes).
#[derive(Debug, Serialize, ToSchema)]
pub struct SeasonDetailResponse {
    pub season: SeasonResponse,
    pub show: ShowSummary,
    /// Cast across the season's episodes, ordered by episode-appearance count.
    #[schema(required)]
    pub cast: Vec<CastSummary>,
    /// Crew across the season's episodes, ordered by episode-appearance count.
    #[schema(required)]
    pub crew: Vec<CrewSummary>,
    /// Season-level trailers.
    #[schema(required)]
    pub trailers: Vec<TrailerSummary>,
    /// Genres aggregated from the season's episodes (distinct).
    #[schema(required)]
    pub genres: Vec<GenreSummary>,
}

impl ShowResponse {
    /// Build a `ShowResponse` from a domain show.
    pub fn from_show(show: &TvShow) -> Self {
        ShowResponse {
            id: show.id.to_string(),
            library_id: show.library_id.to_string(),
            title: show.title.clone(),
            provider_id: show.provider_id.clone(),
            provider: show.provider.clone(),
            needs_review: false,
            // Artwork is served through the local image cache; see `ItemResponse::from_item`.
            poster_url: show
                .poster_url
                .clone()
                .map(|_| format!("/api/v1/shows/{}/images/poster", show.id)),
            backdrop_url: show
                .backdrop_url
                .clone()
                .map(|_| format!("/api/v1/shows/{}/images/backdrop", show.id)),
            overview: show.overview.clone(),
            year: show.year,
            content_rating: show.content_rating.clone(),
            status: show.status.clone(),
            original_language: show.original_language.clone(),
            original_country: show.original_country.clone(),
            original_network: show.original_network.clone(),
            score: show.score,
            mariner_score: show.mariner_score,
            mariner_popularity: show.mariner_popularity,
            first_aired: show.first_aired,
            last_aired: show.last_aired,
            next_aired: show.next_aired,
            average_runtime: show.average_runtime,
            created_at: show.created_at,
            updated_at: show.updated_at,
        }
    }

    /// Apply localized display fields for the viewer's UI language.
    pub fn localized(mut self, translations: &mariner_core::TranslationMap, locale: &str) -> Self {
        use mariner_core::localized_value;
        if let Some(value) = localized_value(translations, "title", locale) {
            self.title = value.to_owned();
        }
        if let Some(value) = localized_value(translations, "overview", locale) {
            self.overview = Some(value.to_owned());
        }
        self
    }

    /// Set the show's best-effort-review flag.
    pub fn with_needs_review(mut self, needs_review: bool) -> Self {
        self.needs_review = needs_review;
        self
    }
}

impl SeasonResponse {
    /// Build a `SeasonResponse` from a domain season.
    pub fn from_season(season: &TvSeason) -> Self {
        SeasonResponse {
            id: season.id.to_string(),
            show_id: season.show_id.to_string(),
            season_number: season.season_number,
            provider_id: season.provider_id.clone(),
            needs_review: false,
            // Artwork is served through the local image cache; see `ItemResponse::from_item`.
            poster_url: season
                .poster_url
                .clone()
                .map(|_| format!("/api/v1/seasons/{}/images/poster", season.id)),
            backdrop_url: season
                .backdrop_url
                .clone()
                .map(|_| format!("/api/v1/seasons/{}/images/backdrop", season.id)),
            overview: season.overview.clone(),
            name: season.name.clone(),
            year: season.year,
            air_date: season.air_date,
            created_at: season.created_at,
            updated_at: season.updated_at,
        }
    }

    /// Set the season's best-effort-review flag.
    pub fn with_needs_review(mut self, needs_review: bool) -> Self {
        self.needs_review = needs_review;
        self
    }

    /// Apply localized season name/overview for the viewer's UI language.
    pub fn localized(mut self, translations: &mariner_core::TranslationMap, locale: &str) -> Self {
        use mariner_core::localized_value;
        if let Some(value) = localized_value(translations, "name", locale) {
            self.name = Some(value.to_owned());
        }
        if let Some(value) = localized_value(translations, "overview", locale) {
            self.overview = Some(value.to_owned());
        }
        self
    }
}

impl ShowDetailResponse {
    /// Build a `ShowDetailResponse` from a service-level show detail (show +
    /// seasons + the aggregated cast/crew rollup + trailers + companies).
    pub fn from_detail(detail: &mariner_core::services::ShowDetail) -> Self {
        Self::from_detail_localized(detail, "en")
    }

    /// Build a show-detail response with localized show/season display fields.
    pub fn from_detail_localized(
        detail: &mariner_core::services::ShowDetail,
        locale: &str,
    ) -> Self {
        ShowDetailResponse {
            show: ShowResponse::from_show(&detail.show)
                .with_needs_review(detail.needs_review)
                .localized(&detail.translations, locale),
            seasons: detail
                .seasons
                .iter()
                .map(|season| {
                    SeasonResponse::from_season(season).localized(
                        detail
                            .season_translations
                            .get(&season.id)
                            .unwrap_or(&Default::default()),
                        locale,
                    )
                })
                .collect(),
            cast: detail
                .cast
                .iter()
                .map(|c| {
                    CastSummary::from_aggregated_localized(
                        c,
                        detail.person_translations.get(&c.person_id.to_string()),
                        locale,
                    )
                })
                .collect(),
            crew: detail
                .crew
                .iter()
                .map(|c| {
                    CrewSummary::from_aggregated_localized(
                        c,
                        detail.person_translations.get(&c.person_id.to_string()),
                        locale,
                    )
                })
                .collect(),
            trailers: detail
                .trailers
                .iter()
                .map(TrailerSummary::from_trailer)
                .collect(),
            companies: detail
                .companies
                .iter()
                .map(CompanySummary::from_company)
                .collect(),
            genres: detail.genres.iter().map(GenreSummary::from_genre).collect(),
        }
    }
}

impl SeasonDetailResponse {
    /// Build a `SeasonDetailResponse` from a service-level season detail
    /// (season + parent show + the season's aggregated cast/crew rollup +
    /// trailers + genres).
    pub fn from_season_detail(detail: &mariner_core::services::SeasonDetail) -> Self {
        Self::from_season_detail_localized(detail, "en")
    }

    /// Build a season-detail response with localized season display fields.
    pub fn from_season_detail_localized(
        detail: &mariner_core::services::SeasonDetail,
        locale: &str,
    ) -> Self {
        SeasonDetailResponse {
            season: SeasonResponse::from_season(&detail.season)
                .with_needs_review(detail.needs_review)
                .localized(&detail.translations, locale),
            show: ShowSummary {
                id: detail.show.id.to_string(),
                title: mariner_core::localized_value(&detail.show_translations, "title", locale)
                    .unwrap_or(detail.show.title.as_str())
                    .to_owned(),
            },
            cast: detail
                .cast
                .iter()
                .map(|c| {
                    CastSummary::from_aggregated_localized(
                        c,
                        detail.person_translations.get(&c.person_id.to_string()),
                        locale,
                    )
                })
                .collect(),
            crew: detail
                .crew
                .iter()
                .map(|c| {
                    CrewSummary::from_aggregated_localized(
                        c,
                        detail.person_translations.get(&c.person_id.to_string()),
                        locale,
                    )
                })
                .collect(),
            trailers: detail
                .trailers
                .iter()
                .map(TrailerSummary::from_trailer)
                .collect(),
            genres: detail.genres.iter().map(GenreSummary::from_genre).collect(),
        }
    }
}
