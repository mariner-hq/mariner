//! Media requests — the non-admin wishlist inbox.
//!
//! One capability: create/read/withdraw requests and let an admin resolve
//! them. A provider request stores a server-fetched provider snapshot; a
//! manual request is the provider-unavailable fallback with a user-supplied
//! title and description. Neither creates or mutates a catalog row.

use crate::events::{EventBus, MediaRequestCreated, MediaRequestResolved, MediaRequestWithdrawn};
use crate::services::{EnrichmentError, EnrichmentService, ServiceError, Viewer};
use crate::util;
use crate::{GatewayError, LibraryType, MediaRequestId, UserId};
use mariner_db::models::error::ModelError;
use mariner_db::models::media_request::{
    self, AdminMediaRequest, MediaRequest, NewMediaRequest, ProviderRequestSnapshot,
    RequestMediaType, RequestStatus,
};
use mariner_db::models::provider_id::{self, ProviderIdEntity};
use mariner_db::write_actor::WriteActorHandle;
use mariner_providers::{ProviderCandidate, ProviderMediaType, ProviderMetadata};
use sqlx::SqlitePool;
use std::collections::{HashMap, HashSet};

/// Default page size for the user/admin request lists.
pub const DEFAULT_PAGE_SIZE: i64 = 20;
/// Hard maximum page size for the request lists.
pub const MAX_PAGE_SIZE: i64 = 100;
/// Maximum title length (provider snapshots are truncated; manual input is
/// rejected when longer).
pub const MAX_TITLE_CHARS: usize = 500;
/// Maximum optional note length.
pub const MAX_NOTE_CHARS: usize = 1000;
/// Maximum manual description length.
pub const MAX_DESCRIPTION_CHARS: usize = 4000;
/// Maximum provider synopsis length stored on a request snapshot.
pub const MAX_OVERVIEW_CHARS: usize = 4000;
/// Maximum provider name length stored on a snapshot.
pub const MAX_PROVIDER_CHARS: usize = 100;
/// Maximum provider id length stored on a snapshot.
pub const MAX_PROVIDER_ID_CHARS: usize = 256;
/// Longest accepted poster URL. The artwork loads in every inbox viewer's
/// browser, so anything absurd is dropped rather than stored.
pub const MAX_POSTER_URL_CHARS: usize = 2048;
/// Provider release date is an ISO date; bound it anyway.
pub const MAX_RELEASE_DATE_CHARS: usize = 64;
/// Provider content rating is a short label; bound it anyway.
pub const MAX_CONTENT_RATING_CHARS: usize = 32;

