//! Repository-selected Rust toolchain paths.
//!
//! rustup's `cargo` and `rustc` proxies pick a toolchain from the nearest
//! `rust-toolchain.toml` or `rust-toolchain` at or above the working
//! directory. A `[toolchain] path = "..."` entry makes the proxy execute
//! `<path>/bin/cargo`, and `/proc/self/cwd/...` turns that into a path inside
//! the checkout. Running `cargo --version` or `cargo metadata` in an untrusted
//! repository would then run the repository's own program, so ripr refuses to
//! spawn the Rust toolchain there unless the caller pinned one.

use std::path::{Path, PathBuf};

const TOOLCHAIN_FILE_NAMES: [&str; 2] = ["rust-toolchain.toml", "rust-toolchain"];

/// rustup ignores toolchain files when this is set.
const RUSTUP_TOOLCHAIN_ENV: &str = "RUSTUP_TOOLCHAIN";

/// The toolchain file whose `path` rustup would execute for a process started
/// in `root`, or `None` when the Rust toolchain is safe to spawn there.
pub(crate) fn repository_toolchain_path_pin(root: &Path) -> Option<PathBuf> {
    if std::env::var_os(RUSTUP_TOOLCHAIN_ENV).is_some_and(|value| !value.is_empty()) {
        return None;
    }
    nearest_toolchain_path_pin(root)
}

/// [`repository_toolchain_path_pin`] without the environment override. Cargo
/// exports `RUSTUP_TOOLCHAIN` to the tests it runs, so tests call this.
fn nearest_toolchain_path_pin(root: &Path) -> Option<PathBuf> {
    let start = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    for directory in start.ancestors() {
        let files: Vec<PathBuf> = TOOLCHAIN_FILE_NAMES
            .iter()
            .map(|name| directory.join(name))
            .filter(|file| file.is_file())
            .collect();
        if files.is_empty() {
            continue;
        }
        // rustup stops at the nearest directory with a toolchain file. When
        // both names exist there it picks one of them, so either pin counts.
        return files.into_iter().find(|file| names_toolchain_path(file));
    }
    None
}

/// Fail closed: an unreadable file, or a legacy one-line file that looks like
/// a path rather than a channel name, is treated as a path pin.
fn names_toolchain_path(file: &Path) -> bool {
    let Ok(text) = crate::bounded_input::read_metadata_toml(file) else {
        return true;
    };
    match toml::from_str::<toml::Value>(&text) {
        Ok(value) => value
            .get("toolchain")
            .and_then(|toolchain| toolchain.get("path"))
            .is_some(),
        Err(_) => text.contains(['/', '\\']),
    }
}

/// The refusal ripr reports instead of running the toolchain.
pub(crate) fn toolchain_path_pin_refusal(file: &Path) -> String {
    format!(
        "not run: {} selects a toolchain by `path`, which would execute a program the \
         repository chooses; set {RUSTUP_TOOLCHAIN_ENV} to use your own toolchain here",
        file.display()
    )
}

#[cfg(test)]
mod tests;
