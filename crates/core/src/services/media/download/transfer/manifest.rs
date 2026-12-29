//! A generation owns one immutable block index. File metadata is a fast
//! invalidation hint; only the block hashes authorize bytes for that generation.

use super::{ServedDownload, TransferError};
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::fs::{File, Metadata};
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};
use tokio::sync::{Mutex, OwnedSemaphorePermit, Semaphore, watch};

const BLOCK: usize = 1024 * 1024;
pub(super) const MAX_INDEXES: usize = 256;
pub(super) const MAX_BLOCKS: usize = 2 * 1024 * 1024; // 64 MiB total, including live readers.
type Hash = [u8; 32];
type ScanParents = (std::sync::Weak<super::Transfers>, sqlx::SqlitePool);

pub(super) fn check_size(size: i64, owner_blocks: usize) -> Result<(), TransferError> {
    let bytes = u64::try_from(size).map_err(|_| TransferError::Changed)?;
    if bytes.div_ceil(BLOCK as u64) > owner_blocks.min(MAX_BLOCKS) as u64 {
        return Err(TransferError::TooLarge);
    }
    Ok(())
}

#[derive(PartialEq, Eq)]
struct Generation {
    path: PathBuf,
    size: u64,
    modified: SystemTime,
    #[cfg(unix)]
    identity: (u64, u64, i64, i64),
    #[cfg(not(unix))]
    created: SystemTime,
}

impl Generation {
    fn new(path: PathBuf, metadata: &Metadata) -> Result<Self, TransferError> {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        if !metadata.is_file() {
            return Err(TransferError::Missing);
        }
        Ok(Self {
            path,
            size: metadata.len(),
            modified: metadata.modified().map_err(|_| TransferError::Failed)?,
            #[cfg(unix)]
            identity: (
                metadata.dev(),
                metadata.ino(),
                metadata.ctime(),
                metadata.ctime_nsec(),
            ),
            #[cfg(not(unix))]
            created: metadata.created().map_err(|_| TransferError::Failed)?,
        })
    }

    fn check(&self, file: &File) -> Result<(), TransferError> {
        let metadata = file.metadata().map_err(|_| TransferError::Missing)?;
        if Self::new(self.path.clone(), &metadata)? != *self {
            return Err(TransferError::Changed);
        }
        Ok(())
    }
}

pub(super) struct Index {
    entries: Arc<Mutex<VecDeque<Arc<Manifest>>>>,
    scans: Arc<Semaphore>,
    budget: Arc<Semaphore>,
    lifetime: Arc<()>,
    #[cfg(any(test, feature = "test-utils"))]
    pub(super) before_io: Arc<dyn Fn() + Send + Sync>,
}

impl Default for Index {
    fn default() -> Self {
        Self {
            entries: Arc::default(),
            scans: Arc::new(Semaphore::new(2)),
            budget: Arc::new(Semaphore::new(MAX_BLOCKS)),
            lifetime: Arc::new(()),
            #[cfg(any(test, feature = "test-utils"))]
            before_io: Arc::new(|| {}),
        }
    }
}

impl Index {
    #[cfg(feature = "test-utils")]
    pub(super) async fn idle(&self) {
        drop(self.scans.acquire_many(2).await);
    }

    #[cfg(feature = "test-utils")]
    pub(super) async fn len(&self) -> usize {
        self.entries.lock().await.len()
    }

    #[cfg(test)]
    async fn lookup(
        &self,
        attachment: &ServedDownload,
    ) -> Result<(Arc<Manifest>, Option<String>), TransferError> {
        self.lookup_for(attachment, None).await
    }

