//! Item browse and detail routes.
//!
//! `GET /Items` is Jellyfin's compound browse surface. The 0.1 subset supports
//! three parent scopes plus the root:
//!
//! - no `parentId` → the viewer's libraries as `CollectionFolder` items;
//! - a library id → that library's entries (movies/audio as flat items, TV as
//!   `Series` entries);
//! - a show id → its episodes;
//! - a season id → its episodes.
//!
//! Everything else (compound filters, recursive search, include/exclude item
//! types) is intentionally ignored rather than half-implemented. See the
//! README for the boundary.

use crate::auth::AuthenticatedUser;
use crate::dto::{BaseItemDto, BaseItemDtoQueryResult};
use crate::error::AdapterError;
use crate::mapping::{
    base_item_from_enriched, base_item_from_library, base_item_from_show, user_item_data,
};
use crate::state::JellyfinState;
use axum::extract::{Path, Query, State};
use axum::routing::get;
use axum::{Json, Router};
use mariner_core::services::{EnrichedItem, LibraryItem, ServiceError};
use mariner_core::{ItemId, ModelError, SeasonId, ShowId};
use serde::Deserialize;

const DEFAULT_LIMIT: i64 = 50;
const MAX_LIMIT: i64 = 200;

pub(crate) fn router() -> Router<JellyfinState> {
    Router::new()
        .route("/Items", get(list_items))
        .route("/Items/:item_id", get(get_item))
}

/// The subset of Jellyfin's `GET /Items` query the adapter honors.
#[derive(Debug, Deserialize, Default)]
pub(crate) struct ItemsQuery {
    #[serde(default, rename = "parentId", alias = "ParentId")]
    parent_id: Option<String>,
    #[serde(default, rename = "startIndex", alias = "StartIndex")]
    start_index: Option<i64>,
    #[serde(default, rename = "limit", alias = "Limit")]
    limit: Option<i64>,
}

fn page(query: &ItemsQuery) -> (i64, i64) {
    let offset = query.start_index.unwrap_or(0).max(0);
    let limit = match query.limit {
        Some(limit) if limit > 0 => limit.min(MAX_LIMIT),
        _ => DEFAULT_LIMIT,
    };
    (offset, limit)
}

