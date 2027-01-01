//! Ephemeral delegation for native players. Only the authenticated control
//! plane can extend a lease. Closing its watch channel revokes every reader.
use crate::services::{
    StreamError, StreamMetadata, StreamService, TranscodeProfile, TranscodeService,
};
use crate::{ContentRestriction, ItemId, SessionId, UserId};
use mariner_db::{TokenHash, models::session};
use std::{collections::HashMap, sync::Arc, time::Duration};
use tokio::{
    sync::{Mutex, watch},
    time::Instant,
};
use uuid::Uuid;

const CAPACITY: usize = 4096;
const RETRY_SECONDS: u64 = 60;

#[derive(Debug, thiserror::Error)]
pub enum GrantError {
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

struct Scope {
    parent: TokenHash,
    session: SessionId,
    item: ItemId,
    mode: Delivery,
    profile: TranscodeProfile,
}

struct Entry {
    id: String,
    scope: Arc<Scope>,
    deadline: watch::Sender<Instant>,
}

#[derive(Clone)]
pub struct PlaybackGrants {
    entries: Arc<Mutex<HashMap<TokenHash, Entry>>>,
    stream: StreamService,
}

pub struct IssuedGrant {
    pub id: String,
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
        let meta = stream
            .resolve_metadata(
                self.item.clone(),
                restriction.as_ref(),
                Some((&row.id, row.is_admin)),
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

    pub async fn issue(
        &self,
        session: SessionId,
        bearer: &str,
        item: ItemId,
        mode: Delivery,
        profile: TranscodeProfile,
        interval: u64,
    ) -> Result<IssuedGrant, GrantError> {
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
            session,
            parent: TokenHash::from_raw(bearer),
            item,
            mode,
            profile,
        });
        scope.authorize(&self.stream).await?;
        let mut entries = self.entries.lock().await;
        let now = Instant::now();
        entries.retain(|_, entry| *entry.deadline.borrow() > now);
        if entries.len() >= CAPACITY {
            return Err(GrantError::Busy);
        }
        let secret = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        let id = Uuid::now_v7().to_string();
        let expires_in = interval + RETRY_SECONDS;
        let (deadline, _) = watch::channel(now + Duration::from_secs(expires_in));
        entries.insert(
            TokenHash::from_raw(&secret),
            Entry {
                id: id.to_owned(),
                scope,
                deadline,
            },
        );
        Ok(IssuedGrant {
            id,
            secret,
            expires_in,
        })
    }

    pub async fn renew(
        &self,
        id: &str,
        session: &SessionId,
        interval: u64,
    ) -> Result<u64, GrantError> {
        let scope = {
            let entries = self.entries.lock().await;
            let entry = entries
                .values()
                .find(|e| {
                    e.id == id
                        && &e.scope.session == session
                        && *e.deadline.borrow() > Instant::now()
                })
                .ok_or(GrantError::Unauthorized)?;
            Arc::clone(&entry.scope)
        };
        scope.authorize(&self.stream).await?;
        // A concurrent DELETE or expiry during the database read wins.
        let entries = self.entries.lock().await;
        let entry = entries
            .values()
            .find(|e| Arc::ptr_eq(&scope, &e.scope))
            .ok_or(GrantError::Unauthorized)?;
        let now = Instant::now();
        if *entry.deadline.borrow() <= now {
            return Err(GrantError::Unauthorized);
        }
        let expires_in = interval + RETRY_SECONDS;
        entry
            .deadline
            .send_replace(now + Duration::from_secs(expires_in));
        Ok(expires_in)
    }

    pub async fn revoke(&self, id: &str, session: &SessionId) {
        self.entries
            .lock()
            .await
            .retain(|_, e| e.id != id || &e.scope.session != session);
    }

    pub async fn open(&self, secret: &str, item: &ItemId) -> Result<Reader, GrantError> {
        let hash = TokenHash::from_raw(secret);
        let entries = self.entries.lock().await;
        let entry = entries
            .get(&hash)
            .filter(|e| &e.scope.item == item && *e.deadline.borrow() > Instant::now())
            .ok_or(GrantError::Unauthorized)?;
        Ok(Reader {
            scope: Arc::clone(&entry.scope),
            deadline: entry.deadline.subscribe(),
            stream: self.stream.clone(),
        })
    }
}

impl Reader {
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
    pub async fn closed(&self) {
        let mut rx = self.deadline.clone();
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
