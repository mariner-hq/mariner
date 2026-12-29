//! Short-lived delegation for a single attachment. Neither the session nor
//! the transfer bearer is retained in plaintext. Restart drops all grants.

mod attempts;
mod manifest;

use super::{DownloadActor, DownloadService, DownloadServiceError, ServedDownload};
use crate::services::ValidatedSession;
use crate::{ContentRestriction, DownloadAttemptId, DownloadId, ItemId, SessionId, UserId};
use manifest::{Index, Manifest};
use mariner_db::{TokenHash, models::session};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tokio::sync::{Mutex, Semaphore};
use tokio_util::sync::CancellationToken;

const LIFETIME: i64 = 86_400;
const MAX_GRANTS: usize = 4096;
const PER_USER: usize = 512;
const LIVE_RECHECK: Duration = Duration::from_secs(5);

#[cfg(feature = "test-utils")]
type OpenRelease = tokio::sync::oneshot::Sender<()>;

#[derive(Clone, PartialEq, Eq, Hash)]
pub enum Resource {
    Original(ItemId),
    Prepared(DownloadId),
}

#[derive(Debug, thiserror::Error)]
pub enum TransferError {
    #[error("download attempt retired; start a new attempt")]
    Retired,
    #[error("invalid download ticket or session")]
    Unauthorized,
    #[error("download changed")]
    Changed,
    #[error("download unavailable")]
    Missing,
    #[error("download capacity reached")]
    Busy,
    #[error("attachment exceeds the download verification limit")]
    TooLarge,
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
    original_key: OnceLock<TokenHash>,
    attempt: Option<DownloadAttemptId>,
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
        if self.manifest.invalid() {
            return Err(self.manifest.failure());
        }
        Ok(())
    }
}

pub(super) struct Transfers {
    admission: Mutex<attempts::Retirements>,
    grants: Mutex<HashMap<TokenHash, Arc<Grant>>>,
    index: Index,
    readers: Arc<Semaphore>,
    waiters: Semaphore,
    nonce: uuid::Uuid,
    per_user: usize,
    owner_blocks: usize,
    poll_timeout: Duration,
    recheck: Duration,
    #[cfg(feature = "test-utils")]
    open_gate: Mutex<Option<tokio::sync::oneshot::Sender<OpenRelease>>>,
}

impl Default for Transfers {
    fn default() -> Self {
        Self {
            admission: Mutex::default(),
            grants: Mutex::default(),
            index: Index::default(),
            readers: Arc::new(Semaphore::new(32)),
            waiters: Semaphore::new(64),
            nonce: uuid::Uuid::new_v4(),
            per_user: PER_USER,
            owner_blocks: manifest::MAX_BLOCKS / 4,
            poll_timeout: Duration::from_secs(240),
            recheck: LIVE_RECHECK,
            #[cfg(feature = "test-utils")]
            open_gate: Mutex::default(),
        }
    }
}

impl DownloadService {
    #[cfg(feature = "test-utils")]
    pub async fn pause_next_transfer_open(&self) -> tokio::sync::oneshot::Receiver<OpenRelease> {
        let (entered, wait) = tokio::sync::oneshot::channel();
        *self.transfers.open_gate.lock().await = Some(entered);
        wait
    }

    #[cfg(feature = "test-utils")]
    async fn wait_at_open_gate(&self) {
        let gate = self.transfers.open_gate.lock().await.take();
        if let Some(entered) = gate {
            let (release, wait) = tokio::sync::oneshot::channel();
            if entered.send(release).is_ok() {
                let _ = wait.await;
            }
        }
    }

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
    pub async fn idle_transfer_counts(&self) -> (usize, usize) {
        self.transfers.index.idle().await;
        (
            self.transfers.grants.lock().await.len(),
            self.transfers.index.len().await,
        )
    }

    async fn resolve_transfer(
        &self,
        parent: &TokenHash,
        resource: &Resource,
    ) -> Result<(ValidatedSession, ServedDownload), TransferError> {
        let Some(row) = session::find_valid_by_hash(&self.pool, parent)
            .await
            .map_err(|_| TransferError::Failed)?
        else {
            self.transfers.retire(|g| &g.session == parent).await;
            return Err(TransferError::Unauthorized);
        };
        let viewer: ValidatedSession = row.into();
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
        self.issue_attempt(session_token, resource, None).await
    }

