//! Device identity service.
//!
//! One business capability: resolve and manage client devices. A device groups
//! every login from one browser installation (a server-issued opaque token)
//! so the device list shows one entry per device, not one per session.
//!
//! The token is **not** an auth credential — sessions still authenticate. Its
//! only job is to link a new session to the device the client already uses.

use crate::services::ServiceError;
use crate::util;
use crate::{DeviceId, UserId};
use mariner_db::models::device::{self, Device, DeviceWithCounts, DeviceWithUser, NewDevice};
use mariner_db::write_actor::WriteActorHandle;
use sqlx::SqlitePool;

/// The parsed presentation fields of a User-Agent.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeviceLabel {
    pub platform: Option<String>,
    pub browser: Option<String>,
    pub model: Option<String>,
}

impl DeviceLabel {
    /// "Chrome on macOS", "iPad", or `None` when nothing was recognised.
    pub fn text(&self) -> Option<String> {
        match (&self.browser, &self.platform) {
            (Some(browser), Some(platform)) => Some(format!("{browser} on {platform}")),
            (Some(browser), None) => Some(browser.clone()),
            (None, Some(platform)) => Some(platform.clone()),
            (None, None) => self.model.clone(),
        }
    }
}

/// Best-effort, dependency-free User-Agent labelling. Cosmetic only — an
/// unrecognised agent yields `None` and the UI falls back to a generic icon.
pub fn parse_user_agent(user_agent: &str) -> DeviceLabel {
    let platform = if user_agent.contains("iPhone") {
        Some("iPhone")
    } else if user_agent.contains("iPad") {
        Some("iPad")
    } else if user_agent.contains("Android") {
        Some("Android")
    } else if user_agent.contains("Macintosh") || user_agent.contains("Mac OS X") {
        Some("macOS")
    } else if user_agent.contains("Windows") {
        Some("Windows")
    } else if user_agent.contains("Linux") {
        Some("Linux")
    } else {
        None
    };

    let browser = if user_agent.contains("Edg/") {
        Some("Edge")
    } else if user_agent.contains("OPR/") || user_agent.contains("Opera") {
        Some("Opera")
    } else if user_agent.contains("Firefox/") {
        Some("Firefox")
    } else if user_agent.contains("Chrome/") || user_agent.contains("CriOS/") {
        Some("Chrome")
    } else if user_agent.contains("Safari/") {
        Some("Safari")
    } else {
        None
    };

    let model = match platform {
        Some("iPhone") => Some("iPhone".to_owned()),
        Some("iPad") => Some("iPad".to_owned()),
        _ => None,
    };

    DeviceLabel {
        platform: platform.map(str::to_owned),
        browser: browser.map(str::to_owned),
        model,
    }
}

/// Resolve + manage client devices.
#[derive(Debug, Clone)]
pub struct DeviceService {
    pool: SqlitePool,
    write_actor: Option<WriteActorHandle>,
}

impl DeviceService {
    pub fn new(pool: SqlitePool) -> Self {
        Self {
            pool,
            write_actor: None,
        }
    }

