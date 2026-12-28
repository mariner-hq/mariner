//! Short-lived delegation for a single attachment. Neither the session nor
//! the transfer bearer is retained in plaintext. Restart drops all grants.

mod manifest;

use super::{DownloadActor, DownloadService, DownloadServiceError, ServedDownload};
use crate::services::ValidatedSession;
use crate::{ContentRestriction, DownloadId, ItemId, SessionId, UserId};
use manifest::{Index, Manifest};
use mariner_db::{TokenHash, models::session};
use std::collections::HashMap;
use std::sync::Arc;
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
    etag: Option<String>,
    expires_at: i64,
}

pub(super) struct Transfers {
    grants: Mutex<HashMap<TokenHash, Arc<Grant>>>,
    index: Index,
    readers: Arc<Semaphore>,
    waiters: Semaphore,
}

impl Default for Transfers {
    fn default() -> Self {
        Self {
            grants: Mutex::default(),
            index: Index::default(),
            readers: Arc::new(Semaphore::new(32)),
            waiters: Semaphore::new(64),
        }
    }
}

impl DownloadService {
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
        drop(self.transfers.check_capacity(&viewer.user.id).await?);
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
                    etag,
                    expires_at: Self::now() + LIFETIME,
                },
                attachment.file_size,
                None,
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
        let remaining = (grant.expires_at - Self::now()).clamp(0, 240) as u64;
        let etag = tokio::select! {
            biased;
            _ = grant.revoked.cancelled() => return Err(TransferError::Unauthorized),
            result = grant.manifest.wait(Duration::from_secs(remaining)) => result?,
        };
        // Never delegate from the pre-wait authorization snapshot.
        let (viewer, attachment) = self.resolve_transfer(&grant.session, resource).await?;
        if viewer.session_id != grant.session_id || viewer.user.id != grant.owner {
            return Err(TransferError::Unauthorized);
        }
        grant.manifest.open(&attachment).await?;
        if etag.is_none() {
            self.transfers.find(token, resource, false).await?;
            return Ok(Ticket {
                token: token.to_owned(),
                etag,
                file_size: attachment.file_size,
                expires_at: grant.expires_at,
            });
        }
        self.transfers
            .insert(
                Grant {
                    etag,
                    ..(*grant).clone()
                },
                attachment.file_size,
                Some(token),
            )
            .await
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
        Ok(VerifiedTransfer {
            grant,
            attachment,
            file,
            _permit: permit,
        })
    }
}

impl Transfers {
    async fn check_capacity(
        &self,
        owner: &UserId,
    ) -> Result<tokio::sync::MutexGuard<'_, HashMap<TokenHash, Arc<Grant>>>, TransferError> {
        let mut grants = self.grants.lock().await;
        let now = DownloadService::now();
        grants.retain(|_, grant| grant.expires_at > now);
        if grants.len() >= MAX_GRANTS
            || grants.values().filter(|g| &g.owner == owner).count() >= PER_USER
        {
            return Err(TransferError::Busy);
        }
        Ok(grants)
    }

    async fn insert(
        &self,
        grant: Grant,
        file_size: i64,
        parent: Option<&str>,
    ) -> Result<Ticket, TransferError> {
        let mut grants = self.check_capacity(&grant.owner).await?;
        if parent.is_some_and(|token| !grants.contains_key(&TokenHash::from_raw(token))) {
            return Err(TransferError::Unauthorized);
        }
        let ticket = Ticket {
            token: uuid::Uuid::new_v4().to_string(),
            etag: grant.etag.to_owned(),
            file_size,
            expires_at: grant.expires_at,
        };
        grants.insert(TokenHash::from_raw(&ticket.token), Arc::new(grant));
        Ok(ticket)
    }

    async fn find(
        &self,
        token: &str,
        resource: &Resource,
        ready: bool,
    ) -> Result<Arc<Grant>, TransferError> {
        self.grants
            .lock()
            .await
            .get(&TokenHash::from_raw(token))
            .filter(|grant| {
                grant.expires_at > DownloadService::now()
                    && &grant.resource == resource
                    && grant.etag.is_some() == ready
            })
            .cloned()
            .ok_or(TransferError::Unauthorized)
    }
}

pub struct VerifiedTransfer {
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
        self.grant.etag.as_deref().unwrap_or_default()
    }

    /// Buffer and authenticate a complete aligned block before yielding any
    /// slice of it. A concurrent rewrite terminates the stream, never splices.
    pub async fn read_block(mut self, offset: u64) -> Result<(Self, Vec<u8>), TransferError> {
        tokio::task::spawn_blocking(move || {
            let bytes = self.grant.manifest.read(&mut self.file, offset)?;
            Ok((self, bytes))
        })
        .await
        .map_err(|_| TransferError::Failed)?
    }
}
