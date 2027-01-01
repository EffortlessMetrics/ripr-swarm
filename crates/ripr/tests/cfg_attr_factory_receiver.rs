//! End-to-end pin for receiver typing through a constructor that carries a
//! `cfg_attr` (#17827).
//!
//! itoa spells `#[cfg_attr(feature = "no-panic", no_panic)]` on `Buffer::new`
//! and `Buffer::format`. A `cfg_attr` cannot remove the item it sits on; only
//! a `cfg` it introduces can. So `let mut buffer = shape::Buffer::new();
//! buffer.format(0)` still types `buffer` as `Buffer`, and the test is a
//! direct call of `Buffer::format`.
//!
//! Controls: a plain `cfg`, and every `cfg_attr` spelling that introduces a
//! `cfg` ripr cannot show to hold in both the test build and the plain build
//! integration tests link, keep the receiver untyped.

#![cfg(feature = "lang-rust")]

use ripr::domain::RelationReason;
use ripr::{CheckInput, Finding, Mode, OutputFormat, check_workspace};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const MANIFEST: &str = "[package]\nname = \"shape\"\nversion = \"0.0.0\"\nedition = \"2024\"\npublish = false\n[workspace]\n";

const OLD_LINE: &str = "        if i == 0 {";
const NEW_LINE: &str = "        if i != 0 {";

const TEST_FILE: &str = r#"#[test]
fn formats_zero() {
    let mut buffer = shape::Buffer::new();
    let text = buffer.format(0);
    assert_eq!(text, "0");
}
"#;

/// The library with `factory_attribute` on `Buffer::new` and
/// `method_attribute` on `Buffer::format` (each may be empty).
fn lib(factory_attribute: &str, method_attribute: &str) -> String {
    format!(
        r#"pub struct Buffer {{
    bytes: [u8; 4],
}}

impl Buffer {{
    {factory_attribute}
    pub fn new() -> Buffer {{
        Buffer {{ bytes: [0; 4] }}
    }}

    {method_attribute}
    pub fn format(&mut self, i: u64) -> &str {{
        if i == 0 {{
            self.bytes[0] = b'0';
            "0"
        }} else {{
            "n"
        }}
    }}
}}
"#
    )
}

struct Fixture(PathBuf);

impl Fixture {
    fn create(lib: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-cfg-attr-factory-receiver-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
        std::fs::create_dir_all(root.join("tests")).map_err(|error| error.to_string())?;
        let fixture = Self(root);
        fixture.write("Cargo.toml", MANIFEST)?;
        fixture.write("src/lib.rs", lib)?;
        fixture.write("tests/format.rs", TEST_FILE)?;
        Ok(fixture)
    }

    fn write(&self, relative: &str, contents: &str) -> Result<(), String> {
        std::fs::write(self.0.join(relative), contents)
            .map_err(|error| format!("write {relative}: {error}"))
    }

    /// The finding on the changed zero check of `Buffer::format`.
    fn finding(&self, lib: &str) -> Result<Finding, String> {
        let changed = lib.replacen(OLD_LINE, NEW_LINE, 1);
        if changed == lib {
            return Err(format!("setup: `{OLD_LINE}` missing from the fixture"));
        }
        self.write("src/lib.rs", &changed)?;
        let line = changed
            .lines()
            .position(|line| line == NEW_LINE)
            .ok_or_else(|| format!("setup: `{NEW_LINE}` is not a whole line"))?
            + 1;
        let diff = format!(
            "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{line},1 +{line},1 @@\n-{OLD_LINE}\n+{NEW_LINE}\n"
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
            .filter(|finding| path_ends_with(&finding.probe.location.file, "src/lib.rs"))
            .filter(|finding| finding.probe.location.line == line)
            .collect();
        match on_line.as_slice() {
            [finding] => Ok((*finding).clone()),
            other => Err(format!(
                "setup: expected one finding on src/lib.rs:{line}, got {}",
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

/// How `formats_zero` relates to the changed owner, with a dump for messages.
fn relation(
    factory_attribute: &str,
    method_attribute: &str,
) -> Result<(Option<RelationReason>, String), String> {
    let lib = lib(factory_attribute, method_attribute);
    let fixture = Fixture::create(&lib)?;
    let finding = fixture.finding(&lib)?;
    let reason = finding
        .related_tests
        .iter()
        .find(|test| test.name == "formats_zero")
        .and_then(|test| test.relation_reason);
    let dump = format!(
        "factory attribute `{factory_attribute}`: class={} related={:?}",
        finding.class.as_str(),
        finding
            .related_tests
            .iter()
            .map(|test| (test.name.clone(), test.relation_reason))
            .collect::<Vec<_>>()
    );
    Ok((reason, dump))
}

fn assert_typed(factory_attribute: &str, method_attribute: &str) -> Result<(), String> {
    let (reason, dump) = relation(factory_attribute, method_attribute)?;
    if reason == Some(RelationReason::DirectOwnerCall) {
        Ok(())
    } else {
        Err(format!(
            "the receiver must be typed through the constructor: {dump}"
        ))
    }
}

fn assert_untyped(factory_attribute: &str) -> Result<(), String> {
    let (reason, dump) = relation(factory_attribute, "")?;
    if reason == Some(RelationReason::DirectOwnerCall) {
        Err(format!(
            "a constructor a cfg may remove must not type the receiver: {dump}"
        ))
    } else {
        Ok(())
    }
}

/// The fixture itself: without any attribute the test is a direct call.
#[test]
fn plain_constructor_types_the_receiver() -> Result<(), String> {
    assert_typed("", "")
}

/// The itoa spelling, on the constructor and on the method.
#[test]
fn cfg_attr_introducing_an_ordinary_attribute_keeps_the_receiver_typed() -> Result<(), String> {
    let attribute = r#"#[cfg_attr(feature = "no-panic", no_panic)]"#;
    assert_typed(attribute, attribute)
}

#[test]
fn cfg_attr_introducing_several_ordinary_attributes_keeps_the_receiver_typed() -> Result<(), String>
{
    assert_typed(r#"#[cfg_attr(feature = "no-panic", inline, no_panic)]"#, "")?;
    assert_typed(
        r#"#[cfg_attr(feature = "a", cfg_attr(feature = "b", inline))]"#,
        "",
    )
}

#[test]
fn plain_cfg_on_the_constructor_keeps_the_receiver_untyped() -> Result<(), String> {
    assert_untyped(r#"#[cfg(feature = "no-panic")]"#)
}

#[test]
fn cfg_attr_introducing_a_cfg_keeps_the_receiver_untyped() -> Result<(), String> {
    for attribute in [
        r#"#[cfg_attr(feature = "no-panic", cfg(feature = "other"))]"#,
        r#"#[cfg_attr(feature = "a", inline, cfg(feature = "c"))]"#,
        r#"#[cfg_attr(feature = "a", cfg_attr(feature = "b", cfg(feature = "c")))]"#,
        r#"#[cfg_attr(feature = "a", r#cfg(feature = "c"))]"#,
    ] {
        assert_untyped(attribute)?;
    }
    Ok(())
}

/// The constructor is present in one build and gone in the other. An
/// integration test links the plain build, a unit test the test build, so
/// neither spelling is always available.
#[test]
fn cfg_attr_removing_the_constructor_in_one_build_keeps_the_receiver_untyped() -> Result<(), String>
{
    assert_untyped("#[cfg_attr(not(test), cfg(any()))]")?;
    assert_untyped("#[cfg_attr(test, cfg(any()))]")
}
