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
pub(super) struct Generation {
    path: PathBuf,
    size: u64,
    modified: SystemTime,
    #[cfg(unix)]
    identity: (u64, u64, i64, i64),
    #[cfg(not(unix))]
    created: SystemTime,
}

impl Generation {
    pub(super) async fn open_source(
        attachment: &ServedDownload,
    ) -> Result<(Self, File), TransferError> {
        let file = tokio::fs::File::open(&attachment.file_path)
            .await
            .map_err(|_| TransferError::Missing)?;
        let metadata = file.metadata().await.map_err(|_| TransferError::Missing)?;
        let generation = Self::new(attachment.file_path.to_owned(), &metadata)?;
        if generation.size != attachment.file_size as u64 {
            return Err(TransferError::Changed);
        }
        Ok((generation, file.into_std().await))
    }

    pub(super) fn blocks(&self) -> usize {
        self.size.div_ceil(BLOCK as u64) as usize
    }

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
        self.check_metadata(&metadata)
    }

    pub(super) async fn check_path(&self) -> Result<(), TransferError> {
        let metadata = tokio::fs::metadata(&self.path)
            .await
            .map_err(|_| TransferError::Missing)?;
        self.check_metadata(&metadata)
    }

    fn check_metadata(&self, metadata: &Metadata) -> Result<(), TransferError> {
        if Self::new(self.path.clone(), metadata)? != *self {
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
        self.lookup_for(Generation::open_source(attachment).await?, None)
            .await
    }

    pub(super) async fn lookup_for(
        &self,
        source: (Generation, File),
        parents: Option<ScanParents>,
    ) -> Result<(Arc<Manifest>, Option<String>), TransferError> {
        let (generation, file) = source;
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
            scan_error: Default::default(),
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
                Err(error) => {
                    let _ = scan.scan_error.set(error);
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
    pub(super) generation: Generation,
    invalid: AtomicBool,
    scan_error: std::sync::OnceLock<TransferError>,
    hashes: watch::Receiver<Option<Content>>,
    _budget: OwnedSemaphorePermit,
}

struct Content {
    etag: String,
    blocks: Vec<Hash>,
}

impl Manifest {
    pub(super) fn failure(&self) -> TransferError {
        match self.scan_error.get() {
            Some(TransferError::Missing) => TransferError::Missing,
            Some(TransferError::Changed) | None => TransferError::Changed,
            _ => TransferError::Failed,
        }
    }

    pub(super) fn invalid(&self) -> bool {
        self.invalid.load(Ordering::Acquire)
    }

    pub(super) async fn wait(&self, timeout: Duration) -> Result<Option<String>, TransferError> {
        let mut hashes = self.hashes.clone();
        match tokio::time::timeout(timeout, hashes.wait_for(Option::is_some)).await {
            Ok(Ok(content)) => Ok(content.as_ref().map(|c| c.etag.to_owned())),
            Ok(Err(_)) => Err(self.failure()),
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
            file.read_exact(bytes).map_err(|error| {
                if error.kind() == std::io::ErrorKind::UnexpectedEof {
                    TransferError::Changed
                } else {
                    TransferError::Failed
                }
            })?;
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
mod tests;
