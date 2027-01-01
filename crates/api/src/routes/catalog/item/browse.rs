//! Unified browse endpoint — one compound query behind every listing surface: a scope, an
//! optional filter tree and ordered sorts in, a structured page plus the total out.

use crate::error::ApiError;
use crate::middleware::AuthUser;
use crate::routes::dto::{PaginatedItemsResponse, PaginatedLibraryItemsResponse};
use crate::routes::pagination::{PaginationParams, clamp_pagination};
use axum::routing::post;
use axum::{Json, Router, extract::State};
use mariner_core::PersonId;
use mariner_core::{
    BrowseCursor, BrowseQuery, BrowseScope, FilterNode, SortKey, parse_sort_key,
    validate_filter_node,
};
use mariner_core::{CollectionId, LibraryId};

// Used in #[utoipa::path] — not referenced in non-macro Rust code.
#[allow(unused_imports)]
use crate::error::ErrorBody;

/// Routes for compound browsing.
pub fn router() -> Router<crate::AppState> {
    Router::new()
        .route("/api/v1/browse", post(browse_entries))
        .route("/api/v1/browse/favorites", post(browse_favorites))
}

/// Which universe a browse request lists.
#[derive(Debug, serde::Deserialize, utoipa::ToSchema)]
pub struct BrowseScopeRequest {
    /// One of `library`, `genre`, `person`, `collection`, `favorites`, `all`.
    pub kind: String,
    /// The scope's id — required for everything but `favorites` and `all`.
    pub id: Option<String>,
}

/// Compound browse request body.
#[derive(Debug, serde::Deserialize, utoipa::ToSchema)]
pub struct BrowseRequest {
    /// The universe to list.
    pub scope: BrowseScopeRequest,
    /// Recursive filter tree (`{kind: "clause"|"group", …}`); omitted means no
    /// filtering.
    #[serde(default)]
    pub filter: Option<serde_json::Value>,
    /// Ordered sort tokens (`rating_desc`, `title_asc`, …), primary first.
    /// Omitted defaults to title ascending.
    #[serde(default)]
    pub sorts: Vec<String>,
    /// Opaque keyset cursor from a previous page's `next_cursor`. When set it
    /// takes precedence over `offset`; a malformed or mismatched cursor is a
    /// 422. Only single-key sorts mint one — multi-key and per-show aggregate
    /// sorts page with `offset`.
    #[serde(default)]
    pub cursor: Option<String>,
    pub offset: Option<i64>,
    pub limit: Option<i64>,
}

/// List structured library entries for a compound query.
#[utoipa::path(
    post,
    path = "/api/v1/browse",
    request_body = BrowseRequest,
    responses(
        (status = 200, description = "Structured library entries", body = PaginatedLibraryItemsResponse),
        (status = 422, description = "Invalid scope, filter, or sort", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "browse"
)]
pub async fn browse_entries(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Json(request): Json<BrowseRequest>,
) -> Result<Json<PaginatedLibraryItemsResponse>, ApiError> {
    let viewer = auth.viewer(&state.library_service).await?;
    let query = build_query(request)?;
    let result = state.browse_service.query_entries(&query, &viewer).await?;
    Ok(Json(PaginatedLibraryItemsResponse::from_result_localized(
        result,
        &auth.ui_language,
    )))
}

/// List the viewer's favorited media items for a compound query.
/// The request must include a valid scope. A valid scope never narrows the
/// result: the route always searches the viewer's favorites.
///
/// Flat `ItemSummaryResponse` entries — favorites are file-level, so episodes
/// surface directly rather than rolling up into their show.
#[utoipa::path(
    post,
    path = "/api/v1/browse/favorites",
    request_body = BrowseRequest,
    responses(
        (status = 200, description = "Favorited items", body = PaginatedItemsResponse),
        (status = 422, description = "Invalid scope, filter, or sort", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "browse"
)]
pub async fn browse_favorites(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Json(request): Json<BrowseRequest>,
) -> Result<Json<PaginatedItemsResponse>, ApiError> {
    let viewer = auth.viewer(&state.library_service).await?;
    // Preserve v1 scope validation before applying the fixed favorites scope.
    let mut query = build_query(request)?;
    query.scope = BrowseScope::Favorites;
    let result = state
        .browse_service
        .query_favorites(&query, &viewer)
        .await?;
    Ok(Json(PaginatedItemsResponse::from_result_localized(
        result,
        &auth.ui_language,
    )))
}