    pub async fn issue_attempt(
        &self,
        session_token: &str,
        resource: Resource,
        attempt: Option<DownloadAttemptId>,
    ) -> Result<Ticket, TransferError> {
        let session = TokenHash::from_raw(session_token);
        let (viewer, attachment) = self.resolve_transfer(&session, &resource).await?;
        manifest::check_size(attachment.file_size, self.transfers.owner_blocks)?;
        let source = manifest::Generation::open_source(&attachment).await?;
        // Serialize only admission, outside the file open and hashing. No other
        // mint can spend this owner's remaining capacity before insertion.
        let mut retired = self.transfers.admission.lock().await;
        if let Some(id) = &attempt {
            retired.check(&viewer.session_id, &resource, id)?;
        }
        if let Resource::Prepared(id) = &resource {
            mariner_db::models::download::find_by_id(&self.pool, id.clone())
                .await
                .map_err(DownloadServiceError::from)?;
        }
        if let Some(ticket) = self
            .transfers
            .reconcile_generation(
                &viewer.session_id,
                &resource,
                attempt.as_ref(),
                &source.0,
                attachment.file_size,
            )
            .await?
        {
            return Ok(ticket);
        }
        self.transfers
            .admit(&viewer.user.id, &source.0, &self.pool)
            .await?;
        let (manifest, etag) = self
            .transfers
            .index
            .lookup_for(
                source,
                Some((Arc::downgrade(&self.transfers), self.pool.clone())),
            )
            .await?;
        self.transfers
            .insert(
                Grant {
                    original_key: OnceLock::new(),
                    attempt,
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
            _ = grant.revoked.cancelled() => return Err(if grant.manifest.invalid() {
                grant.manifest.failure()
            } else {
                TransferError::Unauthorized
            }),
            result = grant.manifest.wait(remaining.min(self.transfers.poll_timeout)) => result?,
        };
        // Never delegate from the pre-wait authorization snapshot.
        let opened = self.authorized_open(&grant).await?;
        let token = if let Some(tag) = &etag {
            grant.etag.get_or_init(|| tag.to_owned());
            self.transfers.child(token)
        } else {
            token.to_owned()
        };
        Ok(Ticket {
            token,
            etag,
            file_size: opened.attachment.file_size,
            expires_at: grant.expires_at,
        })
    }

    pub async fn revoke_tickets(&self, session_id: &SessionId, resource: &Resource) {
        let _admission = self.transfers.admission.lock().await;
        self.transfers
            .retire(|grant| &grant.session_id == session_id && &grant.resource == resource)
            .await;
    }

    /// Resolution includes storage I/O. Charge it and the open against the
    /// snapshot's lifetime; allow one fresh attempt after a transient stall.
    async fn authorized_open(&self, grant: &Grant) -> Result<AuthorizedOpen, TransferError> {
        tokio::select! {
            biased;
            _ = grant.revoked.cancelled() => Err(TransferError::Unauthorized),
            result = self.open_live(grant) => result,
        }
    }

    async fn open_live(&self, grant: &Grant) -> Result<AuthorizedOpen, TransferError> {
        for _ in 0..2 {
            grant.check()?;
            let checked_at = Instant::now();
            let (viewer, attachment) = self
                .resolve_transfer(&grant.session, &grant.resource)
                .await?;
            if viewer.session_id != grant.session_id || viewer.user.id != grant.owner {
                return Err(TransferError::Unauthorized);
            }
            #[cfg(feature = "test-utils")]
            self.wait_at_open_gate().await;
            let file = match grant.manifest.open(&attachment).await {
                Err(TransferError::Changed) => {
                    // A resource may have moved while another still refers
                    // to the original file. Only retire this exact binding.
                    self.transfers
                        .retire(|g| {
                            g.resource == grant.resource
                                && Arc::ptr_eq(&g.manifest, &grant.manifest)
                        })
                        .await;
                    return Err(TransferError::Changed);
                }
                result => result?,
            };
            grant.check()?;
            if checked_at.elapsed() < LIVE_RECHECK {
                return Ok(AuthorizedOpen {
                    checked_at,
                    attachment,
                    file,
                });
            }
        }
        Err(TransferError::Failed)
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
        let opened = self.authorized_open(&grant).await?;
        Ok(VerifiedTransfer {
            // The body outlives the request; retain the service for live authorization.
            service: self.clone(),
            last_checked: opened.checked_at,
            grant,
            attachment: opened.attachment,
            file: opened.file,
            _permit: permit,
        })
    }
}

impl Transfers {
    pub(super) async fn retire_prepared(&self, id: &DownloadId) {
        let _admission = self.admission.lock().await;
        self.retire(|g| matches!(&g.resource,Resource::Prepared(resource) if resource==id))
            .await;
    }

    async fn admit(
        &self,
        owner: &UserId,
        incoming: &manifest::Generation,
        pool: &sqlx::SqlitePool,
    ) -> Result<(), TransferError> {
        if self.check_capacity(owner, incoming).await.is_err() {
            self.sweep(pool, None).await;
            drop(self.check_capacity(owner, incoming).await?);
        }
        Ok(())
    }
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