/// Normalize stored user/provider text for display: drop control characters
/// (which can spoof tables via bidi overrides) and collapse newline runs,
/// while keeping ordinary line breaks.
fn sanitize_text(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut newlines = 0u8;
    for ch in value.chars() {
        if ch == '\n' {
            newlines += 1;
            if newlines <= 2 {
                out.push(ch);
            }
            continue;
        }
        newlines = 0;
        if ch.is_control() {
            continue;
        }
        // Explicit bidi controls, zero-width marks and word joiners are
        // formatting, not content.
        if matches!(ch, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
        {
            continue;
        }
        out.push(ch);
    }
    out.trim().to_owned()
}

/// Bound a provider-supplied artwork URL for a request response or snapshot.
/// The CSP only permits https images, and every viewer's browser loads the
/// URL directly.
pub fn bounded_candidate_poster(value: Option<&str>) -> Option<String> {
    mariner_types::bounded_https_url(value, MAX_POSTER_URL_CHARS)
}

fn sanitize_poster_url(value: Option<&str>) -> Option<String> {
    bounded_candidate_poster(value)
}

/// Media-request capability.
#[derive(Clone)]
pub struct MediaRequestService {
    pool: SqlitePool,
    write_actor: Option<WriteActorHandle>,
    events: Option<EventBus>,
}

impl MediaRequestService {
    pub fn new(pool: SqlitePool) -> Self {
        Self {
            pool,
            write_actor: None,
            events: None,
        }
    }

    /// Attach the serial writer. Called from `main.rs` after AppState
    /// construction.
    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle);
        self
    }

    /// Attach the event bus so request facts reach the SSE/feed subscribers.
    pub fn with_events(mut self, events: EventBus) -> Self {
        self.events = Some(events);
        self
    }

    fn wa(&self) -> Result<&WriteActorHandle, ServiceError> {
        self.write_actor
            .as_ref()
            .ok_or(ServiceError::WriteActorNotConfigured)
    }

    /// Create a request from a **server-fetched** provider snapshot.
    ///
    /// The client only selected a candidate; all snapshot fields come from
    /// `metadata`. Music/other results are not requestable.
    pub async fn create_from_provider(
        &self,
        requested_by: UserId,
        metadata: &ProviderMetadata,
        note: Option<&str>,
    ) -> Result<MediaRequest, ServiceError> {
        let media_type = provider_media_type(&metadata.media_type)?;
        let provider = truncate(
            &metadata.provider.trim().to_ascii_lowercase(),
            MAX_PROVIDER_CHARS,
        );
        let provider_id = truncate(metadata.provider_id.trim(), MAX_PROVIDER_ID_CHARS);
        // Sanitize before the emptiness check: a title made only of control or
        // bidi characters must be rejected, not fail the DB CHECK later.
        let title = truncate(&sanitize_text(metadata.title.trim()), MAX_TITLE_CHARS);
        if provider.is_empty() {
            return Err(ServiceError::InvalidInput(
                "provider returned an empty provider name".into(),
            ));
        }
        if provider_id.is_empty() {
            return Err(ServiceError::InvalidInput(
                "provider returned an empty provider id".into(),
            ));
        }
        if title.is_empty() {
            return Err(ServiceError::InvalidInput(
                "provider returned an empty title".into(),
            ));
        }

        let now = util::now_secs()?;
        let new = NewMediaRequest::Provider {
            requested_by,
            snapshot: Box::new(ProviderRequestSnapshot {
                provider,
                provider_id,
                media_type,
                title,
                overview: metadata
                    .overview
                    .as_deref()
                    .map(|value| truncate(&sanitize_text(value), MAX_OVERVIEW_CHARS)),
                year: metadata.year,
                poster_url: sanitize_poster_url(metadata.poster_url.as_deref()),
                runtime_minutes: metadata.runtime,
                release_date: metadata
                    .release_date
                    .as_deref()
                    .map(|value| truncate(&sanitize_text(value), MAX_RELEASE_DATE_CHARS)),
                content_rating: metadata
                    .content_rating
                    .as_deref()
                    .map(|value| truncate(&sanitize_text(value), MAX_CONTENT_RATING_CHARS)),
                vote_average: metadata.vote_average,
                vote_count: metadata.vote_count,
            }),
            note: normalize_note(note)?,
            created_at: now,
            updated_at: now,
        };
        let request = media_request::insert(self.wa()?, &new).await?;
        self.publish_created(&request).await;
        tracing::info!(request_id = %request.id, source = "provider", "media request created");
        Ok(request)
    }

    /// Create the provider-unavailable fallback: a user-supplied title and
    /// optional description. No provider snapshot is accepted.
    pub async fn create_manual(
        &self,
        requested_by: UserId,
        title: &str,
        description: Option<&str>,
    ) -> Result<MediaRequest, ServiceError> {
        let title = sanitize_text(title);
        let title = title.as_str();
        if title.is_empty() {
            return Err(ModelError::InvalidFieldValue {
                field_name: "title".into(),
                message: "title must not be empty".into(),
            }
            .into());
        }
        if title.chars().count() > MAX_TITLE_CHARS {
            return Err(ModelError::InvalidFieldValue {
                field_name: "title".into(),
                message: format!("title must be at most {MAX_TITLE_CHARS} characters"),
            }
            .into());
        }
        let description = match description
            .map(sanitize_text)
            .filter(|value| !value.is_empty())
        {
            Some(value) if value.chars().count() > MAX_DESCRIPTION_CHARS => {
                return Err(ModelError::InvalidFieldValue {
                    field_name: "description".into(),
                    message: format!(
                        "description must be at most {MAX_DESCRIPTION_CHARS} characters"
                    ),
                }
                .into());
            }
            Some(value) => Some(value),
            None => None,
        };

        let now = util::now_secs()?;
        let new = NewMediaRequest::Manual {
            requested_by,
            title: title.to_owned(),
            description,
            created_at: now,
            updated_at: now,
        };
        let request = media_request::insert(self.wa()?, &new).await?;
        self.publish_created(&request).await;
        tracing::info!(request_id = %request.id, source = "manual", "media request created");
        Ok(request)
    }

    /// The caller's own requests, newest first.
    pub async fn list_own(
        &self,
        user_id: UserId,
        page: i64,
        per_page: i64,
    ) -> Result<(Vec<MediaRequest>, i64), ServiceError> {
        let (offset, limit) = page_bounds(page, per_page);
        let items =
            media_request::list_by_requester(&self.pool, user_id.clone(), offset, limit).await?;
        let total = media_request::count_by_requester(&self.pool, user_id).await?;
        Ok((items, total))
    }

    /// The caller's own page, enriched with the viewer-scoped library link.
    /// The handler invokes one service instead of composing list + viewer +
    /// entity lookup itself.
    pub async fn list_own_for_viewer(
        &self,
        user_id: UserId,
        page: i64,
        per_page: i64,
        viewer: &Viewer,
    ) -> Result<(Vec<(MediaRequest, Option<String>)>, i64), ServiceError> {
        let (items, total) = self.list_own(user_id, page, per_page).await?;
        let items = self.with_existing_entities(items, viewer).await?;
        Ok((items, total))
    }

    /// Which provider candidates already exist in this viewer's library
    /// scope. The request explorer uses this for its “In library” tag; a
    /// standard viewer only sees matches inside granted libraries.
    pub async fn existing_library_keys(
        &self,
        media_type: RequestMediaType,
        candidates: &[(String, String)],
        viewer: &Viewer,
    ) -> Result<HashSet<(String, String)>, ServiceError> {
        Ok(self
            .existing_library_entities(media_type, candidates, viewer)
            .await?
            .into_keys()
            .collect())
    }

    /// The library entity id behind each provider candidate that already
    /// exists in this viewer's library scope, keyed by `(provider, key)`.
    /// Standard viewers only see matches inside granted libraries.
    pub async fn existing_library_entities(
        &self,
        media_type: RequestMediaType,
        candidates: &[(String, String)],
        viewer: &Viewer,
    ) -> Result<HashMap<(String, String), String>, ServiceError> {
        Ok(provider_id::find_existing_keys(
            &self.pool,
            provider_entity(media_type),
            candidates,
            viewer.allowed_libraries(),
            viewer.restriction(),
        )
        .await?)
    }

    /// Attach the library entity behind each admin row. The admin inbox is
    /// unrestricted, so this is the same provider-id read without a viewer
    /// scope — never a hand-rolled join in the request repository.
    pub async fn with_admin_existing_entities(
        &self,
        rows: Vec<AdminMediaRequest>,
    ) -> Result<Vec<AdminMediaRequest>, ServiceError> {
        let mut existing: HashMap<(String, String), String> = HashMap::new();
        for media_type in [RequestMediaType::Movie, RequestMediaType::Tv] {
            let candidates: Vec<(String, String)> = rows
                .iter()
                .filter(|row| row.request.media_type == Some(media_type))
                .filter_map(
                    |row| match (&row.request.provider, &row.request.provider_id) {
                        (Some(provider), Some(key)) => Some((provider.clone(), key.clone())),
                        _ => None,
                    },
                )
                .collect();
            if candidates.is_empty() {
                continue;
            }
            existing.extend(
                provider_id::find_existing_keys(
                    &self.pool,
                    provider_entity(media_type),
                    &candidates,
                    None,
                    None,
                )
                .await?,
            );
        }

        Ok(rows
            .into_iter()
            .map(|mut row| {
                row.existing_entity_id = row
                    .request
                    .provider
                    .as_ref()
                    .zip(row.request.provider_id.as_ref())
                    .and_then(|(provider, key)| {
                        existing.get(&(provider.clone(), key.clone())).cloned()
                    });
                row
            })
            .collect())
    }

    /// Explorer search: one provider meta-search per requested media type
    /// (movies + TV when `media_type` is omitted), merged with the
    /// viewer-scoped "owned" flag. Returns `503`-mapped errors when no
    /// provider answered for any requested type, so the client offers the
    /// manual fallback.
    pub async fn search_candidates(
        &self,
        enrichment: &EnrichmentService,
        query: &str,
        media_type: Option<RequestMediaType>,
        viewer: &Viewer,
    ) -> Result<Vec<(ProviderCandidate, bool)>, ServiceError> {
        let library_types = requested_types(media_type);

        // The per-type searches are independent provider calls — run them
        // concurrently so "all" is not slower than one type.
        let searches = library_types
            .iter()
            .map(|library_type| enrichment.search_candidates(query, *library_type));
        let results = futures_util::future::join_all(searches).await;

        let mut candidates = Vec::new();
        let mut no_provider = 0usize;
        let mut last_error: Option<EnrichmentError> = None;
        for outcome in results {
            match outcome {
                Ok(mut hits) => candidates.append(&mut hits),
                Err(EnrichmentError::Gateway(GatewayError::NoMatchProvider(_))) => {
                    no_provider += 1;
                }
                Err(error) => last_error = Some(error),
            }
        }
        if candidates.is_empty() {
            if let Some(error) = last_error {
                return Err(ServiceError::Enrichment(error));
            }
            if no_provider == library_types.len() {
                // The provider path is disabled; the client must offer the
                // manual fallback.
                return Err(ServiceError::Enrichment(EnrichmentError::Gateway(
                    GatewayError::NoMatchProvider(
                        library_types.first().copied().unwrap_or(LibraryType::Movie),
                    ),
                )));
            }
        }

        let mut in_library = HashSet::new();
        for media_type in [RequestMediaType::Movie, RequestMediaType::Tv] {
            let keys: Vec<(String, String)> = candidates
                .iter()
                .filter(|candidate| request_type_of(&candidate.media_type) == Some(media_type))
                .map(|candidate| (candidate.provider.clone(), candidate.provider_id.clone()))
                .collect();
            if keys.is_empty() {
                continue;
            }
            in_library.extend(
                self.existing_library_keys(media_type, &keys, viewer)
                    .await?,
            );
        }

        Ok(candidates
            .into_iter()
            .map(|candidate| {
                let owned = in_library
                    .contains(&(candidate.provider.clone(), candidate.provider_id.clone()));
                (candidate, owned)
            })
            .collect())
    }

    /// Create a request from a selected provider candidate. The service owns
    /// the fetch → media-type match → snapshot sequence; the handler only
    /// validates transport shape.
    pub async fn create_from_candidate(
        &self,
        enrichment: &EnrichmentService,
        requested_by: UserId,
        provider: &str,
        provider_id: &str,
        media_type: RequestMediaType,
        note: Option<&str>,
    ) -> Result<MediaRequest, ServiceError> {
        let library_type = match media_type {
            RequestMediaType::Movie => LibraryType::Movie,
            RequestMediaType::Tv => LibraryType::Tv,
        };
        let metadata = enrichment
            .fetch_candidate_summary(provider, provider_id, library_type)
            .await?;
        if provider_media_type(&metadata.media_type)? != media_type {
            return Err(ServiceError::InvalidInput(
                "provider id does not match media_type".into(),
            ));
        }
        self.create_from_provider(requested_by, &metadata, note)
            .await
    }

    /// Pair each provider request with the library entity its provider key
    /// resolves to inside the viewer's scope. Manual requests and unenriched
    /// titles keep `None`. One query per media type, not one per row.
    pub async fn with_existing_entities(
        &self,
        requests: Vec<MediaRequest>,
        viewer: &Viewer,
    ) -> Result<Vec<(MediaRequest, Option<String>)>, ServiceError> {
        let mut existing: HashMap<(String, String), String> = HashMap::new();
        for media_type in [RequestMediaType::Movie, RequestMediaType::Tv] {
            let candidates: Vec<(String, String)> = requests
                .iter()
                .filter(|request| request.media_type == Some(media_type))
                .filter_map(|request| match (&request.provider, &request.provider_id) {
                    (Some(provider), Some(key)) => Some((provider.clone(), key.clone())),
                    _ => None,
                })
                .collect();
            if candidates.is_empty() {
                continue;
            }
            existing.extend(
                self.existing_library_entities(media_type, &candidates, viewer)
                    .await?,
            );
        }

        Ok(requests
            .into_iter()
            .map(|request| {
                let entity = request
                    .provider
                    .as_ref()
                    .zip(request.provider_id.as_ref())
                    .and_then(|(provider, key)| {
                        existing.get(&(provider.clone(), key.clone())).cloned()
                    });
                (request, entity)
            })
            .collect())
    }

    /// Withdraw one own pending request. Foreign/missing ids are the same 404
    /// (a foreign id is a 404); a resolved request is a 409.
    pub async fn withdraw(&self, id: MediaRequestId, user_id: UserId) -> Result<(), ServiceError> {
        let request = media_request::find_by_id(&self.pool, id.clone()).await?;
        if request.requested_by != user_id {
            return Err(ModelError::MediaRequestNotFound(id.to_string()).into());
        }
        if !request.status.is_pending() {
            return Err(ModelError::MediaRequestNotPending(id.to_string()).into());
        }
        let rows = media_request::delete_pending(self.wa()?, id.clone()).await?;
        if rows == 0 {
            return Err(ModelError::MediaRequestNotPending(id.to_string()).into());
        }
        self.publish_withdrawn(&request).await;
        tracing::info!(request_id = %id, "media request withdrawn");
        Ok(())
    }

    /// Admin inbox, newest first, optionally filtered by status.
    pub async fn list_admin(
        &self,
        status: Option<RequestStatus>,
        page: i64,
        per_page: i64,
    ) -> Result<(Vec<AdminMediaRequest>, i64), ServiceError> {
        let (offset, limit) = page_bounds(page, per_page);
        let items = media_request::list_admin(&self.pool, status, offset, limit).await?;
        let items = self.with_admin_existing_entities(items).await?;
        let total = media_request::count_admin(&self.pool, status).await?;
        Ok((items, total))
    }

    /// Number of pending requests — the admin rail badge.
    pub async fn pending_count(&self) -> Result<i64, ServiceError> {
        Ok(media_request::count_pending(&self.pool).await?)
    }

    /// Resolve a pending request. `Pending` is rejected as an action; a
    /// second resolve is a 409.
    pub async fn resolve(
        &self,
        id: MediaRequestId,
        admin_id: UserId,
        status: RequestStatus,
    ) -> Result<MediaRequest, ServiceError> {
        if status.is_pending() {
            return Err(ServiceError::InvalidInput(
                "pending is not a resolution action".into(),
            ));
        }
        let request = media_request::find_by_id(&self.pool, id.clone()).await?;
        if !request.status.is_pending() {
            return Err(ModelError::MediaRequestNotPending(id.to_string()).into());
        }
        let now = util::now_secs()?;
        let resolved = media_request::resolve(
            &self.pool,
            self.wa()?,
            media_request::ResolveMediaRequest {
                id,
                status,
                resolved_by: admin_id,
                now,
            },
        )
        .await?;
        self.publish_resolved(&resolved, status).await;
        tracing::info!(
            request_id = %resolved.id,
            status = status.as_str(),
            "media request resolved"
        );
        Ok(resolved)
    }

    async fn publish_created(&self, request: &MediaRequest) {
        if let Some(bus) = &self.events {
            bus.publish(&MediaRequestCreated {
                request_id: request.id.clone(),
                user_id: request.requested_by.clone(),
            })
            .await;
        }
    }

    async fn publish_resolved(&self, request: &MediaRequest, status: RequestStatus) {
        if let Some(bus) = &self.events {
            bus.publish(&MediaRequestResolved {
                request_id: request.id.clone(),
                user_id: request.requested_by.clone(),
                status,
            })
            .await;
        }
    }

    async fn publish_withdrawn(&self, request: &MediaRequest) {
        if let Some(bus) = &self.events {
            bus.publish(&MediaRequestWithdrawn {
                request_id: request.id.clone(),
                user_id: request.requested_by.clone(),
            })
            .await;
        }
    }
}

