//! Guest sharing service — share token lifecycle and guest scope resolution.
//!
//! One business capability: issuing, listing, revoking, and validating
//! time-limited share tokens scoped to exactly one library or one media item.
//! Token issuance is admin-gated at the API layer; this service owns the token
//! lifecycle and the scope rules:
//!
//! - **Scope is exactly one library or one item per token** — a library token
//!   grants read/stream access to every item in that library; an item token
//!   grants access to exactly that item, never the containing library.
//! - **Revocation is independent of expiry** — a token dies the moment
//!   `revoked_at` is set, even when its natural `expires_at` is still in the
//!   future (the "oops, shared the wrong thing" case).
//! - **No guest accounts** — tokens carry no user identity; per-user tables
//!   (`playback_state`, `smart_playlists`, favorites, …) never apply to guest
//!   access.

use crate::services::ServiceError;
use crate::util;
use crate::{ItemId, LibraryId, UserId};
use mariner_db::models::error::ModelError;
use mariner_db::models::library;
use mariner_db::models::media_item;
use mariner_db::models::share_token::{self, NewShareToken, ShareScope, ShareToken};
use mariner_db::models::{Library, MediaItem};
use mariner_db::write_actor::WriteActorHandle;
use sqlx::SqlitePool;

/// Floor for explicit token expiry — a token can never be created
/// already-expired, and sub-minute expiries are too fragile for share links.
const MIN_EXPIRY_SECONDS: i64 = 60;

/// Guest sharing capability: token lifecycle + guest scope resolution.
#[derive(Clone)]
pub struct ShareService {
    pool: SqlitePool,
    write_actor: Option<WriteActorHandle>,
}

impl ShareService {
    /// Create a share service backed by the given pool.
    pub fn new(pool: SqlitePool) -> Self {
        Self {
            pool,
            write_actor: None,
        }
    }

