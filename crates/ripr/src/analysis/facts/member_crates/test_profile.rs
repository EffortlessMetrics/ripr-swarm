//! Whether the default `test` profile still decides a build option
//! (`debug-assertions`, `overflow-checks`) for the package owning a file.
//!
//! Cargo turns both on under `cargo test`. A `[profile.dev]` or
//! `[profile.test]` table in the workspace manifest or a `.cargo/config`,
//! a package override inside one, or a `rustflags` entry may turn them off.

use super::{MemberCrates, below_root, lexical, parse_manifest, read_manifest, snapshot_root};
use std::path::Path;

/// The options the default `test` profile turns on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TestProfileOption {
    DebugAssertions,
    OverflowChecks,
}

/// Per option, whether nothing in the analyzed tree may turn it off.
#[derive(Clone, Copy, Debug)]
pub(super) struct TestProfile {
    debug_assertions: bool,
    overflow_checks: bool,
}

impl TestProfile {
    const DEFAULT: Self = Self {
        debug_assertions: true,
        overflow_checks: true,
    };
    const UNKNOWN: Self = Self {
        debug_assertions: false,
        overflow_checks: false,
    };

    fn restrict(&mut self, may_turn_off: impl Fn(&str) -> bool) {
        self.debug_assertions &= !may_turn_off("debug-assertions");
        self.overflow_checks &= !may_turn_off("overflow-checks");
    }
}

impl MemberCrates {
    /// Whether a plain `cargo test` builds `file` (root-relative) with
    /// `option` on, as far as the manifests and `.cargo/config` files from its
    /// directory up to the analyzed root say. `false` when one of them may
    /// turn it off or cannot be read, and for a package naming
    /// `package.workspace`, whose workspace manifest this does not look for.
    /// Environment variables and files above the root are not read.
    pub(crate) fn test_profile_keeps(&self, file: &Path, option: TestProfileOption) -> bool {
        let Some(root) = &self.root else {
            return true;
        };
        let directory = file.parent().map(lexical).unwrap_or_default();
        let known = self
            .test_profiles
            .lock()
            .ok()
            .and_then(|memo| memo.get(&directory).copied());
        let profile = known.unwrap_or_else(|| {
            let read = read_profile(&lexical(root), &directory).unwrap_or(TestProfile::UNKNOWN);
            if let Ok(mut memo) = self.test_profiles.lock() {
                memo.insert(directory, read);
            }
            read
        });
        match option {
            TestProfileOption::DebugAssertions => profile.debug_assertions,
            TestProfileOption::OverflowChecks => profile.overflow_checks,
        }
    }
}

fn read_profile(root: &Path, directory: &Path) -> Option<TestProfile> {
    let directory = lexical(&root.join(directory));
    let read_root = snapshot_root(root)?;
    let mut profile = TestProfile::DEFAULT;
    for directory in directory.ancestors() {
        let Some(relative) = below_root(directory, root) else {
            break;
        };
        match read_manifest(root, directory, true) {
            Ok(Some(text)) => {
                let manifest = parse_manifest(&text)?;
                if manifest
                    .get("package")
                    .is_some_and(|package| package.get("workspace").is_some())
                {
                    return None;
                }
                profile.restrict(|key| profiles_may_turn_off(&manifest, key));
            }
            Ok(None) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return None,
        }
        for name in ["config", "config.toml"] {
            let path = relative.join(".cargo").join(name);
            if let Some(config) = read_config(&read_root, &path)? {
                // An `include` can bring in any of the tables read here.
                if config.contains_key("include") {
                    return None;
                }
                profile.restrict(|key| {
                    profiles_may_turn_off(&config, key)
                        || ["build", "target", "host"]
                            .iter()
                            .filter_map(|table| config.get(*table))
                            .any(|table| names_option(table, key))
                });
            }
        }
    }
    Some(profile)
}

/// A `.cargo/config` of the analyzed tree: `Some(None)` when there is none,
/// `None` when it cannot be read.
fn read_config(read_root: &Path, path: &Path) -> Option<Option<toml::Table>> {
    match crate::analysis::committed_source::read_source_bytes(read_root, path) {
        Ok(Some(bytes)) if bytes.len() as u64 <= crate::bounded_input::MAX_METADATA_TOML_BYTES => {
            String::from_utf8(bytes).ok()?.parse().ok().map(Some)
        }
        Ok(Some(_)) => None,
        Ok(None) => Some(None),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(None),
        Err(_) => None,
    }
}

/// Whether the `dev` profile, which `test` inherits, or the `test` profile
/// sets `key` to anything but `true`, for one package or for all.
fn profiles_may_turn_off(table: &toml::Table, key: &str) -> bool {
    fn sets(value: &toml::Value, key: &str) -> bool {
        value.as_table().is_some_and(|table| {
            table.iter().any(|(name, value)| {
                (name == key && value.as_bool() != Some(true)) || sets(value, key)
            })
        })
    }
    ["dev", "test"]
        .iter()
        .filter_map(|name| table.get("profile")?.get(*name))
        .any(|profile| sets(profile, key))
}

/// Whether any string under `value` names `key`, as
/// `rustflags = ["-Cdebug-assertions=off"]` does.
fn names_option(value: &toml::Value, key: &str) -> bool {
    match value {
        toml::Value::String(text) => text.contains(key) || text.contains(&key.replace('-', "_")),
        toml::Value::Array(items) => items.iter().any(|item| names_option(item, key)),
        toml::Value::Table(table) => table.values().any(|item| names_option(item, key)),
        _ => false,
    }
}
