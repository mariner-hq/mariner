//! Ephemeral derivatives. Only a fresh resolution of the original can reach
//! the cache, and replacing bytes at the same path invalidates the key.

use super::{ImageResolution, ImageService, MAX_IMAGE_BYTES};
use image::{DynamicImage, ImageDecoder, ImageReader, Limits, codecs::jpeg::JpegEncoder};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, VecDeque};
use std::io::{Cursor, Read};
use std::sync::{Arc, Mutex, Weak};
use tokio::sync::Semaphore;

const MAX_PIXELS: u64 = 10_000_000;
const MAX_DECODE_BYTES: u64 = 40_000_000;
const MAX_ENTRIES: usize = 128;
const MAX_ENTRY_BYTES: usize = 256 * 1024;

type Bounds = (u32, u32);
type Key = ([u8; 32], Bounds);
type Entries = Mutex<VecDeque<(Key, Box<[u8]>)>>;
type Flights = Mutex<HashMap<(String, String), Weak<tokio::sync::Mutex<()>>>>;

pub(super) struct Thumbnails {
    admission: Semaphore,
    flights: Flights,
    workers: Arc<Semaphore>,
    entries: Arc<Entries>,
}

impl Default for Thumbnails {
    fn default() -> Self {
        Self {
            admission: Semaphore::new(32),
            flights: Mutex::default(),
            workers: Arc::new(Semaphore::new(2)),
            entries: Arc::default(),
        }
    }
}

impl ImageService {
    /// Admit before origin resolution. A concurrent request for this subject
    /// resolves again after the first fill, so a changed selection wins.
    pub async fn thumbnail_slot(
        &self,
        id: &str,
        kind: &str,
    ) -> Result<ThumbnailSlot<'_>, ThumbnailBusy> {
        let admission = self
            .thumbnails
            .admission
            .try_acquire()
            .map_err(|_| ThumbnailBusy)?;
        let flight = {
            let mut flights = self.thumbnails.flights.lock().map_err(|_| ThumbnailBusy)?;
            flights.retain(|_, slot| slot.strong_count() > 0);
            let slot = flights.entry((id.to_owned(), kind.to_owned())).or_default();
            slot.upgrade().unwrap_or_else(|| {
                let lock = Arc::new(tokio::sync::Mutex::new(()));
                *slot = Arc::downgrade(&lock);
                lock
            })
        };
        Ok(ThumbnailSlot {
            _admission: admission,
            _flight: flight.lock_owned().await,
        })
    }

    /// Returns JPEG bytes, `None` for unavailable artwork, or a busy error.
    /// Never follow a fallback URL or pass original bytes through.
    pub async fn thumbnail(
        &self,
        source: ImageResolution,
        kind: &str,
    ) -> Result<Option<Vec<u8>>, ThumbnailBusy> {
        let ImageResolution::Cached(file) = source else {
            return Ok(None);
        };
        let bounds = match kind {
            "poster" => (320, 480),
            "headshot" => (192, 288),
            "still" | "backdrop" => (640, 360),
            _ => return Ok(None),
        };
        self.thumbnails
            .run(move |entries| {
                let mut input = Vec::new();
                std::fs::File::open(file.path)
                    .ok()?
                    .take(MAX_IMAGE_BYTES + 1)
                    .read_to_end(&mut input)
                    .ok()?;
                if input.len() as u64 > MAX_IMAGE_BYTES {
                    return None;
                }
                let key = (Sha256::digest(&input).into(), bounds);
                if let Some((_, bytes)) = entries.lock().ok()?.iter().find(|(k, _)| *k == key) {
                    return Some(bytes.to_vec());
                }
                let bytes = render(&input, bounds)?;
                if bytes.len() <= MAX_ENTRY_BYTES {
                    let mut cache = entries.lock().ok()?;
                    if cache.len() == MAX_ENTRIES {
                        cache.pop_front();
                    }
                    cache.push_back((key, bytes.as_slice().into()));
                }
                Some(bytes)
            })
            .await
    }
}

#[must_use = "hold the slot through resolution and rendering"]
pub struct ThumbnailSlot<'a> {
    _admission: tokio::sync::SemaphorePermit<'a>,
    _flight: tokio::sync::OwnedMutexGuard<()>,
}

#[derive(Debug, thiserror::Error)]
#[error("thumbnail workers unavailable")]
pub struct ThumbnailBusy;

impl Thumbnails {
    async fn run<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Entries) -> T + Send + 'static,
    ) -> Result<T, ThumbnailBusy> {
        let permit = Arc::clone(&self.workers)
            .acquire_owned()
            .await
            .map_err(|_| ThumbnailBusy)?;
        let entries = Arc::clone(&self.entries);
        tokio::task::spawn_blocking(move || {
            // A disconnected request must not release a running worker's slot.
            let _permit = permit;
            work(&entries)
        })
        .await
        .map_err(|_| ThumbnailBusy)
    }
}