/// Validate and assemble a request into the domain query the engine consumes.
fn build_query(request: BrowseRequest) -> Result<BrowseQuery, ApiError> {
    let (offset, limit) = clamp_pagination(PaginationParams {
        offset: request.offset,
        limit: request.limit,
    });
    // Decode at the trust boundary: the repository gets a typed position and bad tokens are 422.
    let cursor = match request.cursor.as_deref() {
        Some(token) if !token.trim().is_empty() => Some(BrowseCursor::decode(token)?),
        _ => None,
    };
    Ok(BrowseQuery {
        scope: parse_scope(&request.scope)?,
        filter: parse_filter(request.filter)?,
        sorts: parse_sorts(&request.sorts)?,
        offset,
        limit,
        cursor,
    })
}

fn parse_scope(scope: &BrowseScopeRequest) -> Result<BrowseScope, ApiError> {
    let id = scope.id.as_deref().filter(|s| !s.is_empty());
    match scope.kind.as_str() {
        "library" => Ok(BrowseScope::Library(parse_id::<LibraryId>(id, "library")?)),
        "genre" => Ok(BrowseScope::Genre(parse_id::<mariner_core::GenreId>(
            id, "genre",
        )?)),
        "person" => Ok(BrowseScope::Person(parse_id::<PersonId>(id, "person")?)),
        "collection" => Ok(BrowseScope::Collection(parse_id::<CollectionId>(
            id,
            "collection",
        )?)),
        "favorites" => Ok(BrowseScope::Favorites),
        "all" => Ok(BrowseScope::All),
        other => Err(ApiError::UnprocessableEntity(format!(
            "unknown scope kind: {other}"
        ))),
    }
}

fn parse_id<T: std::str::FromStr>(id: Option<&str>, kind: &str) -> Result<T, ApiError>
where
    ApiError: From<T::Err>,
{
    let id =
        id.ok_or_else(|| ApiError::UnprocessableEntity(format!("scope '{kind}' requires an id")))?;
    Ok(id.parse::<T>()?)
}

fn parse_filter(value: Option<serde_json::Value>) -> Result<Option<FilterNode>, ApiError> {
    match value {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(value) => {
            let node: FilterNode = serde_json::from_value(value)
                .map_err(|e| ApiError::UnprocessableEntity(format!("invalid filter: {e}")))?;
            validate_filter_node(&node)
                .map_err(|e| ApiError::UnprocessableEntity(format!("invalid filter: {e}")))?;
            Ok(Some(node))
        }
    }
}

