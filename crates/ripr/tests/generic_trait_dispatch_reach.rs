//! End-to-end pin for reach through a generic entry's trait dispatch (#16041).
//!
//! itoa-shaped crate: the test calls `Buffer::new().format(0u128)`,
//! `format<I: Integer>` calls `i.write(..)` (a method of the sealed
//! supertrait), the `u128` impl of `write` calls `Unsigned::fmt(self, buf)`,
//! and `impl Unsigned for u128` calls a private helper. The test runs the
//! `u128` impl and its helper, so they are reached; the dispatch hops are not
//! shown to forward the owner's result, so the finding abstains on
//! propagation instead of reading `exposed`.
//!
//! Controls: a `u64` argument does not reach the `u128` impl, an untyped
//! literal reaches nothing, and a method name that a second bound trait also
//! declares reaches nothing. The argument is read only from the one call the
//! entry's identity is about: a second same-named call on a receiver ripr does
//! not type, a call in dead code (an `if false` body, the `else` of `if true`,
//! an uncalled closure, a nested `fn`), a free call through another crate's
//! path or import, and a shadowed free name read nothing. An impl macro this
//! reading cannot expand (another file's, another crate's) refuses the types
//! its call names.

#![cfg(feature = "lang-rust")]

use ripr::domain::RelationReason;
use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, check_workspace};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const MANIFEST: &str = "[package]\nname = \"itoa_shape\"\nversion = \"0.0.0\"\nedition = \"2024\"\npublish = false\n[workspace]\n";

const ENTRY: &str = r#"pub struct Buffer {
    bytes: [u8; 40],
}

impl Buffer {
    pub fn new() -> Buffer {
        Buffer { bytes: [0; 40] }
    }

    pub fn format<I: Integer>(&mut self, i: I) -> usize {
        i.write(&mut self.bytes)
    }
}

pub trait Integer: private::Sealed {}

mod private {
    pub trait Sealed: Copy {
        fn write(self, buf: &mut [u8; 40]) -> usize;
    }
}

trait Unsigned {
    fn fmt(self, buf: &mut [u8; 40]) -> usize;
}
"#;

const SOURCE_IMPLS: &str = r#"
impl Integer for u64 {}
impl Integer for u128 {}

impl private::Sealed for u64 {
    fn write(self, buf: &mut [u8; 40]) -> usize {
        Unsigned::fmt(self, buf)
    }
}

impl private::Sealed for u128 {
    fn write(self, buf: &mut [u8; 40]) -> usize {
        Unsigned::fmt(self, buf)
    }
}
"#;

/// The same impls spelled by a `macro_rules!` with an `$x:ident` matcher,
/// as itoa's `impl_Integer!` spells them.
const MACRO_IMPLS: &str = r#"
macro_rules! impl_integer {
    ($Unsigned:ident) => {
        impl Integer for $Unsigned {}

        impl private::Sealed for $Unsigned {
            fn write(self, buf: &mut [u8; 40]) -> usize {
                Unsigned::fmt(self, buf)
            }
        }
    };
}

impl_integer!(u64);
impl_integer!(u128);
"#;

const UNSIGNED_IMPLS: &str = r#"
impl Unsigned for u64 {
    fn fmt(self, buf: &mut [u8; 40]) -> usize {
        if self < 1 {
            buf[39] = b'0';
            return 39;
        }
        narrow_digits(self, buf)
    }
}

impl Unsigned for u128 {
    fn fmt(self, buf: &mut [u8; 40]) -> usize {
        if self == 0 {
            buf[39] = b'0';
            return 39;
        }
        wide_digits(self, buf)
    }
}

fn narrow_digits(value: u64, buf: &mut [u8; 40]) -> usize {
    let mut remain = value;
    let mut offset = 40;
    while remain > 0 {
        offset -= 1;
        buf[offset] = b'0' + (remain % 10) as u8;
        remain /= 10;
    }
    offset
}

fn wide_digits(value: u128, buf: &mut [u8; 40]) -> usize {
    let mut place = value;
    let mut offset = 40;
    while place > 0 {
        offset -= 1;
        buf[offset] = b'0' + (place % 10) as u8;
        place /= 10;
    }
    offset
}
"#;

/// The changed lines: the `u128` impl's zero check and its helper's loop.
const OLD_FMT_LINE: &str = "        if self == 0 {";
const NEW_FMT_LINE: &str = "        if self != 0 {";
const OLD_HELPER_LINE: &str = "    while place > 0 {";
const NEW_HELPER_LINE: &str = "    while place >= 0 {";