fn render(input: &[u8], (width, height): Bounds) -> Option<Vec<u8>> {
    let mut limits = Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(MAX_DECODE_BYTES);
    let mut reader = ImageReader::new(Cursor::new(input))
        .with_guessed_format()
        .ok()?;
    reader.limits(limits);
    let mut decoder = reader.into_decoder().ok()?;
    let (w, h) = decoder.dimensions();
    if w == 0
        || h == 0
        || u64::from(w) * u64::from(h) > MAX_PIXELS
        || decoder.total_bytes() > MAX_DECODE_BYTES
    {
        return None;
    }
    let orientation = decoder.orientation().ok()?;
    let mut image = DynamicImage::from_decoder(decoder).ok()?;
    image.apply_orientation(orientation);
    // Composite against black before sampling, so transparent pixels never
    // expose hidden RGB values in the opaque result.
    if image.color().has_alpha() {
        let mut pixels = image.into_rgba8();
        for pixel in pixels.pixels_mut() {
            let alpha = u16::from(pixel[3]);
            for channel in &mut pixel.0[..3] {
                *channel = (u16::from(*channel) * alpha / 255) as u8;
            }
        }
        image = DynamicImage::ImageRgba8(pixels);
    }
    let small = image.thumbnail(width.min(image.width()), height.min(image.height()));
    let mut bytes = Vec::new();
    JpegEncoder::new_with_quality(&mut bytes, 82)
        .encode_image(&small.into_rgb8())
        .ok()?;
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::CachedImage;
    use std::time::Duration;

    #[tokio::test]
    async fn thumbnail_admission_serializes_same_art_and_recovers_capacity() {
        let service = ImageService::new_for_test(
            sqlx::SqlitePool::connect_lazy("sqlite::memory:").unwrap(),
            Default::default(),
            true,
        );
        let first = service.thumbnail_slot("a", "poster").await.unwrap();
        let next = service.thumbnail_slot("a", "poster");
        tokio::pin!(next);
        tokio::select! {
            biased;
            _ = &mut next => panic!("duplicate origin fill admitted"),
            () = std::future::ready(()) => {}
        }
        let rest = service.thumbnails.admission.try_acquire_many(30).unwrap();
        assert!(service.thumbnail_slot("b", "poster").await.is_err());
        drop(first);
        drop(next.await.unwrap());
        drop(rest);
        assert_eq!(service.thumbnails.admission.available_permits(), 32);
    }

    #[tokio::test]
    async fn cached_thumbnail_tracks_source_and_requested_kind() {
        let dir = tempfile::tempdir().unwrap();
        let service = ImageService::new_for_test(
            sqlx::SqlitePool::connect_lazy("sqlite::memory:").unwrap(),
            dir.path().into(),
            true,
        );
        let path = dir.path().join("art");
        let source = || {
            ImageResolution::Cached(CachedImage {
                path: path.clone(),
                content_type: "image/jpeg".into(),
            })
        };
        for (w, h) in [(1280, 720), (16, 9)] {
            let mut input = Vec::new();
            JpegEncoder::new(&mut input)
                .encode_image(&image::RgbImage::new(w, h))
                .unwrap();
            tokio::fs::write(&path, input).await.unwrap();
            for (kind, max_w, max_h) in [
                ("headshot", 192, 108),
                ("still", 640, 360),
                ("backdrop", 640, 360),
            ] {
                let bytes = service.thumbnail(source(), kind).await.unwrap().unwrap();
                let thumb = image::load_from_memory(&bytes).unwrap();
                assert_eq!(
                    (thumb.width(), thumb.height()),
                    (w.min(max_w), h.min(max_h))
                );
            }
        }
        tokio::fs::write(&path, b"broken").await.unwrap();
        assert!(
            service
                .thumbnail(source(), "still")
                .await
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn oversized_header_is_rejected() {
        let mut bytes = Vec::new();
        JpegEncoder::new(&mut bytes)
            .encode_image(&image::RgbImage::new(8193, 1))
            .unwrap();
        assert!(render(&bytes, (320, 480)).is_none());
    }

    #[tokio::test]
    async fn two_blocking_workers_leave_the_runtime_free_and_limit_admission() {
        let pool = Thumbnails::default();
        let (ready, mut started) = tokio::sync::mpsc::unbounded_channel();
        let worker = || {
            let ready = ready.clone();
            let (release, wait) = std::sync::mpsc::channel();
            (
                release,
                pool.run(move |_| {
                    ready.send(()).unwrap();
                    wait.recv_timeout(Duration::from_secs(3)).unwrap();
                }),
            )
        };
        let (a, first) = worker();
        let (b, second) = worker();
        let instant = async {
            started.recv().await.unwrap();
            started.recv().await.unwrap();
            assert_eq!(pool.workers.available_permits(), 0);
            assert!(pool.workers.try_acquire().is_err());
            a.send(()).unwrap();
            b.send(()).unwrap();
        };
        let (one, two, ()) = tokio::join!(first, second, instant);
        one.unwrap();
        two.unwrap();
    }
}
