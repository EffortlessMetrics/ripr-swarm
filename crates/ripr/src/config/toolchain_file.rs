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

/// Cargo reads these at every directory from the working directory upward.
const CARGO_CONFIG_NAMES: [&str; 2] = [".cargo/config.toml", ".cargo/config"];

/// The file that makes the Rust toolchain unsafe to spawn in `root`, or `None`
/// when it is safe: a toolchain file whose `path` rustup would execute, or a
/// toolchain or Cargo configuration file that is a device, FIFO or socket.
/// `cargo` and `rustc` read those without a bound, so a committed link to
/// `/dev/zero` would grow the child until memory runs out (#17514).
pub(crate) fn repository_toolchain_path_pin(root: &Path) -> Option<PathBuf> {
    if let Some(file) = nearest_special_config(root, &CARGO_CONFIG_NAMES) {
        return Some(file);
    }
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
            .filter(|file| file.is_file() || is_special_file(file))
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

/// The first of `names` at or above `root` that is not a regular file.
fn nearest_special_config(root: &Path, names: &[&str]) -> Option<PathBuf> {
    let start = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    start
        .ancestors()
        .flat_map(|directory| names.iter().map(|name| directory.join(name)))
        .find(|file| is_special_file(file))
}

/// Whether `file` exists and is a device, FIFO or socket, links followed. A
/// link to `/dev/null` is an ordinary way to switch a file off and reads as
/// empty, so it is not one.
fn is_special_file(file: &Path) -> bool {
    std::fs::metadata(file).is_ok_and(|metadata| !metadata.is_file() && !metadata.is_dir())
        && std::fs::canonicalize(file).map_or(true, |real| real != Path::new("/dev/null"))
}

/// Fail closed: an unreadable file, or a legacy one-line file that looks like
/// a path rather than a channel name, is treated as a path pin.
fn names_toolchain_path(file: &Path) -> bool {
    use crate::bounded_input::{MAX_METADATA_TOML_BYTES, read_metadata_toml_with_limit};
    // rustup obeys the file on disk, whatever `HEAD` holds (#21936).
    let Ok(text) = read_metadata_toml_with_limit(file, MAX_METADATA_TOML_BYTES) else {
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
    if is_special_file(file) {
        return format!(
            "not run: {} is a device, FIFO or socket, which cargo and rustc would read without \
             a limit; replace it with a regular file",
            file.display()
        );
    }
    format!(
        "not run: {} selects a toolchain by `path`, which would execute a program the \
         repository chooses; set {RUSTUP_TOOLCHAIN_ENV} to use your own toolchain here",
        file.display()
    )
}

#[cfg(test)]
mod tests;
