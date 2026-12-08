// SPDX-License-Identifier: AGPL-3.0-only
//! A small on-demand cache for figures nobody pays for until they ask.
//!
//! One slot per owner. A slot is only valid for the exact stamp it was computed under; a new stamp replaces it.
//! Requests that arrive together share one computation, a failed computation is not remembered, and the number
//! of slots, their total size and the computations running at once are all bounded.

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex};
use tokio::sync::{OnceCell, Semaphore};
use uuid::Uuid;

pub trait Weigh {
    /// Rough size in items, such as spans.
    fn weight(&self) -> usize;
}

struct Slot<S, V> {
    stamp: S,
    value: Arc<OnceCell<Arc<V>>>,
    used: u64,
}

struct Inner<S, V> {
    slots: HashMap<Uuid, Slot<S, V>>,
    clock: u64,
}

pub struct Cache<S, V> {
    inner: Mutex<Inner<S, V>>,
    running: Semaphore,
    max_slots: usize,
    max_weight: usize,
}

impl<S: PartialEq + Clone, V: Weigh> Cache<S, V> {
    pub fn new(max_slots: usize, max_weight: usize, max_running: usize) -> Self {
        Cache {
            inner: Mutex::new(Inner {
                slots: HashMap::new(),
                clock: 0,
            }),
            running: Semaphore::new(max_running.max(1)),
            max_slots: max_slots.max(1),
            max_weight,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner<S, V>> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn len(&self) -> usize {
        self.lock().slots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub async fn get<F, Fut>(&self, owner: Uuid, stamp: S, compute: F) -> anyhow::Result<Arc<V>>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = anyhow::Result<V>>,
    {
        let cell = {
            let mut inner = self.lock();
            inner.clock += 1;
            let now = inner.clock;
            let slot = inner.slots.entry(owner).or_insert_with(|| Slot {
                stamp: stamp.clone(),
                value: Arc::default(),
                used: now,
            });
            if slot.stamp != stamp {
                slot.stamp = stamp;
                slot.value = Arc::default();
            }
            slot.used = now;
            slot.value.clone()
        };
        let value = cell
            .get_or_try_init(|| async {
                let _permit = self.running.acquire().await?;
                compute().await.map(Arc::new)
            })
            .await?
            .clone();
        self.trim(owner);
        Ok(value)
    }

    /// Drops the longest unused slots until both bounds hold. The one just used stays unless it alone is too big.
    fn trim(&self, keep: Uuid) {
        let mut inner = self.lock();
        loop {
            let weight: usize = inner
                .slots
                .values()
                .filter_map(|slot| slot.value.get())
                .map(|value| value.weight())
                .sum();
            if inner.slots.len() <= self.max_slots && weight <= self.max_weight {
                return;
            }
            let oldest = inner
                .slots
                .iter()
                .filter(|(owner, _)| **owner != keep)
                .min_by_key(|(_, slot)| slot.used)
                .map(|(owner, _)| *owner)
                .unwrap_or(keep);
            if inner.slots.remove(&oldest).is_none() {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Size(usize);
    impl Weigh for Size {
        fn weight(&self) -> usize {
            self.0
        }
    }

    #[tokio::test]
    async fn callers_share_one_computation_until_the_stamp_changes() {
        let cache: Cache<u32, Size> = Cache::new(8, 100, 2);
        let runs = AtomicUsize::new(0);
        let owner = Uuid::from_u128(1);
        let ask = |stamp| {
            cache.get(owner, stamp, || async {
                runs.fetch_add(1, Ordering::SeqCst);
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                Ok(Size(1))
            })
        };
        let (a, b, c) = tokio::join!(ask(1), ask(1), ask(1));
        assert!(a.is_ok() && b.is_ok() && c.is_ok());
        assert_eq!(runs.load(Ordering::SeqCst), 1);
        ask(1).await.unwrap();
        assert_eq!(runs.load(Ordering::SeqCst), 1);
        ask(2).await.unwrap();
        assert_eq!(runs.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn failures_are_not_kept_and_the_bounds_hold() {
        let cache: Cache<u32, Size> = Cache::new(2, 10, 1);
        let owner = Uuid::from_u128(1);
        let failed = cache
            .get(owner, 1, || async { Err(anyhow::anyhow!("no")) })
            .await;
        assert!(failed.is_err());
        let again = cache.get(owner, 1, || async { Ok(Size(4)) }).await.unwrap();
        assert_eq!(again.0, 4);

        for n in 2..5u128 {
            cache
                .get(Uuid::from_u128(n), 1, || async { Ok(Size(4)) })
                .await
                .unwrap();
        }
        assert!(cache.len() <= 2);
        // Too large to keep at all: it is still returned to whoever asked.
        let huge = cache
            .get(Uuid::from_u128(9), 1, || async { Ok(Size(50)) })
            .await
            .unwrap();
        assert_eq!(huge.0, 50);
        assert!(cache.is_empty());
    }
}
