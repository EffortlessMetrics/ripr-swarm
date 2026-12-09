//! Which workspace packages a local change set can reach, for the
//! `covered_by` enumeration in local `precommit` (RIPR-SPEC-0280 Rule 9,
//! #14201).
//!
//! A test-valued `covered_by` selector `cargo test -p <package> ...` lists
//! test names. Those names come from the files the package compiles: the
//! files under its own directory, plus any file it pulls in from elsewhere
//! with `#[path = ".."]` or `include!("..")`. When no changed path lies in any
//! of those places, and no manifest, lockfile, workspace-wide Rust control
//! file or `policy/` path changed (the caller checks those), the listing is
//! the merge base's, which hosted qualification already enumerated.
//!
//! The reach is read as text, so it over-approximates: a `#[path]` inside a
//! string literal or comment also counts, and a reached file's whole directory
//! counts. A file that cannot be read makes its package reached. Over-reaching
//! only costs a build; it never skips a listing that could have changed.

use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

/// One workspace package: its name and its directory relative to the
/// repository root (`""` for a package at the root).
pub(crate) struct ReachPackage<'a> {
    pub(crate) name: &'a str,
    pub(crate) relative_root: &'a str,
}

/// Names of the packages that no path in `changed` can reach, sorted. Every
/// path in `changed` is relative to `root` with `/` separators, and must
/// include the old path of a rename.
pub(crate) fn unreached_packages(
    root: &Path,
    changed: &[String],
    packages: &[ReachPackage<'_>],
) -> Vec<String> {
    let mut unreached = Vec::new();
    for package in packages {
        let mut places = vec![package.relative_root.to_string()];
        match external_reach(root, package.relative_root) {
            Some(directories) => places.extend(directories),
            None => continue,
        }
        let reached = changed
            .iter()
            .any(|path| places.iter().any(|place| is_under(path, place)));
        if !reached {
            unreached.push(package.name.to_string());
        }
    }
    unreached.sort();
    unreached
}

/// Whether `path` is `place` or lies under it. The empty place (the
/// repository root) holds every path.
fn is_under(path: &str, place: &str) -> bool {
    place.is_empty()
        || path == place
        || path
            .strip_prefix(place)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// Directories outside `package_root` that the package's Rust files pull in,
/// relative to the repository root. Followed transitively through the files
/// they reach. `None` when a file cannot be read: the package is then treated
/// as reached.
fn external_reach(root: &Path, package_root: &str) -> Option<BTreeSet<String>> {
    let mut files = Vec::new();
    collect_rust_files(&root.join(package_root), &mut files)?;
    let mut directories = BTreeSet::new();
    let mut seen = BTreeSet::new();
    while let Some(file) = files.pop() {
        if !seen.insert(file.clone()) {
            continue;
        }
        let text = std::fs::read_to_string(&file).ok()?;
        let relative_file = file.strip_prefix(root).ok()?;
        for target in included_paths(&text) {
            for candidate in candidate_targets(relative_file, &target) {
                let Some(directory) = candidate.parent().and_then(slash_path) else {
                    continue;
                };
                let Some(target_text) = slash_path(&candidate) else {
                    continue;
                };
                if is_under(&target_text, package_root) {
                    continue;
                }
                directories.insert(directory);
                let absolute = root.join(&candidate);
                if absolute.is_file() {
                    files.push(absolute);
                }
            }
        }
    }
    Some(directories)
}

/// Every `.rs` file under `directory`, skipping `target` and hidden
/// directories. `None` when a directory cannot be read.
fn collect_rust_files(directory: &Path, files: &mut Vec<PathBuf>) -> Option<()> {
    for entry in std::fs::read_dir(directory).ok()? {
        let entry = entry.ok()?;
        let path = entry.path();
        let file_type = entry.file_type().ok()?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if file_type.is_dir() {
            if name == "target" || name.starts_with('.') {
                continue;
            }
            collect_rust_files(&path, files)?;
        } else if file_type.is_file() && name.ends_with(".rs") {
            files.push(path);
        }
    }
    Some(())
}

/// The string arguments of `#[path = ".."]` and `include!("..")` in `text`,
/// read as plain text. A value holding a backslash (an escaped quote inside a
/// fixture string) is left out.
fn included_paths(text: &str) -> Vec<String> {
    let mut paths = Vec::new();
    for (marker, opener) in [("#[path", '='), ("include!(", '(')] {
        let mut rest = text;
        while let Some(index) = rest.find(marker) {
            rest = &rest[index + marker.len()..];
            let after = rest.trim_start();
            let after = if opener == '=' {
                match after.strip_prefix('=') {
                    Some(value) => value.trim_start(),
                    None => continue,
                }
            } else {
                after
            };
            let Some(quoted) = after.strip_prefix('"') else {
                continue;
            };
            let Some(end) = quoted.find('"') else {
                continue;
            };
            let value = &quoted[..end];
            if !value.is_empty() && !value.contains('\\') {
                paths.push(value.to_string());
            }
        }
    }
    paths
}

/// Where `target`, written in `file`, can point, relative to the repository
/// root: beside the file, and (for a module declared inside a non-`mod.rs`
/// file) under the directory named after the file. A candidate that leaves
/// the repository is left out.
fn candidate_targets(file: &Path, target: &str) -> Vec<PathBuf> {
    let Some(directory) = file.parent() else {
        return Vec::new();
    };
    let mut bases = vec![directory.to_path_buf()];
    if let Some(stem) = file.file_stem() {
        bases.push(directory.join(stem));
    }
    bases
        .into_iter()
        .filter_map(|base| normalize(&base.join(target)))
        .collect()
}

/// `path` with `.` and `..` folded, or `None` when it climbs above the
/// repository root or is absolute.
fn normalize(path: &Path) -> Option<PathBuf> {
    let mut parts: Vec<&std::ffi::OsStr> = Vec::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => parts.push(part),
            Component::CurDir => {}
            Component::ParentDir => {
                parts.pop()?;
            }
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(parts.iter().collect())
}

/// `path` as a `/`-separated string, or `None` when it is not valid UTF-8.
fn slash_path(path: &Path) -> Option<String> {
    let parts = path
        .components()
        .map(|component| component.as_os_str().to_str())
        .collect::<Option<Vec<_>>>()?;
    Some(parts.join("/"))
}

#[cfg(test)]
mod tests {
    use super::{ReachPackage, included_paths, unreached_packages};
    use std::path::{Path, PathBuf};

    struct Tree(PathBuf);

    impl Tree {
        fn new(label: &str) -> Result<Self, String> {
            let path = std::env::temp_dir().join(format!(
                "ripr-covered-by-reach-{label}-{}",
                std::process::id()
            ));
            if path.exists() {
                std::fs::remove_dir_all(&path).map_err(|error| error.to_string())?;
            }
            Ok(Self(path))
        }

        fn write(&self, relative: &str, contents: &str) -> Result<(), String> {
            let path = self.0.join(relative);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
            }
            std::fs::write(path, contents).map_err(|error| error.to_string())
        }

        fn root(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Tree {
        fn drop(&mut self) {
            if let Err(error) = std::fs::remove_dir_all(&self.0) {
                eprintln!("temporary tree not removed: {error}");
            }
        }
    }

    const PACKAGES: [ReachPackage<'static>; 3] = [
        ReachPackage {
            name: "a",
            relative_root: "crates/a",
        },
        ReachPackage {
            name: "b",
            relative_root: "crates/b",
        },
        ReachPackage {
            name: "tool",
            relative_root: "tool",
        },
    ];

    /// `b` compiles `crates/a/src/shared/common.rs` through `#[path]`, and
    /// that file pulls in `support/extra.rs` with `include!`. `tool` reaches
    /// nothing outside its own directory.
    fn tree(label: &str) -> Result<Tree, String> {
        let tree = Tree::new(label)?;
        tree.write("crates/a/src/lib.rs", "pub mod shared;\npub mod other;\n")?;
        tree.write("crates/a/src/other.rs", "pub fn other() {}\n")?;
        tree.write(
            "crates/a/src/shared/common.rs",
            "include!(\"../../../../support/extra.rs\");\n",
        )?;
        tree.write("support/extra.rs", "#[test]\nfn extra() {}\n")?;
        tree.write(
            "crates/b/src/main.rs",
            "#[path = \"../../a/src/shared/common.rs\"]\nmod common;\nfn main() {}\n",
        )?;
        tree.write(
            "tool/src/lib.rs",
            "const FIXTURE: &str = \"#[path = \\\"../../../../anything.rs\\\"] mod x;\";\n",
        )?;
        Ok(tree)
    }

    fn unreached(tree: &Tree, changed: &[&str]) -> Vec<String> {
        let changed = changed
            .iter()
            .map(|path| path.to_string())
            .collect::<Vec<_>>();
        unreached_packages(tree.root(), &changed, &PACKAGES)
    }

    #[test]
    fn a_change_reaches_its_own_package_and_every_package_that_compiles_it() -> Result<(), String> {
        let tree = tree("own")?;
        let cases: [(&[&str], &[&str]); 7] = [
            // Inside `a` only: `b` and `tool` cannot list differently.
            (&["crates/a/src/other.rs"], &["b", "tool"]),
            (&["crates/a/tests/it.rs"], &["b", "tool"]),
            // `b` compiles a file in this directory through `#[path]`.
            (&["crates/a/src/shared/common.rs"], &["tool"]),
            (&["crates/a/src/shared/sibling.rs"], &["tool"]),
            // `a` includes this file itself; `b` reaches it transitively
            // through the `#[path]` file that includes it.
            (&["support/extra.rs"], &["tool"]),
            // A path outside every package and its reach reaches nothing.
            (&["docs/guide.md"], &["a", "b", "tool"]),
            (&["tool/src/lib.rs", "crates/b/src/main.rs"], &["a"]),
        ];
        for (changed, expected) in cases {
            let observed = unreached(&tree, changed);
            if observed != expected {
                return Err(format!(
                    "{changed:?}: unreached {observed:?}, expected {expected:?}"
                ));
            }
        }
        Ok(())
    }

    /// A package at the repository root holds every path; an unreadable
    /// package is reached rather than skipped.
    #[test]
    fn a_root_package_or_an_unreadable_package_is_always_reached() -> Result<(), String> {
        let tree = tree("root")?;
        let packages = [
            ReachPackage {
                name: "root",
                relative_root: "",
            },
            ReachPackage {
                name: "missing",
                relative_root: "crates/missing",
            },
        ];
        let observed = unreached_packages(tree.root(), &["docs/guide.md".to_string()], &packages);
        if !observed.is_empty() {
            return Err(format!("unreached {observed:?}, expected none"));
        }
        Ok(())
    }

    #[test]
    fn included_paths_reads_path_attributes_and_include_macros_only() {
        let text = concat!(
            "#[path = \"../x/a.rs\"]\nmod a;\n",
            "#[path=\"b.rs\"] mod b;\n",
            "include!(\"gen/c.rs\");\n",
            "include_str!(\"data.txt\");\n",
            "#[pathological]\n",
            "const S: &str = \"#[path = \\\"../../e.rs\\\"]\";\n",
        );
        assert_eq!(included_paths(text), ["../x/a.rs", "b.rs", "gen/c.rs"]);
    }
}
