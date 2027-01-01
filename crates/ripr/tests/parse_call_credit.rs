//! Public-API controls for relating `str::parse` to `FromStr::from_str`
//! (#5334).
//!
//! `"".parse::<Version>()` runs `from_str` of `impl FromStr for Version`
//! without naming it. A same-file test that parses a string literal into the
//! impl's type reaches the changed method exactly as `Version::from_str("")`
//! does, so the two spellings of one test read the same. A receiver ripr
//! cannot type, a byte string, another target type, a redeclared type, a local
//! `FromStr` trait or a file that may generate impls relates nothing. An
//! integration test is related when it imports the type by name, and only an
//! assertion on the parse result credits it.

use ripr::domain::{ExposureClass, RelationReason};
use ripr::{CheckInput, Finding, Mode, OutputFormat, check_workspace};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// One impl plus the test body under study.
#[derive(Clone, Copy)]
struct Case {
    label: &'static str,
    /// Items placed after the impls, at file level.
    extra_items: &'static str,
    /// Items placed inside the test module, before the test.
    test_module_items: &'static str,
    /// Source of `src/other.rs`, a second workspace file.
    sibling: &'static str,
    test_body: &'static str,
}

const OLD_LINE: &str = "            return Err(Error::Bad);";
const NEW_LINE: &str = "            return Err(Error::Empty);";

fn source(case: &Case) -> String {
    format!(
        "use std::str::FromStr;

#[derive(Debug, PartialEq)]
pub struct Version {{
    pub major: u64,
}}

#[derive(Debug, PartialEq)]
pub struct Other {{
    pub major: u64,
}}

#[derive(Debug, PartialEq)]
pub enum Error {{
    Empty,
    Bad,
}}

impl FromStr for Version {{
    type Err = Error;

    fn from_str(text: &str) -> Result<Self, Self::Err> {{
        if text.is_empty() {{
{new_line}
        }}
        let major = text.parse::<u64>().map_err(|_| Error::Bad)?;
        Ok(Version {{ major }})
    }}
}}

impl FromStr for Other {{
    type Err = Error;

    fn from_str(text: &str) -> Result<Self, Self::Err> {{
        Ok(Other {{ major: text.len() as u64 }})
    }}
}}
{extra}
#[cfg(test)]
mod tests {{
    use super::*;
{module_items}
    #[test]
    fn syntax_under_test() {{
        {body}
    }}
}}
",
        new_line = NEW_LINE,
        extra = case.extra_items,
        module_items = case.test_module_items,
        body = case.test_body,
    )
}

