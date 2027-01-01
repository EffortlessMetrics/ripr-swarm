//! Tuple-struct constructor receivers typed through crate-path imports (#21219).
//!
//! A test that calls `E(3).five()` must read as exercising the owner's `E`
//! when the test module imports the workspace's only tuple struct `E` through
//! `use crate::enc::E`, `use crate::E`, `use crate::enc::*`, or
//! `use super::{E}`, not only through `use super::*` / `use super::E` at the
//! file root (#18914).

#![cfg(feature = "lang-rust")]

use ripr::domain::RelationReason;
use ripr::{CheckInput, Finding, Mode, OutputFormat, check_workspace};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const MANIFEST: &str = "[package]\nname = \"shape\"\nversion = \"0.0.0\"\nedition = \"2024\"\npublish = false\n[workspace]\n";

const OLD_LINE: &str = "        self.0 * 5";
const NEW_LINE: &str = "        self.0 + 5";

const OWNER: &str = "pub struct E(u32);\n\nimpl E {\n    pub fn five(&self) -> u32 {\n        self.0 * 5\n    }\n}\n";

fn test_module(import: &str, call: &str) -> String {
    format!(
        "\nmod enc;\npub use enc::E;\n\n#[cfg(test)]\nmod tests {{\n    {import}\n\n    #[test]\n    fn reaches_owner() {{\n        assert_eq!({call}, 15);\n    }}\n}}\n"
    )
}

struct Fixture(PathBuf);

impl Fixture {
    fn create(files: &[(&str, &str)]) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-tuple-struct-crate-import-{}-{}",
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

    fn finding(&self, owner_source: &str) -> Result<Finding, String> {
        let owner_file = "src/enc.rs";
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

fn relation(import: &str, call: &str) -> Result<(Option<RelationReason>, String), String> {
    let lib = test_module(import, call);
    let fixture = Fixture::create(&[("src/lib.rs", &lib), ("src/enc.rs", OWNER)])?;
    let finding = fixture.finding(OWNER)?;
    let reason = finding
        .related_tests
        .iter()
        .find(|test| test.name == "reaches_owner")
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

#[test]
fn crate_path_imports_type_tuple_constructor_receiver() -> Result<(), String> {
    for import in [
        "use crate::enc::E;",
        "use crate::E;",
        "use crate::enc::*;",
        "use super::{E};",
    ] {
        let (reason, dump) = relation(import, "E(3).five()")?;
        if reason != Some(RelationReason::DirectOwnerCall) {
            return Err(format!("`{import}` must type `E(3).five()`: {dump}"));
        }
    }
    Ok(())
}

#[test]
fn associated_constructor_stays_typed_under_crate_path_import() -> Result<(), String> {
    let owner = "pub struct E(u32);\n\nimpl E {\n    pub fn new(v: u32) -> Self { Self(v) }\n    pub fn five(&self) -> u32 {\n        self.0 * 5\n    }\n}\n";
    let lib = test_module("use crate::enc::E;", "E::new(3).five()");
    let fixture = Fixture::create(&[("src/lib.rs", &lib), ("src/enc.rs", owner)])?;
    let finding = fixture.finding(owner)?;
    let reason = finding
        .related_tests
        .iter()
        .find(|test| test.name == "reaches_owner")
        .and_then(|test| test.relation_reason);
    if reason == Some(RelationReason::DirectOwnerCall) {
        Ok(())
    } else {
        Err(format!(
            "associated constructor control regressed: {:?}",
            finding.related_tests
        ))
    }
}

#[test]
fn rival_meaning_keeps_tuple_constructor_receiver_untyped() -> Result<(), String> {
    for (extra, import, call) in [
        (
            "pub fn E(_: u32) -> u32 { 0 }\n",
            "use crate::enc::E;",
            "E(3).five()",
        ),
        (
            "pub const E: fn(u32) -> u32 = |_| 0;\n",
            "use crate::E;",
            "E(3).five()",
        ),
        (
            "pub mod other { pub fn E(_: u32) -> u32 { 0 } }\npub use other::E;\n",
            "use crate::enc::*;",
            "E(3).five()",
        ),
        (
            "pub mod dup { pub struct E(pub u32); }\n",
            "use super::{E};",
            "E(3).five()",
        ),
        ("", "use crate::other::X as E;", "E(3).five()"),
        ("", "use external_dep::E;", "E(3).five()"),
        ("", "use external_dep::*;", "E(3).five()"),
        (
            "pub mod other { pub enum Choice { E(u32) } }\n",
            "use crate::other::Choice::E;",
            "E(3).five()",
        ),
    ] {
        let lib = format!(
            "{extra}{}{}",
            test_module(import, call),
            if import.contains("other::X") {
                "mod other { pub fn X(_: u32) -> u32 { 0 } }\n"
            } else {
                ""
            }
        );
        let fixture = Fixture::create(&[("src/lib.rs", &lib), ("src/enc.rs", OWNER)])?;
        let finding = fixture.finding(OWNER)?;
        let reason = finding
            .related_tests
            .iter()
            .find(|test| test.name == "reaches_owner")
            .and_then(|test| test.relation_reason);
        if reason == Some(RelationReason::DirectOwnerCall) {
            return Err(format!(
                "rival meaning must not type the receiver ({import}): {:?}",
                finding.related_tests
            ));
        }
    }
    Ok(())
}