    pub(super) async fn lookup_for(
        &self,
        attachment: &ServedDownload,
        parents: Option<ScanParents>,
    ) -> Result<(Arc<Manifest>, Option<String>), TransferError> {
        let file = tokio::fs::File::open(&attachment.file_path)
            .await
            .map_err(|_| TransferError::Missing)?;
        let metadata = file.metadata().await.map_err(|_| TransferError::Missing)?;
        let generation = Generation::new(attachment.file_path.to_owned(), &metadata)?;
        if generation.size != attachment.file_size as u64 {
            return Err(TransferError::Changed);
        }
        let file = file.into_std().await;
        let mut entries = self.entries.lock().await;
        entries.retain(|entry| !entry.invalid.load(Ordering::Acquire));
        if let Some(entry) = entries.iter().find(|entry| entry.generation == generation) {
            let etag = entry.hashes.borrow().as_ref().map(|c| c.etag.to_owned());
            return Ok((Arc::clone(entry), etag));
        }
        let slot = Arc::clone(&self.scans)
            .try_acquire_owned()
            .map_err(|_| TransferError::Busy)?;
        let count = u32::try_from(generation.size.div_ceil(BLOCK as u64))
            .map_err(|_| TransferError::Busy)?;
        if count as usize > MAX_BLOCKS {
            return Err(TransferError::Busy);
        }
        while entries.len() >= MAX_INDEXES || self.budget.available_permits() < count as usize {
            let Some(i) = entries
                .iter()
                .position(|entry| Arc::strong_count(entry) == 1)
            else {
                return Err(TransferError::Busy);
            };
            entries.remove(i);
        }
        let budget = Arc::clone(&self.budget)
            .try_acquire_many_owned(count)
            .map_err(|_| TransferError::Busy)?;
        let (sender, hashes) = watch::channel(None);
        let entry = Arc::new(Manifest {
            #[cfg(any(test, feature = "test-utils"))]
            before_io: Arc::clone(&self.before_io),
            generation,
            invalid: AtomicBool::new(false),
            hashes,
            _budget: budget,
        });
        entries.push_back(Arc::clone(&entry));
        let scan = Arc::clone(&entry);
        let cache = Arc::clone(&self.entries);
        let lifetime = Arc::downgrade(&self.lifetime);
        tokio::task::spawn_blocking(move || {
            let _slot = slot;
            match scan.build(file, count, lifetime, &cache, parents.as_ref()) {
                Ok(hashes) => {
                    sender.send_replace(Some(hashes));
                }
                Err(_) => {
                    scan.invalid.store(true, Ordering::Release);
                    cache.blocking_lock().retain(|m| !Arc::ptr_eq(m, &scan));
                    if let Some(registry) = parents.and_then(|(weak, _)| weak.upgrade()) {
                        tokio::runtime::Handle::current()
                            .block_on(registry.retire(|g| Arc::ptr_eq(&g.manifest, &scan)));
                    }
                }
            }
            drop(scan);
        });
        Ok((entry, None))
    }
}

pub(super) struct Manifest {
    #[cfg(any(test, feature = "test-utils"))]
    before_io: Arc<dyn Fn() + Send + Sync>,
    generation: Generation,
    invalid: AtomicBool,
    hashes: watch::Receiver<Option<Content>>,
    _budget: OwnedSemaphorePermit,
}

struct Content {
    etag: String,
    blocks: Vec<Hash>,
}

impl Manifest {
    pub(super) fn blocks(&self) -> usize {
        self._budget.num_permits()
    }

    pub(super) fn invalid(&self) -> bool {
        self.invalid.load(Ordering::Acquire)
    }

    pub(super) async fn wait(&self, timeout: Duration) -> Result<Option<String>, TransferError> {
        let mut hashes = self.hashes.clone();
        match tokio::time::timeout(timeout, hashes.wait_for(Option::is_some)).await {
            Ok(Ok(content)) => Ok(content.as_ref().map(|c| c.etag.to_owned())),
            Ok(Err(_)) => Err(TransferError::Changed),
            Err(_) => Ok(None),
        }
    }

