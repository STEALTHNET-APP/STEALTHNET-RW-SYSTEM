use std::collections::HashMap;
use std::hash::Hash;
use std::sync::{Arc, Mutex, PoisonError};

#[derive(Debug)]
pub(crate) struct Turns<K> {
    running: Mutex<HashMap<K, Arc<tokio::sync::Mutex<()>>>>,
}

impl<K> Default for Turns<K> {
    fn default() -> Self {
        Turns {
            running: Mutex::default(),
        }
    }
}

impl<K: Eq + Hash> Turns<K> {
    pub(super) fn slot(&self, key: K) -> Arc<tokio::sync::Mutex<()>> {
        let mut running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        running.retain(|_, slot| Arc::strong_count(slot) > 1);
        Arc::clone(running.entry(key).or_default())
    }
}
