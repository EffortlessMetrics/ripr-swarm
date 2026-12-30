//! End-to-end pin for the bitflags-shaped trait-default `.contains` false
//! link (#11113).
//!
//! A `Vec<(&str, TestFlags)>` receiver calls `slice::contains`, never the
//! trait default `Flags::contains`. The std-receiver demotion from #11208
//! must hold when a `macro_rules!` declares `TestFlags` and implements
//! `Flags` for it, as a bitflags-shaped crate does, and when the impl's self
//! type is an `$name:ident` metavariable that no local macro call can bind to
//! `Vec` (the real crate's `impl $crate::Flags for $PublicBitFlags`). Where
//! the macro does not establish the impl's self type (a `ty` metavariable,
//! an identifier a local call passes as `Vec`, or `Vec` itself), the relation
//! keeps today's credit. Relating a `TestFlags::contains` path argument to
//! the trait owner is out of scope.

#![cfg(feature = "lang-rust")]

use ripr::domain::RelationReason;
use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const MANIFEST: &str = "[package]\nname = \"bitflags-trait-receiver\"\nversion = \"0.0.0\"\nedition = \"2024\"\npublish = false\n[workspace]\n";

const TRAITS: &str = r#"pub trait Flags: Sized + Copy {
    fn bits(&self) -> u8;

    fn intersects(&self, other: Self) -> bool {
        self.bits() & other.bits() != 0
    }

    fn contains(&self, other: Self) -> bool {
        self.bits() & other.bits() != other.bits()
    }
}
"#;

const TESTS_MOD: &str = "mod contains;\n";

const MACRO_LIB: &str = r#"pub mod traits;
pub use traits::Flags;

#[macro_export]
macro_rules! test_flags {
    () => {
        #[derive(Clone, Copy, PartialEq, Eq)]
        struct TestFlags {
            bits: u8,
        }
        impl TestFlags {
            const A: Self = Self { bits: 0b01 };
            const B: Self = Self { bits: 0b10 };
        }
        impl $crate::Flags for TestFlags {
            fn bits(&self) -> u8 {
                self.bits
            }
        }
    };
}

#[cfg(test)]
mod tests;
"#;

const MACRO_CONTAINS: &str = r#"crate::test_flags!();

#[test]
fn cases() {
    let value: Vec<(&str, TestFlags)> = vec![("A", TestFlags::A), ("B", TestFlags::B)];
    for (name, _) in &value {
        let _ = name;
    }
    assert!(value.contains(&("A", TestFlags::A)));
}
"#;

const DIRECT_CONTAINS: &str = r#"crate::test_flags!();

#[test]
fn cases() {
    let value = TestFlags::A;
    assert!(value.contains(TestFlags::A));
}
"#;

/// The macro's impl self type is a metavariable: which type gets the impl is
/// decided at the call site, which this rule does not read.
const METAVAR_LIB: &str = r#"pub mod traits;
pub use traits::Flags;

#[macro_export]
macro_rules! test_flags {
    ($name:ident) => {
        #[derive(Clone, Copy, PartialEq, Eq)]
        struct $name {
            bits: u8,
        }
        impl $name {
            const A: Self = Self { bits: 0b01 };
            const B: Self = Self { bits: 0b10 };
        }
        impl $crate::Flags for $name {
            fn bits(&self) -> u8 {
                self.bits
            }
        }
    };
}

#[cfg(test)]
mod tests;
"#;

/// The real crate's shape: the declaring macro hands an `$name:ident` to an
/// implementing macro, which names the trait in a qualified path and has a
/// lifetime-generic impl, and a call's doc comment says "Flags".
const CHAINED_METAVAR_LIB: &str = r#"pub mod traits;
pub use traits::Flags;