    async fn retire(&self, predicate: impl Fn(&Grant) -> bool) {
        let mut grants = self.grants.lock().await;
        Self::retire_locked(&mut grants, predicate);
    }

    fn retire_locked(
        grants: &mut HashMap<TokenHash, Arc<Grant>>,
        mut predicate: impl FnMut(&Grant) -> bool,
    ) {
        grants.retain(|_, grant| {
            if predicate(grant) {
                grant.revoked.cancel();
                return false;
            }
            true
        });
    }

    pub(super) async fn cleanup(&self, pool: &sqlx::SqlitePool) {
        self.sweep(pool, None).await;
    }

    async fn sweep(&self, pool: &sqlx::SqlitePool, scan: Option<&Manifest>) {
        let snapshot: HashSet<_> = self
            .grants
            .lock()
            .await
            .values()
            .filter(|g| scan.is_none_or(|m| std::ptr::eq(m, g.manifest.as_ref())))
            .map(|g| g.session_id.clone())
            .collect();
        if snapshot.is_empty() {
            return;
        }
        let active = session::active_subset(pool, &snapshot).await.ok();
        self.retire(|grant| {
            grant.check().is_err()
                || (snapshot.contains(&grant.session_id)
                    && active
                        .as_ref()
                        .is_some_and(|ids| !ids.contains(&grant.session_id)))
        })
        .await;
    }

    async fn check_capacity(
        &self,
        owner: &UserId,
        incoming: &manifest::Generation,
    ) -> Result<tokio::sync::MutexGuard<'_, HashMap<TokenHash, Arc<Grant>>>, TransferError> {
        let mut grants = self.grants.lock().await;
        Self::retire_locked(&mut grants, |g| g.check().is_err());
        // A retry alias shares the original reservation, including at quota.
        let mut distinct = HashSet::new();
        let owned = grants
            .values()
            .filter(|g| distinct.insert(Arc::as_ptr(g)))
            .filter(|g| &g.owner == owner)
            .count();
        if distinct.len() >= MAX_GRANTS || owned >= self.per_user {
            return Err(TransferError::Busy);
        }
        {
            let mut seen = HashSet::new();
            let blocks: usize = grants
                .values()
                .filter(|g| &g.owner == owner)
                .map(|g| &g.manifest)
                .filter(|m| seen.insert(Arc::as_ptr(m)))
                .map(|m| m.generation.blocks())
                .sum();
            let extra = usize::from(
                !grants
                    .values()
                    .any(|g| &g.owner == owner && &g.manifest.generation == incoming),
            );
            if blocks + extra * incoming.blocks() > self.owner_blocks
                || seen.len() + extra > manifest::MAX_INDEXES / 4
            {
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
        let mut grants = match self
            .check_capacity(&grant.owner, &grant.manifest.generation)
            .await
        {
            Err(TransferError::Busy) => {
                self.sweep(pool, None).await;
                self.check_capacity(&grant.owner, &grant.manifest.generation)
                    .await?
            }
            result => result?,
        };
        if grant.manifest.invalid() {
            return Err(grant.manifest.failure());
        }
        Ok(self.delegate(&mut grants, Arc::new(grant), file_size))
    }

    fn delegate(
        &self,
        grants: &mut HashMap<TokenHash, Arc<Grant>>,
        grant: Arc<Grant>,
        file_size: i64,
    ) -> Ticket {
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
        // Keep the original and the latest retry usable in parallel. Rotating
        // a retry hash never cancels a reader that already opened its body.
        if let Some(original) = grant.original_key.get() {
            grants.retain(|k, g| !Arc::ptr_eq(g, &grant) || k == original);
        } else {
            // The grant and lookup table each own the initial hash.
            let _ = grant.original_key.set(key.clone());
        }
        grants.insert(key, grant);
        ticket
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
        let mut grants = self.grants.lock().await;
        let grant = grants
            .get(&key)
            .filter(|grant| &grant.resource == resource && (!ready || grant.etag.get().is_some()))
            .cloned()
            .ok_or(TransferError::Unauthorized)?;
        if let Err(error) = grant.check() {
            Self::retire_locked(&mut grants, |g| g.check().is_err());
            return Err(error);
        }
        Ok(grant)
    }
}

struct AuthorizedOpen {
    checked_at: Instant,
    attachment: ServedDownload,
    file: std::fs::File,
}

pub struct VerifiedTransfer {
    service: DownloadService,
    last_checked: Instant,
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
            let opened = reader.service.authorized_open(grant).await?;
            reader.last_checked = opened.checked_at;
            reader.file = opened.file;
        }
        grant.check()?;
        if reader.last_checked.elapsed() >= LIVE_RECHECK {
            return Err(TransferError::Failed);
        }
        Ok((reader, bytes))
    }
}
