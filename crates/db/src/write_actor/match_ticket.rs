//! Optimistic per-root coordination shared by every clone of the writer.
//! Only the commit phase is serialized. A slow provider never blocks Apply.
use super::{ModelError, WriteActorHandle};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};
use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard};

type Generation = AsyncMutex<u64>;

#[derive(Clone, Debug, Default)]
pub(super) struct ActiveMatches(Arc<Mutex<HashMap<String, Weak<Generation>>>>);

pub struct MatchTicket {
    generation: Arc<Generation>,
    observed: u64,
}

#[must_use]
pub struct MatchLease(OwnedMutexGuard<u64>);

impl WriteActorHandle {
    /// Take before reading the current match or starting a provider request.
    /// Linked episodes share their show's key. The map scales with in-flight
    /// work rather than the number of items ever scanned.
    pub async fn match_ticket(&self, root: &str) -> MatchTicket {
        let generation = {
            let mut active = self.matches.0.lock().unwrap_or_else(|e| e.into_inner());
            active.retain(|_, slot| slot.strong_count() > 0);
            let slot = active.entry(root.to_owned()).or_default();
            slot.upgrade().unwrap_or_else(|| {
                let generation = Arc::new(Generation::new(0));
                *slot = Arc::downgrade(&generation);
                generation
            })
        };
        let observed = *generation.lock().await;
        MatchTicket {
            generation,
            observed,
        }
    }
}

impl MatchTicket {
    /// Hold through the last chunk and refresh verdict. If Apply won during
    /// fetch, the stale snapshot must never enter the queue.
    pub async fn commit(self) -> Result<MatchLease, ModelError> {
        let current = self.generation.lock_owned().await;
        if *current != self.observed {
            return Err(ModelError::InvalidFieldValue {
                field_name: "provider".into(),
                message: "Match changed while fetching metadata. Refresh and retry.".into(),
            });
        }
        Ok(MatchLease(current))
    }
}

impl MatchLease {
    /// Only a committed correction supersedes in-flight candidates.
    pub(super) fn supersede(&mut self) {
        *self.0 += 1;
    }
}