fn parse_sorts(tokens: &[String]) -> Result<Vec<SortKey>, ApiError> {
    tokens
        .iter()
        .map(|token| {
            parse_sort_key(token).ok_or_else(|| {
                ApiError::UnprocessableEntity(format!("invalid sort token: {token}"))
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::{authenticated_test_state, body_json, standard_user_state};
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use mariner_core::LibraryType;
    use mariner_core::NewMediaMetadata;
    use mariner_core::test_support::{self, TestDb};
    use mariner_core::write_actor::WriteActorHandle;
    use tower::util::ServiceExt;

    async fn seed_library(handle: &WriteActorHandle, name: &str) -> mariner_core::Library {
        test_support::seed_library(handle, name, LibraryType::Movie, "").await
    }

    async fn seed_movie(
        db: &TestDb,
        library_id: &mariner_core::LibraryId,
        path: &str,
        title: &str,
        year: i64,
        rating: f64,
    ) -> mariner_core::ItemId {
        let item = test_support::seed_media_item(&db.handle, library_id, path).await;
        let t = test_support::now_secs();
        test_support::insert_media_metadata(
            &db.handle,
            &NewMediaMetadata::builder()
                .media_item_id(item.id.clone())
                .title(title.to_owned())
                .year(Some(year))
                .vote_average(Some(rating))
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid metadata"),
        )
        .await
        .expect("insert metadata");
        item.id
    }

    fn post(uri: &str, token: &str, body: serde_json::Value) -> Request<Body> {
        Request::builder()
            .method("POST")
            .uri(uri)
            .header("content-type", "application/json")
            .header("cookie", format!("mariner_session={token}"))
            .body(Body::from(body.to_string()))
            .unwrap()
    }

    #[tokio::test]
    async fn browse_entries_filters_and_sorts_a_library() {
        let (state, token, db) = authenticated_test_state().await;
        let lib = seed_library(&db.handle, "Movies").await;
        seed_movie(&db, &lib.id, "/movies/alpha.mkv", "Alpha", 1995, 6.0).await;
        seed_movie(&db, &lib.id, "/movies/beta.mkv", "Beta", 2005, 9.0).await;
        let app = router().with_state(state);

        let body = serde_json::json!({
            "scope": { "kind": "library", "id": lib.id.to_string() },
            "filter": {
                "kind": "clause",
                "field": "year",
                "operator": "gte",
                "value": { "type": "number", "value": 2000 }
            },
            "sorts": ["rating_desc"],
            "limit": 20
        });
        let res = app
            .oneshot(post("/api/v1/browse", &token, body))
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 1);
        assert_eq!(body["items"][0]["kind"], "movie");
        assert_eq!(body["items"][0]["item"]["title"], "Beta");
    }

    #[tokio::test]
    async fn browse_entries_rejects_an_unknown_sort_token() {
        let (state, token, db) = authenticated_test_state().await;
        let lib = seed_library(&db.handle, "Movies").await;
        let app = router().with_state(state);

        let body = serde_json::json!({
            "scope": { "kind": "library", "id": lib.id.to_string() },
            "sorts": ["nonsense_desc"]
        });
        let res = app
            .oneshot(post("/api/v1/browse", &token, body))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }

    #[tokio::test]
    async fn browse_entries_rejects_a_too_deep_filter() {
        use mariner_core::MAX_FILTER_DEPTH;

        let (state, token, db) = authenticated_test_state().await;
        let lib = seed_library(&db.handle, "Movies").await;
        let app = router().with_state(state);

        let mut filter = serde_json::json!({
            "kind": "clause",
            "field": "year",
            "operator": "gte",
            "value": { "type": "number", "value": 2000 }
        });
        for _ in 0..=MAX_FILTER_DEPTH {
            filter = serde_json::json!({
                "kind": "group",
                "conjunction": "and",
                "children": [filter]
            });
        }

        let body = serde_json::json!({
            "scope": { "kind": "library", "id": lib.id.to_string() },
            "filter": filter
        });
        let res = app
            .oneshot(post("/api/v1/browse", &token, body))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }

    #[tokio::test]
    async fn browse_entries_rejects_too_many_filter_children() {
        use mariner_core::MAX_FILTER_CHILDREN;

        let (state, token, db) = authenticated_test_state().await;
        let lib = seed_library(&db.handle, "Movies").await;
        let app = router().with_state(state);

        let children: Vec<serde_json::Value> = (0..=MAX_FILTER_CHILDREN)
            .map(|_| {
                serde_json::json!({
                    "kind": "clause",
                    "field": "year",
                    "operator": "gte",
                    "value": { "type": "number", "value": 2000 }
                })
            })
            .collect();
        let body = serde_json::json!({
            "scope": { "kind": "library", "id": lib.id.to_string() },
            "filter": {
                "kind": "group",
                "conjunction": "and",
                "children": children
            }
        });
        let res = app
            .oneshot(post("/api/v1/browse", &token, body))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }

    #[tokio::test]
    async fn browse_entries_is_scoped_to_the_viewers_grants() {
        let db = test_support::test_db().await;
        let visible = seed_library(&db.handle, "Visible").await;
        let hidden = seed_library(&db.handle, "Hidden").await;
        seed_movie(&db, &visible.id, "/movies/seen.mkv", "Seen", 2000, 5.0).await;
        seed_movie(&db, &hidden.id, "/movies/unseen.mkv", "Unseen", 2000, 5.0).await;

        let (state, token) =
            standard_user_state(&db, std::slice::from_ref(&visible.id), None).await;
        let app = router().with_state(state);

        let body = serde_json::json!({ "scope": { "kind": "all" }, "limit": 20 });
        let res = app
            .oneshot(post("/api/v1/browse", &token, body))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 1, "only the granted library is visible");
        assert_eq!(body["items"][0]["item"]["title"], "Seen");
    }

    /// Cursor paging returns every row exactly once and keeps working when the
    /// client also sends an (ignored) offset.
    #[tokio::test]
    async fn browse_entries_pages_by_cursor_without_gaps() {
        let (state, token, db) = authenticated_test_state().await;
        let lib = seed_library(&db.handle, "Movies").await;
        seed_movie(&db, &lib.id, "/movies/a.mkv", "Alpha", 2000, 5.0).await;
        seed_movie(&db, &lib.id, "/movies/b.mkv", "Beta", 2001, 6.0).await;
        seed_movie(&db, &lib.id, "/movies/c.mkv", "Gamma", 2002, 7.0).await;
        let app = router().with_state(state);

        let mut titles = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..10 {
            let mut body = serde_json::json!({
                "scope": { "kind": "library", "id": lib.id.to_string() },
                "sorts": ["title_desc"],
                "limit": 1
            });
            if let Some(token) = &cursor {
                body["cursor"] = serde_json::Value::String(token.clone());
                // A cursor takes precedence over any offset the client sends.
                body["offset"] = serde_json::Value::from(99);
            }
            let res = app
                .clone()
                .oneshot(post("/api/v1/browse", &token, body))
                .await
                .unwrap();
            assert_eq!(res.status(), StatusCode::OK);
            let body = body_json(res).await;
            let items = body["items"].as_array().expect("items array");
            assert_eq!(items.len(), 1, "no phantom continuation on exact multiples");
            titles.push(items[0]["item"]["title"].as_str().unwrap().to_owned());
            cursor = body["next_cursor"].as_str().map(str::to_owned);
            if cursor.is_none() {
                break;
            }
        }

        assert_eq!(titles, vec!["Gamma", "Beta", "Alpha"]);
    }

    #[tokio::test]
    async fn browse_entries_rejects_an_invalid_cursor() {
        let (state, token, db) = authenticated_test_state().await;
        let lib = seed_library(&db.handle, "Movies").await;
        let app = router().with_state(state);

        let body = serde_json::json!({
            "scope": { "kind": "library", "id": lib.id.to_string() },
            "cursor": "not-a-cursor"
        });
        let res = app
            .oneshot(post("/api/v1/browse", &token, body))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }

    /// A cursor minted for one order cannot be replayed against another, and a
    /// multi-key sort (an OFFSET fallback) refuses a cursor outright.
    #[tokio::test]
    async fn browse_entries_rejects_a_mismatched_or_unsupported_cursor() {
        let (state, token, db) = authenticated_test_state().await;
        let lib = seed_library(&db.handle, "Movies").await;
        seed_movie(&db, &lib.id, "/movies/a.mkv", "Alpha", 2000, 5.0).await;
        seed_movie(&db, &lib.id, "/movies/b.mkv", "Beta", 2001, 6.0).await;
        let app = router().with_state(state);

        let body = serde_json::json!({
            "scope": { "kind": "library", "id": lib.id.to_string() },
            "sorts": ["title_desc"],
            "limit": 1
        });
        let res = app
            .clone()
            .oneshot(post("/api/v1/browse", &token, body))
            .await
            .unwrap();
        let first = body_json(res).await;
        let cursor = first["next_cursor"]
            .as_str()
            .expect("full page mints a cursor")
            .to_owned();

        let mismatched = serde_json::json!({
            "scope": { "kind": "library", "id": lib.id.to_string() },
            "sorts": ["title_asc"],
            "limit": 1,
            "cursor": cursor
        });
        let res = app
            .clone()
            .oneshot(post("/api/v1/browse", &token, mismatched))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);

        let unsupported = serde_json::json!({
            "scope": { "kind": "library", "id": lib.id.to_string() },
            "sorts": ["title_desc", "year_asc"],
            "limit": 1,
            "cursor": cursor
        });
        let res = app
            .oneshot(post("/api/v1/browse", &token, unsupported))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }

    #[tokio::test]
    async fn browse_favorites_returns_flat_sorted_items() {
        let (state, token, db) = authenticated_test_state().await;
        let lib = seed_library(&db.handle, "Movies").await;
        seed_movie(&db, &lib.id, "/movies/one.mkv", "One", 2001, 7.0).await;
        let two = seed_movie(&db, &lib.id, "/movies/two.mkv", "Two", 2002, 8.0).await;

        let app = crate::create_router(state, vec![]);
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v1/favorites/{two}"))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);

        let invalid = app
            .clone()
            .oneshot(post(
                "/api/v1/browse/favorites",
                &token,
                serde_json::json!({"scope":{"kind":"library"}}),
            ))
            .await
            .unwrap();
        assert_eq!(invalid.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let another = app
            .clone()
            .oneshot(post(
                "/api/v1/browse/favorites",
                &token,
                serde_json::json!({"scope":{"kind":"library","id":LibraryId::new().to_string()}}),
            ))
            .await
            .unwrap();
        assert_eq!(another.status(), StatusCode::OK);
        assert_eq!(body_json(another).await["items"][0]["title"], "Two");

        let body = serde_json::json!({
            "scope": { "kind": "favorites" },
            "sorts": ["title_desc"],
            "limit": 20
        });
        let res = app
            .oneshot(post("/api/v1/browse/favorites", &token, body))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["total"], 1);
        assert_eq!(body["items"][0]["title"], "Two");
    }
}