/// The provider-id entity type a request can point at.
fn provider_entity(media_type: RequestMediaType) -> ProviderIdEntity {
    match media_type {
        RequestMediaType::Movie => ProviderIdEntity::Movie,
        RequestMediaType::Tv => ProviderIdEntity::Show,
    }
}

/// The request media type of a provider result; music/other are not
/// requestable.
fn request_type_of(media_type: &ProviderMediaType) -> Option<RequestMediaType> {
    match media_type {
        ProviderMediaType::Movie => Some(RequestMediaType::Movie),
        ProviderMediaType::Tv => Some(RequestMediaType::Tv),
        ProviderMediaType::Music | ProviderMediaType::Other(_) => None,
    }
}

/// Parse the explorer's "all / movie / tv" filter.
fn requested_types(media_type: Option<RequestMediaType>) -> Vec<LibraryType> {
    match media_type {
        None => vec![LibraryType::Movie, LibraryType::Tv],
        Some(RequestMediaType::Movie) => vec![LibraryType::Movie],
        Some(RequestMediaType::Tv) => vec![LibraryType::Tv],
    }
}

/// Map a provider hit type to a requestable type; music/other are rejected.
fn provider_media_type(media_type: &ProviderMediaType) -> Result<RequestMediaType, ServiceError> {
    match media_type {
        ProviderMediaType::Movie => Ok(RequestMediaType::Movie),
        ProviderMediaType::Tv => Ok(RequestMediaType::Tv),
        ProviderMediaType::Music | ProviderMediaType::Other(_) => Err(ServiceError::InvalidInput(
            "only movies and TV shows can be requested".into(),
        )),
    }
}