    fn build(
        self: &Arc<Self>,
        mut file: File,
        count: u32,
        lifetime: std::sync::Weak<()>,
        cache: &Mutex<VecDeque<Arc<Manifest>>>,
        parents: Option<&ScanParents>,
    ) -> Result<Content, TransferError> {
        let mut checked = std::time::Instant::now();
        #[cfg(any(test, feature = "test-utils"))]
        (self.before_io)();
        let mut hashes = Vec::with_capacity(count as usize);
        let mut digest = Sha256::new();
        let mut buffer = vec![0; BLOCK];
        for i in 0..count {
            // Blocking work cannot be aborted; stop at the next block on shutdown.
            if lifetime.strong_count() == 0 {
                return Err(TransferError::Failed);
            }
            // Only a live cold scan needs to revalidate its owners. No timer
            // runs while the cache is idle or while disk I/O is stalled.
            if let Some((weak, pool)) = parents
                && checked.elapsed() >= super::LIVE_RECHECK
            {
                let registry = weak.upgrade().ok_or(TransferError::Failed)?;
                tokio::runtime::Handle::current().block_on(registry.sweep(pool, Some(self)));
                checked = std::time::Instant::now();
            }
            // Only index + worker remain. Serialize the final interest check
            // with lookup so a concurrent mint cannot adopt an abandoned scan.
            if Arc::strong_count(self) == 2 {
                let mut entries = cache.blocking_lock();
                if Arc::strong_count(self) == 2 {
                    entries.retain(|entry| !Arc::ptr_eq(entry, self));
                    return Err(TransferError::Failed);
                }
            }
            let remaining = self.generation.size - u64::from(i) * BLOCK as u64;
            let bytes = &mut buffer[..remaining.min(BLOCK as u64) as usize];
            file.read_exact(bytes).map_err(|_| TransferError::Changed)?;
            digest.update(&*bytes);
            hashes.push(Sha256::digest(bytes).into());
        }
        self.generation.check(&file)?;
        Ok(Content {
            etag: format!("\"{:x}\"", digest.finalize()),
            blocks: hashes,
        })
    }

    pub(super) async fn open(&self, attachment: &ServedDownload) -> Result<File, TransferError> {
        let file = tokio::fs::File::open(&attachment.file_path)
            .await
            .map_err(|_| TransferError::Missing)?;
        let metadata = file.metadata().await.map_err(|_| TransferError::Missing)?;
        if self.invalid.load(Ordering::Acquire)
            || Generation::new(attachment.file_path.to_owned(), &metadata)? != self.generation
            || attachment.file_size as u64 != self.generation.size
        {
            return Err(TransferError::Changed);
        }
        Ok(file.into_std().await)
    }

    pub(super) fn read(&self, file: &mut File, offset: u64) -> Result<Vec<u8>, TransferError> {
        #[cfg(any(test, feature = "test-utils"))]
        (self.before_io)();
        let index = offset / BLOCK as u64;
        let expected = self
            .hashes
            .borrow()
            .as_ref()
            .and_then(|v| v.blocks.get(index as usize))
            .copied()
            .ok_or(TransferError::Changed)?;
        let start = index * BLOCK as u64;
        let mut bytes = vec![0; (self.generation.size - start).min(BLOCK as u64) as usize];
        file.seek(SeekFrom::Start(start))
            .map_err(|_| TransferError::Failed)?;
        if file.read_exact(&mut bytes).is_err() || Hash::from(Sha256::digest(&bytes)) != expected {
            self.invalid.store(true, Ordering::Release);
            return Err(TransferError::Changed);
        }
        bytes.drain(..(offset - start) as usize);
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn attachment(path: PathBuf) -> ServedDownload {
        ServedDownload {
            file_size: path.metadata().unwrap().len() as i64,
            file_path: path,
            filename: "source".into(),
            content_type: "video/mp4",
        }
    }

    #[tokio::test]
    async fn concurrent_cold_mints_share_one_index_and_capacity_is_hard_bounded() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("first");
        std::fs::write(&path, vec![7; BLOCK + 1]).unwrap();
        let first = attachment(path);
        let index = Index::default();
        let (a, b) = tokio::join!(index.lookup(&first), index.lookup(&first));
        let (a, b) = (a.unwrap().0, b.unwrap().0);
        assert!(Arc::ptr_eq(&a, &b));
        assert_eq!(index.budget.available_permits(), MAX_BLOCKS - 2);
        let etag = a.wait(Duration::from_secs(10)).await.unwrap().unwrap();
        let slots = index.scans.acquire_many(2).await.unwrap();
        assert_eq!(index.lookup(&first).await.unwrap().1, Some(etag));
        let second = dir.path().join("second");
        std::fs::write(&second, "unrelated").unwrap();
        assert!(matches!(
            index.lookup(&attachment(second)).await,
            Err(TransferError::Busy)
        ));
        drop(slots);
        let changed = dir.path().join("new");
        std::fs::write(&changed, vec![8; BLOCK + 1]).unwrap();
        std::fs::rename(changed, &first.file_path).unwrap();
        assert!(matches!(a.open(&first).await, Err(TransferError::Changed)));
        assert!(!Arc::ptr_eq(&index.lookup(&first).await.unwrap().0, &a));
    }

