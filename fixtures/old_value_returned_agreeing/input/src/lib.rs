use std::sync::atomic::{AtomicU32, Ordering};

/// Hands out numbers, each one once.
pub struct Ids {
    next: AtomicU32,
}

impl Ids {
    pub fn starting_at(first: u32) -> Self {
        Self {
            next: AtomicU32::new(first),
        }
    }

    pub fn next_id(&self) -> u32 {
        self.next.fetch_add(2, Ordering::Relaxed)
    }
}