async fn list_items(
    State(state): State<JellyfinState>,
    auth: AuthenticatedUser,
    Query(query): Query<ItemsQuery>,
) -> Result<Json<BaseItemDtoQueryResult>, AdapterError> {
    let (offset, limit) = page(&query);
    let viewer = auth.viewer(&state).await?;

    let Some(parent) = query.parent_id.as_deref() else {
        // Root: the viewer's libraries. Pagination is applied in memory; the
        // list is small and already viewer-filtered by the library service.
        let libraries = state
            .libraries
            .list_all(auth.is_admin(), &auth.id())
            .await?;
        let total = libraries.len() as i64;
        let items = libraries
            .iter()
            .skip(offset as usize)
            .take(limit as usize)
            .map(|library| base_item_from_library(library, &state.server_id))
            .collect();
        return Ok(Json(BaseItemDtoQueryResult {
            items,
            total_record_count: total,
            start_index: offset,
        }));
    };

    let libraries = state
        .libraries
        .list_all(auth.is_admin(), &auth.id())
        .await?;
    if let Some(library) = libraries
        .iter()
        .find(|library| library.library.id.as_str() == parent)
    {
        let result = state
            .browse
            .list_library_entries(
                library.library.id.clone(),
                offset,
                limit,
                Vec::new(),
                &viewer,
            )
            .await?;
        let items = result
            .items
            .iter()
            .map(|entry| match entry {
                LibraryItem::Movie(enriched) | LibraryItem::Music(enriched) => {
                    base_item_from_enriched(enriched, &state.server_id)
                }
                LibraryItem::Tv(show) => {
                    let episode_count: i64 = show
                        .seasons
                        .iter()
                        .map(|season| season.episodes.len() as i64)
                        .sum();
                    base_item_from_show(
                        &show.show,
                        show.seasons.len() as i64,
                        Some(episode_count),
                        &state.server_id,
                    )
                }
            })
            .collect();
        return Ok(Json(BaseItemDtoQueryResult {
            items,
            total_record_count: result.total,
            start_index: result.offset,
        }));
    }

    if let Ok(show_id) = ShowId::parse_str(parent) {
        if let Ok(show) = state
            .shows
            .get_show(show_id.clone(), Some((&auth.id(), auth.is_admin())))
            .await
        {
            let result = state
                .shows
                .list_show_items(
                    show_id.clone(),
                    offset,
                    limit,
                    auth.restriction().as_ref(),
                    Some(auth.id()),
                    auth.is_admin(),
                )
                .await?;
            let context = state
                .browse
                .resolve_episode_show_context(&result.items)
                .await?;
            let items = result
                .items
                .iter()
                .map(|enriched| {
                    let mut dto = base_item_from_enriched(enriched, &state.server_id);
                    if let Some((show_title, season_number)) = context.get(&enriched.item.id) {
                        dto.series_id = Some(show.show.id.to_string());
                        dto.series_name = Some(show_title.clone());
                        dto.parent_index_number = Some(*season_number);
                    }
                    dto
                })
                .collect();
            return Ok(Json(BaseItemDtoQueryResult {
                items,
                total_record_count: result.total,
                start_index: result.offset,
            }));
        }
    }

    if let Ok(season_id) = SeasonId::parse_str(parent) {
        if let Ok(season) = state
            .shows
            .get_season(season_id.clone(), Some((&auth.id(), auth.is_admin())))
            .await
        {
            let result = state
                .shows
                .list_season_items(
                    season_id,
                    offset,
                    limit,
                    auth.restriction().as_ref(),
                    Some(auth.id()),
                    auth.is_admin(),
                )
                .await?;
            let items = result
                .items
                .iter()
                .map(|enriched| {
                    let mut dto = base_item_from_enriched(enriched, &state.server_id);
                    dto.series_id = Some(season.show.id.to_string());
                    dto.series_name = Some(season.show.title.clone());
                    dto.parent_index_number = Some(season.season.season_number);
                    dto
                })
                .collect();
            return Ok(Json(BaseItemDtoQueryResult {
                items,
                total_record_count: result.total,
                start_index: result.offset,
            }));
        }
    }

    // An unknown parent is a 404, matching Jellyfin: the client must not be
    // able to probe which library/show ids exist outside its grants.
    Err(AdapterError::NotFound)
}

async fn get_item(
    State(state): State<JellyfinState>,
    auth: AuthenticatedUser,
    Path(id): Path<String>,
) -> Result<Json<BaseItemDto>, AdapterError> {
    let item_id = ItemId::parse_str(&id)
        .map_err(|_| AdapterError::BadRequest("invalid item id".to_owned()))?;
    let viewer_id = auth.id();
    let restriction = auth.restriction();

    let enriched = match state
        .browse
        .get_item(
            item_id.clone(),
            restriction.as_ref(),
            Some(viewer_id.clone()),
            auth.is_admin(),
        )
        .await
    {
        Ok(enriched) => enriched,
        // A media file id can also be a TV show id from a library listing;
        // when the media lookup misses, try the show surface before 404ing.
        Err(ServiceError::Repository(ModelError::MediaItemNotFound(_))) => {
            return show_detail(&state, &auth, &id).await
        }
        Err(error) => return Err(error.into()),
    };

    let playback_state = state
        .playback
        .get_state(
            viewer_id,
            item_id.clone(),
            auth.is_admin(),
            restriction.as_ref(),
        )
        .await?;
    let mut dto = base_item_from_enriched(&enriched, &state.server_id);
    dto.user_data = Some(user_item_data(
        &item_id,
        playback_state.as_ref(),
        enriched.favorited,
    ));

    if dto.item_type == "Episode" {
        apply_episode_context(&state, &auth, &enriched, &mut dto).await;
    }

    Ok(Json(dto))
}

async fn show_detail(
    state: &JellyfinState,
    auth: &AuthenticatedUser,
    id: &str,
) -> Result<Json<BaseItemDto>, AdapterError> {
    let show_id = ShowId::parse_str(id)
        .map_err(|_| AdapterError::BadRequest("invalid item id".to_owned()))?;
    let detail = state
        .shows
        .get_show(show_id, Some((&auth.id(), auth.is_admin())))
        .await?;
    Ok(Json(base_item_from_show(
        &detail.show,
        detail.seasons.len() as i64,
        None,
        &state.server_id,
    )))
}

