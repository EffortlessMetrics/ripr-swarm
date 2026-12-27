//! Whether a file's crate links `std` with its macro prelude (#21719).
//!
//! rustc rejects a call whose name both a glob import and the macro prelude
//! supply (E0659), so a glob cannot take over `format!` or `vec!` in such a
//! crate. `#![no_std]` drops the names that only `std` exports. It is written
//! in the crate root, so every file that can be the root of the target that
//! compiles `file` is read, and any mention of it refuses.

use std::path::{Path, PathBuf};

const TARGET_TABLES: &[&str] = &["bin", "test", "example", "bench"];

/// Directories whose entries Cargo builds as one target each.
const TARGET_DIRECTORIES: &[&str] = &["src/bin", "tests", "examples", "benches"];

/// `directory` holds the file. Anything unread or unexpected answers no.
pub(super) fn links_std(root: &Path, directory: &Path) -> bool {
    crate_roots(root, directory).is_some_and(|roots| {
        !roots.is_empty()
            && roots.iter().all(|path| {
                crate::bounded_input::read_to_string(path)
                    .is_ok_and(|text| !text.contains("no_std") && !text.contains("no_core"))
            })
    })
}

/// The files that may be the root of a target holding a file of `directory`.
fn crate_roots(root: &Path, directory: &Path) -> Option<Vec<PathBuf>> {
    let package = directory
        .ancestors()
        .take_while(|candidate| candidate.starts_with(root))
        .find(|candidate| candidate.join("Cargo.toml").is_file())?;
    let manifest = crate::bounded_input::read_metadata_toml(package.join("Cargo.toml"))
        .ok()?
        .parse::<toml::Table>()
        .ok()?;
    manifest.get("package")?.as_table()?;
    let mut roots = Vec::new();
    let tables = TARGET_TABLES
        .iter()
        .filter_map(|key| manifest.get(*key)?.as_array())
        .flatten()
        .chain(manifest.get("lib"));
    for table in tables {
        if let Some(path) = table.get("path") {
            roots.push(package.join(path.as_str()?));
        }
    }
    // A build script of its own path; Cargo also takes a list of them.
    match manifest.get("package")?.get("build") {
        None | Some(toml::Value::Boolean(_)) => {}
        Some(toml::Value::String(path)) => roots.push(package.join(path)),
        Some(_) => return None,
    }
    let usual = ["src/lib.rs", "src/main.rs", "build.rs"];
    roots.extend(usual.iter().map(|path| package.join(path)));
    for targets in TARGET_DIRECTORIES.iter().map(|path| package.join(path)) {
        // A program of `src/bin` may mount any file of `src` by its path.
        let mounts = targets.ends_with("src/bin")
            && targets.is_dir()
            && directory.starts_with(package.join("src"));
        if mounts || directory.starts_with(&targets) {
            for entry in std::fs::read_dir(&targets).ok()? {
                let path = entry.ok()?.path();
                if path.is_dir() {
                    roots.push(path.join("main.rs"));
                } else if path.extension().is_some_and(|extension| extension == "rs") {
                    roots.push(path);
                }
            }
        }
    }
    roots.retain(|path| path.is_file());
    Some(roots)
}
