//! Ephemeral delegation for native players. Only the authenticated control
//! plane can extend a lease. Closing its watch channel revokes every reader.
use crate::services::{
    StreamError, StreamMetadata, StreamService, TranscodeProfile, TranscodeService,
};
use crate::{ContentRestriction, ItemId, PlaybackGrantId, SessionId, UserId};
use mariner_db::{TokenHash, models::session};
use std::{
    collections::{BTreeSet, HashMap},
    sync::Arc,
    time::Duration,
};
use tokio::{
    sync::{Mutex, watch},
    time::Instant,
};
use uuid::Uuid;

const CAPACITY: usize = 4096;
const RETRY_SECONDS: u64 = 60;

fn lifetime(interval: u64) -> Result<u64, GrantError> {
    let (min, max) = mariner_media::config::GRANT_RENEWAL_BOUNDS;
    if !(min..=max).contains(&interval) {
        return Err(GrantError::InvalidInterval);
    }
    Ok(interval + RETRY_SECONDS)
}

#[derive(Debug, thiserror::Error)]
pub enum GrantError {
    #[error("invalid playback anchor")]
    InvalidAnchor,
    #[error("invalid playback grant renewal interval")]
    InvalidInterval,
    #[error("invalid playback grant or session")]
    Unauthorized,
    #[error("native delivery unavailable; use authenticated HLS")]
    Unsupported,
    #[error("playback grant capacity reached")]
    Busy,
    #[error(transparent)]
    Stream(#[from] StreamError),
    #[error("session lookup failed")]
    Lookup(#[from] mariner_db::models::error::ModelError),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Delivery {
    Direct,
    Remux,
}

impl Delivery {
    pub fn anchor(self, seconds: Option<f64>) -> Result<f64, GrantError> {
        StreamService::normalize_anchor(seconds)
            .filter(|value| self == Self::Remux || *value == 0.0)
            .ok_or(GrantError::InvalidAnchor)
    }
}

pub struct GrantRequest<'a> {
    pub session: SessionId,
    pub bearer: &'a str,
    pub item: ItemId,
    pub mode: Delivery,
    pub profile: TranscodeProfile,
    pub start_seconds: Option<f64>,
    pub interval: u64,
}

struct Scope {
    started: std::sync::atomic::AtomicBool,
    initial_anchor: f64,
    parent: TokenHash,
    session: SessionId,
    item: ItemId,
    mode: Delivery,
    profile: TranscodeProfile,
}

struct Entry {
    secret: TokenHash,
    scope: Arc<Scope>,
    deadline: watch::Sender<Instant>,
}

#[derive(Default)]
struct Registry {
    grants: HashMap<PlaybackGrantId, Entry>,
    credentials: HashMap<TokenHash, PlaybackGrantId>,
    expiry: BTreeSet<(Instant, PlaybackGrantId)>,
}

impl Registry {
    fn remove(&mut self, id: &PlaybackGrantId) {
        if let Some(entry) = self.grants.remove(id) {
            self.credentials.remove(&entry.secret);
            self.expiry.remove(&(*entry.deadline.borrow(), id.clone()));
        }
    }

    fn issue(&mut self, scope: Arc<Scope>, interval: u64) -> Result<IssuedGrant, GrantError> {
        let now = Instant::now();
        while let Some((_, id)) = self.expiry.first().filter(|(end, _)| *end <= now) {
            self.remove(&id.clone());
        }
        if self.grants.len() >= CAPACITY {
            return Err(GrantError::Busy);
        }
        let secret = Uuid::new_v4().to_string();
        let digest = TokenHash::from_raw(&secret);
        let id = PlaybackGrantId::new();
        let expires_in = lifetime(interval)?;
        let end = now + Duration::from_secs(expires_in);
        let (deadline, _) = watch::channel(end);
        // The credential index and the management record each own the digest.
        self.credentials.insert(digest.clone(), id.clone());
        self.expiry.insert((end, id.clone()));
        let start_seconds = scope.initial_anchor;
        self.grants.insert(
            id.clone(),
            Entry {
                secret: digest,
                scope,
                deadline,
            },
        );
        Ok(IssuedGrant {
            start_seconds,
            id,
            secret,
            expires_in,
        })
    }

    fn active(&self, id: &PlaybackGrantId) -> Result<&Entry, GrantError> {
        self.grants
            .get(id)
            .filter(|e| *e.deadline.borrow() > Instant::now())
            .ok_or(GrantError::Unauthorized)
    }