/// Trim an optional note and enforce its bound.
fn normalize_note(note: Option<&str>) -> Result<Option<String>, ServiceError> {
    match note.map(sanitize_text).filter(|value| !value.is_empty()) {
        Some(value) if value.chars().count() > MAX_NOTE_CHARS => {
            Err(ModelError::InvalidFieldValue {
                field_name: "note".into(),
                message: format!("note must be at most {MAX_NOTE_CHARS} characters"),
            }
            .into())
        }
        Some(value) => Ok(Some(value)),
        None => Ok(None),
    }
}

/// Truncate provider-provided text to a character bound. Provider responses
/// are upstream, but a request row must stay bounded.
fn truncate(value: &str, max_chars: usize) -> String {
    mariner_types::truncate_chars(value, max_chars).to_owned()
}

/// Clamp page/per_page into the API contract and return `(offset, limit)`.
fn page_bounds(page: i64, per_page: i64) -> (i64, i64) {
    let page = page.max(0);
    let limit = per_page.clamp(1, MAX_PAGE_SIZE);
    (page.saturating_mul(limit), limit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::UserService;
    use crate::test_support;
    use mariner_db::models::media_request::RequestSource;
    use mariner_providers::ProviderMetadata;
    use std::sync::Arc;

    fn provider_metadata(media_type: ProviderMediaType) -> ProviderMetadata {
        ProviderMetadata {
            provider_id: "tmdb-movie-27205".into(),
            title: "Inception".into(),
            year: Some(2010),
            media_type,
            runtime: Some(148),
            overview: Some("A thief who steals corporate secrets…".into()),
            poster_url: Some("https://image.example/inception.jpg".into()),
            provider: "tmdb".into(),
            release_date: Some("2010-07-16".into()),
            vote_average: Some(8.8),
            vote_count: Some(2_500_000),
            content_rating: Some("PG-13".into()),
            ..Default::default()
        }
    }

    fn service(db: &test_support::TestDb) -> MediaRequestService {
        MediaRequestService::new(db.pool.clone()).with_write_actor(db.handle.clone())
    }

    #[derive(Default, Clone)]
    struct RecordingSubscriber {
        names: Arc<std::sync::Mutex<Vec<String>>>,
    }

    #[async_trait::async_trait]
    impl crate::events::EventSubscriber for RecordingSubscriber {
        fn interested_in(&self, _event: &dyn crate::events::DomainEvent) -> bool {
            true
        }

        async fn handle(&self, event: &dyn crate::events::DomainEvent) {
            self.names
                .lock()
                .expect("event names lock")
                .push(event.event_name().to_owned());
        }
    }

    async fn standard_user(db: &test_support::TestDb, name: &str) -> UserId {
        UserService::new(db.pool.clone())
            .with_write_actor(db.handle.clone())
            .create_user(name, "password", None, false)
            .await
            .expect("create user")
            .id
    }

    #[tokio::test]
    async fn provider_request_stores_the_snapshot() {
        let db = test_support::test_db().await;
        let user = standard_user(&db, "viewer").await;
        let request = service(&db)
            .create_from_provider(
                user.clone(),
                &provider_metadata(ProviderMediaType::Movie),
                Some("  please  "),
            )
            .await
            .expect("create request");

        assert_eq!(request.requested_by, user);
        assert_eq!(request.source, RequestSource::Provider);
        assert_eq!(request.status, RequestStatus::Pending);
        assert_eq!(request.provider.as_deref(), Some("tmdb"));
        assert_eq!(request.provider_id.as_deref(), Some("tmdb-movie-27205"));
        assert_eq!(request.media_type, Some(RequestMediaType::Movie));
        assert_eq!(request.title, "Inception");
        assert_eq!(request.year, Some(2010));
        assert_eq!(request.note.as_deref(), Some("please"));
        assert_eq!(
            request.poster_url.as_deref(),
            Some("https://image.example/inception.jpg")
        );
    }

    #[tokio::test]
    async fn provider_snapshot_strips_control_characters_and_bounds_the_poster() {
        let db = test_support::test_db().await;
        let user = standard_user(&db, "viewer").await;
        let mut metadata = provider_metadata(ProviderMediaType::Movie);
        metadata.title = "Inception\u{202E}\u{0007}".into();
        metadata.overview = Some("first\n\n\n\nsecond".into());
        metadata.poster_url = Some("javascript:alert(1)".into());

        let request = service(&db)
            .create_from_provider(user, &metadata, None)
            .await
            .expect("create request");

        assert_eq!(request.title, "Inception");
        assert_eq!(request.overview.as_deref(), Some("first\n\nsecond"));
        assert_eq!(request.poster_url, None);
    }

    #[tokio::test]
    async fn provider_title_that_sanitizes_to_empty_is_rejected() {
        let db = test_support::test_db().await;
        let user = standard_user(&db, "viewer").await;
        let mut metadata = provider_metadata(ProviderMediaType::Movie);
        metadata.title = "\u{202E}\u{0007}".into();

        let err = service(&db)
            .create_from_provider(user, &metadata, None)
            .await
            .expect_err("empty after sanitize");
        assert!(matches!(err, ServiceError::InvalidInput(_)), "{err:?}");
    }

    #[tokio::test]
    async fn manual_text_strips_bidi_overrides() {
        let db = test_support::test_db().await;
        let user = standard_user(&db, "viewer").await;
        let request = service(&db)
            .create_manual(user, "Title\u{202E}spoof", Some("desc\u{200B}ription"))
            .await
            .expect("create manual request");
        assert_eq!(request.title, "Titlespoof");
        assert_eq!(request.description.as_deref(), Some("description"));
    }

    #[tokio::test]
    async fn manual_request_stores_title_and_description_without_provider_fields() {
        let db = test_support::test_db().await;
        let user = standard_user(&db, "viewer").await;
        let request = service(&db)
            .create_manual(user, "  A rare film  ", Some("  1999 director's cut  "))
            .await
            .expect("create manual request");

        assert_eq!(request.source, RequestSource::Manual);
        assert_eq!(request.title, "A rare film");
        assert_eq!(request.description.as_deref(), Some("1999 director's cut"));
        assert_eq!(request.provider, None);
        assert_eq!(request.provider_id, None);
        assert_eq!(request.media_type, None);
    }

    #[tokio::test]
    async fn manual_request_rejects_an_empty_title() {
        let db = test_support::test_db().await;
        let user = standard_user(&db, "viewer").await;
        let err = service(&db)
            .create_manual(user, "   ", None)
            .await
            .expect_err("empty title");
        assert!(matches!(
            err,
            ServiceError::Repository(ModelError::InvalidFieldValue { field_name, .. })
                if field_name == "title"
        ));
    }

    #[tokio::test]
    async fn provider_request_rejects_music() {
        let db = test_support::test_db().await;
        let user = standard_user(&db, "viewer").await;
        let err = service(&db)
            .create_from_provider(user, &provider_metadata(ProviderMediaType::Music), None)
            .await
            .expect_err("music is not requestable");
        assert!(matches!(err, ServiceError::InvalidInput(_)));
    }

    #[tokio::test]
    async fn list_own_is_scoped_and_newest_first() {
        let db = test_support::test_db().await;
        let alice = standard_user(&db, "alice").await;
        let bob = standard_user(&db, "bob").await;
        let svc = service(&db);
        let first = svc
            .create_manual(alice.clone(), "First", None)
            .await
            .expect("first");
        let second = svc
            .create_manual(alice.clone(), "Second", None)
            .await
            .expect("second");
        svc.create_manual(bob, "Bob's", None).await.expect("bob");

        let (items, total) = svc.list_own(alice, 0, 20).await.expect("list");
        assert_eq!(total, 2);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].title, "Second");
        assert_eq!(items[1].title, "First");
        assert_ne!(first.id, second.id);
    }

    #[tokio::test]
    async fn withdraw_only_works_for_the_owner_while_pending() {
        let db = test_support::test_db().await;
        let alice = standard_user(&db, "alice").await;
        let bob = standard_user(&db, "bob").await;
        let svc = service(&db);
        let request = svc
            .create_manual(alice.clone(), "Withdraw me", None)
            .await
            .expect("request");

        let err = svc
            .withdraw(request.id.clone(), bob)
            .await
            .expect_err("foreign id");
        assert!(matches!(
            err,
            ServiceError::Repository(ModelError::MediaRequestNotFound(_))
        ));

        svc.withdraw(request.id.clone(), alice.clone())
            .await
            .expect("owner withdraw");
        let (items, total) = svc.list_own(alice, 0, 20).await.expect("list");
        assert_eq!(total, 0);
        assert!(items.is_empty());
    }

    #[tokio::test]
    async fn admin_resolve_is_pending_only_and_sets_the_terminal_state() {
        let db = test_support::test_db().await;
        let admin = test_support::seed_user(&db.handle, "admin", true).await;
        let viewer = standard_user(&db, "viewer").await;
        let svc = service(&db);
        let request = svc
            .create_manual(viewer, "Resolve me", None)
            .await
            .expect("request");

        let resolved = svc
            .resolve(request.id.clone(), admin.id.clone(), RequestStatus::Exists)
            .await
            .expect("resolve");
        assert_eq!(resolved.status, RequestStatus::Exists);
        assert_eq!(resolved.resolved_by, Some(admin.id.clone()));
        assert!(resolved.resolved_at.is_some());

        let err = svc
            .resolve(request.id, admin.id, RequestStatus::Added)
            .await
            .expect_err("already resolved");
        assert!(matches!(
            err,
            ServiceError::Repository(ModelError::MediaRequestNotPending(_))
        ));
    }

    #[tokio::test]
    async fn publishes_created_resolved_and_withdrawn_events() {
        let db = test_support::test_db().await;
        let admin = test_support::seed_user(&db.handle, "admin", true).await;
        let viewer = standard_user(&db, "viewer").await;
        let subscriber = RecordingSubscriber::default();
        let mut bus = crate::events::EventBus::new();
        bus.subscribe(subscriber.clone());
        let svc = service(&db).with_events(bus);

        let first = svc
            .create_manual(viewer.clone(), "Event request", None)
            .await
            .expect("create");
        svc.resolve(first.id.clone(), admin.id, RequestStatus::Declined)
            .await
            .expect("resolve");
        let second = svc
            .create_manual(viewer.clone(), "Withdraw request", None)
            .await
            .expect("create second");
        svc.withdraw(second.id, viewer)
            .await
            .expect("owner withdraw");

        let names = subscriber.names.lock().expect("names").clone();
        assert_eq!(
            names,
            vec![
                "media_request.created".to_owned(),
                "media_request.resolved".to_owned(),
                "media_request.created".to_owned(),
                "media_request.withdrawn".to_owned(),
            ]
        );
    }

    #[tokio::test]
    async fn existing_library_keys_respects_the_viewer_grants() {
        use crate::services::Viewer;
        use crate::LibraryType;

        let db = test_support::test_db().await;
        let library =
            test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
        let item =
            test_support::seed_media_item(&db.handle, &library.id, "/media/inception.mkv").await;
        test_support::seed_provider_id(
            &db.handle,
            mariner_db::models::ProviderIdEntity::Movie,
            item.id.as_str(),
            "stub",
            "stub-movie-inception",
        )
        .await;
        // Rated R: a PG-13 ceiling must hide the entity + key entirely.
        test_support::seed_media_metadata_with(
            &db.handle,
            &item.id,
            "Inception",
            test_support::SeedMediaMetadata {
                content_rating: Some("R".into()),
                ..Default::default()
            },
        )
        .await;

        let svc = service(&db);
        let keys = vec![("stub".to_owned(), "stub-movie-inception".to_owned())];
        let admin = Viewer::admin(UserId::new());
        assert!(svc
            .existing_library_keys(RequestMediaType::Movie, &keys, &admin)
            .await
            .expect("admin")
            .contains(&keys[0]));

        let granted = Viewer::standard(UserId::new(), None, vec![library.id.clone()]);
        assert!(svc
            .existing_library_keys(RequestMediaType::Movie, &keys, &granted)
            .await
            .expect("granted")
            .contains(&keys[0]));

        let ungranted = Viewer::standard(UserId::new(), None, Vec::new());
        assert!(svc
            .existing_library_keys(RequestMediaType::Movie, &keys, &ungranted)
            .await
            .expect("ungranted")
            .is_empty());

        let restricted = Viewer::standard(
            UserId::new(),
            Some(crate::parental::ContentRestriction::from_max_rating(
                "PG-13",
            )),
            vec![library.id.clone()],
        );
        assert!(svc
            .existing_library_keys(RequestMediaType::Movie, &keys, &restricted)
            .await
            .expect("restricted")
            .is_empty());
    }

    #[tokio::test]
    async fn existing_library_keys_applies_the_show_ceiling() {
        use crate::services::Viewer;
        use crate::LibraryType;

        let db = test_support::test_db().await;
        let library = test_support::seed_library(&db.handle, "Shows", LibraryType::Tv, "").await;
        let show =
            test_support::seed_tv_show(&db.handle, &library.id, "Breaking Bad", Some("TV-MA"))
                .await;
        test_support::seed_provider_id(
            &db.handle,
            mariner_db::models::ProviderIdEntity::Show,
            show.id.as_str(),
            "tvdb",
            "tvdb-tv-81189",
        )
        .await;

        let svc = service(&db);
        let keys = vec![("tvdb".to_owned(), "tvdb-tv-81189".to_owned())];
        let restricted = Viewer::standard(
            UserId::new(),
            Some(crate::parental::ContentRestriction::from_max_rating(
                "TV-14",
            )),
            vec![library.id.clone()],
        );
        assert!(svc
            .existing_library_keys(RequestMediaType::Tv, &keys, &restricted)
            .await
            .expect("restricted")
            .is_empty());

        let allowed = Viewer::standard(UserId::new(), None, vec![library.id.clone()]);
        assert!(svc
            .existing_library_keys(RequestMediaType::Tv, &keys, &allowed)
            .await
            .expect("allowed")
            .contains(&keys[0]));
    }

    #[tokio::test]
    async fn with_existing_entities_is_viewer_scoped_and_skips_manual_rows() {
        use crate::services::Viewer;
        use crate::LibraryType;

        let db = test_support::test_db().await;
        let library =
            test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
        let item =
            test_support::seed_media_item(&db.handle, &library.id, "/media/inception.mkv").await;
        test_support::seed_provider_id(
            &db.handle,
            mariner_db::models::ProviderIdEntity::Movie,
            item.id.as_str(),
            "tmdb",
            "tmdb-movie-27205",
        )
        .await;

        let user = standard_user(&db, "viewer").await;
        let svc = service(&db);
        svc.create_from_provider(
            user.clone(),
            &provider_metadata(ProviderMediaType::Movie),
            None,
        )
        .await
        .expect("provider request");
        svc.create_manual(user.clone(), "Manual title", None)
            .await
            .expect("manual request");

        let (requests, _) = svc.list_own(user.clone(), 0, 20).await.expect("list");

        let granted = Viewer::standard(user.clone(), None, vec![library.id.clone()]);
        let rows = svc
            .with_existing_entities(requests.clone(), &granted)
            .await
            .expect("granted");
        // Newest first: the manual row has no provider key, so no entity.
        assert_eq!(rows[0].1, None);
        assert_eq!(rows[1].1.as_deref(), Some(item.id.as_str()));

        let ungranted = Viewer::standard(user, None, Vec::new());
        let rows = svc
            .with_existing_entities(requests, &ungranted)
            .await
            .expect("ungranted");
        assert!(rows.iter().all(|(_, entity)| entity.is_none()));
    }

    #[tokio::test]
    async fn admin_list_includes_requester_identity_and_manual_rows() {
        let db = test_support::test_db().await;
        let viewer = standard_user(&db, "viewer").await;
        let svc = service(&db);
        svc.create_manual(viewer, "Manual title", Some("details"))
            .await
            .expect("request");

        let (items, total) = svc.list_admin(None, 0, 20).await.expect("admin list");
        assert_eq!(total, 1);
        assert_eq!(items[0].requester_username, "viewer");
        assert_eq!(items[0].request.title, "Manual title");
        assert_eq!(items[0].existing_entity_id, None);
        assert_eq!(svc.pending_count().await.expect("count"), 1);
    }
}
