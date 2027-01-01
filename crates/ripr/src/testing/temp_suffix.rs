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

/// The temp directory fixture roots are built under (#19665): the directory
/// [`std::env::temp_dir`] names with 8.3 short names and symbolic links
/// resolved, and the Windows verbatim prefix [`std::fs::canonicalize`] adds
/// folded away. The typed spelling is kept when the directory cannot be
/// resolved, so a missing temp directory still fails at the fixture's own
/// `create_dir`.
///
/// A hosted Windows runner spells `TEMP` with the 8.3 short name of the
/// runner account (`RUNNER~1` where the long name is `runneradmin`). A fixture
/// root under that spelling prints, canonicalizes and registers under another
/// name than the one it was typed as, so a test that compares the two reads a
/// mismatch that is not the product's. This is the unit-test mirror of
/// `tests/common/fixture_temp.rs` (#22500); the unit-test suite cannot import
/// it.
pub(crate) fn fixture_temp_dir() -> std::path::PathBuf {
    let typed = std::env::temp_dir();
    match std::fs::canonicalize(&typed) {
        Ok(canonical) => fold_verbatim(&canonical),
        Err(_) => typed,
    }
}

/// Drop a Windows verbatim prefix without changing any other character: the
/// prefix before a drive letter goes away, and the `UNC` form becomes the
/// plain two-separator server spelling. Any other path is returned as given,
/// and a non-UTF-8 path is never rewritten through a lossy conversion.
fn fold_verbatim(path: &std::path::Path) -> std::path::PathBuf {
    let Some(text) = path.to_str() else {
        return path.to_path_buf();
    };
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        return std::path::PathBuf::from(format!(r"\\{rest}"));
    }
    if let Some(rest) = text.strip_prefix(r"\\?\") {
        return std::path::PathBuf::from(rest);
    }
    path.to_path_buf()
}
