//! Public-API controls for doc examples as owner pins (#6648,
//! RIPR-SPEC-0279).
//!
//! `cargo test` runs each runnable fenced example in a library's `///` docs
//! as its own crate that links the library. An exact `assert_eq!` there on
//! the owner's call through the library's import name pins the owner's
//! return like a unit test does. Every alternate below keeps the same
//! comparison but changes one fact rustdoc or name resolution depends on,
//! and must leave the return unpinned.

use ripr::domain::{RelationReason, StageState};
use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const OLD: &str = "u16::from_be_bytes([bytes[0], bytes[1]])";
const NEW: &str = "(u16::from(bytes[0]) << 8) | u16::from(bytes[1])";

/// `src/lib.rs` with `example` as the doc example of `read_u16` behind the
/// fence `fence`, then `extra`; `read_u16`'s body is on line
/// `example lines + 6`.
fn library(fence: &str, example: &[&str], tail: &str, extra: &str) -> String {
    let mut text = String::from("/// Reads a big-endian `u16`.\n///\n");
    text.push_str(&format!("/// ```{fence}\n"));
    for line in example {
        text.push_str(&format!("/// {line}\n"));
    }
    text.push_str("/// ```\n");
    text.push_str(&format!(
        "pub fn read_u16(bytes: &[u8]) -> u16 {{\n    {tail}\n}}\n"
    ));
    text.push_str(extra);
    text
}

/// The diff from the `OLD` body to the `NEW` one of `library(..)`.
fn patch(fence: &str, example: &[&str]) -> String {
    let body_line = example.len() + 6;
    let context = library(fence, example, NEW, "");
    let declaration = context
        .lines()
        .nth(body_line - 2)
        .unwrap_or_default()
        .to_string();
    format!(
        "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -{start},3 +{start},3 @@
 {declaration}
-    {OLD}
+    {NEW}
 }}
