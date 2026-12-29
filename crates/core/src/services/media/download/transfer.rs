//! Short-lived delegation for a single attachment. Neither the session nor
//! the transfer bearer is retained in plaintext. Restart drops all grants.

mod manifest;

use super::{DownloadActor, DownloadService, DownloadServiceError, ServedDownload};
use crate::services::ValidatedSession;
use crate::{ContentRestriction, DownloadId, ItemId, SessionId, UserId};
use manifest::{Index, Manifest};
use mariner_db::{TokenHash, models::session};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::sync::{Mutex, Semaphore};
use tokio_util::sync::CancellationToken;

const LIFETIME: i64 = 86_400;
const MAX_GRANTS: usize = 4096;
const PER_USER: usize = 512;

#[derive(Clone, PartialEq, Eq)]
pub enum Resource {
    Original(ItemId),
    Prepared(DownloadId),
}

#[derive(Debug, thiserror::Error)]
pub enum TransferError {
    #[error("invalid download ticket or session")]
    Unauthorized,
    #[error("download changed")]
    Changed,
    #[error("download unavailable")]
    Missing,
    #[error("download capacity reached")]
    Busy,
    #[error("download verification failed")]
    Failed,
    #[error(transparent)]
    Download(#[from] DownloadServiceError),
}

pub struct Ticket {
    pub token: String,
    /// Absent for a readiness-only credential.
    pub etag: Option<String>,
    pub file_size: i64,
    pub expires_at: i64,
}

#[derive(Clone)]
struct Grant {
    session: TokenHash,
    session_id: SessionId,
    owner: UserId,
    resource: Resource,
    manifest: Arc<Manifest>,
    revoked: CancellationToken,
    etag: OnceLock<String>,
    expires_at: i64,
}

impl Grant {
    fn check(&self) -> Result<(), TransferError> {
        if self.revoked.is_cancelled() || self.expires_at <= DownloadService::now() {
            return Err(TransferError::Unauthorized);
        }
        Ok(())
    }
}

pub(super) struct Transfers {
    grants: Mutex<HashMap<TokenHash, Arc<Grant>>>,
    index: Index,
    readers: Arc<Semaphore>,
    waiters: Semaphore,
    nonce: uuid::Uuid,
    per_user: usize,
    owner_blocks: usize,
    poll_timeout: Duration,
    recheck: Duration,
    cleanup: OnceLock<()>,
}

impl Default for Transfers {
    fn default() -> Self {
        Self {
            grants: Mutex::default(),
            index: Index::default(),
            readers: Arc::new(Semaphore::new(32)),
            waiters: Semaphore::new(64),
            nonce: uuid::Uuid::new_v4(),
            per_user: PER_USER,
            owner_blocks: manifest::MAX_BLOCKS / 4,
            poll_timeout: Duration::from_secs(240),
            recheck: Duration::from_secs(5),
            cleanup: OnceLock::new(),
        }
    }
}

impl DownloadService {
    /// Exercise slow disks, short polling and small owner quotas through the
    /// real router without changing global state or the production limits.
    #[cfg(feature = "test-utils")]
    pub fn with_transfer_test_limits(
        mut self,
        before_io: impl Fn() + Send + Sync + 'static,
        poll_timeout: Duration,
        per_user: usize,
        owner_blocks: usize,
    ) -> Self {
        let mut registry = Transfers {
            per_user,
            owner_blocks,
            poll_timeout,
            recheck: Duration::ZERO,
            ..Transfers::default()
        };
        registry.index.before_io = Arc::new(before_io);
        self.transfers = Arc::new(registry);
        self
    }

    #[cfg(feature = "test-utils")]
    pub async fn sweep_transfer_test_sessions(&self) {
        self.transfers.sweep(&self.pool).await;
    }

    async fn resolve_transfer(
        &self,
        parent: &TokenHash,
        resource: &Resource,
    ) -> Result<(ValidatedSession, ServedDownload), TransferError> {
        let viewer: ValidatedSession = session::find_valid_by_hash(&self.pool, parent)
            .await
            .map_err(|_| TransferError::Failed)?
            .ok_or(TransferError::Unauthorized)?
            .into();
        let restriction = ContentRestriction::for_session(
            viewer.user.is_admin,
            viewer.profile.max_content_rating.as_deref(),
            viewer.pin_override_active,
        );
        let actor = DownloadActor {
            user_id: viewer.user.id.clone(),
            is_admin: viewer.user.is_admin,
            session_id: Some(viewer.session_id.to_string()),
            device_id: viewer.device_id.clone(),
        };
        let attachment = match resource {
            Resource::Original(id) => {
                let source = self
                    .original_file(&actor, id.clone(), restriction.as_ref())
                    .await?;
                ServedDownload {
                    file_path: source.file_path,
                    file_size: source.file_size,
                    filename: source.filename,
                    content_type: source.content_type,
                }
            }
            Resource::Prepared(id) => {
                self.get_download(
                    actor.user_id,
                    id.clone(),
                    restriction.as_ref(),
                    actor.is_admin,
                )
                .await?
            }
        };
        Ok((viewer, attachment))
    }