    #[tokio::test]
    async fn owner_budget_counts_distinct_generations_and_releases_failed_scans() {
        use super::super::{Grant, Resource, Transfers};
        use crate::{ItemId, SessionId, UserId};
        use mariner_db::TokenHash;
        use tokio_util::sync::CancellationToken;

        let db = crate::test_support::test_db().await;
        let registry = Arc::new(Transfers {
            owner_blocks: 1,
            ..Transfers::default()
        });
        let first = tempfile::NamedTempFile::new().unwrap();
        let second = tempfile::NamedTempFile::new().unwrap();
        let owner = UserId::new();
        let other = UserId::new();
        let grant = async |file: &tempfile::NamedTempFile, user: &UserId| {
            file.as_file().set_len(1).unwrap();
            let (manifest, _) = registry
                .index
                .lookup(&attachment(file.path().to_owned()))
                .await
                .unwrap();
            manifest
                .wait(Duration::from_secs(5))
                .await
                .unwrap()
                .unwrap();
            Grant {
                session: TokenHash::from_raw("session"),
                session_id: SessionId::new(),
                owner: user.clone(),
                resource: Resource::Original(ItemId::new()),
                manifest,
                etag: Default::default(),
                revoked: CancellationToken::new(),
                expires_at: super::super::DownloadService::now() + 60,
            }
        };
        let a = grant(&first, &owner).await;
        let b = grant(&second, &owner).await;
        registry.insert(a.clone(), 1, &db.pool).await.unwrap();
        registry.insert(a.clone(), 1, &db.pool).await.unwrap();
        assert!(matches!(
            registry.check_capacity(&owner, Some(&b.manifest)).await,
            Err(TransferError::Busy)
        ));
        registry
            .insert(
                Grant {
                    owner: other,
                    ..b.clone()
                },
                1,
                &db.pool,
            )
            .await
            .unwrap();
        a.manifest.invalid.store(true, Ordering::Release);
        registry.insert(b, 1, &db.pool).await.unwrap();
        assert_eq!(registry.grants.lock().await.len(), 2);
    }