    /// Attach the write actor. Called from the binary crate.
    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle);
        self
    }

    fn wa(&self) -> Result<&WriteActorHandle, ServiceError> {
        self.write_actor
            .as_ref()
            .ok_or(ServiceError::WriteActorNotConfigured)
    }

    /// Resolve the device for a login: reuse the device matching `token`
    /// (scoped to the account), otherwise mint a fresh one labelled from the
    /// User-Agent. Returns the device so the caller can persist its token.
    pub async fn resolve(
        &self,
        user_id: UserId,
        token: Option<&str>,
        user_agent: Option<&str>,
    ) -> Result<Device, ServiceError> {
        if let Some(token) = token {
            if let Some(existing) =
                device::find_by_token_for_user(&self.pool, &user_id, token).await?
            {
                // Walk the merge chain to its terminal target so a device
                // merged more than once still resolves to the live entry. The
                // hop cap guards against a cycle.
                let mut target = existing;
                let mut hops = 0u8;
                while let Some(next_id) = target.merged_into_id.clone() {
                    hops += 1;
                    if hops > 8 {
                        break;
                    }
                    match device::find_by_id(&self.pool, &next_id).await? {
                        Some(next) => target = next,
                        None => break,
                    }
                }
                // A login is real activity: stamp the terminal device *now* so
                // the profile/admin lists reflect it immediately, rather than
                // waiting for the next throttled request-path touch.
                let now = util::now_secs()?;
                device::touch(self.wa()?, &target.id, now).await?;
                target.last_seen_at = now;
                return Ok(target);
            }
        }

        let now = util::now_secs()?;
        let label = user_agent.map(parse_user_agent).unwrap_or_default();
        let new = NewDevice {
            id: DeviceId::new(),
            user_id,
            token: uuid::Uuid::new_v4().to_string(),
            kind: "web".to_owned(),
            label: label.text(),
            platform: label.platform,
            browser: label.browser,
            model: label.model,
            first_seen_at: now,
            last_seen_at: now,
        };
        Ok(device::insert(self.wa()?, &new).await?)
    }

    /// One account's devices, newest-seen first.
    pub async fn list_for_user(
        &self,
        user_id: &UserId,
    ) -> Result<Vec<DeviceWithCounts>, ServiceError> {
        Ok(device::list_for_user(&self.pool, user_id).await?)
    }

    /// Every device with its owner — the admin list.
    pub async fn list_all(&self) -> Result<Vec<DeviceWithUser>, ServiceError> {
        Ok(device::list_all(&self.pool).await?)
    }

    /// Fetch one device, enforcing ownership unless `is_admin`.
    pub async fn get_owned(
        &self,
        id: &DeviceId,
        owner: &UserId,
        is_admin: bool,
    ) -> Result<Device, ServiceError> {
        let device = device::find_by_id(&self.pool, id).await?.ok_or_else(|| {
            ServiceError::Repository(mariner_db::models::error::ModelError::DeviceNotFound(
                id.to_string(),
            ))
        })?;
        if !is_admin && &device.user_id != owner {
            return Err(ServiceError::Repository(
                mariner_db::models::error::ModelError::DeviceNotFound(id.to_string()),
            ));
        }
        Ok(device)
    }

    /// Rename a device the caller owns (or any, as admin). The name is capped
    /// at 100 characters and trimmed; blank clears it.
    pub async fn rename(
        &self,
        id: &DeviceId,
        owner: &UserId,
        is_admin: bool,
        name: Option<&str>,
    ) -> Result<(), ServiceError> {
        self.get_owned(id, owner, is_admin).await?;
        let name = name.map(str::trim).filter(|name| !name.is_empty());
        if let Some(name) = name {
            if name.chars().count() > 100 {
                return Err(ServiceError::InvalidInput(
                    "device name must be at most 100 characters".to_owned(),
                ));
            }
        }
        let now = util::now_secs()?;
        Ok(device::rename(self.wa()?, id, name, now).await?)
    }

    /// Revoke every session on a device and remove the device itself (with
    /// any devices merged into it). An empty device is dead weight the moment
    /// its last session is gone, so the sign-out also cleans up the entry
    /// rather than leaving a zero-session row behind.
    pub async fn revoke(
        &self,
        id: &DeviceId,
        owner: &UserId,
        is_admin: bool,
    ) -> Result<u64, ServiceError> {
        self.get_owned(id, owner, is_admin).await?;
        let removed = device::revoke_sessions(self.wa()?, id).await?;
        device::delete_tree(self.wa()?, id).await?;
        Ok(removed)
    }

    /// Merge `from` into `into` — both must belong to the caller. Sessions on
    /// the source move to the target and the source is hidden from the list.
    pub async fn merge(
        &self,
        from: &DeviceId,
        into: &DeviceId,
        owner: &UserId,
        is_admin: bool,
    ) -> Result<(), ServiceError> {
        if from == into {
            return Err(ServiceError::InvalidInput(
                "a device cannot be merged into itself".to_owned(),
            ));
        }
        let source = self.get_owned(from, owner, is_admin).await?;
        let target = self.get_owned(into, owner, is_admin).await?;
        if source.user_id != target.user_id {
            return Err(ServiceError::Repository(
                mariner_db::models::error::ModelError::DeviceNotFound(into.to_string()),
            ));
        }
        if target.merged_into_id.is_some() {
            return Err(ServiceError::InvalidInput(
                "cannot merge into a device that was itself merged away".to_owned(),
            ));
        }
        let now = util::now_secs()?;
        // The surviving entry inherits the newest activity of the two.
        let last_seen_at = source.last_seen_at.max(target.last_seen_at);
        Ok(device::merge(self.wa()?, from, into, last_seen_at, now).await?)
    }

    /// Bump a device's last-seen stamp (best-effort; called from the request
    /// path only when stale).
    pub async fn touch(&self, id: &DeviceId, now: i64) -> Result<(), ServiceError> {
        Ok(device::touch(self.wa()?, id, now).await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{seed_device, seed_user, test_db};

    fn service(db: &crate::test_support::TestDb) -> DeviceService {
        DeviceService::new(db.pool.clone()).with_write_actor(db.handle.clone())
    }

    #[tokio::test]
    async fn resolve_walks_the_full_merge_chain() {
        let db = test_db().await;
        let user = seed_user(&db.handle, "viewer", false).await;
        let svc = service(&db);

        let a = seed_device(&db.handle, &user.id).await;
        let b = seed_device(&db.handle, &user.id).await;
        let c = seed_device(&db.handle, &user.id).await;
        // A → B → C: a re-login presenting A's token must resolve to C.
        svc.merge(&a.id, &b.id, &user.id, false).await.expect("a→b");
        svc.merge(&b.id, &c.id, &user.id, false).await.expect("b→c");

        let resolved = svc
            .resolve(user.id.clone(), Some(&a.token), None)
            .await
            .expect("resolve");
        assert_eq!(resolved.id, c.id);
    }

    #[tokio::test]
    async fn merge_rejects_an_already_merged_target() {
        let db = test_db().await;
        let user = seed_user(&db.handle, "viewer", false).await;
        let svc = service(&db);

        let a = seed_device(&db.handle, &user.id).await;
        let b = seed_device(&db.handle, &user.id).await;
        let c = seed_device(&db.handle, &user.id).await;
        svc.merge(&b.id, &c.id, &user.id, false).await.expect("b→c");

        let err = svc
            .merge(&a.id, &b.id, &user.id, false)
            .await
            .expect_err("b is already merged away");
        assert!(matches!(err, ServiceError::InvalidInput(_)));
    }

    #[tokio::test]
    async fn revoke_removes_the_device_when_its_sessions_are_gone() {
        let db = test_db().await;
        let user = seed_user(&db.handle, "viewer", false).await;
        let svc = service(&db);
        let device = seed_device(&db.handle, &user.id).await;

        svc.revoke(&device.id, &user.id, false)
            .await
            .expect("revoke");
        let devices = svc.list_for_user(&user.id).await.expect("list");
        assert!(devices.is_empty(), "an emptied device must be removed");
    }

    #[test]
    fn user_agent_labelling_covers_common_browsers() {
        let chrome = parse_user_agent(
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 \
             (KHTML, like Gecko) Chrome/120.0 Safari/537.36",
        );
        assert_eq!(chrome.browser.as_deref(), Some("Chrome"));
        assert_eq!(chrome.platform.as_deref(), Some("macOS"));
        assert_eq!(chrome.text().as_deref(), Some("Chrome on macOS"));

        let safari = parse_user_agent(
            "Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X) AppleWebKit/605.1.15 \
             (KHTML, like Gecko) Version/17.0 Mobile/15E148 Safari/604.1",
        );
        assert_eq!(safari.browser.as_deref(), Some("Safari"));
        assert_eq!(safari.platform.as_deref(), Some("iPhone"));
        assert_eq!(safari.model.as_deref(), Some("iPhone"));

        // Chrome's UA also contains "Safari/", so order matters.
        assert_eq!(chrome.browser.as_deref(), Some("Chrome"));
        assert_eq!(parse_user_agent("curl/8.0").text(), None);
    }
}
