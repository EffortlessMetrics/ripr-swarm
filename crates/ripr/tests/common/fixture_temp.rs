//! The temp directory fixture roots are built under (#19665).
//!
//! `std::env::temp_dir()` returns `TMPDIR`/`TEMP`/`TMP` as the environment
//! spells them. A hosted Windows runner spells them with the 8.3 short name
//! of the runner account (a `RUNNER~1` directory component where the long
//! name is `runneradmin`), and a developer machine whose account name is
//! longer than eight characters often does the same. A fixture root under
//! that spelling differs from its canonical (long-name) spelling, and its
//! `~` is outside the bare-token set of `shell_arg`, so `ripr` prints the
//! root in the host's quoted form (#6947). Tests that compare a printed
//! root with `canonicalize`, that expect a whitespace-free root to print
//! bare, or that replay a printed command split on whitespace then fail
//! for a reason that is not the product's. On main `41ce12bd` the
//! [12-28 Windows Advisory](
//! https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/52230758050)
//! failed 35 integration tests in its a-c and rest parts on this spelling
//! alone; each reproduces under an 8.3 short-name temp directory on a
//! native Windows host and passes under the long-name spelling of the same
//! directory.
//!
//! The affected fixture roots are therefore built under the canonical
//! spelling, which prints bare and is the spelling these tests already
//! compare a printed root with.

use std::path::{Path, PathBuf};

/// The temp directory for fixture roots: [`std::env::temp_dir`] with 8.3
/// short names and symbolic links resolved, and the Windows verbatim prefix
/// [`std::fs::canonicalize`] adds folded away. The typed spelling is kept
/// when the directory cannot be resolved (it does not exist yet), so a
/// missing temp directory still fails the way it did before, at the
/// fixture's own `create_dir`.
pub(crate) fn fixture_temp_dir() -> PathBuf {
    let typed = std::env::temp_dir();
    match std::fs::canonicalize(&typed) {
        Ok(canonical) => fold_verbatim(&canonical),
        Err(_) => typed,
    }
}

/// Drop a Windows verbatim prefix without changing any other character: the
/// prefix before a drive letter goes away, and the `UNC` form becomes the
/// plain two-separator server spelling. Any other path is returned as
/// given, and a non-UTF-8 path is never rewritten through a lossy
/// conversion.
fn fold_verbatim(path: &Path) -> PathBuf {
    let Some(text) = path.to_str() else {
        return path.to_path_buf();
    };
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{rest}"));
    }
    if let Some(rest) = text.strip_prefix(r"\\?\") {
        return PathBuf::from(rest);
    }
    path.to_path_buf()
}