fn findings_of(case: &Case) -> Result<Vec<Finding>, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let root: PathBuf = std::env::temp_dir().join(format!(
        "ripr-parse-credit-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let result = run(case, &root);
    let _ = std::fs::remove_dir_all(&root);
    result.map_err(|message| format!("{}: {message}", case.label))
}

fn run(case: &Case, root: &Path) -> Result<Vec<Finding>, String> {
    std::fs::create_dir_all(root.join("src")).map_err(|e| format!("create dir: {e}"))?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"parse-credit\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )
    .map_err(|e| format!("write Cargo.toml: {e}"))?;
    let lib = source(case);
    let line = lib
        .lines()
        .position(|line| line == NEW_LINE)
        .map(|at| at + 1)
        .ok_or("premise: the changed line is in the source")?;
    if !case.sibling.is_empty() {
        std::fs::write(root.join("src/other.rs"), case.sibling)
            .map_err(|e| format!("write sibling: {e}"))?;
    }
    std::fs::write(root.join("src/lib.rs"), &lib).map_err(|e| format!("write source: {e}"))?;
    std::fs::write(
        root.join("diff.patch"),
        format!(
            "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -{line},1 +{line},1 @@
-{OLD_LINE}
+{NEW_LINE}
"
        ),
    )
    .map_err(|e| format!("write diff: {e}"))?;
    let output = check_workspace(CheckInput {
        root: root.to_path_buf(),
        base: None,
        diff_file: Some(root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let findings: Vec<Finding> = output
        .findings
        .into_iter()
        .filter(|finding| finding.probe.location.line == line)
        .collect();
    if findings.is_empty() {
        return Err("premise: the changed line yields a finding".to_string());
    }
    Ok(findings)
}

/// Whether some finding on the changed line relates the test by a direct
/// owner call.
fn relates_directly(findings: &[Finding]) -> bool {
    findings.iter().any(|finding| {
        finding.related_tests.iter().any(|test| {
            test.name == "syntax_under_test"
                && test.relation_reason == Some(RelationReason::DirectOwnerCall)
        })
    })
}

fn classes(findings: &[Finding]) -> Vec<ExposureClass> {
    let mut classes: Vec<ExposureClass> = findings
        .iter()
        .map(|finding| finding.class.clone())
        .collect();
    classes.sort_by_key(|class| format!("{class:?}"));
    classes
}

const PARSED: Case = Case {
    label: "turbofish",
    extra_items: "",
    test_module_items: "",
    sibling: "",
    test_body: "assert_eq!(\"\".parse::<Version>(), Err(Error::Empty));",
};

/// The same assertion spelled as the direct owner call.
const NAMED: Case = Case {
    label: "named_from_str",
    test_body: "assert_eq!(Version::from_str(\"\"), Err(Error::Empty));",
    ..PARSED
};

fn with_body(label: &'static str, test_body: &'static str) -> Case {
    Case {
        label,
        test_body,
        ..PARSED
    }
}

#[test]
fn a_string_literal_parsed_into_the_type_reads_as_the_named_from_str_call() -> Result<(), String> {
    let named = findings_of(&NAMED)?;
    if !relates_directly(&named) {
        return Err("premise: the named call relates the test directly".to_string());
    }
    let named_classes = classes(&named);
    if !named_classes.contains(&ExposureClass::Exposed) {
        return Err(format!(
            "premise: the named call reads exposed, got {named_classes:?}"
        ));
    }
    let cases = [
        PARSED,
        with_body(
            "spaced_turbofish",
            "assert_eq!(\"\" . parse :: < Version > ( ), Err(Error::Empty));",
        ),
        with_body(
            "raw_string_receiver",
            "assert_eq!(r#\"\"#.parse::<Version>(), Err(Error::Empty));",
        ),
        with_body(
            "literal_bound_receiver",
            "let text = \"\";\n        assert_eq!(text.parse::<Version>(), Err(Error::Empty));",
        ),
        with_body(
            "let_bound_result",
            "let parsed = \"\".parse::<Version>();\n        assert_eq!(parsed, Err(Error::Empty));",
        ),
        with_body(
            "std_qualified_assert_eq",
            "::std::assert_eq!(\"\".parse::<Version>(), Err(Error::Empty));",
        ),
        with_body(
            "core_qualified_assert_eq",
            "core::assert_eq!(\"\".parse::<Version>(), Err(Error::Empty));",
        ),
        with_body(
            "spaced_std_qualified_assert_eq",
            ":: std :: assert_eq ! ( \"\" . parse :: < Version > ( ), Err ( Error :: Empty ) );",
        ),
    ];
    let mut failures = Vec::new();
    for case in &cases {
        let findings = findings_of(case)?;
        if !relates_directly(&findings) {
            failures.push(format!(
                "{}: not related by a direct owner call",
                case.label
            ));
        }
        if case.label == PARSED.label && classes(&findings) != named_classes {
            failures.push(format!(
                "{}: got {:?}, the named call reads {named_classes:?}",
                case.label,
                classes(&findings)
            ));
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n"))
    }
}

#[test]
fn a_parse_ripr_cannot_tie_to_the_impl_stays_unrelated() -> Result<(), String> {
    let cases = [
        with_body(
            "untyped_receiver",
            "let text = String::new();\n        assert_eq!(text.parse::<Version>(), Err(Error::Empty));",
        ),
        with_body(
            "annotated_binding",
            "let parsed: Result<Version, Error> = \"\".parse();\n        assert_eq!(parsed, Err(Error::Empty));",
        ),
        with_body(
            "other_target_type",
            "assert_eq!(\"\".parse::<Other>(), Ok(Other { major: 0 }));",
        ),
        with_body(
            "stringified",
            "let _ = stringify!(\"\".parse::<Version>());\n        assert_eq!(Error::Empty, Error::Empty);",
        ),
        with_body(
            "commented",
            "// \"\".parse::<Version>()\n        assert_eq!(Error::Empty, Error::Empty);",
        ),
        Case {
            label: "byte_string_with_its_own_parse",
            extra_items: "\npub trait BytesParse {\n    fn parse<T>(&self) -> Result<T, Error>;\n}\n\nimpl BytesParse for [u8; 0] {\n    fn parse<T>(&self) -> Result<T, Error> {\n        Err(Error::Empty)\n    }\n}\n",
            test_body: "assert_eq!(b\"\".parse::<Version>(), Err(Error::Empty));",
            ..PARSED
        },
        Case {
            label: "type_redeclared_in_the_test_module",
            test_module_items: "\n    #[derive(Debug, PartialEq)]\n    struct Version;\n",
            ..PARSED
        },
        Case {
            label: "workspace_declares_a_from_str_trait",
            sibling: "pub trait FromStr {\n    fn from_str(text: &str) -> Self;\n}\n",
            ..PARSED
        },
        Case {
            label: "file_defines_a_macro",
            extra_items: "\nmacro_rules! noop {\n    () => {};\n}\n",
            ..PARSED
        },
    ];
    let mut failures = Vec::new();
    for case in &cases {
        if relates_directly(&findings_of(case)?) {
            failures.push(format!("{}: related by a direct owner call", case.label));
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n"))
    }
}

// --- Integration tests of the owner's package --------------------------------

const LIB: &str = "use std::str::FromStr;

#[derive(Debug, PartialEq)]
pub struct Size(pub u64);

#[derive(Debug, PartialEq)]
pub struct Other(pub u64);

impl Size {
    pub fn new(n: u64) -> Self {
        Size(n)
    }
}

impl FromStr for Size {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let n: u64 = value.parse().map_err(|_| \"bad\".to_string())?;
        Ok(Size(n * 2))
    }
}

impl FromStr for Other {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let n: u64 = value.parse().map_err(|_| \"bad\".to_string())?;
        Ok(Other(n))
    }
}
";
const CHANGED: &str = "        Ok(Size(n * 2))";

/// The return-value finding for the changed line of [`LIB`], with `test` as
/// `tests/sizes.rs`.
fn integration_finding(label: &str, test: &str) -> Result<Finding, String> {
    finding_in(LIB, "        Ok(Size(n))", CHANGED, label, test)
}

/// The finding for line `changed` of `lib` (it replaced `old`), with `test`
/// as `tests/sizes.rs`: the return-value one.
fn finding_in(
    lib: &str,
    old: &str,
    changed: &str,
    label: &str,
    test: &str,
) -> Result<Finding, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-parse-integration-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let result = run_integration(lib, old, changed, test, &root);
    let _ = std::fs::remove_dir_all(&root);
    result.map_err(|message| format!("{label}: {message}"))
}

fn run_integration(
    lib: &str,
    old: &str,
    changed: &str,
    test: &str,
    root: &Path,
) -> Result<Finding, String> {
    let write = |path: &str, text: &str| {
        std::fs::write(root.join(path), text).map_err(|e| format!("write {path}: {e}"))
    };
    for directory in ["src", "tests"] {
        std::fs::create_dir_all(root.join(directory)).map_err(|e| format!("create dir: {e}"))?;
    }
    write(
        "Cargo.toml",
        "[package]\nname = \"app\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )?;
    write("src/lib.rs", lib)?;
    write("tests/sizes.rs", test)?;
    let line = lib
        .lines()
        .position(|line| line == changed)
        .map(|at| at + 1)
        .ok_or("premise: the changed line is in the source")?;
    write(
        "diff.patch",
        &format!(
            "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -{line},1 +{line},1 @@
-{old}
+{changed}
"
        ),
    )?;
    let output = check_workspace(CheckInput {
        root: root.to_path_buf(),
        base: None,
        diff_file: Some(root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    output
        .findings
        .into_iter()
        .find(|finding| {
            finding.probe.location.line == line
                && finding.probe.family == ripr::domain::ProbeFamily::ReturnValue
        })
        .ok_or_else(|| "premise: the changed line yields a return-value finding".to_string())
}

fn related_directly(finding: &Finding) -> bool {
    relates_directly(std::slice::from_ref(finding))
}

/// A `#[test]` named like [`relates_directly`] expects, after `items`.
fn integration_test(items: &str, body: &str) -> String {
    format!("use app::Size;\n\n{items}#[test]\nfn syntax_under_test() {{\n{body}\n}}\n")
}

/// The trial shape: a same-file helper parses its `&str` parameter.
fn helper(body: &str, call: &str) -> String {
    integration_test(
        &format!("#[track_caller]\nfn check(input: &str, expected: u64) {{\n{body}\n}}\n\n"),
        call,
    )
}

const PIN: &str = "    assert_eq!(input.parse::<Size>(), Ok(Size(expected)), \"{input:?}\");";

#[test]
fn an_integration_test_parsing_a_known_str_reads_as_the_named_from_str_call() -> Result<(), String>
{
    let named = integration_finding(
        "named",
        &integration_test(
            "use std::str::FromStr;\n\n",
            "    assert_eq!(Size::from_str(\"75\"), Ok(Size(150)));",
        ),
    )?;
    if named.class != ExposureClass::Exposed {
        return Err(format!(
            "premise: the named call reads exposed, got {:?}",
            named.class
        ));
    }
    let cases = [
        ("helper", helper(PIN, "    check(\"75\", 150);")),
        (
            "literal",
            integration_test("", "    assert_eq!(\"75\".parse::<Size>(), Ok(Size(150)));"),
        ),
        (
            "std_qualified_literal",
            integration_test(
                "",
                "    ::std::assert_eq!(\"75\".parse::<Size>(), Ok(Size(150)));",
            ),
        ),
        (
            "core_qualified_literal",
            integration_test(
                "",
                "    core::assert_eq!(\"75\".parse::<Size>(), Ok(Size(150)));",
            ),
        ),
        (
            "bound_literal",
            integration_test(
                "",
                "    let text = \"75\";\n    assert_eq!(text.parse::<Size>().unwrap(), Size(150));",
            ),
        ),
    ];
    let mut failures = Vec::new();
    for (label, test) in &cases {
        let finding = integration_finding(label, test)?;
        if !related_directly(&finding) || finding.class != named.class {
            failures.push(format!("{label}: {:?}", finding.class));
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n"))
    }
}

#[test]
fn a_spaced_std_qualified_assert_links_a_bound_parse_result() -> Result<(), String> {
    let test = integration_test(
        "",
        "    let parsed = \"75\".parse::<Size>();\n    :: std :: assert_eq ! (parsed, Ok(Size(150)));",
    );
    if !related_directly(&integration_finding("bound_spaced_std_qualified", &test)?) {
        return Err("bound_spaced_std_qualified: not related by a direct owner call".into());
    }
    Ok(())
}

#[test]
fn a_parse_whose_result_the_assertion_does_not_compare_is_never_exposed() -> Result<(), String> {
    let discard = "    let _ = input.parse::<Size>();\n";
    let cases = [
        (
            "unrelated_value",
            helper(
                &format!("{discard}    assert_eq!(Size(expected), Size(expected));"),
                "    check(\"75\", 150);",
            ),
        ),
        (
            "other_type_parse",
            helper(
                &format!("{discard}    assert_eq!(input.parse::<u64>(), Ok(expected));"),
                "    check(\"75\", 75);",
            ),
        ),
        (
            "both_sides_parsed",
            helper(
                "    assert_eq!(input.parse::<Size>(), input.parse::<Size>());",
                "    check(\"75\", 150);",
            ),
        ),
        (
            "expected_from_a_parse",
            helper(
                "    let want = input.parse::<Size>().unwrap();\n    assert_eq!(input.parse::<Size>().unwrap(), want);",
                "    check(\"75\", 150);",
            ),
        ),
        (
            "only_is_ok",
            helper(
                "    assert_eq!(input.parse::<Size>().is_ok(), true);",
                "    check(\"75\", 150);",
            ),
        ),
        (
            "argument_the_test_computes",
            helper(
                PIN,
                "    let n = std::hint::black_box(0u64);\n    check(&n.to_string(), n * 2);",
            ),
        ),
        (
            "another_types_from_str_beside_the_parse",
            integration_test(
                "use app::Other;\nuse std::str::FromStr;\n\n",
                "    let _v = \"75\".parse::<Size>();\n    let _o = Other::from_str(\"1\");\n    let other = Size(3);\n    assert_eq!(other, Size(3));",
            ),
        ),
        (
            "unrelated_beside_a_literal_parse",
            integration_test(
                "",
                "    let _v = \"75\".parse::<Size>();\n    let other = Size(3);\n    assert_eq!(other, Size(3));",
            ),
        ),
    ];
    let mut failures = Vec::new();
    for (label, test) in &cases {
        let finding = integration_finding(label, test)?;
        if !related_directly(&finding) {
            failures.push(format!("{label}: premise: the parse relates the test"));
        }
        if finding.class == ExposureClass::Exposed {
            failures.push(format!("{label}: exposed"));
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n"))
    }
}

#[test]
fn an_integration_parse_that_may_not_run_the_owner_stays_unrelated() -> Result<(), String> {
    let raw = "struct Raw;\nimpl Raw {\n    fn parse<T>(&self) -> Result<Size, String> {\n        Ok(Size(7))\n    }\n}\n\n";
    let call = "    check(\"75\", 150);";
    let cases = [
        (
            "receiver_with_its_own_parse",
            integration_test(
                raw,
                "    let text = Raw;\n    assert_eq!(text.parse::<Size>(), Ok(Size(7)));",
            ),
        ),
        (
            "string_receiver",
            integration_test(
                "",
                "    let text = String::from(\"75\");\n    assert_eq!(text.parse::<Size>(), Ok(Size(150)));",
            ),
        ),
        (
            "glob_import",
            helper(PIN, call).replace("use app::Size;", "use app::*;"),
        ),
        (
            "another_crates_type",
            helper(PIN, call).replace("use app::Size;", "use other::Size;"),
        ),
        (
            "local_type",
            helper(PIN, call).replace(
                "use app::Size;",
                "#[derive(Debug, PartialEq)]\nstruct Size(u64);",
            ),
        ),
        (
            "aliased_type",
            helper(PIN, call).replace("use app::Size;", "type Size = app::Other;"),
        ),
        (
            "inferred_target",
            helper(&PIN.replace("parse::<Size>", "parse::<_>"), call),
        ),
        (
            "file_defines_a_macro",
            format!(
                "macro_rules! noop {{\n    () => {{}};\n}}\n{}",
                helper(PIN, call)
            ),
        ),
        (
            "foreign_qualified_assert_eq",
            integration_test(
                "",
                "    my_mod::assert_eq!(\"75\".parse::<Size>(), Ok(Size(150)));",
            ),
        ),
        (
            "nested_std_path_assert_eq",
            integration_test(
                "",
                "    other::std::assert_eq!(\"75\".parse::<Size>(), Ok(Size(150)));",
            ),
        ),
        (
            "local_core_module_rebinds_assert_eq",
            integration_test(
                "mod core {\n    pub use ::std::stringify as assert_eq;\n}\n\n",
                "    core::assert_eq!(\"75\".parse::<Size>(), Ok(Size(150)));",
            ),
        ),
    ];
    let mut failures = Vec::new();
    for (label, test) in &cases {
        if related_directly(&integration_finding(label, test)?) {
            failures.push(format!("{label}: related by a direct owner call"));
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n"))
    }
}

/// Fails naming every case that reads `exposed`, or that no parse relates.
fn assert_never_exposed(cases: &[(&str, String)]) -> Result<(), String> {
    let mut failures = Vec::new();
    for (label, test) in cases {
        let finding = integration_finding(label, test)?;
        if !related_directly(&finding) {
            failures.push(format!("{label}: premise: the parse relates the test"));
        }
        if finding.class != ExposureClass::WeaklyExposed {
            failures.push(format!("{label}: {:?}", finding.class));
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n"))
    }
}

#[test]
fn another_type_whose_name_ends_like_the_owner_does_not_spell_its_from_str() -> Result<(), String> {
    // `LIB` has no `BigSize`; the reading is syntactic, so the test's import
    // of it is enough.
    let beside = |call: &str, assertion: &str| {
        integration_test(
            "use app::BigSize;\nuse std::str::FromStr;\n\n",
            &format!("    let _ = \"7\".parse::<Size>();\n    {call}\n    {assertion}"),
        )
    };
    let unrelated = "let size = Size(14);\n    assert_eq!(size, Size(14));";
    assert_never_exposed(&[
        (
            "tail_name",
            beside("let _ = BigSize::from_str(\"7\");", unrelated),
        ),
        (
            "tail_name_field",
            beside(
                "let _ = BigSize::from_str(\"7\");",
                "assert_eq!(Size(14).0, 14);",
            ),
        ),
        (
            "tail_name_asserted",
            beside(
                "assert_eq!(BigSize::from_str(\"7\"), Ok(BigSize(1)));",
                unrelated,
            ),
        ),
        (
            "tail_name_qualified",
            beside("let _ = <BigSize as FromStr>::from_str(\"7\");", unrelated),
        ),
        (
            "other_types_turbofish",
            beside("let _ = BigSize::<Size>::from_str(\"7\");", unrelated),
        ),
    ])
}

#[test]
fn an_operand_not_shown_parse_free_keeps_a_parse_unconfirmed() -> Result<(), String> {
    const P: &str = "\"7\".parse::<Size>().unwrap()";
    let body = |text: &str| integration_test("", &text.replace('P', P));
    let taking = |signature: &str, inside: &str, call: &str| {
        integration_test(
            &format!("fn check({signature}) {{\n    {inside}\n}}\n\n").replace('P', P),
            &call.replace('P', P),
        )
    };
    let pin = "assert_eq!(input.parse::<Size>().unwrap(), want);";
    assert_never_exposed(&[
        (
            "mut_local",
            body("    let mut want = P;\n    assert_eq!(P, want);"),
        ),
        (
            "rebound_local",
            body(
                "    let want = 0u64;\n    let _ = want;\n    let want = P;\n    assert_eq!(P, want);",
            ),
        ),
        (
            "shadowed_in_a_block",
            body(
                "    let want = P;\n    {\n        let want = 0;\n    }\n    assert_eq!(P, want);",
            ),
        ),
        (
            "tuple_pattern",
            body("    let (want, _) = (P, 0);\n    assert_eq!(P, want);"),
        ),
        (
            "mut_field_local",
            body("    let mut want = P.0;\n    assert_eq!(P.0, want);"),
        ),
        (
            "deferred_local",
            body("    let want;\n    want = P;\n    assert_eq!(P, want);"),
        ),
        (
            "loop_binding",
            body("    for want in [P] {\n        assert_eq!(P, want);\n    }"),
        ),
        (
            "closure_parameter",
            body("    let run = |want: Size| assert_eq!(P, want);\n    run(P);"),
        ),
        (
            "cloned_parse",
            body("    let a = P;\n    let b = a.clone();\n    assert_eq!(P, b);"),
        ),
        (
            "untyped_parse_local",
            body("    let want: Size = \"7\".parse().unwrap();\n    assert_eq!(P, want);"),
        ),
        (
            "vector_of_parses",
            body("    let wants = vec![P];\n    assert_eq!(P, wants[0]);"),
        ),
        (
            "function_that_parses",
            integration_test(
                "fn want() -> Size {\n    \"7\".parse().unwrap()\n}\n\n",
                "    assert_eq!(\"7\".parse::<Size>().unwrap(), want());",
            ),
        ),
        (
            "reassigned_receiver",
            taking(
                "mut input: &str, want: u64",
                "input = \"0\";\n    assert_eq!(input.parse::<Size>(), Ok(Size(want)));",
                "    check(\"7\", 0);",
            ),
        ),
        (
            "argument_that_parses",
            taking("input: &str, want: Size", pin, "    check(\"7\", P);"),
        ),
        (
            "argument_from_an_untyped_parse",
            taking(
                "input: &str, want: Size",
                pin,
                "    let w: Size = \"7\".parse().unwrap();\n    check(\"7\", w);",
            ),
        ),
        (
            "helper_local_from_an_untyped_parse",
            taking(
                "input: &str",
                "let want: Size = input.parse().unwrap();\n    assert_eq!(input.parse::<Size>().unwrap(), want);",
                "    check(\"7\");",
            ),
        ),
    ])
}

#[test]
fn a_parse_compared_with_a_parse_free_value_stays_credited() -> Result<(), String> {
    let field = "assert_eq!(input.parse::<Size>().unwrap().0, want);";
    let cases = [
        (
            "field_against_a_parameter",
            integration_test(
                &format!("fn check(input: &str, want: u64) {{\n    {field}\n}}\n\n"),
                "    check(\"75\", 150);",
            ),
        ),
        (
            "parameter_filled_from_a_literal_local",
            helper(PIN, "    let n = 150;\n    check(\"75\", n);"),
        ),
        (
            "literal_local",
            integration_test(
                "",
                "    let want = Size(150);\n    assert_eq!(\"75\".parse::<Size>().unwrap(), want);",
            ),
        ),
    ];
    let mut failures = Vec::new();
    for (label, test) in &cases {
        let finding = integration_finding(label, test)?;
        if finding.class != ExposureClass::Exposed {
            failures.push(format!("{label}: {:?}", finding.class));
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n"))
    }
}

#[test]
fn a_parse_compared_with_a_constructed_value_stays_credited() -> Result<(), String> {
    const P: &str = "\"75\".parse::<Size>().unwrap()";
    let body = |text: &str| integration_test("", &text.replace('P', P));
    let taking = |signature: &str, inside: &str, call: &str| {
        integration_test(
            &format!("fn check({signature}) {{\n    {inside}\n}}\n\n"),
            call,
        )
    };
    let pin = "assert_eq!(input.parse::<Size>().unwrap(), want);";
    let field = "assert_eq!(input.parse::<Size>().unwrap().0, want);";
    let cases = [
        (
            "associated_function",
            body("    assert_eq!(P, Size::new(150));"),
        ),
        (
            "helper_given_an_associated_function",
            taking(
                "input: &str, want: Size",
                pin,
                "    check(\"75\", Size::new(150));",
            ),
        ),
        (
            "turbofish_constructor",
            body("    assert_eq!(\"75\".parse::<Size>(), Ok::<Size, String>(Size(150)));"),
        ),
        (
            "method_call",
            body("    assert_eq!(P.0, 75u64.saturating_mul(2));"),
        ),
        (
            "destructured_tuple",
            body("    let (a, _b) = (150, 1);\n    assert_eq!(P.0, a);"),
        ),
        (
            "loop_over_an_array",
            body("    for want in [150] {\n        assert_eq!(P.0, want);\n    }"),
        ),
        (
            "helper_given_a_loop_binding",
            taking(
                "input: &str, want: u64",
                field,
                "    for w in [150] {\n        check(\"75\", w);\n    }",
            ),
        ),
        (
            "helper_rebinding_its_parameter",
            taking(
                "input: &str, want: u64",
                "let want = Size(want);\n    assert_eq!(input.parse::<Size>().unwrap(), want);",
                "    check(\"75\", 150);",
            ),
        ),
    ];
    let mut failures = Vec::new();
    for (label, test) in &cases {
        let finding = integration_finding(label, test)?;
        if finding.class != ExposureClass::Exposed {
            failures.push(format!("{label}: {:?}", finding.class));
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n"))
    }
}

#[test]
fn a_mutable_borrow_or_a_helper_taken_as_a_value_is_never_exposed() -> Result<(), String> {
    const P: &str = "\"7\".parse::<Size>().unwrap()";
    let body = |text: &str| integration_test("", &text.replace('P', P));
    let taking = |signature: &str, inside: &str, call: &str| {
        integration_test(
            &format!("fn check({signature}) {{\n    {inside}\n}}\n\n"),
            &call.replace('P', P),
        )
    };
    let pin = "assert_eq!(input.parse::<Size>().unwrap(), want);";
    assert_never_exposed(&[
        (
            "mutable_borrow_written_through",
            body(
                "    let want = &mut Size(0);\n    *want = \"7\".parse().unwrap();\n    assert_eq!(P, *want);",
            ),
        ),
        (
            "mutable_borrow_field",
            body("    let want = &mut Size(0);\n    want.0 = P.0;\n    assert_eq!(P.0, want.0);"),
        ),
        (
            "mutable_borrow_parameter",
            taking(
                "input: &str, want: &mut Size",
                "*want = input.parse().unwrap();\n    assert_eq!(input.parse::<Size>().unwrap(), *want);",
                "    check(\"7\", &mut Size(0));",
            ),
        ),
        (
            "helper_assigned_to_a_local",
            taking(
                "input: &str, want: Size",
                pin,
                "    check(\"0\", Size(0));\n    let f = check;\n    f(\"7\", \"7\".parse().unwrap());",
            ),
        ),
        (
            "helper_called_in_parentheses",
            taking(
                "input: &str, want: Size",
                pin,
                "    check(\"0\", Size(0));\n    (check)(\"7\", \"7\".parse().unwrap());",
            ),
        ),
        (
            "associated_function_of_the_test_file",
            integration_test(
                "struct Make;\nimpl Make {\n    fn seven() -> Size {\n        \"7\".parse().unwrap()\n    }\n}\n\n",
                &format!("    assert_eq!({P}, Make::seven());"),
            ),
        ),
        (
            "interior_mutability",
            body(
                "    let want = std::cell::Cell::new(0);\n    want.set(P.0);\n    assert_eq!(P.0, want.get());",
            ),
        ),
    ])
}

/// Same-file literal parses were related before the other links, so no rule of
/// theirs withholds from them.
#[test]
fn a_same_file_literal_parse_is_read_as_before_the_other_links() -> Result<(), String> {
    let cases = [
        with_body(
            "err_projection",
            "assert_eq!(\"\".parse::<Version>().err(), Some(Error::Empty));",
        ),
        with_body(
            "mapped_error",
            "assert_eq!(\"\".parse::<Version>().map_err(|e| e), Err(Error::Empty));",
        ),
        with_body(
            "let_else",
            "let Err(e) = \"\".parse::<Version>() else { panic!() };\n        assert_eq!(e, Error::Empty);",
        ),
        with_body(
            "mut_result",
            "let mut r = \"\".parse::<Version>();\n        assert_eq!(r, Err(Error::Empty));",
        ),
    ];
    let mut failures = Vec::new();
    for case in &cases {
        let got = classes(&findings_of(case)?);
        if got.iter().any(|class| *class != ExposureClass::Exposed) {
            failures.push(format!("{}: {got:?}", case.label));
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n"))
    }
}

/// [`LIB`] with other routes to the changed `from_str`.
fn routed_lib() -> String {
    format!(
        "{LIB}
impl From<&str> for Size {{
    fn from(text: &str) -> Self {{
        Size::from_str(text).unwrap_or(Size(0))
    }}
}}

pub trait Known {{
    fn known(&self) -> Size;
}}

impl Known for str {{
    fn known(&self) -> Size {{
        Size::from(self)
    }}
}}

impl Size {{
    pub const K: Size = Size(150);

    pub fn of(text: &str) -> Self {{
        Size::from(text)
    }}

    pub fn built(n: u64, _tag: &str) -> Self {{
        Size(n)
    }}
}}
"
    )
}

/// The return-value finding of each `body` over [`routed_lib`] reads `exposed`
/// exactly when `exposed` says so.
fn assert_routed(exposed: bool, cases: &[(&str, &str)]) -> Result<(), String> {
    let lib = routed_lib();
    let mut failures = Vec::new();
    for (label, body) in cases {
        let test =
            format!("use app::Size;\n\n#[test]\nfn syntax_under_test() {{\n    {body}\n}}\n");
        let finding = finding_in(&lib, "        Ok(Size(n))", CHANGED, label, &test)?;
        if (finding.class == ExposureClass::Exposed) != exposed {
            failures.push(format!("{label}: {:?}", finding.class));
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n"))
    }
}

#[test]
fn an_expected_value_computed_from_the_parsed_input_is_never_exposed() -> Result<(), String> {
    assert_routed(
        false,
        &[
            (
                "from",
                "assert_eq!(\"7\".parse::<Size>().unwrap(), Size::from(\"7\"));",
            ),
            (
                "associated_function",
                "assert_eq!(\"7\".parse::<Size>().unwrap(), Size::of(\"7\"));",
            ),
            (
                "into",
                "let want: Size = \"7\".into();\n    assert_eq!(\"7\".parse::<Size>().unwrap(), want);",
            ),
            (
                "trait_method",
                "assert_eq!(\"7\".parse::<Size>().unwrap(), \"7\".known());",
            ),
            (
                "bound_input",
                "let text = \"7\";\n    assert_eq!(text.parse::<Size>().unwrap(), Size::from(text));",
            ),
            (
                "bound_input_spelled_again",
                "let text = \"7\";\n    assert_eq!(text.parse::<Size>().unwrap(), Size::of(\"7\"));",
            ),
            (
                "raw_and_owned",
                "assert_eq!(\"7\".parse::<Size>().unwrap(), Size::of(&r\"7\".to_string()));",
            ),
        ],
    )
}

#[test]
fn an_expected_value_not_computed_from_the_parsed_input_stays_credited() -> Result<(), String> {
    assert_routed(
        true,
        &[
            (
                "other_literal",
                "assert_eq!(\"75\".parse::<Size>().unwrap(), Size::built(150, \"b\"));",
            ),
            (
                "constant",
                "assert_eq!(\"75\".parse::<Size>().unwrap(), Size::K);",
            ),
            (
                "constructor",
                "assert_eq!(\"75\".parse::<Size>(), Ok::<Size, String>(Size(150)));",
            ),
            (
                "text_method_on_the_input",
                "assert_eq!(\"75\".parse::<Size>().unwrap().0, \"75\".len() as u64 * 75);",
            ),
        ],
    )
}

/// An owner whose error is an enum, so a type argument can name it.
const VERSIONS: &str = "use std::str::FromStr;

#[derive(Debug, PartialEq)]
pub struct Version(pub u64);

#[derive(Debug, PartialEq)]
pub enum Error {
    Empty,
    Bad,
}

impl FromStr for Version {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if text.is_empty() {
            return Err(Error::Empty);
        }
        let major = text.parse::<u64>().map_err(|_| Error::Bad)?;
        Ok(Version(major))
    }
}
";

fn version_test(body: &str) -> String {
    format!(
        "use app::Error;\nuse app::Version;\n\n#[test]\nfn syntax_under_test() {{\n    {body}\n}}\n"
    )
}

#[test]
fn an_error_type_named_only_aside_does_not_pin_the_changed_variant() -> Result<(), String> {
    let error_line = "            return Err(Error::Empty);";
    let success_line = "        Ok(Version(major))";
    let turbofish = "assert_eq!(\"3\".parse::<Version>(), Ok::<_, Error>(Version(3)));";
    let cases = [
        ("turbofish", error_line, turbofish, false),
        (
            "qualified",
            error_line,
            "assert_eq!(\"3\".parse::<Version>(), Result::<Version, Error>::Ok(Version(3)));",
            false,
        ),
        (
            "element",
            error_line,
            "assert_eq!(\"3\".parse::<Version>(), [Ok(Version(3)), Err(Error::Empty)][0]);",
            false,
        ),
        (
            "field",
            error_line,
            "assert_eq!(\"3\".parse::<Version>().unwrap().0, (3, Error::Empty).0);",
            false,
        ),
        (
            "local",
            error_line,
            "let want = Ok::<_, Error>(Version(3));\n    assert_eq!(\"3\".parse::<Version>(), want);",
            false,
        ),
        (
            "compared_variant",
            error_line,
            "assert_eq!(\"\".parse::<Version>(), Err(Error::Empty));",
            true,
        ),
        (
            "compared_variant_with_turbofish",
            error_line,
            "assert_eq!(\"\".parse::<Version>(), Err::<Version, Error>(Error::Empty));",
            true,
        ),
        // The change names no error, so the type argument pins nothing false.
        ("success_change", success_line, turbofish, true),
    ];
    let mut failures = Vec::new();
    for (label, changed, body, exposed) in cases {
        let old = if changed == error_line {
            "            return Err(Error::Bad);"
        } else {
            "        Ok(Version(major + 1))"
        };
        let finding = finding_in(VERSIONS, old, changed, label, &version_test(body))?;
        if (finding.class == ExposureClass::Exposed) != exposed {
            failures.push(format!("{label}: {:?}", finding.class));
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n"))
    }
}
