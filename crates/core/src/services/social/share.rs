//! Guest sharing — share-token lifecycle and guest scope resolution.
//! A token is scoped to exactly one library or item, dies the moment `revoked_at` is set
//! (independent of expiry), and carries no user identity.

use crate::services::ServiceError;
use crate::util;
use crate::{ItemId, LibraryId, ShareTokenId, UserId};
use mariner_db::models::error::ModelError;
use mariner_db::models::library;
use mariner_db::models::media_item;
use mariner_db::models::share_token::{self, NewShareToken, ShareScope, ShareToken};
use mariner_db::models::{Library, MediaItem};
use mariner_db::write_actor::WriteActorHandle;
use sqlx::SqlitePool;
use std::ops::Deref;

/// Floor for explicit expiry: a token can never be created already-expired, and
/// sub-minute links are too fragile to share.
const MIN_EXPIRY_SECONDS: i64 = 60;

/// A newly created share token plus the one-time raw token for the admin link.
#[derive(Debug, Clone)]
pub struct CreatedShareToken {
    pub share: ShareToken,
    pub token: String,
}
impl Deref for CreatedShareToken {
    type Target = ShareToken;
    fn deref(&self) -> &Self::Target {
        &self.share
    }
}

#[derive(Clone)]
pub struct ShareService {
    pool: SqlitePool,
    write_actor: Option<WriteActorHandle>,
}

impl ShareService {
    pub fn new(pool: SqlitePool) -> Self {
        Self {
            pool,
            write_actor: None,
        }
    }

    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle);
        self
    }

    fn wa(&self) -> Result<&WriteActorHandle, ServiceError> {
        self.write_actor
            .as_ref()
            .ok_or(ServiceError::WriteActorNotConfigured)
    }

    /// `None` issues a never-expiring token; `Some(n)` requires `n >= 60`.
    pub async fn create_library_token(
        &self,
        created_by: UserId,
        library_id: LibraryId,
        expires_in_seconds: Option<i64>,
    ) -> Result<CreatedShareToken, ServiceError> {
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

    /// Same expiry rules as [`ShareService::create_library_token`].
    pub async fn create_item_token(
        &self,
        created_by: UserId,
        item_id: ItemId,
        expires_in_seconds: Option<i64>,
    ) -> Result<CreatedShareToken, ServiceError> {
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

    /// Same expiry rules as [`ShareService::create_library_token`].
    pub async fn create_server_token(
        &self,
        created_by: UserId,
        expires_in_seconds: Option<i64>,
    ) -> Result<CreatedShareToken, ServiceError> {
        self.create(
            created_by,
            ShareScope::Server,
            None,
            None,
            expires_in_seconds,
        )
        .await
    }

    async fn create(
        &self,
        created_by: UserId,
        scope: ShareScope,
        library_id: Option<LibraryId>,
        item_id: Option<ItemId>,
        expires_in_seconds: Option<i64>,
    ) -> Result<CreatedShareToken, ServiceError> {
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
        let row = share_token::insert(
            self.wa()?,
            &NewShareToken {
                id: ShareTokenId::new(),
                token: token.clone(),
                scope,
                library_id,
                item_id,
                created_by,
                created_at: now,
                expires_at,
            },
        )
        .await?;
        Ok(CreatedShareToken { share: row, token })
    }

    /// Includes revoked and expired tokens — the admin's oversight view.
    pub async fn list_by_creator(
        &self,
        created_by: UserId,
    ) -> Result<Vec<ShareToken>, ServiceError> {
        Ok(share_token::list_by_creator(&self.pool, created_by).await?)
    }

    /// Independent of natural expiry, and idempotent for already-revoked tokens.
    pub async fn revoke(&self, id: &ShareTokenId) -> Result<(), ServiceError> {
        Ok(share_token::revoke(&self.pool, self.wa()?, id).await?)
    }

    /// Removes the row entirely, so the admin's oversight view forgets the link.
    pub async fn delete_token(&self, id: &ShareTokenId) -> Result<(), ServiceError> {
        Ok(share_token::delete(&self.pool, self.wa()?, id).await?)
    }

    /// Rejects missing, revoked, and expired tokens; revocation and expiry stay
    /// distinguishable so the guest UI can say which happened.
    pub async fn validate(&self, token: &str) -> Result<ShareToken, ServiceError> {
        let row = share_token::find_by_token(&self.pool, token)
            .await?
            .ok_or_else(|| ModelError::ShareTokenNotFound(token.to_owned()))?;

        if row.revoked_at.is_some() {
            return Err(ModelError::ShareTokenRevoked(token.to_owned()).into());
        }
        if let Some(expires_at) = row.expires_at
            && expires_at <= util::now_secs()?
        {
            return Err(ModelError::ShareTokenExpired(token.to_owned()).into());
        }
        Ok(row)
    }

    /// Rejects item-scoped tokens with `ShareTokenScopeMismatch` and deleted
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

    /// Validates the token and checks `item_id` falls inside its scope **without
    /// fetching the item row** (a library token costs one single-column lookup), so
    /// callers that need the row pay for it once. An item token can never browse
    /// its containing library.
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
                // Which library does the item belong to? A missing item is a 404
                // here, before the scope compare.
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

    /// Scope check for an ALREADY-validated token. Callers that must resolve the
    /// entity's owning library first validate the token up front (so an invalid
    /// token 401s before the entity lookup can 404), giving one token read and no
    /// existence oracle.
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

    /// Same scope rules as [`ShareService::validate_scope_for_item`], but also
    /// fetches the item row; prefer that method when the row is fetched again anyway.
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

    /// Seed an admin, two libraries, and items; returns
    /// `(admin_id, lib_a, item_a1, item_a2, lib_b, item_b)`.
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
        assert_eq!(validated.id, token.id);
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

        let (_, item) = svc
            .resolve_item(&token.token, item_a1.clone())
            .await
            .expect("scoped item resolves");
        assert_eq!(item.id, item_a1);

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
        // The scope check compares ids only and does not fetch the item row, so a
        // soft-deleted item still passes; missing-ness is the caller's downstream
        // concern. A token-pinned item cannot be hard-deleted — the scope FK is
        // ON DELETE RESTRICT.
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

        // Insert at the repo level to bypass the service's expiry floor — validity
        // is decided at validate time.
        let now = test_support::now_secs();
        let raw = uuid::Uuid::new_v4().to_string();
        share_token::insert(
            &db.handle,
            &NewShareToken {
                id: ShareTokenId::new(),
                token: raw.clone(),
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
            .validate(&raw)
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

        svc.revoke(&token.id).await.expect("revoke");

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
        svc.revoke(&token.id).await.expect("first revoke");
        svc.revoke(&token.id)
            .await
            .expect("second revoke is idempotent");

        let err = svc
            .revoke(&ShareTokenId::new())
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
        svc.revoke(&revoked.id).await.expect("revoke");

        let tokens = svc.list_by_creator(admin).await.expect("list");
        assert_eq!(tokens.len(), 2);
        assert!(
            tokens
                .iter()
                .any(|t| t.id == active.id && t.revoked_at.is_none()),
            "active token should be listed as active"
        );
        assert!(
            tokens
                .iter()
                .any(|t| t.id == revoked.id && t.revoked_at.is_some()),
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
            id: ShareTokenId::new(),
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