    #[tokio::test]
    async fn only_the_last_revocation_abandons_a_shared_scan() {
        use super::super::{DownloadService, Grant, Resource};
        use crate::{ItemId, SessionId, UserId};
        use mariner_db::TokenHash;
        use tokio_util::sync::CancellationToken;

        let db = crate::test_support::test_db().await;
        for keep_second in [true, false] {
            let mut service = DownloadService::new(db.pool.clone(), PathBuf::new(), 60);
            let (release, rx) = std::sync::mpsc::channel::<()>();
            let rx = std::sync::Mutex::new(rx);
            let index = &mut Arc::get_mut(&mut service.transfers).unwrap().index;
            index.before_io = Arc::new(move || {
                rx.lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(10))
                    .unwrap();
            });
            let file = tempfile::NamedTempFile::new().unwrap();
            file.as_file().set_len(BLOCK as u64 + 1).unwrap();
            let source = attachment(file.path().to_owned());
            let resource = Resource::Original(ItemId::new());
            let sessions = [SessionId::new(), SessionId::new()];
            for id in &sessions {
                let (manifest, etag) = service.transfers.index.lookup(&source).await.unwrap();
                assert!(etag.is_none());
                let grant = Grant {
                    session: TokenHash::from_raw(id.as_str()),
                    session_id: id.clone(),
                    owner: UserId::new(),
                    resource: resource.clone(),
                    manifest,
                    etag: Default::default(),
                    revoked: CancellationToken::new(),
                    expires_at: DownloadService::now() + 60,
                };
                service
                    .transfers
                    .insert(grant, source.file_size, &db.pool)
                    .await
                    .unwrap();
            }
            service.revoke_tickets(&sessions[0], &resource).await;
            if !keep_second {
                service.revoke_tickets(&sessions[1], &resource).await;
            }
            release.send(()).unwrap();
            let index = &service.transfers.index;
            let _idle = index.scans.acquire_many(2).await.unwrap();
            if keep_second {
                assert!(index.lookup(&source).await.unwrap().1.is_some());
            } else {
                assert!(index.entries.lock().await.is_empty());
                assert_eq!(index.budget.available_permits(), MAX_BLOCKS);
            }
        }
    }

    #[tokio::test]
    async fn pending_wait_disconnect_revocation_and_expiry_release_capacity() {
        use super::super::{DownloadService, Grant, Resource};
        use crate::{ItemId, SessionId, UserId};
        use mariner_db::TokenHash;
        use tokio_util::sync::CancellationToken;

        let db = crate::test_support::test_db().await;
        let service = DownloadService::new(db.pool.clone(), PathBuf::new(), 60);
        let file = tempfile::NamedTempFile::new().unwrap();
        // Hold the sender open to model a slow disk without wall-clock sleeps.
        let (_sender, hashes) = watch::channel(None);
        let manifest = Arc::new(Manifest {
            before_io: Arc::new(|| {}),
            generation: Generation::new(file.path().to_owned(), &file.path().metadata().unwrap())
                .unwrap(),
            invalid: AtomicBool::new(false),
            hashes,
            _budget: Arc::new(Semaphore::new(1)).try_acquire_owned().unwrap(),
        });
        assert!(manifest.wait(Duration::ZERO).await.unwrap().is_none());
        let resource = Resource::Original(ItemId::new());
        let grant = Grant {
            session: TokenHash::from_raw("parent"),
            session_id: SessionId::new(),
            owner: UserId::new(),
            resource: resource.clone(),
            manifest,
            etag: Default::default(),
            revoked: CancellationToken::new(),
            expires_at: DownloadService::now() + 60,
        };
        let token = service
            .transfers
            .insert(grant.clone(), 0, &db.pool)
            .await
            .unwrap()
            .token;
        let pending = || Box::pin(service.await_ticket(&token, &resource));
        let slots = service.transfers.waiters.available_permits();
        let mut disconnected = pending();
        assert!(futures_util::poll!(&mut disconnected).is_pending());
        assert_eq!(service.transfers.waiters.available_permits(), slots - 1);
        drop(disconnected);
        assert_eq!(service.transfers.waiters.available_permits(), slots);
        let mut waiting = pending();
        assert!(futures_util::poll!(&mut waiting).is_pending());
        service.revoke_tickets(&grant.session_id, &resource).await;
        assert!(matches!(waiting.await, Err(TransferError::Unauthorized)));
        let expired = Grant {
            expires_at: DownloadService::now(),
            etag: std::sync::OnceLock::from(String::from("\"old\"")),
            ..grant
        };
        let token = service
            .transfers
            .insert(expired, 0, &db.pool)
            .await
            .unwrap()
            .token;
        assert!(matches!(
            service.open_transfer(&token, &resource).await,
            Err(TransferError::Unauthorized)
        ));
    }
}