    fn renew(
        &mut self,
        id: &PlaybackGrantId,
        scope: &Arc<Scope>,
        interval: u64,
    ) -> Result<u64, GrantError> {
        // A concurrent DELETE or expiry during the database read wins.
        let entry = self.active(id)?;
        if !Arc::ptr_eq(scope, &entry.scope) {
            return Err(GrantError::Unauthorized);
        }
        let expires_in = lifetime(interval)?;
        let end = Instant::now() + Duration::from_secs(expires_in);
        let old = entry.deadline.send_replace(end);
        self.expiry.remove(&(old, id.clone()));
        self.expiry.insert((end, id.clone()));
        Ok(expires_in)
    }
}

#[derive(Clone)]
pub struct PlaybackGrants {
    entries: Arc<Mutex<Registry>>,
    stream: StreamService,
}

pub struct IssuedGrant {
    pub start_seconds: f64,
    pub id: PlaybackGrantId,
    pub secret: String,
    pub expires_in: u64,
}

pub struct Reader {
    scope: Arc<Scope>,
    deadline: watch::Receiver<Instant>,
    stream: StreamService,
}

impl Scope {
    async fn authorize(
        &self,
        stream: &StreamService,
    ) -> Result<(UserId, StreamMetadata), GrantError> {
        let row = session::find_valid_by_hash(&stream.pool(), &self.parent)
            .await?
            .filter(|row| row.session_id == self.session)
            .ok_or(GrantError::Unauthorized)?;
        let restriction = ContentRestriction::for_session(
            row.is_admin,
            row.max_content_rating.as_deref(),
            row.pin_override_active,
        );
        let mut meta = stream
            .resolve_metadata(
                self.item.clone(),
                restriction.as_ref(),
                Some((&row.id, row.is_admin)),
            )
            .await?;
        StreamService::select_audio(
            &stream.pool(),
            &self.item,
            std::path::Path::new(&meta.file_path),
            &mut meta.tech_info,
            self.profile.audio_index,
        )
        .await?;
        let probe = meta.tech_info.as_ref();
        let supported = match self.mode {
            Delivery::Direct => TranscodeService::can_direct_play(probe, &self.profile),
            Delivery::Remux => TranscodeService::can_remux(probe, &self.profile),
        };
        if !supported || probe.is_none() {
            return Err(GrantError::Unsupported);
        }
        Ok((row.id, meta))
    }
}

impl PlaybackGrants {
    pub fn new(stream: StreamService) -> Self {
        Self {
            entries: Arc::default(),
            stream,
        }
    }

    pub async fn issue(&self, request: GrantRequest<'_>) -> Result<IssuedGrant, GrantError> {
        let GrantRequest {
            session,
            bearer,
            item,
            mode,
            profile,
            start_seconds,
            interval,
        } = request;
        let initial_anchor = mode.anchor(start_seconds)?;
        // Bound stored capability strings as well as the number of entries.
        if [&profile.container]
            .into_iter()
            .chain(profile.audio_codec.iter())
            .chain(profile.video_codec.iter())
            .any(|value| value.is_empty() || value.len() > 64)
            || profile.video_codec.is_none()
        {
            return Err(GrantError::Unsupported);
        }
        let scope = Arc::new(Scope {
            started: Default::default(),
            initial_anchor,
            session,
            parent: TokenHash::from_raw(bearer),
            item,
            mode,
            profile,
        });
        scope.authorize(&self.stream).await?;
        self.entries.lock().await.issue(scope, interval)
    }

    pub async fn renew(
        &self,
        id: &PlaybackGrantId,
        session: &SessionId,
        interval: u64,
    ) -> Result<u64, GrantError> {
        let scope = {
            let entries = self.entries.lock().await;
            let entry = entries.active(id)?;
            if &entry.scope.session != session {
                return Err(GrantError::Unauthorized);
            }
            Arc::clone(&entry.scope)
        };
        scope.authorize(&self.stream).await?;
        self.entries.lock().await.renew(id, &scope, interval)
    }

    pub async fn revoke(&self, id: &PlaybackGrantId, session: &SessionId) {
        let mut entries = self.entries.lock().await;
        if entries
            .grants
            .get(id)
            .is_some_and(|e| &e.scope.session == session)
        {
            entries.remove(id);
        }
    }