/// Fill an episode's `Series*`/season context. A dangling season row is not
/// fatal: the episode is still returned with whatever the media row carries.
async fn apply_episode_context(
    state: &JellyfinState,
    auth: &AuthenticatedUser,
    enriched: &EnrichedItem,
    dto: &mut BaseItemDto,
) {
    let Some(season_id) = enriched.item.season_id.clone() else {
        return;
    };
    let Ok(season) = state
        .shows
        .get_season(season_id, Some((&auth.id(), auth.is_admin())))
        .await
    else {
        return;
    };
    dto.series_id = Some(season.show.id.to_string());
    dto.series_name = Some(season.show.title.clone());
    dto.parent_index_number = Some(season.season.season_number);
}

#[cfg(test)]
mod tests {
    use crate::test_support;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use http_body_util::BodyExt;
    use tower::util::ServiceExt;

    #[tokio::test]
    async fn list_items_maps_library_and_movie() {
        let (state, token, db) = test_support::state_with_admin().await;
        let library = test_support::seed_movie_library(&db, "Movies", "movies").await;
        let item = test_support::seed_item(
            &db,
            &library,
            "movies/Heat.1995.mkv",
            "Heat",
            Some("R"),
            170,
        )
        .await;
        let app = crate::router(state);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/Items?parentId={}", library.id))
                    .header("x-emby-token", &token)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body: serde_json::Value =
            serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert_eq!(body["TotalRecordCount"], 1);
        assert_eq!(body["Items"][0]["Id"], item.id.to_string());
        assert_eq!(body["Items"][0]["Name"], "Heat");
        assert_eq!(body["Items"][0]["Type"], "Movie");
        assert_eq!(body["Items"][0]["OfficialRating"], "R");

        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/Items/{}", item.id))
                    .header("x-emby-token", &token)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body: serde_json::Value =
            serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert_eq!(body["Name"], "Heat");
        assert_eq!(body["RunTimeTicks"], 170 * 60 * 10_000_000_i64);
        assert!(body["UserData"]["Played"] == false);
    }

    #[tokio::test]
    async fn tv_library_show_and_episode_mapping() {
        let (state, token, db) = test_support::state_with_admin().await;
        let library = test_support::seed_tv_library(&db, "TV", "tv").await;
        let (show, episode) = test_support::seed_show_with_episode(&db, &library).await;
        let app = crate::router(state);

        // Library listing emits a Series entry.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/Items?parentId={}", library.id))
                    .header("x-emby-token", &token)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body: serde_json::Value =
            serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert_eq!(body["Items"][0]["Type"], "Series");
        assert_eq!(body["Items"][0]["Id"], show.id.to_string());
        assert_eq!(body["Items"][0]["ChildCount"], 1);

        // The show's episodes carry season/index context.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/Items?parentId={}", show.id))
                    .header("x-emby-token", &token)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body: serde_json::Value =
            serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert_eq!(body["Items"][0]["Type"], "Episode");
        assert_eq!(body["Items"][0]["Id"], episode.id.to_string());
        assert_eq!(body["Items"][0]["SeriesId"], show.id.to_string());
        assert_eq!(body["Items"][0]["ParentIndexNumber"], 1);
        assert_eq!(body["Items"][0]["IndexNumber"], 1);

        // Show detail resolves through the series fallback.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/Items/{}", show.id))
                    .header("x-emby-token", &token)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body: serde_json::Value =
            serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert_eq!(body["Type"], "Series");
        assert_eq!(body["Name"], "Test Show");

        // Episode detail includes its show/season context.
        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/Items/{}", episode.id))
                    .header("x-emby-token", &token)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body: serde_json::Value =
            serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert_eq!(body["Type"], "Episode");
        assert_eq!(body["Name"], "Pilot");
        assert_eq!(body["SeriesName"], "Test Show");
        assert_eq!(body["ParentIndexNumber"], 1);
    }

    #[tokio::test]
    async fn unknown_parent_is_not_found() {
        let (state, token, _db) = test_support::state_with_admin().await;
        let app = crate::router(state);
        let res = app
            .oneshot(
                Request::builder()
                    .uri("/Items?parentId=00000000-0000-4000-8000-000000000000")
                    .header("x-emby-token", &token)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }
}