",
        start = body_line - 1,
    )
}

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(lib: &str, patch: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-doctest-owner-pin-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src"))
            .map_err(|error| format!("create source directory failed: {error}"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"wire\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n",
        )
        .map_err(|error| format!("write Cargo.toml failed: {error}"))?;
        std::fs::write(root.join("src/lib.rs"), lib)
            .map_err(|error| format!("write source failed: {error}"))?;
        std::fs::write(root.join("diff.patch"), patch)
            .map_err(|error| format!("write diff failed: {error}"))?;
        Ok(Self { root })
    }

    fn findings(&self) -> Result<Vec<Finding>, String> {
        let output = check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        Ok(output.findings)
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// The one return-value finding of `read_u16`'s changed body.
fn return_value(fence: &str, example: &[&str], extra: &str) -> Result<Finding, String> {
    let lib = library(fence, example, NEW, extra);
    the_return_value(&lib, &patch(fence, example), example.len() + 6)
}

/// The one return-value finding on `line` when `patch` produced `lib`.
fn the_return_value(lib: &str, patch: &str, line: usize) -> Result<Finding, String> {
    let findings = TempRepo::create(lib, patch)?.findings()?;
    let mut returns = findings.iter().filter(|finding| {
        finding.probe.family == ProbeFamily::ReturnValue && finding.probe.location.line == line
    });
    match (returns.next(), returns.next()) {
        (Some(finding), None) => Ok(finding.clone()),
        other => Err(format!(
            "premise: exactly one return_value finding on the body line, got {other:?} in {findings:?}"
        )),
    }
}

const PINNED: &str = "assert_eq!(wire::read_u16(&[0x12, 0x34]), 0x1234);";

/// #12609: exercise the claims payload caller with a real fenced example,
/// rather than calling the scoped-import helper with synthetic test text.
fn claims_payload_doc_example(
    example_import: &str,
    holding_import: &str,
) -> Result<Finding, String> {
    claims_payload_doc_case(
        example_import,
        holding_import,
        "assert_ok",
        "claims = \"0.8\"",
    )
}

fn claims_payload_doc_case(
    example_import: &str,
    holding_import: &str,
    macro_name: &str,
    dependency: &str,
) -> Result<Finding, String> {
    let example = format!(
        "use wire::checked_div;\n{example_import}\nlet q = {macro_name}!(checked_div(17, 5));\nassert_eq!(q, 3);"
    );
    claims_example_finding(&example, holding_import, dependency)
}

fn claims_example_finding(
    example: &str,
    holding_import: &str,
    dependency: &str,
) -> Result<Finding, String> {
    let doc: String = example
        .lines()
        .map(|line| format!("/// {line}\n"))
        .collect();
    let source = format!(
        "{holding_import}\n/// Divide, retaining the Ok payload.\n/// ```\n{doc}/// ```\n\
         pub fn checked_div(a: u32, b: u32) -> Result<u32, ()> {{\n\
             if b == 0 {{ return Err(()); }}\n\
             Ok(a / b)\n\
         }}\n"
    );
    claims_return_finding(&source, "Ok(a / b + 1)", "Ok(a / b)", dependency)
}

fn claims_return_finding(
    source: &str,
    before: &str,
    after: &str,
    dependency: &str,
) -> Result<Finding, String> {
    let manifest = format!(
        "[package]\nname = \"wire\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[dev-dependencies]\n{dependency}\n\n[workspace]\n"
    );
    claims_finding_with_manifest(source, before, after, &manifest)
}

fn claims_finding_with_manifest(
    source: &str,
    before: &str,
    after: &str,
    manifest: &str,
) -> Result<Finding, String> {
    let line = source
        .lines()
        .position(|line| line.trim() == after)
        .ok_or("premise: missing changed return value")?
        + 1;
    let patch = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{line},1 +{line},1 @@\n-{before}\n+{after}\n"
    );
    let repo = TempRepo::create(source, &patch)?;
    std::fs::write(repo.root.join("Cargo.toml"), manifest)
        .map_err(|error| format!("write claims manifest failed: {error}"))?;
    let findings = repo.findings()?;
    let mut returns = findings.into_iter().filter(|finding| {
        finding.probe.family == ProbeFamily::ReturnValue && finding.probe.location.line == line
    });
    match (returns.next(), returns.next()) {
        (Some(finding), None) => Ok(finding),
        other => Err(format!(
            "premise: expected one Ok-tail return finding, got {other:?}"
        )),
    }
}

#[test]
fn a_claims_payload_doc_example_needs_its_own_import() -> Result<(), String> {
    let finding = claims_payload_doc_example("use claims::assert_ok;", "")?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn a_claims_payload_doc_example_cannot_borrow_the_holding_files_import() -> Result<(), String> {
    let finding = claims_payload_doc_example("", "use claims::assert_ok;")?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn a_claims_payload_doc_example_without_an_import_stays_unpinned() -> Result<(), String> {
    let finding = claims_payload_doc_example("", "")?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn claims_doc_example_admission_preserves_binding_and_manifest_refusals() -> Result<(), String> {
    let registry = "claims = \"0.8\"";
    for (name, import, invocation, dependency, exposed) in [
        (
            "grouped import",
            "use claims::{assert_err, assert_ok};",
            "assert_ok",
            registry,
            true,
        ),
        (
            "renamed import",
            "use claims::assert_ok as check_ok;",
            "check_ok",
            registry,
            false,
        ),
        (
            "same-name alias",
            "use claims::assert_ok as assert_ok;",
            "assert_ok",
            registry,
            false,
        ),
        (
            "local macro",
            "use claims::assert_ok; macro_rules! assert_ok { ($e:expr) => { 3 }; }",
            "assert_ok",
            registry,
            false,
        ),
        (
            "shadowed crate",
            "use claims::assert_ok; mod claims {}",
            "assert_ok",
            registry,
            false,
        ),
        (
            "nested block",
            "{ use claims::assert_ok; }",
            "assert_ok",
            registry,
            false,
        ),
        (
            "compiled-out import",
            "#[cfg(any())] use claims::assert_ok;",
            "assert_ok",
            registry,
            false,
        ),
        (
            "foreign import",
            "use other::assert_ok;",
            "assert_ok",
            registry,
            false,
        ),
        (
            "missing dependency",
            "use claims::assert_ok;",
            "assert_ok",
            "",
            false,
        ),
        (
            "path dependency",
            "use claims::assert_ok;",
            "assert_ok",
            "claims = { path = \"../claims\" }",
            false,
        ),
        (
            "renamed package",
            "use claims::assert_ok;",
            "assert_ok",
            "claims = { package = \"other\", version = \"1\" }",
            false,
        ),
        (
            "opaque macro",
            "use claims::assert_ok; unknown!();",
            "assert_ok",
            registry,
            false,
        ),
        (
            "other drop-in remains opaque",
            "use pretty_assertions::assert_eq; use claims::assert_ok;",
            "assert_ok",
            "claims = \"0.8\"\npretty_assertions = \"1\"",
            false,
        ),
    ] {
        let finding = claims_payload_doc_case(import, "", invocation, dependency)?;
        assert_eq!(
            finding.class == ExposureClass::Exposed,
            exposed,
            "{name}: {finding:?}"
        );
    }
    Ok(())
}

#[test]
fn only_an_evaluated_claims_operand_reaches_the_imported_owner() -> Result<(), String> {
    let imports = "use wire::checked_div; use claims::assert_ok;";
    let registry = "claims = \"0.8\"";
    for (name, body) in [
        (
            "opaque qualified macro",
            "macro_rules! inert { ($arg:expr) => { 3 }; } mod other { pub(crate) use inert as assert_ok; } let q = other::assert_ok!(checked_div(17, 5)); assert_eq!(q, 3);",
        ),
        (
            "inert argument",
            "let q = assert_ok!(Ok::<_, ()>({ let _ = stringify!(checked_div(17, 5)); 3 })); assert_eq!(q, 3);",
        ),
        (
            "disabled call",
            "#[cfg(any())] let q = assert_ok!(checked_div(17, 5)); let q = 3; assert_eq!(q, 3);",
        ),
        (
            "earlier return",
            "return; let q = assert_ok!(checked_div(17, 5)); assert_eq!(q, 3);",
        ),
        (
            "earlier conditional return",
            "if true { return; } let q = assert_ok!(checked_div(17, 5)); assert_eq!(q, 3);",
        ),
        (
            "earlier macro argument exits",
            "let _ = assert_ok!({ return; Ok::<(), ()>(()) }); let q = assert_ok!(checked_div(17, 5)); assert_eq!(q, 3);",
        ),
        (
            "rebound earlier assertion exits",
            "macro_rules! assert { () => { return }; } assert!(); let q = assert_ok!(checked_div(17, 5)); assert_eq!(q, 3);",
        ),
        (
            "owner argument exits the example",
            "let q = assert_ok!(checked_div(return, 5)); assert_eq!(q, 3);",
        ),
        (
            "unexecuted closure",
            "let unused = || { let q = assert_ok!(checked_div(17, 5)); assert_eq!(q, 3); };",
        ),
        (
            "shadowed macro",
            "macro_rules! assert_ok { ($arg:expr) => { 3 }; } let q = assert_ok!(checked_div(17, 5)); assert_eq!(q, 3);",
        ),
    ] {
        let finding = claims_example_finding(&format!("{imports}\n{body}"), "", registry)?;
        assert_eq!(
            finding.ripr.reach.state,
            StageState::No,
            "{name}: {finding:?}"
        );
        assert!(finding.related_tests.is_empty(), "{name}: {finding:?}");
    }
    let body = format!("{imports}\nlet q = assert_ok!(checked_div(17, 5));\nassert_eq!(q, 3);");
    for dependency in [
        "claims = \"not a version\"",
        "claims = { version = 42 }",
        "[build-dependencies]\nclaims = \"0.8\"",
        "[target.'cfg(any())'.dev-dependencies]\nclaims = \"0.8\"",
    ] {
        let finding = claims_example_finding(&body, "", dependency)?;
        assert!(
            finding.related_tests.is_empty(),
            "{dependency}: {finding:?}"
        );
    }
    let reads = format!("{imports}\nlet q = assert_ok!(checked_div(17, 5));\nlet _ = q;");
    let finding = claims_example_finding(&reads, "", registry)?;
    assert!(
        finding
            .related_tests
            .iter()
            .any(|row| row.relation_reason == Some(RelationReason::DirectOwnerCall)),
        "{finding:?}"
    );
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn doc_claims_dependency_follows_cargo_edition_and_table_precedence() -> Result<(), String> {
    let source = "/// ```\n/// use wire::checked_div; use claims::assert_ok;\n\
        /// let q = assert_ok!(checked_div(17, 5));\n/// assert_eq!(q, 3);\n/// ```\n\
        pub fn checked_div(a: u32, b: u32) -> Result<u32, ()> {\n\
        if b == 0 { return Err(()); }\n    Ok(a / b)\n}\n";
    let canonical = "[dev-dependencies]\nclaims='0.8'";
    let legacy = "[dev_dependencies]\nclaims='0.8'";
    let overridden = format!("{legacy}\n[dev-dependencies]");
    let legacy_target = format!("{canonical}\n[target.'cfg(any())'.build_dependencies]");
    for (edition, sections, exposed) in [
        ("edition='2021'", legacy, true),
        ("edition='2024'", canonical, true),
        ("edition='2024'", legacy, false),
        ("edition='2021'", &overridden, false),
        ("edition='2024'", &legacy_target, false),
        (
            "edition.workspace=true\n[workspace.package]\nedition='2021'",
            legacy,
            true,
        ),
        (
            "edition.workspace=true\n[workspace.package]\nedition='2024'",
            legacy,
            false,
        ),
    ] {
        let manifest = format!("[package]\nname='wire'\nversion='0.0.0'\n{edition}\n{sections}\n");
        let finding =
            claims_finding_with_manifest(source, "Ok(a / b + 1)", "Ok(a / b)", &manifest)?;
        assert_eq!(
            finding.class == ExposureClass::Exposed,
            exposed,
            "{manifest}: {finding:?}"
        );
        if !exposed {
            assert!(finding.related_tests.is_empty(), "{manifest}: {finding:?}");
        }
    }
    Ok(())
}

#[test]
fn a_claims_some_payload_in_a_doc_example_reaches_and_pins_the_return() -> Result<(), String> {
    let source = "/// ```\n/// use wire::checked_div;\n/// use claims::assert_some;\n\
        /// let q = assert_some!(checked_div(17, 5));\n/// assert_eq!(q, 3);\n/// ```\n\
        pub fn checked_div(a: u32, b: u32) -> Option<u32> {\n    if b == 0 { return None; }\n    Some(a / b)\n}\n";
    let finding = claims_return_finding(
        source,
        "Some(a / b + 1)",
        "Some(a / b)",
        "claims = { version = \"^0.8\" }",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

fn assert_pinned(fence: &str, example: &[&str]) -> Result<(), String> {
    let finding = return_value(fence, example, "")?;
    assert!(
        finding
            .related_tests
            .iter()
            .any(|test| test.relation_reason == Some(RelationReason::DirectOwnerCall)),
        "{finding:?}"
    );
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "{example:?}: {finding:?}"
    );
    Ok(())
}

fn assert_unpinned(fence: &str, example: &[&str]) -> Result<(), String> {
    assert_unpinned_beside(fence, example, "")
}

fn assert_unpinned_beside(fence: &str, example: &[&str], extra: &str) -> Result<(), String> {
    let finding = return_value(fence, example, extra)?;
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "{example:?}: {finding:?}"
    );
    Ok(())
}

#[test]
fn a_doc_example_exact_pin_through_the_crate_name_exposes_the_return() -> Result<(), String> {
    assert_pinned("", &[PINNED])?;
    assert_pinned("rust", &[PINNED])
}

#[test]
fn a_doc_example_bare_call_imported_from_the_crate_exposes_the_return() -> Result<(), String> {
    assert_pinned(
        "",
        &[
            "use wire::read_u16;",
            "assert_eq!(read_u16(&[0x12, 0x34]), 0x1234);",
        ],
    )?;
    assert_pinned(
        "",
        &[
            "use wire::*;",
            "assert_eq!(read_u16(&[0x12, 0x34]), 0x1234);",
        ],
    )?;
    // The hidden-line form rustdoc compiles but does not render.
    assert_pinned(
        "",
        &[
            "# use wire::read_u16;",
            "assert_eq!(read_u16(&[0x12, 0x34]), 0x1234);",
        ],
    )
}

#[test]
fn an_unresolved_call_in_a_doc_example_does_not_reach_the_owner() -> Result<(), String> {
    for example in [
        "assert_eq!(unknown::read_u16(&[0x12, 0x34]), 0x1234);",
        "assert_eq!(read_u16(&[0x12, 0x34]), 0x1234);",
        "assert_eq!(crate::read_u16(&[0x12, 0x34]), 0x1234);",
    ] {
        let finding = return_value("", &[example], "")?;
        assert_ne!(finding.ripr.reach.state, StageState::Yes, "{finding:?}");
    }
    Ok(())
}

#[test]
fn a_doc_example_rustdoc_does_not_run_pins_nothing() -> Result<(), String> {
    // Corpus twin `mined-doctest-ignored-read-u16-le`: the same comparison
    // under a fence rustdoc compiles but does not run, or does not test.
    for fence in ["ignore", "no_run", "should_panic", "compile_fail", "text"] {
        assert_unpinned(fence, &[PINNED])?;
    }
    Ok(())
}

#[test]
fn crate_self_and_super_in_a_doc_example_name_the_example_not_the_library() -> Result<(), String> {
    for example in [
        ["assert_eq!(crate::read_u16(&[0x12, 0x34]), 0x1234);", ""],
        ["assert_eq!(self::read_u16(&[0x12, 0x34]), 0x1234);", ""],
        [
            "use crate::read_u16;",
            "assert_eq!(read_u16(&[0x12, 0x34]), 0x1234);",
        ],
        [
            "use self::read_u16;",
            "assert_eq!(read_u16(&[0x12, 0x34]), 0x1234);",
        ],
        ["assert_eq!(super::read_u16(&[0x12, 0x34]), 0x1234);", ""],
        [
            "use super::read_u16;",
            "assert_eq!(read_u16(&[0x12, 0x34]), 0x1234);",
        ],
    ] {
        assert_unpinned("", &example)?;
    }
    Ok(())
}

#[test]
fn a_bare_call_the_example_does_not_import_pins_nothing() -> Result<(), String> {
    // In the example's crate the bare name is not the library's item.
    assert_unpinned("", &["assert_eq!(read_u16(&[0x12, 0x34]), 0x1234);"])
}

#[test]
fn an_example_that_binds_the_crate_name_or_the_owner_pins_nothing() -> Result<(), String> {
    for example in [
        // A local module takes the path from the extern crate.
        vec![
            "mod wire { pub fn read_u16(_: &[u8]) -> u16 { 0x1234 } }",
            PINNED,
        ],
        // A local twin takes the bare call from the import.
        vec![
            "use wire::*;",
            "fn read_u16(_: &[u8]) -> u16 { 0x1234 }",
            "assert_eq!(read_u16(&[0x12, 0x34]), 0x1234);",
        ],
        // A local module takes the import's root from the extern crate.
        vec![
            "mod wire { pub fn read_u16(_: &[u8]) -> u16 { 0x1234 } }",
            "use wire::read_u16;",
            "assert_eq!(read_u16(&[0x12, 0x34]), 0x1234);",
        ],
        // A glob may bring in a `wire` that shadows the extern crate.
        vec!["use other::*;", PINNED],
        // An import from elsewhere takes the bare call.
        vec![
            "use std::convert::identity as read_u16;",
            "assert_eq!(read_u16(&[0x12, 0x34]), 0x1234);",
        ],
    ] {
        assert_unpinned("", &example)?;
    }
    Ok(())
}

#[test]
fn an_example_that_may_rebind_assert_eq_pins_nothing() -> Result<(), String> {
    assert_unpinned(
        "",
        &["macro_rules! assert_eq { ($($t:tt)*) => {}; }", PINNED],
    )?;
    assert_unpinned(
        "",
        &["std::assert_eq!(wire::read_u16(&[0x12, 0x34]), 0x1234);"],
    )?;
    // An imported `assert_eq` from elsewhere is not std's.
    assert_unpinned("", &["use pretty::assert_eq;", PINNED])?;
    // A std-rooted call elsewhere in the example makes the plain one
    // ambiguous too.
    assert_unpinned("", &["std::assert_eq!(1, 1);", PINNED])
}

#[test]
fn a_rival_owner_of_the_same_name_leaves_a_doc_example_unpinned() -> Result<(), String> {
    // Telling rivals apart reads the scopes of the file holding the comment,
    // which are not the example's, so the example is refused.
    assert_unpinned_beside(
        "",
        &[PINNED],
        "\npub mod le {\n    pub fn read_u16(bytes: &[u8]) -> u16 {\n        u16::from_le_bytes([bytes[0], bytes[1]])\n    }\n}\n",
    )
}

/// `Reader::read_u16` documented by `example`, beside `tests`; its body is
/// on line 11.
fn method_library(example: &str, tests: &str) -> String {
    bound_method_library("let reader = wire::Reader;", example, tests)
}

/// [`method_library`] whose example binds `reader` by the one line `binding`.
fn bound_method_library(binding: &str, example: &str, tests: &str) -> String {
    format!(
        "pub struct Reader;

impl Reader {{
    /// Reads a big-endian `u16`.
    ///
    /// ```
    /// {binding}
    /// {example}
    /// ```
    pub fn read_u16(&self, bytes: &[u8]) -> u16 {{
        {NEW}
    }}
}}
{tests}"
    )
}

const METHOD_PATCH: &str = "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -10,3 +10,3 @@
     pub fn read_u16(&self, bytes: &[u8]) -> u16 {
-        u16::from_be_bytes([bytes[0], bytes[1]])
+        (u16::from(bytes[0]) << 8) | u16::from(bytes[1])
     }
";

#[test]
fn a_method_call_in_a_doc_example_pins_nothing() -> Result<(), String> {
    const METHOD_PIN: &str = "assert_eq!(reader.read_u16(&[0x12, 0x34]), 0x1234);";
    // Control: the same comparison in a unit test beside the owner pins it.
    let unit = format!(
        "
#[cfg(test)]
mod tests {{
    use super::*;

    #[test]
    fn reads_big_endian() {{
        let reader = Reader;
        {METHOD_PIN}
    }}
}}
"
    );
    let finding = the_return_value(&method_library("", &unit), METHOD_PATCH, 11)?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    // In the example the receiver's type would be read from scopes that are
    // not the example's, so it is refused.
    let finding = the_return_value(&method_library(METHOD_PIN, ""), METHOD_PATCH, 11)?;
    assert_ne!(finding.ripr.reach.state, StageState::Yes, "{finding:?}");
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

/// #17427: a method's doc example that imports the method's type from the
/// library and calls the method on a value of it runs the method, so reach
/// reads `yes` through `direct_owner_call`. The example's assertion is not
/// confirmed as an owner pin, so it is not `exposed`.
#[test]
fn a_method_call_on_an_imported_receiver_in_a_doc_example_reaches_it() -> Result<(), String> {
    const METHOD_PIN: &str = "assert_eq!(reader.read_u16(&[0x12, 0x34]), 0x1234);";
    let reaches = |binding: &str, example: &str| -> Result<Finding, String> {
        the_return_value(
            &bound_method_library(binding, example, ""),
            METHOD_PATCH,
            11,
        )
    };
    let finding = reaches("use wire::Reader; let reader = Reader;", METHOD_PIN)?;
    assert_eq!(finding.ripr.reach.state, StageState::Yes, "{finding:?}");
    assert!(
        finding
            .related_tests
            .iter()
            .any(|test| test.relation_reason == Some(RelationReason::DirectOwnerCall)),
        "{finding:?}"
    );
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    assert_ne!(finding.class, ExposureClass::NoStaticPath, "{finding:?}");
    // A discarded result reaches the method and observes nothing.
    let finding = reaches(
        "use wire::Reader; let reader = Reader;",
        "let _ = reader.read_u16(&[0x12, 0x34]);",
    )?;
    assert_eq!(finding.ripr.reach.state, StageState::Yes, "{finding:?}");
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    // The example's own `Reader`, a rename and a missing import bind the
    // name to something other than the library's type: no relation.
    for binding in [
        "struct Reader; impl Reader { fn read_u16(&self, _: &[u8]) -> u16 { 0x1234 } } let reader = Reader;",
        "use wire::Reader as R; let reader = R;",
        "let reader = Reader;",
    ] {
        let finding = reaches(binding, METHOD_PIN)?;
        assert_ne!(
            finding.ripr.reach.state,
            StageState::Yes,
            "{binding}: {finding:?}"
        );
        assert!(finding.related_tests.is_empty(), "{binding}: {finding:?}");
    }
    Ok(())
}

/// A manifest that spells its targets out still runs the library's doc
/// examples (#22103). `cargo test --doc` ran the example under each manifest
/// below that expects `exposed`, and ran none under the others.
#[test]
fn a_manifest_that_names_its_targets_keeps_the_doc_example() -> Result<(), String> {
    let source = library("", &[PINNED], NEW, "");
    let head = "[package]\nname = \"wire\"\nversion = \"0.0.0\"\nedition = \"2021\"\n";
    let test = "[[test]]\nname = \"all\"\npath = \"tests/lib.rs\"\n";
    for (targets, exposed) in [
        (test.to_string(), true),
        (
            format!("autolib = false\n[lib]\npath = \"src/lib.rs\"\n{test}"),
            true,
        ),
        (format!("[lib]\ndoctest = false\n{test}"), false),
        (format!("autolib = false\n{test}"), false),
    ] {
        let manifest = format!("{head}{targets}\n[workspace]\n");
        let finding = claims_finding_with_manifest(&source, OLD, NEW, &manifest)?;
        assert_eq!(
            finding.class == ExposureClass::Exposed,
            exposed,
            "{targets}: {finding:?}"
        );
    }
    Ok(())
}