    /// Return a readiness-only grant if the cold scan would delay scheduling.
    pub async fn issue_ticket(
        &self,
        session_token: &str,
        resource: Resource,
    ) -> Result<Ticket, TransferError> {
        let session = TokenHash::from_raw(session_token);
        let (viewer, attachment) = self.resolve_transfer(&session, &resource).await?;
        drop(self.transfers.check_capacity(&viewer.user.id, None).await?);
        let (manifest, etag) = self.transfers.index.lookup(&attachment).await?;
        self.transfers
            .insert(
                Grant {
                    session,
                    session_id: viewer.session_id,
                    owner: viewer.user.id,
                    resource,
                    manifest,
                    revoked: CancellationToken::new(),
                    etag: etag.map(OnceLock::from).unwrap_or_default(),
                    expires_at: Self::now() + LIFETIME,
                },
                attachment.file_size,
                &self.pool,
            )
            .await
    }

    pub async fn await_ticket(
        &self,
        token: &str,
        resource: &Resource,
    ) -> Result<Ticket, TransferError> {
        let grant = self.transfers.find(token, resource, false).await?;
        let _slot = self
            .transfers
            .waiters
            .try_acquire()
            .map_err(|_| TransferError::Busy)?;
        let remaining = Duration::from_secs((grant.expires_at - Self::now()).max(0) as u64);
        let etag = tokio::select! {
            biased;
            _ = grant.revoked.cancelled() => return Err(TransferError::Unauthorized),
            result = grant.manifest.wait(remaining.min(self.transfers.poll_timeout)) => result?,
        };
        // Never delegate from the pre-wait authorization snapshot.
        let (viewer, attachment) = self.resolve_transfer(&grant.session, resource).await?;
        if viewer.session_id != grant.session_id || viewer.user.id != grant.owner {
            return Err(TransferError::Unauthorized);
        }
        grant.manifest.open(&attachment).await?;
        grant.check()?;
        let token = if let Some(tag) = &etag {
            grant.etag.get_or_init(|| tag.to_owned());
            self.transfers.child(token)
        } else {
            token.to_owned()
        };
        Ok(Ticket {
            token,
            etag,
            file_size: attachment.file_size,
            expires_at: grant.expires_at,
        })
    }

    pub async fn revoke_tickets(&self, session_id: &SessionId, resource: &Resource) {
        self.transfers.grants.lock().await.retain(|_, grant| {
            if &grant.session_id == session_id && &grant.resource == resource {
                grant.revoked.cancel();
                return false;
            }
            true
        });
    }

    pub async fn open_transfer(
        &self,
        token: &str,
        resource: &Resource,
    ) -> Result<VerifiedTransfer, TransferError> {
        let grant = self.transfers.find(token, resource, true).await?;
        let permit = Arc::clone(&self.transfers.readers)
            .try_acquire_owned()
            .map_err(|_| TransferError::Busy)?;
        let (viewer, attachment) = self.resolve_transfer(&grant.session, resource).await?;
        if viewer.session_id != grant.session_id || viewer.user.id != grant.owner {
            return Err(TransferError::Unauthorized);
        }
        let file = grant.manifest.open(&attachment).await?;
        grant.check()?;
        Ok(VerifiedTransfer {
            // The body outlives the request; retain the service for live authorization.
            service: self.clone(),
            last_checked: std::time::Instant::now(),
            grant,
            attachment,
            file,
            _permit: permit,
        })
    }
}

impl Transfers {
    // A cold grant reserves its transfer key from the outset. Replaying a
    // lost readiness response returns the same credential, never another slot.
    // Only the hash of the transfer key survives in the registry.
    fn child(&self, readiness: &str) -> String {
        let digest = Sha256::new()
            .chain_update(self.nonce.as_bytes())
            .chain_update(readiness)
            .finalize();
        format!("{digest:x}")
    }

    async fn sweep(&self, pool: &sqlx::SqlitePool) {
        let snapshot: HashSet<_> = self
            .grants
            .lock()
            .await
            .values()
            .map(|g| g.session_id.clone())
            .collect();
        if snapshot.is_empty() {
            return;
        }
        let active = session::active_subset(pool, &snapshot).await.ok();
        self.grants.lock().await.retain(|_, grant| {
            if grant.check().is_err()
                || grant.manifest.invalid()
                || (snapshot.contains(&grant.session_id)
                    && active
                        .as_ref()
                        .is_some_and(|ids| !ids.contains(&grant.session_id)))
            {
                grant.revoked.cancel();
                return false;
            }
            true
        });
    }

