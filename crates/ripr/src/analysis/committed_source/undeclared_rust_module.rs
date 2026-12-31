//! Which gitignored Rust files no module declares (#17747).
//!
//! The gitignored-files note tells the user to force-add the files it names.
//! An ignored `src/gen.rs` that the crate never declares is not part of the
//! crate, so that advice only leads to committing a stray or generated file.
//! The note keeps every file this module cannot place: it answers "undeclared"
//! only when the file that would declare the module is present and names it
//! nowhere, and no Rust file beside it or one directory up names the file in
//! a string (`include!("gen.rs")` from a sibling module, `#[path = ...]` from
//! a module one level up).

use std::path::Path;

/// A parent module file larger than this is not searched; the ignored file
/// stays disclosed.
const MAX_PARENT_BYTES: u64 = 1024 * 1024;

/// Directories whose Rust files Cargo builds as targets of their own, without
/// a `mod` item.
/// More Rust files than this in one searched directory, and the ignored file
/// stays disclosed instead of being searched for.
const MAX_NEIGHBOR_FILES: usize = 256;

const AUTO_TARGET_DIRECTORIES: [&str; 4] = ["tests", "examples", "benches", "bin"];

/// Whether `path` (root-relative, `/`-separated) is a Rust file that sits
/// beside the module file that would declare it, and that file neither
/// declares it (`mod name`) nor names the file in a string (`#[path = ...]`,
/// `include!`).
pub(super) fn is_undeclared_rust_module(root: &Path, path: &str) -> bool {
    let Some((directory, file_name)) = path.rsplit_once('/') else {
        return false;
    };
    let own_directory = directory;
    let Some(stem) = file_name.strip_suffix(".rs") else {
        return false;
    };
    if matches!(file_name, "lib.rs" | "main.rs" | "build.rs")
        || path
            .split('/')
            .any(|part| AUTO_TARGET_DIRECTORIES.contains(&part))
    {
        return false;
    }
    // `dir/name/mod.rs` is the module `name` declared from `dir`.
    let (directory, module) = if file_name == "mod.rs" {
        match directory.rsplit_once('/') {
            Some((parent, name)) => (parent, name),
            None => return false,
        }
    } else {
        (directory, stem)
    };
    let parents = [
        format!("{directory}/mod.rs"),
        format!("{directory}/lib.rs"),
        format!("{directory}/main.rs"),
        // `dir.rs` declares the modules under `dir/`.
        format!("{directory}.rs"),
    ];
    let mut found_parent = false;
    for parent in parents {
        let parent = root.join(parent);
        if !parent.is_file() {
            continue;
        }
        let Ok(text) = crate::bounded_input::read_with_limit(&parent, MAX_PARENT_BYTES) else {
            return false;
        };
        found_parent = true;
        let text = String::from_utf8_lossy(&text);
        if declares_module(&text, module) || text.contains(&format!("{file_name}\"")) {
            return false;
        }
    }
    if !found_parent {
        return false;
    }
    // A sibling module can `include!` the file, and a module one level up can
    // reach it with `#[path = "dir/name.rs"]`.
    let above = own_directory.rsplit_once('/').map(|(above, _)| above);
    let quoted = format!("{file_name}\"");
    for neighbors in [Some(own_directory), above].into_iter().flatten() {
        match neighbor_names_file(&root.join(neighbors), &root.join(path), &quoted) {
            Some(false) => {}
            Some(true) | None => return false,
        }
    }
    true
}

/// Whether a Rust file directly in `directory`, other than `own`, contains
/// `quoted`. `None` when the directory cannot be searched within the limits.
fn neighbor_names_file(directory: &Path, own: &Path, quoted: &str) -> Option<bool> {
    let entries = std::fs::read_dir(directory).ok()?;
    let mut searched = 0usize;
    for entry in entries {
        let neighbor = entry.ok()?.path();
        if neighbor.extension().is_none_or(|ext| ext != "rs")
            || neighbor == own
            || !neighbor.is_file()
        {
            continue;
        }
        searched += 1;
        if searched > MAX_NEIGHBOR_FILES {
            return None;
        }
        let text = crate::bounded_input::read_with_limit(&neighbor, MAX_PARENT_BYTES).ok()?;
        if String::from_utf8_lossy(&text).contains(quoted) {
            return Some(true);
        }
    }
    Some(false)
}

/// `mod name` as whole words, anywhere in the text. A commented-out
/// declaration counts too, which only keeps the file disclosed.
fn declares_module(text: &str, module: &str) -> bool {
    let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
    let mut rest = text;
    while let Some(at) = rest.find("mod") {
        let before = rest[..at].chars().next_back();
        let after = &rest[at + 3..];
        rest = after;
        if before.is_some_and(is_word) || !after.starts_with(char::is_whitespace) {
            continue;
        }
        let name = after.trim_start();
        let name = name.strip_prefix("r#").unwrap_or(name);
        if let Some(tail) = name.strip_prefix(module)
            && !tail.chars().next().is_some_and(is_word)
        {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests;