#[macro_export]
macro_rules! test_flags {
    ($(#[$outer:meta])* $name:ident) => {
        $(#[$outer])*
        #[derive(Clone, Copy, PartialEq, Eq)]
        struct $name {
            bits: u8,
        }
        $crate::__impl_flags! { $name }
    };
}

test_flags! {
    /// Flags for the impl checks below
    Extra
}

#[macro_export]
macro_rules! __impl_flags {
    ($PublicBitFlags:ident) => {
        impl $PublicBitFlags {
            const A: Self = Self { bits: 0b01 };
            const B: Self = Self { bits: 0b10 };
            fn first() -> u8 {
                <$PublicBitFlags as $crate::Flags>::bits(&$PublicBitFlags::A)
            }
        }
        impl $crate::Flags for $PublicBitFlags {
            fn bits(&self) -> u8 {
                self.bits
            }
        }
        impl<'a> From<&'a u8> for $PublicBitFlags {
            fn from(bits: &'a u8) -> Self {
                Self { bits: *bits }
            }
        }
    };
}

#[cfg(test)]
mod tests;
"#;

/// The impl's self type is a `ty` metavariable, which may be `Vec<u8>`.
const TY_METAVAR_LIB: &str = r#"pub mod traits;
pub use traits::Flags;

#[macro_export]
macro_rules! test_flags {
    ($name:ident, $self_ty:ty) => {
        #[derive(Clone, Copy, PartialEq, Eq)]
        struct $name {
            bits: u8,
        }
        impl $name {
            const A: Self = Self { bits: 0b01 };
            const B: Self = Self { bits: 0b10 };
        }
        impl $crate::Flags for $self_ty {
            fn bits(&self) -> u8 {
                0
            }
        }
    };
}

#[cfg(test)]
mod tests;
"#;

const TY_METAVAR_CONTAINS: &str = r#"crate::test_flags!(TestFlags, TestFlags);

#[test]
fn cases() {
    let value: Vec<(&str, TestFlags)> = vec![("A", TestFlags::A), ("B", TestFlags::B)];
    assert!(value.contains(&("A", TestFlags::A)));
}
"#;

/// `METAVAR_LIB` plus two `$name:ident` macros that a call can bind to `Vec`
/// or a name for `Vec<u8>`: `impl Flags for Vec<u8>` is then real, so a `Vec`
/// receiver may run the default.
fn ident_bound_to_vec_lib(call: &str) -> String {
    METAVAR_LIB.replace(
        "#[cfg(test)]",
        &format!(
            r#"#[macro_export]
macro_rules! impl_bits {{
    ($head:ident) => {{
        impl $crate::Flags for $head<u8> {{
            fn bits(&self) -> u8 {{
                self.len() as u8
            }}
        }}
    }};
}}

#[macro_export]
macro_rules! impl_bytes {{
    ($t:ident) => {{
        impl $crate::Flags for $t {{
            fn bits(&self) -> u8 {{
                self.len() as u8
            }}
        }}
    }};
}}

{call}

#[cfg(test)]"#
        ),
    )
}

const METAVAR_CONTAINS: &str = r#"crate::test_flags!(TestFlags);

#[test]
fn cases() {
    let value: Vec<(&str, TestFlags)> = vec![("A", TestFlags::A), ("B", TestFlags::B)];
    assert!(value.contains(&("A", TestFlags::A)));
}
"#;

/// The macro implements the trait for `Vec` as well as for its own type, so
/// `value.contains(..)` on a `Vec` can be the trait default method.
const VEC_IMPL_LIB: &str = r#"pub mod traits;
pub use traits::Flags;

#[macro_export]
macro_rules! test_flags {
    () => {
        #[derive(Clone, Copy, PartialEq, Eq)]
        struct TestFlags {
            bits: u8,
        }
        impl TestFlags {
            const A: Self = Self { bits: 0b01 };
            const B: Self = Self { bits: 0b10 };
        }
        impl $crate::Flags for TestFlags {
            fn bits(&self) -> u8 {
                self.bits
            }
        }
        impl $crate::Flags for Vec<u8> {
            fn bits(&self) -> u8 {
                self.len() as u8
            }
        }
    };
}

#[cfg(test)]
mod tests;
"#;

/// A transforming macro: its definition never spells the trait name, and the
/// call's arguments (`impl Flags for Marker {}`) are input, not expansion. The
/// expansion implements `Flags` for `Vec<Marker>`, so a `Vec` receiver can
/// run the trait default method.
const TRANSFORM_LIB: &str = r#"pub mod traits;
pub use traits::Flags;

#[macro_export]
macro_rules! test_flags {
    () => {
        #[derive(Clone, Copy, PartialEq, Eq)]
        struct TestFlags {
            bits: u8,
        }
        impl TestFlags {
            const A: Self = Self { bits: 0b01 };
            const B: Self = Self { bits: 0b10 };
        }
        impl $crate::Flags for TestFlags {
            fn bits(&self) -> u8 {
                self.bits
            }
        }
    };
}

macro_rules! lift_to_vec {
    (struct $name:ident; impl $tr:ident for $target:ident {}) => {
        struct $name;
        impl $tr for Vec<$target> {
            fn bits(&self) -> u8 {
                self.len() as u8
            }
        }
    };
}

lift_to_vec!(struct Marker; impl Flags for Marker {});

#[cfg(test)]
mod tests;
"#;

/// The trait is re-exported under another name outside the macro, and the
/// macro implements it for `Vec<u8>` under that name.
const ALIAS_LIB: &str = r#"pub mod traits;
pub use traits::Flags;
pub use traits::Flags as CollectionOps;

#[macro_export]
macro_rules! test_flags {
    () => {
        #[derive(Clone, Copy, PartialEq, Eq)]
        struct TestFlags {
            bits: u8,
        }
        impl TestFlags {
            const A: Self = Self { bits: 0b01 };
            const B: Self = Self { bits: 0b10 };
        }
        impl $crate::Flags for TestFlags {
            fn bits(&self) -> u8 {
                self.bits
            }
        }
        impl $crate::CollectionOps for Vec<u8> {
            fn bits(&self) -> u8 {
                self.len() as u8
            }
        }
    };
}

#[cfg(test)]
mod tests;
"#;

/// The reduced crate from the #11113 reproduction: the macro is invoked in
/// `src/tests/mod.rs`, `iter.rs` calls `Vec::contains`, and `contains.rs`
/// hands `TestFlags::contains` to a helper.
const SPLIT_TESTS_MOD: &str = "crate::test_flags!();\nmod contains;\nmod iter;\n";

const SPLIT_CONTAINS: &str = r#"use super::*;
use crate::Flags;

#[test]
fn cases() {
    case(TestFlags::A, &[(TestFlags::A, true), (TestFlags::B, false)], TestFlags::contains);
}

#[track_caller]
fn case<T: Flags + std::fmt::Debug>(value: T, inputs: &[(T, bool)], inherent: impl FnOnce(&T, T) -> bool + Copy) {
    for (input, expected) in inputs {
        assert_eq!(*expected, inherent(&value, *input), "{:?}.contains({:?})", value, input);
    }
}
"#;

const SPLIT_ITER: &str = r#"use super::*;

#[test]
fn test_defined_names() {
    let all_named: Vec<(&str, TestFlags)> = vec![("A", TestFlags::A), ("B", TestFlags::B)];
    let expected_flag = &("A", TestFlags::A);
    assert!(all_named.contains(expected_flag));
}
"#;

const PLAIN_LIB: &str = r#"pub mod traits;
pub use traits::Flags;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct TestFlags {
    bits: u8,
}

impl TestFlags {
    pub const A: Self = Self { bits: 0b01 };
    pub const B: Self = Self { bits: 0b10 };
}

impl Flags for TestFlags {
    fn bits(&self) -> u8 {
        self.bits
    }
}

#[cfg(test)]
mod tests;
"#;

const PLAIN_CONTAINS: &str = r#"use crate::TestFlags;

#[test]
fn cases() {
    let value: Vec<(&str, TestFlags)> = vec![("A", TestFlags::A), ("B", TestFlags::B)];
    for (name, _) in &value {
        let _ = name;
    }
    assert!(value.contains(&("A", TestFlags::A)));
}
"#;

const OLD_CONTAINS_BODY: &str = "        self.bits() & other.bits() == other.bits()";
const NEW_CONTAINS_BODY: &str = "        self.bits() & other.bits() != other.bits()";

struct Fixture(PathBuf);

impl Fixture {
    fn create(lib: &str, contains: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-bitflags-trait-receiver-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src/tests")).map_err(|error| error.to_string())?;
        let fixture = Self(root);
        fixture.write("Cargo.toml", MANIFEST)?;
        fixture.write("src/lib.rs", lib)?;
        fixture.write("src/traits.rs", TRAITS)?;
        fixture.write("src/tests/mod.rs", TESTS_MOD)?;
        fixture.write("src/tests/contains.rs", contains)?;
        let diff = one_line_replace_diff(
            "src/traits.rs",
            TRAITS,
            OLD_CONTAINS_BODY,
            NEW_CONTAINS_BODY,
        )?;
        fixture.write("change.diff", &diff)?;
        Ok(fixture)
    }

    /// The macro crate with the reproduction's `src/tests` layout.
    fn create_split_tests() -> Result<Self, String> {
        let fixture = Self::create(MACRO_LIB, SPLIT_CONTAINS)?;
        fixture.write("src/tests/mod.rs", SPLIT_TESTS_MOD)?;
        fixture.write("src/tests/iter.rs", SPLIT_ITER)?;
        Ok(fixture)
    }

    fn write(&self, relative: &str, contents: &str) -> Result<(), String> {
        std::fs::write(self.0.join(relative), contents)
            .map_err(|error| format!("write {relative}: {error}"))
    }

    fn contains_finding(&self) -> Result<Finding, String> {
        let output = check_workspace(CheckInput {
            root: self.0.clone(),
            diff_file: Some(self.0.join("change.diff")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        select_contains_finding(&output.findings)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn one_line_replace_diff(
    path: &str,
    source: &str,
    old_line: &str,
    new_line: &str,
) -> Result<String, String> {
    if source.matches(new_line).count() != 1 {
        return Err(format!("setup: unique new line missing in {path}"));
    }
    if source.contains(old_line) {
        return Err(format!("setup: old line must not remain in {path}"));
    }
    let line = source
        .lines()
        .position(|line| line == new_line)
        .ok_or_else(|| format!("setup: new line is not a whole line in {path}"))?
        + 1;
    Ok(format!(
        "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -{line},1 +{line},1 @@\n-{old_line}\n+{new_line}\n"
    ))
}

fn select_contains_finding(findings: &[Finding]) -> Result<Finding, String> {
    let on_traits: Vec<&Finding> = findings
        .iter()
        .filter(|finding| path_ends_with(&finding.probe.location.file, "src/traits.rs"))
        .filter(|finding| {
            finding.probe.family == ProbeFamily::Predicate
                && finding.probe.expression.contains("other.bits()")
        })
        .collect();
    match on_traits.as_slice() {
        [finding] => Ok((*finding).clone()),
        [] => Err(format!(
            "setup: expected a Flags::contains predicate finding, got {}",
            summarize_findings(findings)
        )),
        _ => Err(format!(
            "setup: unique Flags::contains predicate finding, got {}",
            summarize_findings(findings)
        )),
    }
}

fn path_ends_with(path: &Path, suffix: &str) -> bool {
    path.to_string_lossy().replace('\\', "/").ends_with(suffix)
}

fn summarize_findings(findings: &[Finding]) -> String {
    findings
        .iter()
        .map(|finding| {
            format!(
                "{}:{} class={} family={} expr={} related={}",
                finding.probe.location.file.display(),
                finding.probe.location.line,
                finding.class.as_str(),
                finding.probe.family.as_str(),
                finding.probe.expression,
                related_summary(finding)
            )
        })
        .collect::<Vec<_>>()
        .join(" | ")
}

fn related_summary(finding: &Finding) -> String {
    finding
        .related_tests
        .iter()
        .map(|test| {
            format!(
                "{}:{}",
                test.name,
                test.relation_reason
                    .map(RelationReason::as_str)
                    .unwrap_or("none")
            )
        })
        .collect::<Vec<_>>()
        .join(",")
}

fn cases_reason(finding: &Finding) -> Option<RelationReason> {
    test_reason(finding, "cases", "src/tests/contains.rs")
}

fn test_reason(finding: &Finding, name: &str, file: &str) -> Option<RelationReason> {
    finding.related_tests.iter().find_map(|test| {
        (test.name == name && path_ends_with(&test.file, file))
            .then_some(test.relation_reason)
            .flatten()
    })
}

fn dump(finding: &Finding) -> String {
    format!(
        "class={} reach={} related={}",
        finding.class.as_str(),
        finding.ripr.reach.state.as_str(),
        related_summary(finding)
    )
}

/// Bitflags-shaped crate: `macro_rules!` declares `TestFlags` and spells
/// `impl Flags for TestFlags`. The impl's self type is a type the macro
/// declares, so the `Vec` receiver cannot be the trait's receiver and `cases`
/// is a name-only relation that grants no reach.
#[test]
fn bitflags_macro_shape_does_not_credit_vec_contains_as_direct_owner_call() -> Result<(), String> {
    let fixture = Fixture::create(MACRO_LIB, MACRO_CONTAINS)?;
    let finding = fixture.contains_finding()?;
    let dump = dump(&finding);
    match cases_reason(&finding) {
        Some(RelationReason::WeakTokenSubstring) => {}
        other => {
            return Err(format!(
                "macro-declared TestFlags must demote Vec::contains to weak_token_substring, got {other:?} ({dump})"
            ));
        }
    }
    if finding.ripr.reach.state.as_str() == "yes" {
        return Err(format!(
            "Vec::contains must not grant reach to Flags::contains: {dump}"
        ));
    }
    // The macro spelling must read exactly as the source-level impl does:
    // same class, reach and next step as the #11208 control fixture.
    let plain = Fixture::create(PLAIN_LIB, PLAIN_CONTAINS)?.contains_finding()?;
    if finding.class != plain.class
        || finding.ripr.reach.state.as_str() != plain.ripr.reach.state.as_str()
        || finding.recommended_next_step != plain.recommended_next_step
    {
        return Err(format!(
            "macro-declared TestFlags must read as the source-level impl does: {dump} next={:?} vs {} next={:?}",
            finding.recommended_next_step,
            self::dump(&plain),
            plain.recommended_next_step
        ));
    }
    if matches!(
        finding.class,
        ExposureClass::Exposed | ExposureClass::WeaklyExposed
    ) {
        return Err(format!(
            "Vec::contains must not lend Flags::contains an exposed reading: {dump}"
        ));
    }
    Ok(())
}

/// The #11113 reproduction layout: `iter.rs::test_defined_names` calls
/// `Vec::contains` and must not be a direct call of `Flags::contains`, nor
/// lend it reach. `contains.rs::cases` names the trait method only as a path
/// argument; relating it is a separate rule and it is not asserted here.
#[test]
fn reproduction_layout_does_not_credit_iter_vec_contains() -> Result<(), String> {
    let fixture = Fixture::create_split_tests()?;
    let finding = fixture.contains_finding()?;
    let dump = dump(&finding);
    match test_reason(&finding, "test_defined_names", "src/tests/iter.rs") {
        None | Some(RelationReason::WeakTokenSubstring) => {}
        other => {
            return Err(format!(
                "test_defined_names calls Vec::contains and must be name-only at most, got {other:?} ({dump})"
            ));
        }
    }
    if finding.ripr.reach.state.as_str() == "yes" {
        return Err(format!(
            "Vec::contains must not grant reach to Flags::contains: {dump}"
        ));
    }
    if matches!(
        finding.class,
        ExposureClass::Exposed | ExposureClass::WeaklyExposed
    ) {
        return Err(format!(
            "Vec::contains must not lend Flags::contains an exposed reading: {dump}"
        ));
    }
    Ok(())
}

/// Positive control: in the same macro crate, a call whose receiver is a
/// `TestFlags` value is still a direct call of the trait default method.
#[test]
fn bitflags_macro_shape_keeps_a_testflags_receiver_as_direct_owner_call() -> Result<(), String> {
    let fixture = Fixture::create(MACRO_LIB, DIRECT_CONTAINS)?;
    let finding = fixture.contains_finding()?;
    if cases_reason(&finding) != Some(RelationReason::DirectOwnerCall) {
        return Err(format!(
            "a TestFlags receiver must stay direct_owner_call: {}",
            dump(&finding)
        ));
    }
    if finding.ripr.reach.state.as_str() != "yes" {
        return Err(format!(
            "a TestFlags receiver must keep reach yes: {}",
            dump(&finding)
        ));
    }
    Ok(())
}

/// The impl's self type is an `$name:ident` metavariable. An identifier is
/// one name, and no local macro call or definition spells `Vec`, so no
/// expansion implements `Flags` for a `Vec`: the receiver is name-only and
/// reads as the source-level impl does.
#[test]
fn ident_metavariable_self_type_does_not_credit_vec_contains() -> Result<(), String> {
    let plain = Fixture::create(PLAIN_LIB, PLAIN_CONTAINS)?.contains_finding()?;
    for (lib, contains) in [
        (METAVAR_LIB, METAVAR_CONTAINS),
        (CHAINED_METAVAR_LIB, METAVAR_CONTAINS),
    ] {
        let finding = Fixture::create(lib, contains)?.contains_finding()?;
        let dump = dump(&finding);
        if cases_reason(&finding) != Some(RelationReason::WeakTokenSubstring) {
            return Err(format!(
                "an ident metavariable self type must not credit Vec::contains: {dump}"
            ));
        }
        if finding.ripr.reach.state.as_str() == "yes" {
            return Err(format!(
                "Vec::contains must not grant reach to Flags::contains: {dump}"
            ));
        }
        if finding.class != plain.class
            || finding.recommended_next_step != plain.recommended_next_step
        {
            return Err(format!(
                "an ident metavariable self type must read as the source-level impl does: {dump} vs {}",
                self::dump(&plain)
            ));
        }
    }
    Ok(())
}

/// Negative control: a `ty` metavariable may be `Vec<u8>`, so the relation
/// keeps its credit.
#[test]
fn ty_metavariable_self_type_keeps_direct_owner_call() -> Result<(), String> {
    let finding = Fixture::create(TY_METAVAR_LIB, TY_METAVAR_CONTAINS)?.contains_finding()?;
    if cases_reason(&finding) != Some(RelationReason::DirectOwnerCall) {
        return Err(format!(
            "a ty metavariable self type must keep direct_owner_call, got {}",
            dump(&finding)
        ));
    }
    Ok(())
}

/// Negative control: a local call binds an `$name:ident` self type to `Vec`
/// (`impl Flags for Vec<u8>`), directly, through a renamed import of the
/// macro, or through a name for `Vec<u8>` (a type alias in any scope, a
/// `use ... as` rename, a dependency import), so the `Vec` receiver keeps its
/// credit.
#[test]
fn ident_metavariable_bound_to_vec_keeps_direct_owner_call() -> Result<(), String> {
    let mut failures = Vec::new();
    for (call, in_test) in [
        ("impl_bits!(Vec);", ""),
        ("use crate::impl_bits as more_bits;\nmore_bits!(Vec);", ""),
        // #17274 review: the std type reaches the matcher under another name.
        ("pub type Bytes = Vec<u8>;\nimpl_bytes!(Bytes);", ""),
        (
            "use std::vec::Vec as V;\npub type Bytes = V<u8>;\nimpl_bytes!(Bytes);",
            "",
        ),
        ("use std::vec::Vec as V;\nimpl_bits!(V);", ""),
        (
            "pub type Bytes = std::vec::Vec<u8>;\nimpl_bytes!(Bytes);",
            "",
        ),
        ("use bytes_dep::Bytes;\nimpl_bytes!(Bytes);", ""),
        // #17277: a dependency's alias brought in by a glob import.
        ("use depb::*;\nimpl_bytes!(Bytes);", ""),
        (
            "use depb::*;\nuse crate::impl_bytes as more_bytes;\nmore_bytes! { Bytes }",
            "",
        ),
        (
            "",
            "    type Bytes = Vec<u8>;\n    crate::impl_bytes!(Bytes);\n",
        ),
    ] {
        let lib = ident_bound_to_vec_lib(call);
        let contains =
            METAVAR_CONTAINS.replace("fn cases() {\n", &format!("fn cases() {{\n{in_test}"));
        if !in_test.is_empty() && !contains.contains(in_test) {
            return Err("setup: test-local alias not inserted".to_string());
        }
        let call = if call.is_empty() { in_test } else { call };
        let finding = Fixture::create(&lib, &contains)?.contains_finding()?;
        if cases_reason(&finding) != Some(RelationReason::DirectOwnerCall) {
            failures.push(format!(
                "an ident bound to Vec by `{call}` must keep direct_owner_call, got {}",
                dump(&finding)
            ));
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n"))
    }
}

/// Negative control: the macro also spells `impl Flags for Vec<u8>`, so a
/// `Vec` receiver can run the trait default method and keeps its credit.
#[test]
fn macro_impl_for_vec_keeps_direct_owner_call() -> Result<(), String> {
    let fixture = Fixture::create(VEC_IMPL_LIB, MACRO_CONTAINS)?;
    let finding = fixture.contains_finding()?;
    if cases_reason(&finding) != Some(RelationReason::DirectOwnerCall) {
        return Err(format!(
            "a macro impl for Vec must keep direct_owner_call, got {}",
            dump(&finding)
        ));
    }
    Ok(())
}

/// Negative control: a macro call's arguments spell `impl Flags for Marker`,
/// but the transforming definition expands them to `impl Flags for
/// Vec<Marker>`. A call is never narrowed, so the `Vec` receiver keeps its
/// credit.
#[test]
fn transforming_macro_call_keeps_direct_owner_call() -> Result<(), String> {
    let fixture = Fixture::create(TRANSFORM_LIB, MACRO_CONTAINS)?;
    let finding = fixture.contains_finding()?;
    if cases_reason(&finding) != Some(RelationReason::DirectOwnerCall) {
        return Err(format!(
            "a macro call that names the trait must keep direct_owner_call, got {}",
            dump(&finding)
        ));
    }
    Ok(())
}

/// Negative control: the macro implements the trait for `Vec<u8>` under a
/// re-exported alias, so no token equal to `Flags` names that impl. Any
/// `impl ... for` header with an unestablished self type keeps the credit.
#[test]
fn aliased_trait_impl_for_vec_keeps_direct_owner_call() -> Result<(), String> {
    let fixture = Fixture::create(ALIAS_LIB, MACRO_CONTAINS)?;
    let finding = fixture.contains_finding()?;
    if cases_reason(&finding) != Some(RelationReason::DirectOwnerCall) {
        return Err(format!(
            "an aliased macro impl for Vec must keep direct_owner_call, got {}",
            dump(&finding)
        ));
    }
    Ok(())
}

/// Control: the same `Vec<(&str, TestFlags)>` receiver without a crate-level
/// `macro_rules!` that spells `impl Flags for` is not `direct_owner_call`
/// (the #11208 production path).
#[test]
fn source_level_testflags_vec_receiver_is_not_direct_owner_call() -> Result<(), String> {
    let fixture = Fixture::create(PLAIN_LIB, PLAIN_CONTAINS)?;
    let finding = fixture.contains_finding()?;
    let dump = format!(
        "class={} reach={} related={}",
        finding.class.as_str(),
        finding.ripr.reach.state.as_str(),
        related_summary(&finding)
    );
    if cases_reason(&finding) == Some(RelationReason::DirectOwnerCall) {
        return Err(format!(
            "plain TestFlags impl must not credit Vec::contains as Flags::contains: {dump}"
        ));
    }
    match cases_reason(&finding) {
        Some(RelationReason::WeakTokenSubstring) => {}
        other => {
            return Err(format!(
                "plain Vec receiver should demote to weak_token_substring, got {other:?} ({dump})"
            ));
        }
    }
    if finding.class == ExposureClass::InfectionUnknown
        && finding.ripr.reach.state.as_str() == "yes"
    {
        return Err(format!(
            "plain Vec receiver must not keep the fail-open infection_unknown/reach-yes reading: {dump}"
        ));
    }
    if finding.ripr.reach.state.as_str() == "yes" {
        return Err(format!(
            "plain Vec receiver must not keep reach yes after the #11208 demotion: {dump}"
        ));
    }
    Ok(())
}

/// #17277 controls: a glob import from a dependency restores the credit only
/// for an identifier a local call binds to the `$name:ident` self type that
/// the workspace does not declare. A declared type, a type the arm itself
/// declares (`test_flags!`) or another local macro declares (`decl!`), an
/// arm that aliases a user type (`type $t = Marker;`), a glob from a local
/// module or from std, and a crate with no foreign glob all stay name-only.
#[test]
fn dependency_glob_restores_credit_only_for_an_undeclared_binding() -> Result<(), String> {
    let mut failures = Vec::new();
    for call in [
        "use depb::*;\npub struct Marker;\nimpl_bytes!(Marker);",
        "use depb::*;",
        "mod local { pub struct Bytes; }\nuse local::*;\nimpl_bytes!(Bytes);",
        "impl_bytes!(Bytes);",
        // #17290 review: a std glob brings no alias of a std collection.
        "use std::fmt::*;\nmacro_rules! decl { ($n:ident) => { pub struct $n; }; }\ndecl!(Marker);\nimpl_bytes!(Marker);",
        // #17290 review: a type another local macro declares is declared.
        "use depb::*;\nmacro_rules! decl { ($n:ident) => { pub struct $n; }; }\ndecl!(Marker);\nimpl_bytes!(Marker);",
        // #17290 review: an arm that aliases a user type before implementing.
        "use depb::*;\npub struct Marker;\nmacro_rules! alias_impl { ($t:ident) => { type $t = Marker; impl $crate::Flags for $t { fn bits(&self) -> u8 { 0 } } }; }\nalias_impl!(Mk);",
        "use std::fmt::*;\npub struct Marker;\nimpl_bytes!(Marker);",
        // #17290 re-review: a declaring macro whose matcher is not flat.
        "use depb::*;\nmacro_rules! decl { ($v:vis struct $n:ident;) => { $v struct $n; }; }\ndecl!(pub struct Marker;);\nimpl_bytes!(Marker);",
    ] {
        let finding =
            Fixture::create(&ident_bound_to_vec_lib(call), METAVAR_CONTAINS)?.contains_finding()?;
        if cases_reason(&finding) != Some(RelationReason::WeakTokenSubstring) {
            failures.push(format!(
                "`{call}` must stay weak_token_substring, got {}",
                dump(&finding)
            ));
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n"))
    }
}
