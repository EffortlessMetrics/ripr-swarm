//! End-to-end pin: an associated type does not make a same-named inherent
//! type ambiguous (#17827).
//!
//! itoa declares `pub struct Buffer` and, in its sealed trait and the impls
//! `impl_Integer!` spells, an associated `type Buffer`. A bare `Buffer` path
//! never names an associated type (that takes `Self::Buffer` or
//! `<T as Sealed>::Buffer`), so the workspace still has one type named
//! `Buffer`, and `let mut buffer = shape::Buffer::new(); buffer.format(0)` is
//! a direct call of `Buffer::format`.
//!
//! Controls: a second real `Buffer` (a struct or alias in a module, an alias
//! a macro arm emits, an alias inside another macro's call) keeps the name
//! ambiguous and the receiver untyped.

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

const ENTRY: &str = r#"pub struct Buffer {
    bytes: [u8; 4],
}

impl Buffer {
    pub fn new() -> Buffer {
        Buffer { bytes: [0; 4] }
    }

    pub fn format(&mut self, i: u64) -> &str {
        if i == 0 {
            self.bytes[0] = b'0';
            "0"
        } else {
            "n"
        }
    }
}
"#;

struct Fixture(PathBuf);

impl Fixture {
    fn create(lib: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-associated-type-name-{}-{}",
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

/// How `formats_zero` relates to the changed `Buffer::format` when the
/// library also holds `extra`.
fn relation(extra: &str) -> Result<(Option<RelationReason>, String), String> {
    let lib = format!("{ENTRY}{extra}");
    let fixture = Fixture::create(&lib)?;
    let finding = fixture.finding(&lib)?;
    let reason = finding
        .related_tests
        .iter()
        .find(|test| test.name == "formats_zero")
        .and_then(|test| test.relation_reason);
    let dump = format!(
        "with `{extra}`: class={} related={:?}",
        finding.class.as_str(),
        finding
            .related_tests
            .iter()
            .map(|test| (test.name.clone(), test.relation_reason))
            .collect::<Vec<_>>()
    );
    Ok((reason, dump))
}

fn assert_typed(extra: &str) -> Result<(), String> {
    let (reason, dump) = relation(extra)?;
    if reason == Some(RelationReason::DirectOwnerCall) {
        Ok(())
    } else {
        Err(format!(
            "one type is named Buffer, so the receiver is typed: {dump}"
        ))
    }
}

fn assert_untyped(extra: &str) -> Result<(), String> {
    let (reason, dump) = relation(extra)?;
    if reason == Some(RelationReason::DirectOwnerCall) {
        Err(format!(
            "a second type named Buffer must keep the receiver untyped: {dump}"
        ))
    } else {
        Ok(())
    }
}

/// The fixture itself: alone, `Buffer` types the receiver.
#[test]
fn sole_type_types_the_receiver() -> Result<(), String> {
    assert_typed("")
}

#[test]
fn associated_type_of_a_trait_and_its_impl_is_not_a_second_type() -> Result<(), String> {
    assert_typed(
        r#"
pub trait Sealed: Copy {
    type Buffer: 'static;
}

impl Sealed for u64 {
    type Buffer = [u8; 20];
}
"#,
    )
}

/// itoa's spelling: the impls come from a `macro_rules!` body.
#[test]
fn associated_type_in_a_macro_rules_impl_is_not_a_second_type() -> Result<(), String> {
    assert_typed(
        r#"
pub trait Sealed: Copy {
    type Buffer: 'static;
}

macro_rules! impl_sealed {
    ($t:ty, $len:expr) => {
        impl Sealed for $t {
            type Buffer = [u8; $len];
        }
    };
}

impl_sealed!(u64, 20);
impl_sealed!(u128, 39);
"#,
    )
}

#[test]
fn second_struct_or_alias_in_a_module_keeps_the_name_ambiguous() -> Result<(), String> {
    assert_untyped("\npub mod alt {\n    pub struct Buffer;\n}\n")?;
    assert_untyped("\npub mod alt {\n    pub type Buffer = [u8; 20];\n}\n")
}

/// The arm's matcher spells `impl`, but what it emits is a module-level alias.
#[test]
fn alias_a_macro_arm_emits_keeps_the_name_ambiguous() -> Result<(), String> {
    assert_untyped(
        r#"
pub mod alt {
    macro_rules! alias {
        (impl $t:ty) => {
            pub type Buffer = $t;
        };
    }
    alias!(impl u8);
}
"#,
    )
}

/// Another macro's call may emit its tokens anywhere, whatever they look like.
#[test]
fn alias_inside_another_macros_call_keeps_the_name_ambiguous() -> Result<(), String> {
    assert_untyped(
        r#"
macro_rules! lift {
    (impl $holder:ident { type $name:ident = $t:ty; }) => {
        pub mod alt {
            pub type $name = $t;
        }
    };
}

lift! {
    impl Holder {
        type Buffer = u8;
    }
}
"#,
    )
}

/// A local alias in a method body is a real type name in that body.
#[test]
fn alias_local_to_a_method_body_keeps_the_name_ambiguous() -> Result<(), String> {
    assert_untyped(
        r#"
pub struct Other;

impl Other {
    pub fn width(&self) -> usize {
        type Buffer = [u8; 20];
        core::mem::size_of::<Buffer>()
    }
}
"#,
    )
}
