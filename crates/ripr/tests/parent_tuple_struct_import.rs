//! End-to-end pin for a test module that imports its tuple struct by name
//! (#18914).
//!
//! unicase's `src/unicode/mod.rs` declares `pub struct Unicode<S>(pub S)` and
//! its in-file tests write `use super::Unicode;` before
//! `Unicode("Maße").to_folded_case()`. The receiver readers refused any
//! enclosing-module import of the constructor's name, so that test was only a
//! name match while the same test under `use super::*;` was a direct call.
//! `super::Wrap` from a test module at the file root, where the root declares
//! the tuple struct `Wrap`, can only be that struct's constructor.
//!
//! Controls: a renamed import and an import of another module's same-named
//! free function stay untyped, and a test whose own file declares a different
//! `Wrap` is not credited with the changed owner in another file.

#![cfg(feature = "lang-rust")]

use ripr::domain::RelationReason;
use ripr::{CheckInput, Finding, Mode, OutputFormat, check_workspace};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const MANIFEST: &str = "[package]\nname = \"shape\"\nversion = \"0.0.0\"\nedition = \"2024\"\npublish = false\n[workspace]\n";

const OLD_LINE: &str = "        self.0 * 2";
const NEW_LINE: &str = "        self.0 + 2";

const OWNER: &str = "pub struct Wrap(pub u32);\n\nimpl Wrap {\n    pub fn doubled(&self) -> u32 {\n        self.0 * 2\n    }\n}\n";

/// A test module importing with `import` and calling `call` in an exact
/// assertion.
fn test_module(import: &str, call: &str) -> String {
    format!(
        "\n#[cfg(test)]\nmod tests {{\n    {import}\n\n    #[test]\n    fn doubles() {{\n        assert_eq!({call}, 8);\n    }}\n}}\n"
    )
}

struct Fixture(PathBuf);

