//! Short-lived ordering for online saves. SQLite's revision check remains
//! authoritative even when this cache is cold or a writer is cancelled.
use crate::{ItemId, PlaybackLaunchId, UserId};
use std::{
    collections::{HashMap, VecDeque},
    sync::Arc,
};
use tokio::sync::Mutex;

type Pair = Arc<Mutex<Order>>;
type Pairs = HashMap<(UserId, ItemId), Pair>;

#[derive(Clone, Default)]
pub(super) struct Launches(Arc<Mutex<Pairs>>);

impl Launches {
    pub async fn pair(&self, user: &UserId, item: &ItemId) -> Pair {
        let mut pairs = self.0.lock().await;
        let key = (user.clone(), item.clone());
        if let Some(pair) = pairs.get(&key) {
            return Arc::clone(pair);
        }
        if pairs.len() >= super::MAX_MINT_ENTRIES {
            let Some(idle) = pairs
                .iter()
                .filter(|(_, pair)| Arc::strong_count(pair) == 1)
                .min_by_key(|(_, pair)| pair.try_lock().ok().and_then(|order| order.touched))
                .map(|(key, _)| key.clone())
            else {
                // Saturation degrades to strict revision checks.
                return Pair::default();
            };
            pairs.remove(&idle);
        }
        Arc::clone(pairs.entry(key).or_default())
    }
}

#[derive(Default)]
pub(super) struct Order {
    starts: VecDeque<(PlaybackLaunchId, i64)>,
    owner: Option<PlaybackLaunchId>,
    revision: i64,
    touched: Option<std::time::Instant>,
}

impl Order {
    pub fn start(&mut self, launch: PlaybackLaunchId, revision: i64) {
        if self.revision != revision {
            self.starts.clear();
            self.owner = None;
        }
        self.touched = Some(std::time::Instant::now());
        self.revision = revision;
        if self.starts.len() == 16 {
            self.starts.pop_front();
        }
        self.starts.push_back((launch, revision));
    }

    pub fn accepts(&self, launch: &PlaybackLaunchId, base: i64, current: i64) -> bool {
        if self.owner.as_ref() == Some(launch) {
            return current == base && current == self.revision;
        }
        let Some(index) = self.starts.iter().position(|(id, _)| id == launch) else {
            return base == current;
        };
        let owner = self
            .starts
            .iter()
            .position(|(id, _)| Some(id) == self.owner.as_ref());
        owner.is_none_or(|i| index > i) && self.starts[index].1 == base && self.revision == current
    }

    pub fn commit(&mut self, launch: &PlaybackLaunchId, revision: i64) {
        self.touched = Some(std::time::Instant::now());
        self.owner = Some(launch.clone());
        self.revision = revision;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restart_requires_an_exact_revision_and_never_promotes_stale_progress() {
        let a = PlaybackLaunchId::new();
        let b = PlaybackLaunchId::new();
        let mut order = Order::default();
        order.start(a.clone(), 7);
        order.start(b.clone(), 7);
        order.commit(&a, 8);
        assert!(order.accepts(&b, 7, 8));
        let cold = Order::default();
        assert!(!cold.accepts(&b, 7, 8));
        assert!(cold.accepts(&a, 8, 8));
    }
}