    /// Attach a WriteActor handle. Called from main.rs after AppState
    /// construction.
    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle);
        self
    }

    /// Private accessor — all write call sites use this instead of directly
    /// referencing `self.write_actor`.
    fn wa(&self) -> Result<&WriteActorHandle, ServiceError> {
        self.write_actor
            .as_ref()
            .ok_or(ServiceError::WriteActorNotConfigured)
    }

    /// Issue a token scoped to a whole library. The library must exist
    /// (`LibraryNotFound` otherwise). `expires_in_seconds` of `None` issues a
    /// never-expiring token; `Some(n)` requires `n >= 60`.
    pub async fn create_library_token(
        &self,
        created_by: UserId,
        library_id: LibraryId,
        expires_in_seconds: Option<i64>,
    ) -> Result<ShareToken, ServiceError> {
        library::find_by_id(&self.pool, library_id.clone()).await?;
        self.create(
            created_by,
            ShareScope::Library,
            Some(library_id),
            None,
            expires_in_seconds,
        )
        .await
    }

    /// Issue a token scoped to a single media item. The item must exist
    /// (`MediaItemNotFound` otherwise). Same expiry rules as
    /// [`ShareService::create_library_token`].
    pub async fn create_item_token(
        &self,
        created_by: UserId,
        item_id: ItemId,
        expires_in_seconds: Option<i64>,
    ) -> Result<ShareToken, ServiceError> {
        media_item::find_by_id(&self.pool, item_id.clone()).await?;
        self.create(
            created_by,
            ShareScope::Item,
            None,
            Some(item_id),
            expires_in_seconds,
        )
        .await
    }

    /// Issue a token scoped to the whole server (every library). Same expiry
    /// rules as [`ShareService::create_library_token`].
    pub async fn create_server_token(
        &self,
        created_by: UserId,
        expires_in_seconds: Option<i64>,
    ) -> Result<ShareToken, ServiceError> {
        self.create(
            created_by,
            ShareScope::Server,
            None,
            None,
            expires_in_seconds,
        )
        .await
    }

    /// Shared creation path — validates the expiry, generates a UUID token,
    /// and persists the row.
    async fn create(
        &self,
        created_by: UserId,
        scope: ShareScope,
        library_id: Option<LibraryId>,
        item_id: Option<ItemId>,
        expires_in_seconds: Option<i64>,
    ) -> Result<ShareToken, ServiceError> {
        let now = util::now_secs()?;

        let expires_at = match expires_in_seconds {
            Some(secs) if secs < MIN_EXPIRY_SECONDS => {
                return Err(ModelError::InvalidFieldValue {
                    field_name: "expires_in_seconds".into(),
                    message: format!("expiry must be at least {MIN_EXPIRY_SECONDS} seconds"),
                }
                .into());
            }
            Some(secs) => Some(now + secs),
            None => None,
        };

        let token = uuid::Uuid::new_v4().to_string();
        Ok(share_token::insert(
            self.wa()?,
            &NewShareToken {
                token,
                scope,
                library_id,
                item_id,
                created_by,
                created_at: now,
                expires_at,
            },
        )
        .await?)
    }

    /// List every token issued by the given admin, newest first — including
    /// revoked and expired ones (the admin's oversight view).
    pub async fn list_by_creator(
        &self,
        created_by: UserId,
    ) -> Result<Vec<ShareToken>, ServiceError> {
        Ok(share_token::list_by_creator(&self.pool, created_by).await?)
    }

    /// Revoke a token immediately — independent of its natural expiry.
    /// Idempotent for already-revoked tokens; `ShareTokenNotFound` when the
    /// token does not exist.
    pub async fn revoke(&self, token: &str) -> Result<(), ServiceError> {
        Ok(share_token::revoke(&self.pool, self.wa()?, token).await?)
    }

    /// Hard-delete a token — removes the row entirely (the admin's oversight
    /// view forgets the link ever existed). `ShareTokenNotFound` when the
    /// token does not exist.
    pub async fn delete_token(&self, token: &str) -> Result<(), ServiceError> {
        Ok(share_token::delete(&self.pool, self.wa()?, token).await?)
    }

    /// Validate a token for a guest request. Rejects tokens that do not
    /// exist (`ShareTokenNotFound`), were revoked (`ShareTokenRevoked`), or
    /// whose expiry is in the past (`ShareTokenExpired`). The revocation and
    /// expiry reasons stay distinguishable so the guest UI can tell "this
    /// link was revoked" apart from "this link expired".
    pub async fn validate(&self, token: &str) -> Result<ShareToken, ServiceError> {
        let row = share_token::find_by_token(&self.pool, token)
            .await?
            .ok_or_else(|| ModelError::ShareTokenNotFound(token.to_owned()))?;

        if row.revoked_at.is_some() {
            return Err(ModelError::ShareTokenRevoked(token.to_owned()).into());
        }
        if let Some(expires_at) = row.expires_at {
            if expires_at <= util::now_secs()? {
                return Err(ModelError::ShareTokenExpired(token.to_owned()).into());
            }
        }
        Ok(row)
    }

    /// Validate a token and resolve the library it is scoped to. Rejects
    /// item-scoped tokens with `ShareTokenScopeMismatch` and deleted
    /// libraries with `LibraryNotFound`.
    pub async fn resolve_library(
        &self,
        token: &str,
    ) -> Result<(ShareToken, Library), ServiceError> {
        let token = self.validate(token).await?;
        let library_id = token
            .library_id
            .clone()
            .ok_or(ModelError::ShareTokenScopeMismatch)?;
        let library = library::find_by_id(&self.pool, library_id).await?;
        Ok((token, library))
    }

    /// Validate a token and check that the requested item falls inside its
    /// scope, **without fetching the item row**. A library token covers items
    /// whose library matches (resolved via a single-column lookup); an item
    /// token covers exactly its own item. Anything else is
    /// `ShareTokenScopeMismatch` (403) — in particular, an item token can
    /// never be used to browse the containing library.
    ///
    /// Callers that need the item row itself (detail, stream) fetch it after
    /// this check passes — this method exists so those callers don't pay for a
    /// bare `media_item::find_by_id` just to scope-check. Item existence is
    /// the caller's concern downstream: `browse_service.get_item` and
    /// `StreamService::resolve_metadata` both report missing items as 404.
    pub async fn validate_scope_for_item(
        &self,
        token: &str,
        item_id: ItemId,
    ) -> Result<ShareToken, ServiceError> {
        let token = self.validate(token).await?;
        match token.scope {
            ShareScope::Item => {
                if token.item_id != Some(item_id) {
                    return Err(ModelError::ShareTokenScopeMismatch.into());
                }
            }
            ShareScope::Library => {
                // Single-column lookup: which library does the item belong
                // to? 404 semantics for a missing item, then compare.
                let item_library_id = media_item::find_library_id(&self.pool, item_id).await?;
                if token.library_id != Some(item_library_id) {
                    return Err(ModelError::ShareTokenScopeMismatch.into());
                }
            }
            // A server token covers every item on the server.
            ShareScope::Server => {}
        }
        Ok(token)
    }

    /// The pure scope check for an ALREADY-validated token. Callers that must
    /// resolve the entity's owning library first still validate the token up
    /// front (so an invalid token 401s before the entity lookup can 404), then
    /// call this — one token read, no existence oracle.
    pub fn ensure_library_in_scope(
        token: &ShareToken,
        library_id: &LibraryId,
    ) -> Result<(), ServiceError> {
        match token.scope {
            ShareScope::Server => Ok(()),
            ShareScope::Library if token.library_id.as_ref() == Some(library_id) => Ok(()),
            ShareScope::Library | ShareScope::Item => {
                Err(ModelError::ShareTokenScopeMismatch.into())
            }
        }
    }

    /// Validate a token and resolve the item it grants access to.
    ///
    /// Same scope rules as [`ShareService::validate_scope_for_item`], plus it
    /// fetches the item row for callers that need it. Prefer
    /// `validate_scope_for_item` when the item will be fetched again anyway
    /// (e.g. by an enrichment or stream lookup).
    pub async fn resolve_item(
        &self,
        token: &str,
        item_id: ItemId,
    ) -> Result<(ShareToken, MediaItem), ServiceError> {
        let token = self.validate_scope_for_item(token, item_id.clone()).await?;
        let item = media_item::find_by_id(&self.pool, item_id).await?;
        Ok((token, item))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::user::UserService;
    use crate::test_support;
    use mariner_db::models::library::LibraryType;
    use mariner_db::models::media_item::NewMediaItem;

    /// Seed an admin, a library with two items, and a second library with one
    /// item. Returns `(admin_id, lib_a, item_a1, item_a2, lib_b, item_b)`.
    async fn setup(
        db: &test_support::TestDb,
    ) -> (UserId, LibraryId, ItemId, ItemId, LibraryId, ItemId) {
        let pool = &db.pool;
        let admin = UserService::new(pool.clone())
            .with_write_actor(db.handle.clone())
            .register_first_admin("admin", "hunter22", None)
            .await
            .expect("register admin");

        let t = test_support::now_secs();
        let lib_a = test_support::seed_library(&db.handle, "A", LibraryType::Movie, "").await;

        async fn insert_item(
            handle: &WriteActorHandle,
            path: &str,
            lib: LibraryId,
            t: i64,
        ) -> MediaItem {
            let item = NewMediaItem::builder()
                .library_id(lib)
                .path(path.to_owned())
                .size(1024)
                .mtime(t)
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid NewMediaItem");
            media_item::insert(handle, &item)
                .await
                .expect("insert item")
        }

        let item_a1 = insert_item(&db.handle, "/media/a1.mp4", lib_a.id.clone(), t).await;
        let item_a2 = insert_item(&db.handle, "/media/a2.mp4", lib_a.id.clone(), t).await;

        let lib_b = test_support::seed_library(&db.handle, "B", LibraryType::Movie, "").await;
        let item_b = insert_item(&db.handle, "/media/b1.mp4", lib_b.id.clone(), t).await;

        (
            admin.id, lib_a.id, item_a1.id, item_a2.id, lib_b.id, item_b.id,
        )
    }

    #[tokio::test]
    async fn library_token_validates_and_resolves() {
        let db = test_support::test_db().await;
        let (admin, lib_a, _, _, _, _) = setup(&db).await;
        let svc = ShareService::new(db.pool.clone()).with_write_actor(db.handle.clone());

        let token = svc
            .create_library_token(admin, lib_a.clone(), None)
            .await
            .expect("create library token");
        assert_eq!(token.scope, ShareScope::Library);
        assert_eq!(token.library_id, Some(lib_a.clone()));
        assert_eq!(token.expires_at, None, "no expiry by default");

        let (validated, library) = svc.resolve_library(&token.token).await.expect("resolve");
        assert_eq!(validated.token, token.token);
        assert_eq!(library.id, lib_a);
    }

    #[tokio::test]
    async fn item_token_validates_and_resolves_only_its_item() {
        let db = test_support::test_db().await;
        let (admin, _, item_a1, item_a2, _, _) = setup(&db).await;
        let svc = ShareService::new(db.pool.clone()).with_write_actor(db.handle.clone());

        let token = svc
            .create_item_token(admin, item_a1.clone(), None)
            .await
            .expect("create item token");
        assert_eq!(token.scope, ShareScope::Item);
        assert_eq!(token.item_id, Some(item_a1.clone()));

        // The scoped item resolves.
        let (_, item) = svc
            .resolve_item(&token.token, item_a1.clone())
            .await
            .expect("scoped item resolves");
        assert_eq!(item.id, item_a1);

        // Another item in the same library is out of scope.
        let err = svc
            .resolve_item(&token.token, item_a2)
            .await
            .expect_err("other item must be out of scope");
        assert!(
            matches!(
                err,
                ServiceError::Repository(ModelError::ShareTokenScopeMismatch)
            ),
            "expected ShareTokenScopeMismatch, got {err:?}"
        );

        // An item-scoped token cannot browse the containing library.
        let err = svc
            .resolve_library(&token.token)
            .await
            .expect_err("item token must not resolve a library");
        assert!(
            matches!(
                err,
                ServiceError::Repository(ModelError::ShareTokenScopeMismatch)
            ),
            "expected ShareTokenScopeMismatch, got {err:?}"
        );
    }

    #[tokio::test]
    async fn validate_scope_for_item_library_token_covers_its_library() {
        let db = test_support::test_db().await;
        let (admin, lib_a, item_a1, _, _, _) = setup(&db).await;
        let svc = ShareService::new(db.pool.clone()).with_write_actor(db.handle.clone());

        let token = svc
            .create_library_token(admin, lib_a, None)
            .await
            .expect("create library token");
        svc.validate_scope_for_item(&token.token, item_a1)
            .await
            .expect("item in the shared library is in scope");
    }

    #[tokio::test]
    async fn validate_scope_for_item_library_token_rejects_other_library() {
        let db = test_support::test_db().await;
        let (admin, lib_a, _, _, _, item_b) = setup(&db).await;
        let svc = ShareService::new(db.pool.clone()).with_write_actor(db.handle.clone());

        let token = svc
            .create_library_token(admin, lib_a, None)
            .await
            .expect("create library token");
        let err = svc
            .validate_scope_for_item(&token.token, item_b)
            .await
            .expect_err("item in another library must be out of scope");
        assert!(matches!(
            err,
            ServiceError::Repository(ModelError::ShareTokenScopeMismatch)
        ));
    }

    #[tokio::test]
    async fn validate_scope_for_item_library_token_missing_item_is_not_found() {
        let db = test_support::test_db().await;
        let (admin, lib_a, _, _, _, _) = setup(&db).await;
        let svc = ShareService::new(db.pool.clone()).with_write_actor(db.handle.clone());

        let token = svc
            .create_library_token(admin, lib_a, None)
            .await
            .expect("create library token");
        let err = svc
            .validate_scope_for_item(&token.token, ItemId::new())
            .await
            .expect_err("missing item must be 404, not 403");
        assert!(matches!(
            err,
            ServiceError::Repository(ModelError::MediaItemNotFound(_))
        ));
    }

    #[tokio::test]
    async fn validate_scope_for_item_item_token_covers_only_its_item() {
        let db = test_support::test_db().await;
        let (admin, _, item_a1, item_a2, _, _) = setup(&db).await;
        let svc = ShareService::new(db.pool.clone()).with_write_actor(db.handle.clone());

        let token = svc
            .create_item_token(admin, item_a1.clone(), None)
            .await
            .expect("create item token");
        svc.validate_scope_for_item(&token.token, item_a1)
            .await
            .expect("the token's own item is in scope");

        let err = svc
            .validate_scope_for_item(&token.token, item_a2)
            .await
            .expect_err("another item must be out of scope");
        assert!(matches!(
            err,
            ServiceError::Repository(ModelError::ShareTokenScopeMismatch)
        ));
    }

    #[tokio::test]
    async fn validate_scope_for_item_item_token_passes_for_soft_deleted_item() {
        // The scope check compares ids only — it deliberately does not fetch
        // the item row. A soft-deleted item (`missing_since`, scanner-set)
        // still passes scope validation; missing-ness is the caller's
        // downstream concern (browse detail ignores it, streaming rejects it
        // via `resolve_metadata`'s FileMissing). Hard deletion of a
        // token-pinned item is impossible — the scope FK is ON DELETE
        // RESTRICT.
        let db = test_support::test_db().await;
        let (admin, _, item_a1, _, _, _) = setup(&db).await;
        let svc = ShareService::new(db.pool.clone()).with_write_actor(db.handle.clone());

        let token = svc
            .create_item_token(admin, item_a1.clone(), None)
            .await
            .expect("create item token");
        media_item::mark_missing(
            &db.pool,
            &db.handle,
            item_a1.clone(),
            test_support::now_secs(),
        )
        .await
        .expect("soft-delete the item");
        svc.validate_scope_for_item(&token.token, item_a1)
            .await
            .expect("scope check is id-only and does not reject soft-deleted items");
    }

    #[tokio::test]
    async fn library_token_does_not_cover_other_libraries() {
        let db = test_support::test_db().await;
        let (admin, lib_a, _, _, lib_b, item_b) = setup(&db).await;
        let svc = ShareService::new(db.pool.clone()).with_write_actor(db.handle.clone());

        let token = svc
            .create_library_token(admin, lib_a, None)
            .await
            .expect("create library token");

        let err = svc
            .resolve_item(&token.token, item_b)
            .await
            .expect_err("item in another library must be out of scope");
        assert!(matches!(
            err,
            ServiceError::Repository(ModelError::ShareTokenScopeMismatch)
        ));
        assert_ne!(token.library_id, Some(lib_b));
    }

    #[tokio::test]
    async fn expired_token_is_rejected() {
        let db = test_support::test_db().await;
        let (admin, lib_a, _, _, _, _) = setup(&db).await;
        let svc = ShareService::new(db.pool.clone()).with_write_actor(db.handle.clone());

        // Insert a token whose expiry is already in the past (repo-level
        // insert bypasses the service's floor — the service decides validity
        // at validate time).
        let now = test_support::now_secs();
        let expired = share_token::insert(
            &db.handle,
            &NewShareToken {
                token: uuid::Uuid::new_v4().to_string(),
                scope: ShareScope::Library,
                library_id: Some(lib_a),
                item_id: None,
                created_by: admin,
                created_at: now - 1000,
                expires_at: Some(now - 1),
            },
        )
        .await
        .expect("insert expired token");

        let err = svc
            .validate(&expired.token)
            .await
            .expect_err("expired token must be rejected");
        assert!(
            matches!(
                err,
                ServiceError::Repository(ModelError::ShareTokenExpired(_))
            ),
            "expected ShareTokenExpired, got {err:?}"
        );
    }

    #[tokio::test]
    async fn revoked_but_not_expired_token_is_rejected() {
        let db = test_support::test_db().await;
        let (admin, lib_a, _, _, _, _) = setup(&db).await;
        let svc = ShareService::new(db.pool.clone()).with_write_actor(db.handle.clone());

        // Never-expiring token (expires_at NULL) — only revocation can kill it.
        let token = svc
            .create_library_token(admin, lib_a, None)
            .await
            .expect("create token");
        assert_eq!(token.expires_at, None);

        svc.revoke(&token.token).await.expect("revoke");

        let err = svc
            .validate(&token.token)
            .await
            .expect_err("revoked token must be rejected immediately");
        assert!(
            matches!(
                err,
                ServiceError::Repository(ModelError::ShareTokenRevoked(_))
            ),
            "expected ShareTokenRevoked, got {err:?}"
        );
    }

    #[tokio::test]
    async fn unknown_token_is_rejected_as_not_found() {
        let db = test_support::test_db().await;
        let svc = ShareService::new(db.pool.clone()).with_write_actor(db.handle.clone());

        let err = svc
            .validate("not-a-real-token")
            .await
            .expect_err("unknown token must be rejected");
        assert!(
            matches!(
                err,
                ServiceError::Repository(ModelError::ShareTokenNotFound(_))
            ),
            "expected ShareTokenNotFound, got {err:?}"
        );
    }

    #[tokio::test]
    async fn revoke_is_idempotent_and_rejects_unknown_tokens() {
        let db = test_support::test_db().await;
        let (admin, lib_a, _, _, _, _) = setup(&db).await;
        let svc = ShareService::new(db.pool.clone()).with_write_actor(db.handle.clone());

        let token = svc
            .create_library_token(admin, lib_a, None)
            .await
            .expect("create token");
        svc.revoke(&token.token).await.expect("first revoke");
        svc.revoke(&token.token)
            .await
            .expect("second revoke is idempotent");

        let err = svc
            .revoke("no-such-token")
            .await
            .expect_err("unknown token");
        assert!(matches!(
            err,
            ServiceError::Repository(ModelError::ShareTokenNotFound(_))
        ));
    }

    #[tokio::test]
    async fn create_token_validates_target_exists() {
        let db = test_support::test_db().await;
        let (admin, _, _, _, _, _) = setup(&db).await;
        let svc = ShareService::new(db.pool.clone()).with_write_actor(db.handle.clone());

        let err = svc
            .create_library_token(admin.clone(), LibraryId::new(), None)
            .await
            .expect_err("missing library");
        assert!(matches!(
            err,
            ServiceError::Repository(ModelError::LibraryNotFound(_))
        ));

        let err = svc
            .create_item_token(admin, ItemId::new(), None)
            .await
            .expect_err("missing item");
        assert!(matches!(
            err,
            ServiceError::Repository(ModelError::MediaItemNotFound(_))
        ));
    }

    #[tokio::test]
    async fn create_token_rejects_too_short_expiry() {
        let db = test_support::test_db().await;
        let (admin, lib_a, _, _, _, _) = setup(&db).await;
        let svc = ShareService::new(db.pool.clone()).with_write_actor(db.handle.clone());

        let err = svc
            .create_library_token(admin, lib_a, Some(10))
            .await
            .expect_err("sub-minute expiry must be rejected");
        assert!(matches!(
            err,
            ServiceError::Repository(ModelError::InvalidFieldValue { .. })
        ));
    }

    #[tokio::test]
    async fn list_by_creator_shows_revoked_and_expired_tokens() {
        let db = test_support::test_db().await;
        let (admin, lib_a, _, _, _, _) = setup(&db).await;
        let svc = ShareService::new(db.pool.clone()).with_write_actor(db.handle.clone());

        let active = svc
            .create_library_token(admin.clone(), lib_a.clone(), None)
            .await
            .expect("active token");
        let revoked = svc
            .create_library_token(admin.clone(), lib_a.clone(), None)
            .await
            .expect("revocable token");
        svc.revoke(&revoked.token).await.expect("revoke");

        let tokens = svc.list_by_creator(admin).await.expect("list");
        assert_eq!(tokens.len(), 2);
        assert!(
            tokens
                .iter()
                .any(|t| t.token == active.token && t.revoked_at.is_none()),
            "active token should be listed as active"
        );
        assert!(
            tokens
                .iter()
                .any(|t| t.token == revoked.token && t.revoked_at.is_some()),
            "revoked token should still be listed, flagged revoked"
        );
    }

    #[tokio::test]
    async fn explicit_expiry_lands_in_the_future() {
        let db = test_support::test_db().await;
        let (admin, lib_a, _, _, _, _) = setup(&db).await;
        let svc = ShareService::new(db.pool.clone()).with_write_actor(db.handle.clone());

        let now = test_support::now_secs();
        let token = svc
            .create_library_token(admin, lib_a, Some(3600))
            .await
            .expect("create with expiry");
        let expires_at = token.expires_at.expect("expires_at set");
        assert!(
            expires_at >= now + 3600,
            "expires_at should be now + 3600, got {expires_at}"
        );
        svc.validate(&token.token).await.expect("still valid");
    }

    #[test]
    fn ensure_library_in_scope_enforces_the_scope_lattice() {
        use mariner_db::models::share_token::ShareToken;

        let target = LibraryId::new();
        let other = LibraryId::new();
        let base = |scope: ShareScope, library_id: Option<LibraryId>| ShareToken {
            token: "t".to_owned(),
            scope,
            library_id,
            item_id: Some(ItemId::new()),
            created_by: UserId::new(),
            created_at: 0,
            expires_at: None,
            revoked_at: None,
        };

        let server = base(ShareScope::Server, None);
        assert!(ShareService::ensure_library_in_scope(&server, &target).is_ok());

        let library = base(ShareScope::Library, Some(target.clone()));
        assert!(ShareService::ensure_library_in_scope(&library, &target).is_ok());
        assert!(ShareService::ensure_library_in_scope(&library, &other).is_err());

        let item = base(ShareScope::Item, None);
        assert!(ShareService::ensure_library_in_scope(&item, &target).is_err());
    }
}