    pub async fn open(&self, secret: &str, item: &ItemId) -> Result<Reader, GrantError> {
        let hash = TokenHash::from_raw(secret);
        let entries = self.entries.lock().await;
        let id = entries
            .credentials
            .get(&hash)
            .ok_or(GrantError::Unauthorized)?;
        let entry = entries.active(id)?;
        if &entry.scope.item != item {
            return Err(GrantError::Unauthorized);
        }
        Ok(Reader {
            scope: Arc::clone(&entry.scope),
            deadline: entry.deadline.subscribe(),
            stream: self.stream.clone(),
        })
    }
}

impl Reader {
    /// All ranges and renewals share this grant's single start.
    pub fn claim_start(&self) -> bool {
        !self
            .scope
            .started
            .swap(true, std::sync::atomic::Ordering::Relaxed)
    }
    pub fn mode(&self) -> Delivery {
        self.scope.mode
    }
    pub fn profile(&self) -> &TranscodeProfile {
        &self.scope.profile
    }

    pub async fn authorize(&self) -> Result<(UserId, StreamMetadata), GrantError> {
        let result = self.scope.authorize(&self.stream).await?;
        if self.deadline.has_changed().is_err() || *self.deadline.borrow() <= Instant::now() {
            return Err(GrantError::Unauthorized);
        }
        Ok(result)
    }

    /// Also wakes an idle response waiting for more bytes from a growing remux.
    pub fn closed(&self) -> impl Future<Output = ()> + Send + 'static + use<> {
        let mut rx = self.deadline.clone();
        async move {
            loop {
                let end = *rx.borrow_and_update();
                if end <= Instant::now()
                    || tokio::time::timeout_at(end, rx.changed())
                        .await
                        .is_ok_and(|r| r.is_err())
                {
                    return;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_renewal_never_overflows_or_extends_lease() {
        let mut registry = Registry::default();
        let scope = scope();
        let grant = registry.issue(Arc::clone(&scope), 60).unwrap();
        let before = *registry.active(&grant.id).unwrap().deadline.borrow();
        for seconds in [u64::MAX, 0, 59, 1801] {
            assert!(registry.renew(&grant.id, &scope, seconds).is_err());
            assert!(registry.issue(Arc::clone(&scope), seconds).is_err());
            assert_eq!(
                *registry.active(&grant.id).unwrap().deadline.borrow(),
                before
            );
        }
    }

    fn scope() -> Arc<Scope> {
        Arc::new(Scope {
            started: Default::default(),
            initial_anchor: 0.0,
            parent: TokenHash::from_raw("session"),
            session: SessionId::new(),
            item: ItemId::new(),
            mode: Delivery::Direct,
            profile: TranscodeProfile {
                audio_index: None,
                container: "mp4".into(),
                video_codec: Some("h264".into()),
                audio_codec: None,
            },
        })
    }

    #[tokio::test(start_paused = true)]
    async fn capacity_reclaims_expired_entries_without_losing_a_renewed_reader() {
        let mut registry = Registry::default();
        let scope = scope();
        let first = registry.issue(Arc::clone(&scope), 60).unwrap();
        for _ in 1..CAPACITY {
            registry.issue(Arc::clone(&scope), 60).unwrap();
        }
        assert!(matches!(
            registry.issue(Arc::clone(&scope), 60),
            Err(GrantError::Busy)
        ));
        tokio::time::advance(Duration::from_secs(90)).await;
        registry.renew(&first.id, &scope, 300).unwrap();
        tokio::time::advance(Duration::from_secs(30)).await;
        registry.issue(scope, 60).unwrap();
        assert_eq!(registry.grants.len(), 2);
        assert_eq!(registry.expiry.len(), 2);
        assert_eq!(registry.credentials.len(), 2);
        assert!(registry.active(&first.id).is_ok());
        assert_eq!(Uuid::parse_str(&first.secret).unwrap().get_version_num(), 4);
    }

    #[tokio::test(start_paused = true)]
    async fn pending_renewal_cannot_resurrect_a_revoked_or_expired_scope() {
        let mut registry = Registry::default();
        for revoke in [true, false] {
            let grant = registry.issue(scope(), 60).unwrap();
            // Hold the same scope as a renewal awaiting the authorization query.
            let pending = Arc::clone(&registry.active(&grant.id).unwrap().scope);
            if revoke {
                registry.remove(&grant.id);
            } else {
                tokio::time::advance(Duration::from_secs(120)).await;
            }
            assert!(matches!(
                registry.renew(&grant.id, &pending, 300),
                Err(GrantError::Unauthorized)
            ));
        }
    }
}