    async fn check_capacity(
        &self,
        owner: &UserId,
        incoming: Option<&Arc<Manifest>>,
    ) -> Result<tokio::sync::MutexGuard<'_, HashMap<TokenHash, Arc<Grant>>>, TransferError> {
        let mut grants = self.grants.lock().await;
        let now = DownloadService::now();
        grants.retain(|_, grant| grant.expires_at > now && !grant.manifest.invalid());
        if grants.len() >= MAX_GRANTS
            || grants.values().filter(|g| &g.owner == owner).count() >= self.per_user
        {
            return Err(TransferError::Busy);
        }
        if let Some(incoming) = incoming {
            let mut seen = HashSet::new();
            let blocks: usize = grants
                .values()
                .filter(|g| &g.owner == owner)
                .map(|g| &g.manifest)
                .chain(std::iter::once(incoming))
                .filter(|m| seen.insert(Arc::as_ptr(m)))
                .map(|m| m.blocks())
                .sum();
            if blocks > self.owner_blocks || seen.len() > manifest::MAX_INDEXES / 4 {
                return Err(TransferError::Busy);
            }
        }
        Ok(grants)
    }

    async fn insert(
        self: &Arc<Self>,
        grant: Grant,
        file_size: i64,
        pool: &sqlx::SqlitePool,
    ) -> Result<Ticket, TransferError> {
        let mut grants = self
            .check_capacity(&grant.owner, Some(&grant.manifest))
            .await?;
        self.cleanup.get_or_init(|| {
            let registry = Arc::downgrade(self);
            // A weak registry lets shutdown release scans and the session pool.
            let pool = pool.clone();
            tokio::spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_secs(5)).await;
                    let Some(registry) = registry.upgrade() else {
                        break;
                    };
                    registry.sweep(&pool).await;
                }
            });
        });
        let ticket = Ticket {
            token: uuid::Uuid::new_v4().to_string(),
            etag: grant.etag.get().cloned(),
            file_size,
            expires_at: grant.expires_at,
        };
        let key = if ticket.etag.is_some() {
            TokenHash::from_raw(&ticket.token)
        } else {
            TokenHash::from_raw(&self.child(&ticket.token))
        };
        grants.insert(key, Arc::new(grant));
        Ok(ticket)
    }

    async fn find(
        &self,
        token: &str,
        resource: &Resource,
        ready: bool,
    ) -> Result<Arc<Grant>, TransferError> {
        let key = if ready {
            TokenHash::from_raw(token)
        } else {
            TokenHash::from_raw(&self.child(token))
        };
        self.grants
            .lock()
            .await
            .get(&key)
            .filter(|grant| {
                grant.check().is_ok()
                    && &grant.resource == resource
                    && (!ready || grant.etag.get().is_some())
            })
            .cloned()
            .ok_or(TransferError::Unauthorized)
    }
}

pub struct VerifiedTransfer {
    service: DownloadService,
    last_checked: std::time::Instant,
    grant: Arc<Grant>,
    attachment: ServedDownload,
    file: std::fs::File,
    _permit: tokio::sync::OwnedSemaphorePermit,
}

impl VerifiedTransfer {
    pub fn attachment(&self) -> &ServedDownload {
        &self.attachment
    }

    pub fn etag(&self) -> &str {
        self.grant
            .etag
            .get()
            .map(String::as_str)
            .unwrap_or_default()
    }

    /// Buffer and authenticate a complete aligned block before yielding any
    /// slice of it. A concurrent rewrite terminates the stream, never splices.
    pub async fn read_block(mut self, offset: u64) -> Result<(Self, Vec<u8>), TransferError> {
        self.grant.check()?;
        let (mut reader, bytes) = tokio::task::spawn_blocking(move || {
            let bytes = self.grant.manifest.read(&mut self.file, offset)?;
            Ok::<_, TransferError>((self, bytes))
        })
        .await
        .map_err(|_| TransferError::Failed)??;
        let grant = &reader.grant;
        grant.check()?;
        if reader.last_checked.elapsed() >= reader.service.transfers.recheck {
            let (viewer, attachment) = reader
                .service
                .resolve_transfer(&grant.session, &grant.resource)
                .await?;
            if viewer.session_id != grant.session_id || viewer.user.id != grant.owner {
                return Err(TransferError::Unauthorized);
            }
            grant.manifest.open(&attachment).await?;
            reader.last_checked = std::time::Instant::now();
            grant.check()?;
        }
        Ok((reader, bytes))
    }
}
