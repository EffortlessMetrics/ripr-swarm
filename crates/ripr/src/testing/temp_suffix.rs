//! Collision-free suffixes for unit-test scratch paths (#17292).
//!
//! A wall-clock stamp alone does not name a scratch path uniquely. nextest runs
//! each test as its own process and `cargo test` runs them as threads of one
//! process, so tests start at the same instant, and hosted clocks tick in
//! microseconds on macOS and 100 ns steps on Windows. Two callers that pass the
//! same label then read the same stamp and share one directory, which
//! `create_dir_all` accepts silently: one test overwrites or deletes the
//! other's fixture. The process id separates processes, the sequence separates
//! calls within a process, and the stamp keeps a recycled process id from
//! reusing a directory that an earlier run left behind.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// A suffix no other live caller in any process receives, for
/// `temp_dir().join(format!("ripr-{label}-{suffix}"))`.
pub(crate) fn unique_temp_suffix() -> String {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    suffix_at(stamp)
}

/// The suffix for one clock reading; callers that read the same stamp still
/// receive distinct sequences.
fn suffix_at(stamp: u128) -> String {
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    format!("{}-{sequence}-{stamp}", std::process::id())
}

#[cfg(test)]
mod tests;

/// The checkout's `target/`, for fixtures that read what lies above their
/// root: a Git work tree, or the workspace lockfile. Cargo's fallback temp
/// directory has always put them there, but Cargo honours a caller's own temp
/// directory (#13964), which can sit outside the checkout, so such fixtures
/// name this directory instead of inheriting the placement.
pub(crate) fn checkout_temp_dir() -> std::path::PathBuf {
    let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let checkout = manifest
        .parent()
        .and_then(std::path::Path::parent)
        .unwrap_or(manifest);
    let dir = checkout.join("target");
    let _ = std::fs::create_dir_all(&dir);
    dir
}
