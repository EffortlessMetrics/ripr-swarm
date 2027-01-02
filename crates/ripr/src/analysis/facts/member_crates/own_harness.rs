//! #23344: a library or binary with `harness = false`.
//!
//! Cargo compiles its test build without rustc's test runner, so rustc drops
//! every plain `#[test]` function. The crate may bring a runner of its own
//! (Nushell does), which no manifest shows.

use super::{MemberCrates, committed_package, lexical};
use std::path::Path;

impl MemberCrates {
    /// Whether `crate_root` (root-relative) is the library or a binary of its
    /// nearest package and that target sets `harness = false`. A manifest that
    /// is missing or cannot be read answers no.
    pub(crate) fn brings_own_harness(&self, crate_root: &Path) -> bool {
        if let Ok(memo) = self.own_harness_roots.lock()
            && let Some(answer) = memo.get(crate_root)
        {
            return *answer;
        }
        let answer = self.reads_own_harness(crate_root).unwrap_or(false);
        if let Ok(mut memo) = self.own_harness_roots.lock() {
            memo.insert(crate_root.to_path_buf(), answer);
        }
        answer
    }

    fn reads_own_harness(&self, crate_root: &Path) -> Option<bool> {
        let read_root = self.root.as_ref()?;
        let root = lexical(read_root);
        let file = lexical(&root.join(crate_root));
        let (directory, manifest) = committed_package(read_root, &root, file.parent()?)?;
        let is_file = |path: &str| lexical(&directory.join(path)) == file;
        let named =
            |target: &toml::Value, key: &str| Some(target.get(key)?.as_str()?.trim().to_string());
        let no_harness = |target: &toml::Value| {
            target.get("harness").and_then(toml::Value::as_bool) == Some(false)
        };
        if let Some(library) = manifest.get("lib").filter(|library| no_harness(library))
            && is_file(named(library, "path").as_deref().unwrap_or("src/lib.rs"))
        {
            return Some(true);
        }
        let package = manifest
            .get("package")
            .and_then(|package| named(package, "name"));
        let binaries = manifest.get("bin").and_then(toml::Value::as_array);
        Some(
            binaries
                .into_iter()
                .flatten()
                .filter(|binary| no_harness(binary))
                .any(|binary| {
                    if let Some(path) = named(binary, "path") {
                        return is_file(&path);
                    }
                    let Some(name) = named(binary, "name") else {
                        return false;
                    };
                    is_file(&format!("src/bin/{name}.rs"))
                        || is_file(&format!("src/bin/{name}/main.rs"))
                        || package.as_ref() == Some(&name) && is_file("src/main.rs")
                }),
        )
    }
}