impl Fixture {
    fn create(files: &[(&str, &str)]) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-parent-tuple-struct-import-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
        let fixture = Self(root);
        fixture.write("Cargo.toml", MANIFEST)?;
        for (relative, contents) in files {
            fixture.write(relative, contents)?;
        }
        Ok(fixture)
    }

    fn write(&self, relative: &str, contents: &str) -> Result<(), String> {
        std::fs::write(self.0.join(relative), contents)
            .map_err(|error| format!("write {relative}: {error}"))
    }

    /// The finding on the changed `self.0 * 2` line of `owner_file`.
    fn finding(&self, owner_file: &str, owner_source: &str) -> Result<Finding, String> {
        let changed = owner_source.replacen(OLD_LINE, NEW_LINE, 1);
        if changed == owner_source {
            return Err(format!("setup: `{OLD_LINE}` missing from {owner_file}"));
        }
        self.write(owner_file, &changed)?;
        let line = changed
            .lines()
            .position(|line| line == NEW_LINE)
            .ok_or_else(|| format!("setup: `{NEW_LINE}` is not a whole line"))?
            + 1;
        let diff = format!(
            "diff --git a/{owner_file} b/{owner_file}\n--- a/{owner_file}\n+++ b/{owner_file}\n@@ -{line},1 +{line},1 @@\n-{OLD_LINE}\n+{NEW_LINE}\n"
        );
        self.write("change.diff", &diff)?;
        let output = check_workspace(CheckInput {
            root: self.0.clone(),
            diff_file: Some(self.0.join("change.diff")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        let on_line: Vec<&Finding> = output
            .findings
            .iter()
            .filter(|finding| path_ends_with(&finding.probe.location.file, owner_file))
            .filter(|finding| finding.probe.location.line == line)
            .collect();
        match on_line.as_slice() {
            [finding] => Ok((*finding).clone()),
            other => Err(format!(
                "setup: expected one finding on {owner_file}:{line}, got {}",
                other.len()
            )),
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn path_ends_with(path: &Path, suffix: &str) -> bool {
    path.to_string_lossy().replace('\\', "/").ends_with(suffix)
}

/// How `doubles` relates to the changed owner, with a dump for messages.
fn relation(
    files: &[(&str, &str)],
    owner_file: &str,
) -> Result<(Option<RelationReason>, String), String> {
    let owner_source = files
        .iter()
        .find(|(path, _)| *path == owner_file)
        .map(|(_, source)| *source)
        .ok_or("setup: owner file missing")?;
    let fixture = Fixture::create(files)?;
    let finding = fixture.finding(owner_file, owner_source)?;
    let reason = finding
        .related_tests
        .iter()
        .find(|test| test.name == "doubles")
        .and_then(|test| test.relation_reason);
    let dump = format!(
        "class={} related={:?}",
        finding.class.as_str(),
        finding
            .related_tests
            .iter()
            .map(|test| (test.name.clone(), test.relation_reason))
            .collect::<Vec<_>>()
    );
    Ok((reason, dump))
}

/// The one-file crate: the owner, then a test module written with `import`.
fn same_file_relation(
    import: &str,
    call: &str,
) -> Result<(Option<RelationReason>, String), String> {
    let lib = format!("{OWNER}{}", test_module(import, call));
    relation(&[("src/lib.rs", &lib)], "src/lib.rs")
}

#[test]
fn glob_import_types_the_tuple_constructor_receiver() -> Result<(), String> {
    let (reason, dump) = same_file_relation("use super::*;", "Wrap(4).doubled()")?;
    if reason == Some(RelationReason::DirectOwnerCall) {
        Ok(())
    } else {
        Err(format!(
            "setup: the glob import must type the receiver: {dump}"
        ))
    }
}

#[test]
fn named_super_import_types_the_tuple_constructor_receiver() -> Result<(), String> {
    for import in ["use super::Wrap;", "use super::{Wrap};"] {
        let (reason, dump) = same_file_relation(import, "Wrap(4).doubled()")?;
        if reason != Some(RelationReason::DirectOwnerCall) {
            return Err(format!("`{import}` must type `Wrap(4)`: {dump}"));
        }
    }
    // The constructor bound first reads the same under the named import as
    // under the glob.
    let call = "{ let wrap = Wrap(4); wrap.doubled() }";
    let (glob, glob_dump) = same_file_relation("use super::*;", call)?;
    let (named, named_dump) = same_file_relation("use super::Wrap;", call)?;
    if named == glob {
        Ok(())
    } else {
        Err(format!(
            "`let wrap = Wrap(4);` reads differently: glob {glob_dump}, named {named_dump}"
        ))
    }
}

#[test]
fn renamed_or_foreign_import_keeps_the_receiver_untyped() -> Result<(), String> {
    let (reason, dump) = same_file_relation("use super::Wrap as W;", "W(4).doubled()")?;
    if reason == Some(RelationReason::DirectOwnerCall) {
        return Err(format!("a renamed import must not type `W(4)`: {dump}"));
    }
    // `other::Wrap` is a free function here, so `Wrap(4)` is not the struct.
    let lib = format!(
        "{OWNER}\npub mod other {{\n    pub fn Wrap(v: u32) -> u32 {{\n        v + 1\n    }}\n}}\n{}",
        test_module("use crate::other::Wrap;", "Wrap(4).doubled()")
    );
    let (reason, dump) = relation(&[("src/lib.rs", &lib)], "src/lib.rs")?;
    if reason == Some(RelationReason::DirectOwnerCall) {
        Err(format!(
            "an imported free function must not type the receiver: {dump}"
        ))
    } else {
        Ok(())
    }
}

/// The test's own file declares another `Wrap` with its own `doubled`: the
/// test calls that one, never the changed owner in `src/a.rs`.
#[test]
fn named_import_of_another_files_same_named_struct_is_not_the_owner() -> Result<(), String> {
    let other = format!(
        "pub struct Wrap(pub u32);\n\nimpl Wrap {{\n    pub fn doubled(&self) -> u32 {{\n        self.0 * 3\n    }}\n}}\n{}",
        test_module("use super::Wrap;", "Wrap(4).doubled()")
    );
    let (reason, dump) = relation(
        &[
            ("src/lib.rs", "pub mod a;\npub mod b;\n"),
            ("src/a.rs", OWNER),
            ("src/b.rs", &other),
        ],
        "src/a.rs",
    )?;
    if reason == Some(RelationReason::DirectOwnerCall) {
        Err(format!(
            "a same-named struct in the test's own file must not type the receiver as the owner: {dump}"
        ))
    } else {
        Ok(())
    }
}