fn test_file(argument: &str) -> String {
    format!(
        r#"#[test]
fn formats_zero() {{
    let mut buffer = itoa_shape::Buffer::new();
    let offset = buffer.format({argument});
    assert_eq!(offset, 39);
}}
"#
    )
}

struct Fixture(PathBuf);

impl Fixture {
    fn create(lib: &str, argument: &str) -> Result<Self, String> {
        Self::with_test(lib, &test_file(argument))
    }

    fn with_test(lib: &str, test_source: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-generic-trait-dispatch-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
        std::fs::create_dir_all(root.join("tests")).map_err(|error| error.to_string())?;
        let fixture = Self(root);
        fixture.write("Cargo.toml", MANIFEST)?;
        fixture.write("src/lib.rs", lib)?;
        fixture.write("tests/format.rs", test_source)?;
        Ok(fixture)
    }

    fn write(&self, relative: &str, contents: &str) -> Result<(), String> {
        std::fs::write(self.0.join(relative), contents)
            .map_err(|error| format!("write {relative}: {error}"))
    }

    /// The finding on `new_line` after the one-line change `old -> new`.
    fn finding(&self, lib: &str, old_line: &str, new_line: &str) -> Result<Finding, String> {
        let changed = lib.replacen(old_line, new_line, 1);
        if changed == lib {
            return Err(format!("setup: `{old_line}` missing from the fixture"));
        }
        self.write("src/lib.rs", &changed)?;
        let line = changed
            .lines()
            .position(|line| line == new_line)
            .ok_or_else(|| format!("setup: `{new_line}` is not a whole line"))?
            + 1;
        let diff = format!(
            "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{line},1 +{line},1 @@\n-{old_line}\n+{new_line}\n"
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

fn dump(finding: &Finding) -> String {
    format!(
        "class={} reach={} propagate={} related={:?}",
        finding.class.as_str(),
        finding.ripr.reach.state.as_str(),
        finding.ripr.propagate.state.as_str(),
        finding
            .related_tests
            .iter()
            .map(|test| (test.name.clone(), test.relation_reason))
            .collect::<Vec<_>>()
    )
}

fn lib(impls: &str) -> String {
    format!("{ENTRY}{impls}{UNSIGNED_IMPLS}")
}

/// The test reaches the owner through the dispatch, and the finding abstains
/// on propagation rather than reading `exposed` on the test's exact oracle.
fn assert_dispatch_reach(finding: &Finding) -> Result<(), String> {
    let dump = dump(finding);
    let reason = finding
        .related_tests
        .iter()
        .find(|test| test.name == "formats_zero")
        .and_then(|test| test.relation_reason);
    if reason != Some(RelationReason::HelperOwnerCall) {
        return Err(format!(
            "formats_zero must reach the u128 impl through the dispatch: {dump}"
        ));
    }
    if finding.ripr.reach.state.as_str() != "yes" {
        return Err(format!("reach must be established: {dump}"));
    }
    if finding.class != ExposureClass::PropagationUnknown
        || finding.ripr.propagate.state.as_str() != "unknown"
    {
        return Err(format!(
            "the dispatch hops are not shown to forward a result, so propagation abstains: {dump}"
        ));
    }
    Ok(())
}

fn assert_no_dispatch_reach(finding: &Finding, why: &str) -> Result<(), String> {
    let dump = dump(finding);
    let reached = finding.related_tests.iter().any(|test| {
        test.name == "formats_zero" && test.relation_reason == Some(RelationReason::HelperOwnerCall)
    });
    if reached || finding.ripr.reach.state.as_str() == "yes" {
        return Err(format!("{why}: {dump}"));
    }
    if matches!(
        finding.class,
        ExposureClass::Exposed | ExposureClass::WeaklyExposed
    ) {
        return Err(format!("{why}, so no exposure reading: {dump}"));
    }
    Ok(())
}

#[test]
fn u128_argument_reaches_the_u128_impl_through_the_generic_entry() -> Result<(), String> {
    let lib = lib(SOURCE_IMPLS);
    let fixture = Fixture::create(&lib, "0u128")?;
    assert_dispatch_reach(&fixture.finding(&lib, OLD_FMT_LINE, NEW_FMT_LINE)?)
}

/// A test that also carries the owner's name was already listed for that name.
/// The dispatch replaces that row, so the test is listed once, as a reach.
#[test]
fn a_test_named_after_the_owner_is_listed_once_for_its_dispatch() -> Result<(), String> {
    let lib = lib(SOURCE_IMPLS);
    let listed = |argument: &str| -> Result<Vec<_>, String> {
        let source = test_file(argument).replace("formats_zero", "fmt_zero");
        let finding =
            Fixture::with_test(&lib, &source)?.finding(&lib, OLD_FMT_LINE, NEW_FMT_LINE)?;
        Ok(finding
            .related_tests
            .iter()
            .map(|test| (test.name.clone(), test.relation_reason))
            .collect())
    };
    let row = |reason| vec![("fmt_zero".to_string(), Some(reason))];
    // The premise: without the dispatch only the name relates the test.
    assert_eq!(listed("0u64")?, row(RelationReason::OwnerNamedTest));
    assert_eq!(listed("0u128")?, row(RelationReason::HelperOwnerCall));
    Ok(())
}

#[test]
fn u128_argument_reaches_the_private_helper_the_impl_calls() -> Result<(), String> {
    let lib = lib(SOURCE_IMPLS);
    let fixture = Fixture::create(&lib, "u128::MAX")?;
    assert_dispatch_reach(&fixture.finding(&lib, OLD_HELPER_LINE, NEW_HELPER_LINE)?)
}

#[test]
fn macro_spelled_impl_is_followed_like_a_source_impl() -> Result<(), String> {
    let lib = lib(MACRO_IMPLS);
    let fixture = Fixture::create(&lib, "0u128")?;
    assert_dispatch_reach(&fixture.finding(&lib, OLD_FMT_LINE, NEW_FMT_LINE)?)
}

/// A `u64` argument selects the `u64` impls; the `u128` impl is not run.
#[test]
fn u64_argument_does_not_reach_the_u128_impl() -> Result<(), String> {
    let lib = lib(SOURCE_IMPLS);
    let fixture = Fixture::create(&lib, "0u64")?;
    assert_no_dispatch_reach(
        &fixture.finding(&lib, OLD_FMT_LINE, NEW_FMT_LINE)?,
        "a u64 argument must not reach impl Unsigned for u128",
    )
}

/// An unsuffixed literal's type is left to inference, so no impl is chosen.
#[test]
fn untyped_literal_reaches_no_impl() -> Result<(), String> {
    let lib = lib(SOURCE_IMPLS);
    let fixture = Fixture::create(&lib, "0")?;
    assert_no_dispatch_reach(
        &fixture.finding(&lib, OLD_FMT_LINE, NEW_FMT_LINE)?,
        "an untyped literal must not select the u128 impl",
    )
}

/// A second bound trait that also declares `write` makes `i.write(..)` name
/// no one trait, so the dispatch is not followed, even though either impl
/// would run the owner (an ambiguous call does not compile; reading it as
/// either trait would be a guess).
#[test]
fn method_name_declared_by_a_second_bound_trait_reaches_nothing() -> Result<(), String> {
    let colliding = SOURCE_IMPLS.to_string()
        + r#"
pub trait Journal {
    fn write(self, buf: &mut [u8; 40]) -> usize;
}

impl Journal for u128 {
    fn write(self, buf: &mut [u8; 40]) -> usize {
        Unsigned::fmt(self, buf)
    }
}
"#;
    let lib = lib(&colliding).replace(
        "pub fn format<I: Integer>(&mut self, i: I) -> usize {",
        "pub fn format<I: Integer + Journal>(&mut self, i: I) -> usize {",
    );
    let fixture = Fixture::create(&lib, "0u128")?;
    assert_no_dispatch_reach(
        &fixture.finding(&lib, OLD_FMT_LINE, NEW_FMT_LINE)?,
        "a method name two bound traits declare must not be followed",
    )
}

/// The test body around one call, named `formats_zero`.
fn test_body(body: &str) -> String {
    format!("#[test]\nfn formats_zero() {{\n{body}\n}}\n")
}

/// The `u64` call types the receiver; the `u128` argument rides on a second
/// `format` call whose receiver ripr does not type (it may be another
/// crate's `format`), so it must not select the `u128` impl.
#[test]
fn second_same_named_call_on_an_untyped_receiver_reaches_nothing() -> Result<(), String> {
    let lib = lib(SOURCE_IMPLS);
    let fixture = Fixture::with_test(
        &lib,
        &test_body(
            "    let mut buffer = itoa_shape::Buffer::new();\n    buffer.format(0u64);\n    let mut wrapper = other::Wrapper::default();\n    let offset = wrapper.format(0u128);\n    assert_eq!(offset, 39);",
        ),
    )?;
    assert_no_dispatch_reach(
        &fixture.finding(&lib, OLD_FMT_LINE, NEW_FMT_LINE)?,
        "an argument on an untyped receiver's same-named call must not select an impl",
    )
}

/// A call the test never executes selects nothing.
#[test]
fn call_in_dead_code_reaches_nothing() -> Result<(), String> {
    let lib = lib(SOURCE_IMPLS);
    for (shape, body) in [
        (
            "if false",
            "    let mut buffer = itoa_shape::Buffer::new();\n    if false {\n        buffer.format(0u128);\n    }",
        ),
        (
            "else of if true",
            "    let mut buffer = itoa_shape::Buffer::new();\n    if true {\n    } else {\n        buffer.format(0u128);\n    }",
        ),
        (
            "uncalled closure",
            "    let mut buffer = itoa_shape::Buffer::new();\n    let _later = || buffer.format(0u128);",
        ),
        (
            "nested fn",
            "    fn never() {\n        let mut buffer = itoa_shape::Buffer::new();\n        buffer.format(0u128);\n    }",
        ),
    ] {
        let fixture = Fixture::with_test(&lib, &test_body(body))?;
        assert_no_dispatch_reach(
            &fixture.finding(&lib, OLD_FMT_LINE, NEW_FMT_LINE)?,
            &format!("a call in dead code ({shape}) must not select an impl"),
        )?;
    }
    Ok(())
}

/// A free generic entry beside the method one.
const FREE_ENTRY: &str = r#"
pub fn encode<I: Integer>(i: I) -> usize {
    let mut bytes = [0u8; 40];
    i.write(&mut bytes)
}
"#;

/// A bare call of the free entry, imported from the crate itself, is followed.
#[test]
fn free_entry_called_by_its_bare_name_reaches_the_impl() -> Result<(), String> {
    let lib = format!("{}{FREE_ENTRY}", lib(SOURCE_IMPLS));
    let fixture = Fixture::with_test(
        &lib,
        &format!(
            "use itoa_shape::encode;\n\n{}",
            test_body("    let offset = encode(0u128);\n    assert_eq!(offset, 39);")
        ),
    )?;
    assert_dispatch_reach(&fixture.finding(&lib, OLD_FMT_LINE, NEW_FMT_LINE)?)
}

/// `dep::encode` and an `encode` imported from `dep` are that crate's
/// function, which the index cannot see; the workspace `encode` is not run.
#[test]
fn free_entry_name_from_another_crate_reaches_nothing() -> Result<(), String> {
    let lib = format!("{}{FREE_ENTRY}", lib(SOURCE_IMPLS));
    for (shape, source) in [
        (
            "qualified path",
            test_body("    let offset = dep::encode(0u128);\n    assert_eq!(offset, 39);"),
        ),
        (
            "external import",
            format!(
                "use dep::encode;\n\n{}",
                test_body("    let offset = encode(0u128);\n    assert_eq!(offset, 39);")
            ),
        ),
    ] {
        let fixture = Fixture::with_test(&lib, &source)?;
        assert_no_dispatch_reach(
            &fixture.finding(&lib, OLD_FMT_LINE, NEW_FMT_LINE)?,
            &format!("another crate's encode ({shape}) must not select an impl"),
        )?;
    }
    Ok(())
}

/// The live branches of the same literal conditions still run the call.
#[test]
fn call_in_a_taken_literal_branch_reaches_the_impl() -> Result<(), String> {
    let lib = lib(SOURCE_IMPLS);
    for body in [
        "    let mut buffer = itoa_shape::Buffer::new();\n    if true {\n        let offset = buffer.format(0u128);\n        assert_eq!(offset, 39);\n    }",
        "    let mut buffer = itoa_shape::Buffer::new();\n    if false {\n    } else {\n        let offset = buffer.format(0u128);\n        assert_eq!(offset, 39);\n    }",
    ] {
        let fixture = Fixture::with_test(&lib, &test_body(body))?;
        assert_dispatch_reach(&fixture.finding(&lib, OLD_FMT_LINE, NEW_FMT_LINE)?)?;
    }
    Ok(())
}

/// A local binding that shadows the imported entry is not the workspace
/// function, so its call selects no impl.
#[test]
fn shadowed_free_entry_name_reaches_nothing() -> Result<(), String> {
    let lib = format!("{}{FREE_ENTRY}", lib(SOURCE_IMPLS));
    let fixture = Fixture::with_test(
        &lib,
        &format!(
            "use itoa_shape::encode;\n\n{}",
            test_body(
                "    let encode = |_: u128| 39usize;\n    let offset = encode(0u128);\n    assert_eq!(offset, 39);"
            )
        ),
    )?;
    assert_no_dispatch_reach(
        &fixture.finding(&lib, OLD_FMT_LINE, NEW_FMT_LINE)?,
        "a local binding that shadows encode must not select an impl",
    )
}

/// A second spelling of `impl Unsigned for u128` that this reading cannot
/// expand: a workspace macro defined in another file, and another crate's
/// macro (bare after `use`, or path-qualified). Either may be the impl that
/// runs, so the source-spelled one is not followed.
#[test]
fn impl_macro_this_reading_cannot_expand_refuses_the_type() -> Result<(), String> {
    const OTHER_FILE_MACRO: &str = r#"macro_rules! impl_unsigned {
    ($t:ty) => {
        impl Unsigned for $t {
            fn fmt(self, buf: &mut [u8; 40]) -> usize {
                buf.len()
            }
        }
    };
}
"#;
    let mut failures = Vec::new();
    for (shape, prefix, call) in [
        (
            "macro defined in another workspace file",
            "#[macro_use]\nmod other;\n",
            "impl_unsigned!(u128);",
        ),
        (
            "another crate's macro, imported",
            "use dep::impl_unsigned;\n",
            "impl_unsigned!(u128);",
        ),
        (
            "another crate's macro, path-qualified",
            "",
            "dep::impl_unsigned!(u128);",
        ),
    ] {
        let lib = format!("{prefix}{}\n{call}\n", lib(SOURCE_IMPLS));
        let fixture = Fixture::create(&lib, "0u128")?;
        fixture.write("src/other.rs", OTHER_FILE_MACRO)?;
        if let Err(error) = assert_no_dispatch_reach(
            &fixture.finding(&lib, OLD_FMT_LINE, NEW_FMT_LINE)?,
            &format!("an unexpanded impl macro ({shape}) may spell the u128 impl"),
        ) {
            failures.push(error);
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n"))
    }
}

/// An item-position call of another crate's macro that names no dispatched
/// type leaves the reading in place.
#[test]
fn unrelated_item_macro_keeps_the_dispatch() -> Result<(), String> {
    let lib = format!(
        "use dep::declare;\n{}\ndeclare!(Marker);\n",
        lib(SOURCE_IMPLS)
    );
    let fixture = Fixture::create(&lib, "0u128")?;
    assert_dispatch_reach(&fixture.finding(&lib, OLD_FMT_LINE, NEW_FMT_LINE)?)
}

/// A `macro_rules!` impl the reading can expand runs only where its call and
/// definition do. The live `impl Unsigned for Wide` (`type Wide = u128`) is
/// not spelled `u128`, so a `cfg`-discarded `impl_unsigned!(u128)` would be
/// the one `u128` candidate; its helper must not read as reached. The same
/// call without the `cfg` is followed.
#[test]
fn cfg_gated_impl_macro_call_is_not_followed() -> Result<(), String> {
    const OLD_DEAD_LINE: &str = "    let marker = buf.len();";
    const NEW_DEAD_LINE: &str = "    let marker = buf.len() + 1;";
    // The gated shapes keep a live `u128` impl spelled `Wide`; in the
    // unguarded shape the generated impl is the only `u128` one, as Rust
    // coherence requires.
    let gated_base = format!(
        "{ENTRY}{SOURCE_IMPLS}\ntype Wide = u128;\n{}",
        UNSIGNED_IMPLS.replace("impl Unsigned for u128 {", "impl Unsigned for Wide {")
    );
    let (before_wide, wide_onward) = UNSIGNED_IMPLS
        .split_once("impl Unsigned for u128 {")
        .ok_or("setup: the u128 Unsigned impl is missing")?;
    let after_wide = wide_onward
        .split_once("\n}\n")
        .map(|(_, rest)| rest)
        .ok_or("setup: the u128 Unsigned impl is unterminated")?;
    let live_base = format!("{ENTRY}{SOURCE_IMPLS}{before_wide}{after_wide}");
    // `__PRE__`/`__POST__` wrap the transcribed impl: a guard can sit inside
    // the transcriber as well as on the call.
    let macro_template = r#"
macro_rules! impl_unsigned {
    ($t:ident) => {
        __PRE__
        impl Unsigned for $t {
            fn fmt(self, buf: &mut [u8; 40]) -> usize {
                dead_helper(buf)
            }
        }
        __POST__
    };
}

fn dead_helper(buf: &mut [u8; 40]) -> usize {
    let marker = buf.len();
    marker
}
"#;
    let mut failures = Vec::new();
    const CALL: &str = "impl_unsigned!(u128);\n";
    for (shape, (pre, post), call, reached) in [
        (
            "cfg injected by cfg_attr",
            ("", ""),
            "#[cfg_attr(all(), cfg(any()))]\nimpl_unsigned!(u128);\n",
            false,
        ),
        (
            "cfg on the call",
            ("", ""),
            "#[cfg(any())]\nimpl_unsigned!(u128);\n",
            false,
        ),
        (
            "cfg with a comment before its parenthesis",
            ("", ""),
            "#[cfg /* gate */ (any())]\nimpl_unsigned!(u128);\n",
            false,
        ),
        (
            "cfg on a module holding the call",
            ("", ""),
            "#[cfg(any())]\nmod gated {\n    use super::*;\n    impl_unsigned!(u128);\n}\n",
            false,
        ),
        (
            "cfg_attr on the transcribed impl",
            ("#[cfg_attr(all(), cfg(any()))]", ""),
            CALL,
            false,
        ),
        (
            "transcribed impl in a cfg module",
            ("#[cfg(any())] mod generated { use super::*;", "}"),
            CALL,
            false,
        ),
        (
            "cfg injected by a nested cfg_attr",
            ("", ""),
            "#[cfg_attr(all(), cfg_attr(all(), cfg(any())))]\nimpl_unsigned!(u128);\n",
            false,
        ),
        (
            "cfg injected after a raw string holding a quote",
            ("", ""),
            "#[cfg_attr(all(), doc = r#\"a\"b\"#, cfg(any()))]\nimpl_unsigned!(u128);\n",
            false,
        ),
        (
            "raw r#cfg on the call",
            ("", ""),
            "#[r#cfg(any())]\nimpl_unsigned!(u128);\n",
            false,
        ),
        (
            "raw r#cfg injected by cfg_attr",
            ("", ""),
            "#[cfg_attr(all(), r#cfg(any()))]\nimpl_unsigned!(u128);\n",
            false,
        ),
        (
            "cfg injected by a raw r#cfg_attr",
            ("", ""),
            "#[r#cfg_attr(all(), cfg(any()))]\nimpl_unsigned!(u128);\n",
            false,
        ),
        (
            "raw r#cfg on the transcribed impl",
            ("#[r#cfg(any())]", ""),
            CALL,
            false,
        ),
        ("unguarded call", ("", ""), CALL, true),
        (
            "doc(cfg) on a module holding the call",
            ("", ""),
            "#[cfg_attr(docsrs, doc(cfg(feature = \"wide\")))]\nmod documented {\n    use super::*;\n    impl_unsigned!(u128);\n}\n",
            true,
        ),
        (
            "raw r#cfg_attr injecting only doc on a module holding the call",
            ("", ""),
            "#[r#cfg_attr(all(), doc = \"wide\")]\nmod documented {\n    use super::*;\n    impl_unsigned!(u128);\n}\n",
            true,
        ),
    ] {
        let base = if reached { &live_base } else { &gated_base };
        let macro_def = macro_template
            .replace("__PRE__", pre)
            .replace("__POST__", post);
        let lib = format!("{base}{macro_def}{call}");
        let fixture = Fixture::create(&lib, "0u128")?;
        let finding = fixture.finding(&lib, OLD_DEAD_LINE, NEW_DEAD_LINE)?;
        // The helper's own class turns on its body, so the positive pins the
        // reach and the relation only.
        let outcome = if reached {
            let reason = finding
                .related_tests
                .iter()
                .find(|test| test.name == "formats_zero")
                .and_then(|test| test.relation_reason);
            if reason == Some(RelationReason::HelperOwnerCall)
                && finding.ripr.reach.state.as_str() == "yes"
                && finding.class != ExposureClass::Exposed
            {
                Ok(())
            } else {
                Err(format!(
                    "the live macro impl must be followed: {}",
                    dump(&finding)
                ))
            }
        } else {
            assert_no_dispatch_reach(
                &finding,
                &format!("a cfg-discarded impl macro call ({shape}) must not be followed"),
            )
        };
        if let Err(error) = outcome {
            failures.push(format!("{shape}: {error}"));
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n"))
    }
}
