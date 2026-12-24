//! End-to-end witness for RIPR-SPEC-0106 sibling-variant binding (#6673,
//! #6695).
//!
//! A test that pins a SIBLING variant of the changed error's enum
//! (`assert!(matches!(e, PayError::Limit))` when the changed line returns
//! `PayError::Insufficient`) shares only the enum qualifier with the changed
//! line. That qualifier is not the changed behavior's identity, so the
//! sibling pin must never certify the changed error path as `exposed`. The
//! exact-variant pin of the same shape stays the positive control.

use ripr::{
    CheckInput, CheckOutput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace,
};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const PAY_SOURCE: &str = r#"#[derive(Debug, PartialEq)]
pub enum PayError {
    Insufficient,
    Limit,
}

pub fn withdraw(balance: u64, amount: u64) -> Result<u64, PayError> {
    if amount > 100 {
        return Err(PayError::Limit);
    }
    if amount > balance {
        return Err(PayError::Insufficient);
    }
    Ok(balance - amount)
}
"#;
const PAY_CHANGED_LINE: usize = 12;
const PAY_OLD_LINE: &str = "        return Err(PayError::Limit);";

const CODE_SOURCE: &str = r#"#[derive(Debug, PartialEq)]
pub enum CodeError {
    NotDigit,
    TooLong,
}

fn digit(c: char) -> Option<u32> {
    c.to_digit(10)
}

pub fn parse_code(s: &str) -> Result<u32, CodeError> {
    if s.len() > 4 {
        return Err(CodeError::TooLong);
    }
    let mut value = 0;
    for c in s.chars() {
        let d = digit(c).ok_or_else(|| CodeError::NotDigit)?;
        value = value * 10 + d;
    }
    Ok(value)
}
"#;
const CODE_CHANGED_LINE: usize = 17;
const CODE_OLD_LINE: &str = "        let d = digit(c).ok_or_else(|| CodeError::TooLong)?;";

fn pay_test(pattern: &str) -> String {
    format!(
        "use error_path_sibling_variant::{{PayError, withdraw}};\n\n#[test]\nfn withdraw_error_is_pinned() {{\n    match withdraw(10, 20) {{\n        Ok(left) => panic!(\"unexpected {{left}}\"),\n        Err(e) => assert!(matches!(e, {pattern})),\n    }}\n}}\n"
    )
}

fn code_test(pattern: &str) -> String {
    format!(
        "use error_path_sibling_variant::{{CodeError, parse_code}};\n\n#[test]\nfn parse_code_error_is_pinned() {{\n    match parse_code(\"12x4\") {{\n        Ok(value) => panic!(\"unexpected {{value}}\"),\n        Err(e) => assert!(matches!(e, {pattern})),\n    }}\n}}\n"
    )
}

/// A whole-file unified diff that replaces exactly `changed_line` (1-based)
/// of `source` with its new text, from `old_line`.
fn single_line_diff(source: &str, changed_line: usize, old_line: &str) -> String {
    let lines: Vec<&str> = source.lines().collect();
    let mut body = String::new();
    for (index, line) in lines.iter().enumerate() {
        if index + 1 == changed_line {
            body.push_str(&format!("-{old_line}\n+{line}\n"));
        } else {
            body.push_str(&format!(" {line}\n"));
        }
    }
    format!(
        "diff --git a/src/lib.rs b/src/lib.rs\nindex 1111111..2222222 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,{count} +1,{count} @@\n{body}",
        count = lines.len()
    )
}

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(source: &str, test_source: &str, diff: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "ripr-error-path-sibling-variant-{}-{sequence}",
            std::process::id()
        ));
        std::fs::create_dir_all(root.join("src"))
            .map_err(|error| format!("create source directory failed: {error}"))?;
        std::fs::create_dir_all(root.join("tests"))
            .map_err(|error| format!("create test directory failed: {error}"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"error-path-sibling-variant\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|error| format!("write Cargo.toml failed: {error}"))?;
        std::fs::write(root.join("src/lib.rs"), source)
            .map_err(|error| format!("write source failed: {error}"))?;
        std::fs::write(root.join("tests/pin.rs"), test_source)
            .map_err(|error| format!("write test failed: {error}"))?;
        std::fs::write(root.join("diff.patch"), diff)
            .map_err(|error| format!("write diff failed: {error}"))?;
        Ok(Self { root })
    }

    fn check(&self) -> Result<CheckOutput, String> {
        check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// The single error-path finding on the changed line, after asserting the
/// fixture produced it from the intended changed expression.
fn changed_error_path<'a>(
    output: &'a CheckOutput,
    line: usize,
    expression_fragment: &str,
) -> Result<&'a ripr::Finding, String> {
    let mut matches = output.findings.iter().filter(|finding| {
        finding.probe.family == ProbeFamily::ErrorPath && finding.probe.location.line == line
    });
    let finding = matches.next().ok_or_else(|| {
        let observed = output
            .findings
            .iter()
            .map(|finding| {
                format!(
                    "{}:{}:{}:{}",
                    finding.probe.family.as_str(),
                    finding.probe.location.line,
                    finding.class.as_str(),
                    finding.probe.expression
                )
            })
            .collect::<Vec<_>>()
            .join(" | ");
        format!("missing error_path finding at line {line}; observed {observed}")
    })?;
    if matches.next().is_some() {
        return Err(format!("duplicate error_path findings at line {line}"));
    }
    if !finding.probe.expression.contains(expression_fragment) {
        return Err(format!(
            "error_path finding at line {line} is `{}`, not the changed `{expression_fragment}`",
            finding.probe.expression
        ));
    }
    Ok(finding)
}

/// Every finding on the changed line, so a sibling pin cannot certify the
/// changed error through a sibling family either.
fn exposed_on_line(output: &CheckOutput, line: usize) -> Vec<String> {
    output
        .findings
        .iter()
        .filter(|finding| {
            finding.probe.location.line == line && finding.class == ExposureClass::Exposed
        })
        .map(|finding| {
            format!(
                "{}:{}",
                finding.probe.family.as_str(),
                finding.probe.expression
            )
        })
        .collect()
}

#[test]
fn exact_variant_matches_pin_exposes_the_changed_return_err() -> Result<(), String> {
    let diff = single_line_diff(PAY_SOURCE, PAY_CHANGED_LINE, PAY_OLD_LINE);
    let repo = TempRepo::create(PAY_SOURCE, &pay_test("PayError::Insufficient"), &diff)?;
    let output = repo.check()?;
    let finding = changed_error_path(&output, PAY_CHANGED_LINE, "PayError::Insufficient")?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "the exact-variant pin is the positive control; discriminator={:?}",
        finding.ripr.reveal.discriminate
    );
    Ok(())
}

#[test]
fn sibling_variant_matches_pin_cannot_expose_the_changed_return_err() -> Result<(), String> {
    let diff = single_line_diff(PAY_SOURCE, PAY_CHANGED_LINE, PAY_OLD_LINE);
    let repo = TempRepo::create(PAY_SOURCE, &pay_test("PayError::Limit"), &diff)?;
    let output = repo.check()?;
    let finding = changed_error_path(&output, PAY_CHANGED_LINE, "PayError::Insufficient")?;
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "a PayError::Limit pin shares only the enum qualifier with the changed PayError::Insufficient; discriminator={:?}",
        finding.ripr.reveal.discriminate
    );
    let exposed = exposed_on_line(&output, PAY_CHANGED_LINE);
    assert!(
        exposed.is_empty(),
        "no family may borrow the sibling pin: {exposed:?}"
    );
    Ok(())
}

#[test]
fn exact_variant_matches_pin_exposes_the_changed_ok_or_else() -> Result<(), String> {
    let diff = single_line_diff(CODE_SOURCE, CODE_CHANGED_LINE, CODE_OLD_LINE);
    let repo = TempRepo::create(CODE_SOURCE, &code_test("CodeError::NotDigit"), &diff)?;
    let output = repo.check()?;
    let finding = changed_error_path(&output, CODE_CHANGED_LINE, "CodeError::NotDigit")?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "the exact-variant pin is the positive control; discriminator={:?}",
        finding.ripr.reveal.discriminate
    );
    Ok(())
}

#[test]
fn sibling_variant_matches_pin_cannot_expose_the_changed_ok_or_else() -> Result<(), String> {
    let diff = single_line_diff(CODE_SOURCE, CODE_CHANGED_LINE, CODE_OLD_LINE);
    let repo = TempRepo::create(CODE_SOURCE, &code_test("CodeError::TooLong"), &diff)?;
    let output = repo.check()?;
    let finding = changed_error_path(&output, CODE_CHANGED_LINE, "CodeError::NotDigit")?;
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "a CodeError::TooLong pin shares only the enum qualifier with the changed CodeError::NotDigit; discriminator={:?}",
        finding.ripr.reveal.discriminate
    );
    let exposed = exposed_on_line(&output, CODE_CHANGED_LINE);
    assert!(
        exposed.is_empty(),
        "no family may borrow the sibling pin: {exposed:?}"
    );
    Ok(())
}

// ---- #6673: the issue's exact asserted-Err match shape -------------------

const ISSUE_6673_SOURCE: &str = r#"#[derive(Debug, PartialEq)]
pub enum PayError {
    Insufficient,
    Limit,
}

pub fn withdraw(balance: u64, amount: u64) -> Result<u64, PayError> {
    if amount > 500 { return Err(PayError::Limit); }
    if amount > balance { return Result::Err(PayError::Insufficient); }
    Ok(balance - amount)
}
"#;
const ISSUE_6673_CHANGED_LINE: usize = 9;
const ISSUE_6673_OLD_LINE: &str =
    "    if amount > balance { return Result::Err(PayError::Limit); }";

fn issue_6673_test(ok_arm: &str) -> String {
    format!(
        "use error_path_sibling_variant::{{PayError, withdraw}};\n\n#[test]\nfn overdraw_routes_to_insufficient() {{\n    match withdraw(10, 20) {{\n        {ok_arm},\n        Err(e) => assert_eq!(e, PayError::Insufficient),\n    }}\n}}\n"
    )
}

#[test]
fn issue_6673_diverging_ok_arm_and_exact_err_arm_expose_the_changed_error() -> Result<(), String> {
    let diff = single_line_diff(
        ISSUE_6673_SOURCE,
        ISSUE_6673_CHANGED_LINE,
        ISSUE_6673_OLD_LINE,
    );
    let repo = TempRepo::create(
        ISSUE_6673_SOURCE,
        &issue_6673_test("Ok(left) => panic!(\"overdraw left {left}\")"),
        &diff,
    )?;
    let output = repo.check()?;
    let finding = changed_error_path(&output, ISSUE_6673_CHANGED_LINE, "PayError::Insufficient")?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "the RIPR-SPEC-0175 asserted-Err form pins the changed error; discriminator={:?}",
        finding.ripr.reveal.discriminate
    );
    Ok(())
}

#[test]
fn issue_6673_quiet_ok_arm_does_not_expose_the_changed_error() -> Result<(), String> {
    let diff = single_line_diff(
        ISSUE_6673_SOURCE,
        ISSUE_6673_CHANGED_LINE,
        ISSUE_6673_OLD_LINE,
    );
    let repo = TempRepo::create(ISSUE_6673_SOURCE, &issue_6673_test("Ok(_) => {}"), &diff)?;
    let output = repo.check()?;
    let finding = changed_error_path(&output, ISSUE_6673_CHANGED_LINE, "PayError::Insufficient")?;
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "a quiet Ok arm lets a success result pass, so nothing pins the error; discriminator={:?}",
        finding.ripr.reveal.discriminate
    );
    let exposed = exposed_on_line(&output, ISSUE_6673_CHANGED_LINE);
    assert!(exposed.is_empty(), "{exposed:?}");
    Ok(())
}

// ---- #6695: the issue's exact `ok_or(Variant)?` shape --------------------

const ISSUE_6695_SOURCE: &str = r#"#[derive(Debug, PartialEq)]
pub enum CodeError {
    NotDigit,
    Short,
}

fn digit(c: char) -> Option<u32> {
    c.to_digit(10)
}

pub fn parse_code(s: &str) -> Result<u32, CodeError> {
    if s.len() < 4 {
        return Err(CodeError::Short);
    }
    let mut value = 0;
    for c in s.chars() {
        let d = digit(c).ok_or(CodeError::NotDigit)?;
        value = value * 10 + d;
    }
    Ok(value)
}
"#;
const ISSUE_6695_CHANGED_LINE: usize = 17;
const ISSUE_6695_OLD_LINE: &str = "        let d = digit(c).ok_or(CodeError::Short)?;";

fn issue_6695_test(assertion: &str) -> String {
    format!(
        "use error_path_sibling_variant::{{CodeError, parse_code}};\n\n#[test]\nfn a_letter_is_not_a_digit() {{\n    {assertion};\n}}\n"
    )
}

#[test]
fn issue_6695_owner_call_pin_exposes_the_changed_ok_or() -> Result<(), String> {
    let diff = single_line_diff(
        ISSUE_6695_SOURCE,
        ISSUE_6695_CHANGED_LINE,
        ISSUE_6695_OLD_LINE,
    );
    let repo = TempRepo::create(
        ISSUE_6695_SOURCE,
        &issue_6695_test("assert_eq!(parse_code(\"12x4\"), Err(CodeError::NotDigit))"),
        &diff,
    )?;
    let output = repo.check()?;
    let finding = changed_error_path(&output, ISSUE_6695_CHANGED_LINE, "CodeError::NotDigit")?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "the owner-call pin observes the error the `?` returns; discriminator={:?} propagate={:?}",
        finding.ripr.reveal.discriminate,
        finding.ripr.propagate
    );
    Ok(())
}

#[test]
fn issue_6695_sibling_owner_call_pin_does_not_expose_the_changed_ok_or() -> Result<(), String> {
    let diff = single_line_diff(
        ISSUE_6695_SOURCE,
        ISSUE_6695_CHANGED_LINE,
        ISSUE_6695_OLD_LINE,
    );
    let repo = TempRepo::create(
        ISSUE_6695_SOURCE,
        &issue_6695_test("assert_eq!(parse_code(\"12\"), Err(CodeError::Short))"),
        &diff,
    )?;
    let output = repo.check()?;
    let finding = changed_error_path(&output, ISSUE_6695_CHANGED_LINE, "CodeError::NotDigit")?;
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "a CodeError::Short pin does not observe the changed NotDigit error; discriminator={:?}",
        finding.ripr.reveal.discriminate
    );
    let exposed = exposed_on_line(&output, ISSUE_6695_CHANGED_LINE);
    assert!(exposed.is_empty(), "{exposed:?}");
    Ok(())
}

// ---- PR #6786 round 6: refused `ok_or?` lines must not complete ----------
//
// When flow refuses the owner-level `ok_or?` sink (a converting owner error
// type, a closure, a same-named enum from another module), the fallback
// text sink must not complete the witness through the generic identity
// rule. Each test pins `Err(<owner enum>::Bad)` through a different branch,
// so the changed `ok_or` line is never what the test observes.
const CONVERTING_SOURCE: &str = r#"#[derive(Debug, PartialEq)]
pub enum Inner {
    Bad,
    Gone,
}

#[derive(Debug, PartialEq)]
pub enum Outer {
    Bad,
    Missing,
}

impl From<Inner> for Outer {
    fn from(_: Inner) -> Self {
        Outer::Missing
    }
}

pub fn parse(x: Option<u8>, strict: bool) -> Result<u8, Outer> {
    if strict {
        return Err(Outer::Bad);
    }
    let v = x.ok_or(Inner::Bad)?;
    Ok(v)
}
"#;
const CLOSURE_SOURCE: &str = r#"#[derive(Debug, PartialEq)]
pub enum E {
    Bad,
    Gone,
}

pub fn parse(xs: &[Option<u8>]) -> Result<u8, E> {
    let ok_count = xs
        .iter()
        .map(|x| -> Result<u8, E> {
            let v = x.ok_or(E::Bad)?;
            Ok(v)
        })
        .filter(Result::is_ok)
        .count();
    if ok_count == 0 {
        return Err(E::Bad);
    }
    Ok(ok_count as u8)
}
"#;
const OTHER_MODULE_SOURCE: &str = r#"pub mod other {
    #[derive(Debug, PartialEq)]
    pub enum E {
        Bad,
        Gone,
    }
}

#[derive(Debug, PartialEq)]
pub enum E {
    Bad,
    Missing,
}

impl From<other::E> for E {
    fn from(_: other::E) -> Self {
        E::Missing
    }
}

pub fn parse(x: Option<u8>, strict: bool) -> Result<u8, E> {
    if strict {
        return Err(E::Bad);
    }
    let v = x.ok_or(other::E::Bad)?;
    Ok(v)
}
"#;

fn refused_ok_or_case(
    source: &str,
    fragment: &str,
    old_variant: &str,
    new_variant: &str,
    test_body: &str,
    uses: &str,
) -> Result<(), String> {
    let line = source
        .lines()
        .position(|text| text.contains(fragment))
        .map(|index| index + 1)
        .ok_or_else(|| format!("fixture has no `{fragment}` line"))?;
    let new_line = source.lines().nth(line - 1).unwrap_or_default();
    let old_line = new_line.replace(new_variant, old_variant);
    let diff = single_line_diff(source, line, &old_line);
    let test = format!(
        "use error_path_sibling_variant::{{{uses}}};\n\n#[test]\nfn pinned_through_another_branch() {{\n    {test_body};\n}}\n"
    );
    let repo = TempRepo::create(source, &test, &diff)?;
    let output = repo.check()?;
    let finding = changed_error_path(&output, line, fragment)?;
    assert_ne!(
        finding.class,
        ExposureClass::Exposed,
        "`{fragment}` must not read exposed; discriminator={:?} propagate={:?}",
        finding.ripr.reveal.discriminate,
        finding.ripr.propagate
    );
    let exposed = exposed_on_line(&output, line);
    assert!(exposed.is_empty(), "{exposed:?}");
    Ok(())
}

#[test]
fn ok_or_converted_by_the_owner_error_type_does_not_read_exposed() -> Result<(), String> {
    refused_ok_or_case(
        CONVERTING_SOURCE,
        "x.ok_or(Inner::Bad)",
        "Inner::Gone",
        "Inner::Bad",
        "assert_eq!(parse(None, true), Err(Outer::Bad))",
        "Outer, parse",
    )
}

#[test]
fn ok_or_inside_a_closure_does_not_read_exposed() -> Result<(), String> {
    refused_ok_or_case(
        CLOSURE_SOURCE,
        "x.ok_or(E::Bad)",
        "E::Gone",
        "E::Bad",
        "assert_eq!(parse(&[None]), Err(E::Bad))",
        "E, parse",
    )
}

#[test]
fn ok_or_of_a_same_named_enum_in_another_module_does_not_read_exposed() -> Result<(), String> {
    refused_ok_or_case(
        OTHER_MODULE_SOURCE,
        "x.ok_or(other::E::Bad)",
        "other::E::Gone",
        "other::E::Bad",
        "assert_eq!(parse(None, true), Err(E::Bad))",
        "E, parse",
    )
}

// ---- RIPR-SPEC-0231 examples 19 and 20: an inequality excluding a sibling --
//
// `assert_ne!(withdraw(..), Err(PayError::Limit))` names the changed
// `PayError::Insufficient` only through a sibling, but it excludes that
// sibling from the owner's own result: a change that returned `Limit` would
// fail it. It observes the result as `relational_check` / weak (rule 1), so
// the finding is `weakly_exposed` with that oracle, never `exposed`. An
// inequality on anything but the owner call shares only the enum qualifier
// and stays refused.

fn pay_assertion_test(assertion: &str) -> String {
    format!(
        "use error_path_sibling_variant::{{PayError, withdraw}};\n\n#[test]\nfn overdraw_is_not_the_limit() {{\n    let other: Result<u64, PayError> = Ok(1);\n    let _ = &other;\n    {assertion};\n}}\n"
    )
}

/// The error-path finding's class and the oracle its one related test
/// carries, as `kind/strength`.
fn sibling_exclusion_reading(assertion: &str) -> Result<(ExposureClass, Vec<String>), String> {
    let diff = single_line_diff(PAY_SOURCE, PAY_CHANGED_LINE, PAY_OLD_LINE);
    let repo = TempRepo::create(PAY_SOURCE, &pay_assertion_test(assertion), &diff)?;
    let output = repo.check()?;
    let finding = changed_error_path(&output, PAY_CHANGED_LINE, "PayError::Insufficient")?;
    let oracles = finding
        .related_tests
        .iter()
        .map(|test| {
            format!(
                "{}/{}",
                test.oracle_kind.as_str(),
                test.oracle_strength.as_str()
            )
        })
        .collect();
    let exposed = exposed_on_line(&output, PAY_CHANGED_LINE);
    if !exposed.is_empty() {
        return Err(format!(
            "an inequality exposed the changed line: {exposed:?}"
        ));
    }
    Ok((finding.class.clone(), oracles))
}

#[test]
fn spec_0231_inequality_excluding_a_sibling_reads_relational_weak() -> Result<(), String> {
    for assertion in [
        "assert_ne!(withdraw(10, 20), Err(PayError::Limit))",
        "assert!(!matches!(withdraw(10, 20), Err(PayError::Limit)))",
        "assert_ne!(withdraw(10, 20), Err(PayError::Limit), \"not the limit\")",
    ] {
        let (class, oracles) = sibling_exclusion_reading(assertion)?;
        assert_eq!(
            class,
            ExposureClass::WeaklyExposed,
            "{assertion}: {oracles:?}"
        );
        assert_eq!(oracles, vec!["relational_check/weak"], "{assertion}");
    }
    Ok(())
}

#[test]
fn spec_0231_sibling_inequality_off_the_owner_call_stays_refused() -> Result<(), String> {
    // Each test also calls the owner, so it stays related; only the
    // inequality's reading is under test.
    for assertion in [
        // Not the owner's result: only the enum qualifier is shared.
        "let _ = withdraw(1, 0);\n    assert_ne!(other, Err(PayError::Limit))",
        // The owner call is a nested argument, not the compared operand.
        "assert_ne!(other.or(withdraw(10, 20)), Err(PayError::Limit))",
        // The owner call sits only in the message arguments.
        "assert_ne!(other, Err(PayError::Limit), \"{:?}\", withdraw(10, 20))",
        // A negated `matches!` that is only part of the condition.
        "assert!(!matches!(withdraw(10, 20), Err(PayError::Limit)) || other.is_ok())",
        "assert!(!matches!(withdraw(10, 20), Err(PayError::Limit)) ^ other.is_ok())",
        // A guarded pattern excludes the sibling only when the guard holds.
        "assert!(!matches!(withdraw(10, 20), Err(PayError::Limit) if other.is_ok()))",
        // A local closure shadows the owner's name.
        "let _ = withdraw(1, 0);\n    let withdraw = |_: u64, _: u64| other;\n    assert_ne!(withdraw(10, 20), Err(PayError::Limit))",
        // So does a nested function.
        "let _ = withdraw(1, 0);\n    fn withdraw(_: u64, _: u64) -> Result<u64, PayError> { Ok(0) }\n    assert_ne!(withdraw(10, 20), Err(PayError::Limit))",
        // A test-visible macro rebinding the assertion may check nothing.
        "macro_rules! assert_ne { ($l:expr, $r:expr) => { let _ = ($l, $r); }; }\n    assert_ne!(withdraw(10, 20), Err(PayError::Limit))",
        "macro_rules! assert { ($c:expr) => { let _ = $c; }; }\n    assert!(!matches!(withdraw(10, 20), Err(PayError::Limit)))",
        "macro_rules! matches { ($v:expr, $p:pat) => { false }; }\n    assert!(!matches!(withdraw(10, 20), Err(PayError::Limit)))",
    ] {
        let (class, oracles) = sibling_exclusion_reading(assertion)?;
        assert_ne!(class, ExposureClass::WeaklyExposed, "{assertion}");
        assert_eq!(oracles.len(), 1, "{assertion}: {oracles:?}");
        assert_ne!(oracles, vec!["relational_check/weak"], "{assertion}");
    }
    Ok(())
}

// RIPR-SPEC-0227 decision 2 end to end: an uncompared `unwrap_err()` read
// directly off the owner call observes the error side as `broad_error` /
// weak. An adapter that replaces the call's result, written plainly or
// inside a grouping, passes whatever the owner returns and reads no
// error-side oracle (#7872).

#[test]
fn spec_0227_uncompared_unwrap_err_reads_broad_error_only_off_the_owner_call() -> Result<(), String>
{
    for assertion in [
        "withdraw(10, 20).unwrap_err()",
        "(withdraw(10, 20)).unwrap_err()",
        "(withdraw(10, 20).map_err(|e| e)).unwrap_err()",
        "r#withdraw(10, 20).unwrap_err()",
        // #7604: `expect_err(..)` reads the same, not as a mock expectation.
        "withdraw(10, 20).expect_err(\"over the limit\")",
        "(withdraw(10, 20)).expect_err(\"over the limit\")",
    ] {
        let (class, oracles) = sibling_exclusion_reading(assertion)?;
        assert_eq!(
            class,
            ExposureClass::WeaklyExposed,
            "{assertion}: {oracles:?}"
        );
        assert_eq!(oracles, vec!["broad_error/weak"], "{assertion}");
    }
    for assertion in [
        "withdraw(10, 20).and(Err::<u64, _>(PayError::Insufficient)).unwrap_err()",
        "(withdraw(10, 20).and(Err::<u64, _>(PayError::Insufficient))).unwrap_err()",
        "((withdraw(10, 20).and(Err::<u64, _>(PayError::Insufficient)))).unwrap_err()",
        "(withdraw(10, 20).or(Err::<u64, PayError>(PayError::Insufficient))).unwrap_err()",
        "withdraw(10, 20).and(Err::<u64, _>(PayError::Insufficient)).expect_err(\"x\")",
    ] {
        let (class, oracles) = sibling_exclusion_reading(assertion)?;
        assert_ne!(
            class,
            ExposureClass::WeaklyExposed,
            "{assertion}: {oracles:?}"
        );
        assert_eq!(oracles.len(), 1, "{assertion}: {oracles:?}");
        assert_ne!(oracles, vec!["broad_error/weak"], "{assertion}");
    }
    Ok(())
}

#[test]
fn an_ok_pattern_and_a_panic_message_observe_different_parts_of_the_result() -> Result<(), String> {
    let tests = r#"use error_path_sibling_variant::withdraw;

#[test]
fn matches_ok() {
    assert!(matches!(withdraw(10, 2), Ok(_)));
}

#[test]
#[should_panic(expected = "Limit")]
fn checks_error_message() {
    assert_eq!(withdraw(10, 20).unwrap(), 0);
}

#[test]
fn propagates_the_error() -> Result<(), error_path_sibling_variant::PayError> {
    let remaining = withdraw(10, 2)?;
    assert_eq!(remaining, 8);
    Ok(())
}
"#;
    let diff = single_line_diff(PAY_SOURCE, PAY_CHANGED_LINE, PAY_OLD_LINE);
    let repo = TempRepo::create(PAY_SOURCE, tests, &diff)?;
    let output = repo.check()?;
    let finding = changed_error_path(&output, PAY_CHANGED_LINE, "PayError::Insufficient")?;
    for (name, expected) in [
        ("matches_ok", "assertion_not_observing"),
        ("checks_error_message", "assertion_inert"),
        ("propagates_the_error", "missing_exact_assertion"),
    ] {
        let row = finding
            .related_tests
            .iter()
            .find(|row| row.name == name)
            .ok_or_else(|| format!("missing related test {name}"))?;
        assert_eq!(row.miss.map(|miss| miss.as_str()), Some(expected), "{name}");
    }
    Ok(())
}

/// #18602: rustfmt splits a long `return Err(..)` so the payload sits on its
/// own line. A payload-only edit there (`Code(7)` to `Code(8)`) leaves no
/// `Err(` on the changed line; the sibling-variant gate must still bind the
/// changed variant through the enclosing construction, as it does for the
/// one-line spelling. Each test below passes on both versions.
const MULTI_LINE_SOURCE: &str = r#"#[derive(Debug, PartialEq)]
pub enum PayError {
    Other,
    Code(u32),
}

pub fn pay(amount: u32) -> Result<u32, PayError> {
    if amount == 0 {
        return Err(
            PayError::Other,
        );
    }
    if amount > 1000 {
        return Err(
            PayError::Code(8),
        );
    }
    Ok(amount)
}
"#;
const MULTI_LINE_CHANGED_LINE: usize = 15;
const MULTI_LINE_OLD_LINE: &str = "            PayError::Code(7),";

#[test]
fn a_multi_line_err_payload_edit_is_not_exposed_by_a_sibling_or_wildcard_pin() -> Result<(), String>
{
    let diff = single_line_diff(
        MULTI_LINE_SOURCE,
        MULTI_LINE_CHANGED_LINE,
        MULTI_LINE_OLD_LINE,
    );
    for assertion in [
        "assert!(matches!(pay(0), Err(PayError::Other)));",
        "assert_eq!(pay(0), Err(PayError::Other));",
        "assert!(matches!(pay(2000), Err(PayError::Code(_))));",
    ] {
        let test = format!(
            "use error_path_sibling_variant::{{PayError, pay}};\n\n#[test]\nfn pay_error_is_pinned() {{\n    {assertion}\n}}\n"
        );
        let repo = TempRepo::create(MULTI_LINE_SOURCE, &test, &diff)?;
        let output = repo.check()?;
        let finding = changed_error_path(&output, MULTI_LINE_CHANGED_LINE, "PayError::Code(8)")?;
        assert_ne!(
            finding.class,
            ExposureClass::Exposed,
            "{assertion}: discriminator={:?}",
            finding.ripr.reveal.discriminate
        );
        let exposed = exposed_on_line(&output, MULTI_LINE_CHANGED_LINE);
        assert!(exposed.is_empty(), "{assertion}: {exposed:?}");
    }
    Ok(())
}

/// #18602: reading the multi-line construction keeps the credit an exact pin
/// earns. `assert_eq!(pay(2000), Err(PayError::Code(8)))` fails on the old
/// `Code(7)`, and the owner's other exit builds a sibling variant, so the
/// RIPR-SPEC-0197 early error-variant pin observes the changed return.
#[test]
fn a_multi_line_err_payload_edit_keeps_its_exact_pin_credit() -> Result<(), String> {
    let diff = single_line_diff(
        MULTI_LINE_SOURCE,
        MULTI_LINE_CHANGED_LINE,
        MULTI_LINE_OLD_LINE,
    );
    for assertion in [
        "assert_eq!(pay(2000), Err(PayError::Code(8)));",
        "assert_eq!(pay(2000).unwrap_err(), PayError::Code(8));",
    ] {
        let test = format!(
            "use error_path_sibling_variant::{{PayError, pay}};\n\n#[test]\nfn pay_error_is_pinned() {{\n    {assertion}\n}}\n"
        );
        let repo = TempRepo::create(MULTI_LINE_SOURCE, &test, &diff)?;
        let output = repo.check()?;
        let finding = changed_error_path(&output, MULTI_LINE_CHANGED_LINE, "PayError::Code(8)")?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{assertion}: discriminator={:?}",
            finding.ripr.reveal.discriminate
        );
    }
    Ok(())
}

// #18663: an error-variant SWAP at an exit, pinned on the variant the change
// REMOVED. The pin passes on the old code and fails on the new, so it
// discriminates exactly like a pin of the new variant. A pin of any third
// variant, a negative assertion, or a removed line that is not an exact
// construction of the same enum stays below `exposed`.

const SWAP_SOURCE: &str = r#"#[derive(Debug, PartialEq)]
pub enum PayError {
    Other,
    Code(u8),
    Limit,
}

pub fn pay(amount: u64) -> Result<u64, PayError> {
    if amount == 0 {
        return Err(PayError::Code(8));
    }
    Ok(amount)
}
"#;
const SWAP_CHANGED_LINE: usize = 10;
const SWAP_OLD_LINE: &str = "        return Err(PayError::Other);";

/// The old variant is still returned by a second exit the test's input may
/// reach, so a pin of it does not prove the changed exit was observed.
const SWAP_TWO_EXIT_SOURCE: &str = r#"#[derive(Debug, PartialEq)]
pub enum PayError {
    Other,
    Code(u8),
    Limit,
}

pub fn pay(amount: u64) -> Result<u64, PayError> {
    if amount > 100 {
        return Err(PayError::Other);
    }
    if amount == 0 {
        return Err(PayError::Code(8));
    }
    Ok(amount)
}
"#;
const SWAP_TWO_EXIT_CHANGED_LINE: usize = 13;

/// The same swap where the payload variant is the OLD one: the changed
/// variant is payload-free.
const SWAP_TO_UNIT_SOURCE: &str = r#"#[derive(Debug, PartialEq)]
pub enum PayError {
    Other,
    Code(u8),
    Limit,
}

pub fn pay(amount: u64) -> Result<u64, PayError> {
    if amount == 0 {
        return Err(PayError::Other);
    }
    Ok(amount)
}
"#;
const SWAP_TO_UNIT_OLD_LINE: &str = "        return Err(PayError::Code(8));";

fn swap_test(assertion: &str) -> String {
    format!(
        "use error_path_sibling_variant::{{PayError, pay}};\n\n#[test]\nfn assert_pay_zero_is_pinned() {{\n    {assertion};\n}}\n"
    )
}

/// The error-path finding's class on the swapped exit, the oracles its
/// related tests carry, and every exposed finding on that line.
fn swap_reading(
    source: &str,
    changed_line: usize,
    old_line: &str,
    expression_fragment: &str,
    assertion: &str,
) -> Result<(ExposureClass, Vec<String>, Vec<String>), String> {
    let diff = single_line_diff(source, changed_line, old_line);
    let repo = TempRepo::create(source, &swap_test(assertion), &diff)?;
    let output = repo.check()?;
    let finding = changed_error_path(&output, changed_line, expression_fragment)?;
    let oracles = finding
        .related_tests
        .iter()
        .map(|test| {
            format!(
                "{}/{}",
                test.oracle_kind.as_str(),
                test.oracle_strength.as_str()
            )
        })
        .collect();
    Ok((
        finding.class.clone(),
        oracles,
        exposed_on_line(&output, changed_line),
    ))
}

fn swap_class(assertion: &str) -> Result<(ExposureClass, Vec<String>, Vec<String>), String> {
    swap_reading(
        SWAP_SOURCE,
        SWAP_CHANGED_LINE,
        SWAP_OLD_LINE,
        "PayError::Code(8)",
        assertion,
    )
}

/// The pins of the variant the change removed. Each passes on the old code
/// (`pay(0)` returned `Err(PayError::Other)`) and fails on the new code
/// (`pay(0)` returns `Err(PayError::Code(8))`).
const OLD_VARIANT_PINS: [&str; 3] = [
    "assert_eq!(pay(0), Err(PayError::Other))",
    "assert!(matches!(pay(0), Err(PayError::Other)))",
    "assert_eq!(pay(0).unwrap_err(), PayError::Other)",
];

#[test]
fn issue_18663_pin_of_the_removed_variant_reads_like_a_pin_of_the_new_one() -> Result<(), String> {
    // Parity: the same shape pinned on the NEW variant is the reading the
    // old-variant pins must match.
    let (new_class, _, new_exposed) = swap_class("assert_eq!(pay(0), Err(PayError::Code(8)))")?;
    assert_eq!(new_class, ExposureClass::Exposed, "new-variant control");
    // #20036: every finding on the line, not only `error_path`: the same
    // line's `return_value` finding reads the swap too.
    assert_eq!(new_exposed.len(), 2, "new-variant control: {new_exposed:?}");
    for assertion in OLD_VARIANT_PINS {
        let (class, oracles, exposed) = swap_class(assertion)?;
        assert_eq!(class, new_class, "{assertion}: {oracles:?}");
        assert_eq!(exposed, new_exposed, "{assertion}");
    }
    Ok(())
}

#[test]
fn issue_18663_pin_of_a_third_variant_stays_below_exposed() -> Result<(), String> {
    for assertion in [
        "assert_eq!(pay(0), Err(PayError::Limit))",
        "assert!(matches!(pay(0), Err(PayError::Limit)))",
        "assert_eq!(pay(0).unwrap_err(), PayError::Limit)",
    ] {
        let (class, oracles, exposed) = swap_class(assertion)?;
        assert_ne!(class, ExposureClass::Exposed, "{assertion}: {oracles:?}");
        assert!(exposed.is_empty(), "{assertion}: {exposed:?}");
    }
    Ok(())
}

#[test]
fn issue_18663_negative_assertion_on_the_removed_variant_keeps_its_reading() -> Result<(), String> {
    // `assert_ne!(pay(0), Err(Other))` passes on the NEW code and fails on the
    // old: it is not a discriminator of the current tree.
    for assertion in [
        "assert_ne!(pay(0), Err(PayError::Other))",
        "assert!(!matches!(pay(0), Err(PayError::Other)))",
    ] {
        let (class, oracles, exposed) = swap_class(assertion)?;
        assert_ne!(class, ExposureClass::Exposed, "{assertion}: {oracles:?}");
        assert!(exposed.is_empty(), "{assertion}: {exposed:?}");
    }
    Ok(())
}

#[test]
fn issue_18663_removed_variant_still_returned_by_another_exit_stays_below_exposed()
-> Result<(), String> {
    // `pay(0)` and `pay(101)` both fit a static reading of the test; only the
    // first reaches the swapped exit. The pin may be observing the other exit.
    for assertion in OLD_VARIANT_PINS {
        let (class, oracles, exposed) = swap_reading(
            SWAP_TWO_EXIT_SOURCE,
            SWAP_TWO_EXIT_CHANGED_LINE,
            SWAP_OLD_LINE,
            "PayError::Code(8)",
            assertion,
        )?;
        assert_ne!(class, ExposureClass::Exposed, "{assertion}: {oracles:?}");
        assert!(exposed.is_empty(), "{assertion}: {exposed:?}");
    }
    Ok(())
}

#[test]
fn issue_18663_removed_line_of_another_enum_is_not_the_old_variant() -> Result<(), String> {
    for old_line in [
        "        return Err(OtherEnum::Other);",
        // Not an exact construction at all.
        "        let _unused = 1;",
        "        return Err(PayError::from(1));",
    ] {
        for assertion in OLD_VARIANT_PINS {
            let (class, oracles, exposed) = swap_reading(
                SWAP_SOURCE,
                SWAP_CHANGED_LINE,
                old_line,
                "PayError::Code(8)",
                assertion,
            )?;
            assert_ne!(
                class,
                ExposureClass::Exposed,
                "{old_line} / {assertion}: {oracles:?}"
            );
            assert!(exposed.is_empty(), "{old_line} / {assertion}: {exposed:?}");
        }
    }
    Ok(())
}

#[test]
fn issue_18663_payload_only_change_pinned_on_another_variant_stays_below_exposed()
-> Result<(), String> {
    // Same variant, payload 7 -> 8: the removed line is not a swap, so no
    // variant is "removed". A pin of `Other` names neither.
    for assertion in [
        "assert_eq!(pay(0), Err(PayError::Other))",
        "assert!(matches!(pay(0), Err(PayError::Other)))",
    ] {
        let (class, oracles, exposed) = swap_reading(
            SWAP_SOURCE,
            SWAP_CHANGED_LINE,
            "        return Err(PayError::Code(7));",
            "PayError::Code(8)",
            assertion,
        )?;
        assert_ne!(class, ExposureClass::Exposed, "{assertion}: {oracles:?}");
        assert!(exposed.is_empty(), "{assertion}: {exposed:?}");
    }
    Ok(())
}

#[test]
fn issue_18663_swap_to_a_payload_free_variant_credits_the_removed_payload_variant_pin()
-> Result<(), String> {
    let (new_class, _, new_exposed) = swap_reading(
        SWAP_TO_UNIT_SOURCE,
        SWAP_CHANGED_LINE,
        SWAP_TO_UNIT_OLD_LINE,
        "PayError::Other",
        "assert_eq!(pay(0), Err(PayError::Other))",
    )?;
    assert_eq!(new_class, ExposureClass::Exposed, "new-variant control");
    // The removed `Code(8)` pin is written out with its payload.
    for assertion in [
        "assert_eq!(pay(0), Err(PayError::Code(8)))",
        "assert!(matches!(pay(0), Err(PayError::Code(8))))",
    ] {
        let (class, oracles, exposed) = swap_reading(
            SWAP_TO_UNIT_SOURCE,
            SWAP_CHANGED_LINE,
            SWAP_TO_UNIT_OLD_LINE,
            "PayError::Other",
            assertion,
        )?;
        assert_eq!(class, new_class, "{assertion}: {oracles:?}");
        assert_eq!(exposed, new_exposed, "{assertion} (#20036)");
    }
    Ok(())
}

#[test]
fn issue_18663_a_payload_that_may_disagree_with_the_removed_exit_stays_below_exposed()
-> Result<(), String> {
    // The removed exit built `Code(8)`. A pin of another payload fails on the
    // old owner too, so it does not discriminate; a wildcard payload passes
    // on the old owner and fails on the new one.
    for assertion in [
        "assert_eq!(pay(0), Err(PayError::Code(9)))",
        "assert!(matches!(pay(0), Err(PayError::Code(9))))",
        "assert_eq!(pay(0), Err(PayError::Code(4 + 4)))",
    ] {
        let (class, oracles, exposed) = swap_reading(
            SWAP_TO_UNIT_SOURCE,
            SWAP_CHANGED_LINE,
            SWAP_TO_UNIT_OLD_LINE,
            "PayError::Other",
            assertion,
        )?;
        assert_ne!(class, ExposureClass::Exposed, "{assertion}: {oracles:?}");
        assert!(exposed.is_empty(), "{assertion}: {exposed:?}");
    }
    let (class, oracles, _) = swap_reading(
        SWAP_TO_UNIT_SOURCE,
        SWAP_CHANGED_LINE,
        SWAP_TO_UNIT_OLD_LINE,
        "PayError::Other",
        "assert!(matches!(pay(0), Err(PayError::Code(_))))",
    )?;
    assert_eq!(
        class,
        ExposureClass::Exposed,
        "wildcard payload: {oracles:?}"
    );
    Ok(())
}

#[test]
fn issue_18663_a_string_or_char_payload_is_not_read_as_a_wildcard() -> Result<(), String> {
    // The removed exit built `Name("a")` or `Ch('a')`. A pin of another
    // string or char fails on the old owner too.
    let source = r#"#[derive(Debug, PartialEq)]
pub enum PayError {
    Other,
    Name(&'static str),
    Ch(char),
}

pub fn pay(amount: u64) -> Result<u64, PayError> {
    if amount == 0 {
        return Err(PayError::Other);
    }
    Ok(amount)
}
"#;
    for (old_line, assertion) in [
        (
            "        return Err(PayError::Name(\"a\"));",
            "assert_eq!(pay(0), Err(PayError::Name(\"b\")))",
        ),
        (
            "        return Err(PayError::Name(\"a\"));",
            "assert!(matches!(pay(0), Err(PayError::Name(\"\"))))",
        ),
        (
            "        return Err(PayError::Ch('a'));",
            "assert_eq!(pay(0), Err(PayError::Ch('b')))",
        ),
        (
            "        return Err(PayError::Ch('a'));",
            "assert_eq!(pay(0).unwrap_err(), PayError::Ch('b'))",
        ),
    ] {
        let (class, oracles, exposed) =
            swap_reading(source, 10, old_line, "PayError::Other", assertion)?;
        assert_ne!(class, ExposureClass::Exposed, "{assertion}: {oracles:?}");
        assert!(exposed.is_empty(), "{assertion}: {exposed:?}");
    }
    // A wildcard pin of a removed payload that is not integer literals is not
    // read either: an expression there may panic before the exit returns.
    let (class, oracles, exposed) = swap_reading(
        source,
        10,
        "        return Err(PayError::Name(\"a\"));",
        "PayError::Other",
        "assert!(matches!(pay(0), Err(PayError::Name(_))))",
    )?;
    assert_ne!(class, ExposureClass::Exposed, "wildcard: {oracles:?}");
    assert!(exposed.is_empty(), "wildcard: {exposed:?}");
    Ok(())
}

#[test]
fn issue_18663_any_other_statement_in_the_test_withholds_the_removed_pin() -> Result<(), String> {
    // The other statement fails on the old owner as well, so the test does
    // not discriminate even though one assertion pins the removed exit.
    for assertion in [
        "assert_eq!(pay(0), Err(PayError::Code(8)));\n    assert_eq!(pay(0), Err(PayError::Code(9)))",
        "assert_eq!(1, 2);\n    assert!(matches!(pay(0), Err(PayError::Code(_))))",
        "assert_eq!(pay(0), Err(PayError::Code(8)));\n    panic!(\"x\")",
        "pay(0).unwrap();\n    assert_eq!(pay(0), Err(PayError::Code(8)))",
        "assert_matches!(pay(0), Err(PayError::Code(8)))",
        "assert!(matches!(pay(0), Err(PayError::Code(_))));\n    let v: Vec<u8> = Vec::new();\n    let _ = v[std::hint::black_box(7)]",
    ] {
        let (class, oracles, exposed) = swap_reading(
            SWAP_TO_UNIT_SOURCE,
            SWAP_CHANGED_LINE,
            SWAP_TO_UNIT_OLD_LINE,
            "PayError::Other",
            assertion,
        )?;
        assert_ne!(class, ExposureClass::Exposed, "{assertion}: {oracles:?}");
        assert!(exposed.is_empty(), "{assertion}: {exposed:?}");
    }
    Ok(())
}

#[test]
fn issue_18663_an_adapter_on_the_expected_variant_or_a_panicking_old_payload_is_not_read()
-> Result<(), String> {
    // `Err(Code(8)).or(Ok(1))` evaluates to `Ok(1)`: the test fails on both.
    let (class, oracles, exposed) = swap_reading(
        SWAP_TO_UNIT_SOURCE,
        SWAP_CHANGED_LINE,
        SWAP_TO_UNIT_OLD_LINE,
        "PayError::Other",
        "assert_eq!(pay(0), Err(PayError::Code(8)).or(Ok(1)))",
    )?;
    assert_ne!(class, ExposureClass::Exposed, "adapter: {oracles:?}");
    assert!(exposed.is_empty(), "adapter: {exposed:?}");
    // The old exit divides by the input (zero) before it returns.
    let (class, oracles, exposed) = swap_reading(
        SWAP_TO_UNIT_SOURCE,
        SWAP_CHANGED_LINE,
        "        return Err(PayError::Code((8 / amount) as u8));",
        "PayError::Other",
        "assert!(matches!(pay(0), Err(PayError::Code(_))))",
    )?;
    assert_ne!(
        class,
        ExposureClass::Exposed,
        "panicking payload: {oracles:?}"
    );
    assert!(exposed.is_empty(), "panicking payload: {exposed:?}");
    Ok(())
}

#[test]
fn issue_18663_an_underscore_named_input_is_not_an_integer_literal() -> Result<(), String> {
    // `_0` is a binding, not the literal `0`: its value (5) misses the guard.
    let (class, oracles, exposed) =
        swap_class("let _0: u64 = 5;\n    assert_eq!(pay(_0), Err(PayError::Other))")?;
    assert_ne!(class, ExposureClass::Exposed, "{oracles:?}");
    assert!(exposed.is_empty(), "{exposed:?}");
    Ok(())
}

#[test]
fn issue_18663_removed_variant_still_produced_by_a_called_helper_stays_below_exposed()
-> Result<(), String> {
    let source = r#"#[derive(Debug, PartialEq)]
pub enum PayError {
    Other,
    Code(u8),
    Limit,
}

fn check_limit(amount: u64) -> Result<(), PayError> {
    if amount > 100 {
        return Err(PayError::Other);
    }
    Ok(())
}

pub fn pay(amount: u64) -> Result<u64, PayError> {
    check_limit(amount)?;
    if amount == 0 {
        return Err(PayError::Code(8));
    }
    Ok(amount)
}
"#;
    for assertion in OLD_VARIANT_PINS {
        let (class, oracles, exposed) =
            swap_reading(source, 18, SWAP_OLD_LINE, "PayError::Code(8)", assertion)?;
        assert_ne!(class, ExposureClass::Exposed, "{assertion}: {oracles:?}");
        assert!(exposed.is_empty(), "{assertion}: {exposed:?}");
    }
    Ok(())
}

// #18663 soundness: a pin of the removed variant is credited only when the
// test's literal input provably RUNS the changed `return Err(..)` line. Every
// shape below leaves the exit untaken (or the pin observable through some
// other route) while the removed variant still comes out of the owner, so the
// pin passes on the new code too and must not read `exposed`.

const LEAK_ENUM: &str = r#"#[derive(Debug, PartialEq)]
pub enum PayError {
    Other,
    Code(u8),
    Limit,
}

"#;
const LEAK_OWNER: &str = r#"pub fn pay(x: u32, f: bool) -> Result<u32, PayError> {
    if f {
        return Err(PayError::Code(8));
    }
    a(x)
}
"#;
const LEAK_PIN: &str = "assert_eq!(pay(0, false), Err(PayError::Other))";

/// The class of the swapped exit in `source` (which must hold exactly one
/// `return Err(PayError::Code(8));` line) and every exposed finding on it.
/// The finding's existence is asserted, so a malformed fixture fails.
fn leak_reading(source: &str, assertion: &str) -> Result<(ExposureClass, Vec<String>), String> {
    let changed_line = source
        .lines()
        .position(|line| line.contains("return Err(PayError::Code(8));"))
        .ok_or("fixture has no swapped exit")?
        + 1;
    let (class, _, exposed) = swap_reading(
        source,
        changed_line,
        SWAP_OLD_LINE,
        "PayError::Code(8)",
        assertion,
    )?;
    Ok((class, exposed))
}

/// Records a failure line in `failures` when the pin reads `exposed`, so one
/// run names every shape that leaks.
fn check_leak(
    failures: &mut Vec<String>,
    name: &str,
    source: &str,
    assertion: &str,
) -> Result<(), String> {
    let (class, exposed) = leak_reading(source, assertion)?;
    if class == ExposureClass::Exposed || !exposed.is_empty() {
        failures.push(format!("{name}: {assertion}: {class:?} {exposed:?}"));
    }
    Ok(())
}

#[test]
fn issue_18663_removed_variant_reaching_the_pin_through_another_route_stays_below_exposed()
-> Result<(), String> {
    let mut failures = Vec::new();
    let routes: [(&str, &str); 9] = [
        (
            "d1_const",
            "const DEFAULT_ERR: PayError = PayError::Other;\nfn a(_x: u32) -> Result<u32, PayError> {\n    Err(DEFAULT_ERR)\n}\n",
        ),
        (
            "d2_type_alias",
            "type PE = PayError;\nfn a(_x: u32) -> Result<u32, PayError> {\n    Err(PE::Other)\n}\n",
        ),
        (
            "d4_self_constructor",
            "impl PayError {\n    fn mk() -> PayError {\n        Self::Other\n    }\n}\nfn a(_x: u32) -> Result<u32, PayError> {\n    Err(PayError::mk())\n}\n",
        ),
        (
            "d5_from_conversion",
            "impl From<std::num::ParseIntError> for PayError {\n    fn from(_e: std::num::ParseIntError) -> PayError {\n        PayError::Other\n    }\n}\nfn a(_x: u32) -> Result<u32, PayError> {\n    let v: u32 = \"zz\".parse()?;\n    Ok(v)\n}\n",
        ),
        (
            "d6_macro",
            "macro_rules! boom {\n    () => {\n        Err(PayError::Other)\n    };\n}\nfn a(_x: u32) -> Result<u32, PayError> {\n    boom!()\n}\n",
        ),
        (
            "g5_two_level_chain",
            "fn b() -> Result<u32, PayError> {\n    Err(PayError::Other)\n}\nfn a(_x: u32) -> Result<u32, PayError> {\n    b()\n}\n",
        ),
        (
            "h2_module_chain",
            "mod inner {\n    use super::PayError;\n    pub fn b() -> Result<u32, PayError> {\n        Err(PayError::Other)\n    }\n}\nfn a(_x: u32) -> Result<u32, PayError> {\n    inner::b()\n}\n",
        ),
        (
            "static_table",
            "const TABLE: [PayError; 1] = [PayError::Other];\nfn a(_x: u32) -> Result<u32, PayError> {\n    let [e] = TABLE;\n    Err(e)\n}\n",
        ),
        (
            "plain_callee_spelling_it",
            "fn a(_x: u32) -> Result<u32, PayError> {\n    Err(PayError::Other)\n}\n",
        ),
    ];
    for (name, extra) in routes {
        let source = format!("{LEAK_ENUM}{LEAK_OWNER}{extra}");
        check_leak(&mut failures, name, &source, LEAK_PIN)?;
    }
    // g2: the producer is passed to the owner's tail by name.
    let g2 = format!(
        "{LEAK_ENUM}fn mk() -> PayError {{\n    PayError::Other\n}}\npub fn pay(x: u32, f: bool) -> Result<u32, PayError> {{\n    if f {{\n        return Err(PayError::Code(8));\n    }}\n    let _ = x;\n    None::<u32>.ok_or_else(mk)\n}}\n"
    );
    check_leak(&mut failures, "g2_fn_item", &g2, LEAK_PIN)?;
    assert!(failures.is_empty(), "{failures:#?}");
    Ok(())
}

#[test]
fn issue_18663_pin_where_an_opaque_guard_leaves_the_exit_untaken_stays_below_exposed()
-> Result<(), String> {
    // `if f` with `pay(0, false)` never runs the swapped line; the pin passes
    // on the new code too. An opaque condition cannot be decided from the
    // literal arguments, so nothing here credits it.
    let plain =
        format!("{LEAK_ENUM}{LEAK_OWNER}fn a(x: u32) -> Result<u32, PayError> {{\n    Ok(x)\n}}\n");
    let mut failures = Vec::new();
    check_leak(&mut failures, "opaque_flag", &plain, LEAK_PIN)?;
    // The same flag with an input that WOULD enter it is still opaque.
    check_leak(
        &mut failures,
        "opaque_flag_true",
        &plain,
        "assert_eq!(pay(0, true), Err(PayError::Other))",
    )?;
    let conjunction = format!(
        "{LEAK_ENUM}pub fn pay(amount: u64, f: bool) -> Result<u64, PayError> {{\n    if amount == 0 && f {{\n        return Err(PayError::Code(8));\n    }}\n    Ok(amount)\n}}\n"
    );
    check_leak(
        &mut failures,
        "conjunction",
        &conjunction,
        "assert_eq!(pay(0, true), Err(PayError::Other))",
    )?;
    assert!(failures.is_empty(), "{failures:#?}");
    Ok(())
}

#[test]
fn issue_18663_pin_is_credited_only_when_the_exit_is_first_and_the_input_enters_it()
-> Result<(), String> {
    let mut failures = Vec::new();
    let pin = "assert_eq!(pay(0), Err(PayError::Other))";
    // Control: the unmodified swap shape is a true kill.
    let (class, exposed) = leak_reading(&format!("{LEAK_ENUM}{}", SWAP_SOURCE_BODY), pin)?;
    assert_eq!(class, ExposureClass::Exposed, "control");
    assert!(!exposed.is_empty(), "control: exposed finding on the line");
    let guarded = |body: &str| {
        format!(
            "{LEAK_ENUM}pub fn pay(amount: u64) -> Result<u64, PayError> {{\n{body}    Ok(amount)\n}}\n"
        )
    };
    let exit = "        return Err(PayError::Code(8));\n";
    let shapes: [(&str, String, &str); 7] = [
        // The input misses the guard.
        (
            "input_misses_guard",
            guarded(&format!("    if amount == 0 {{\n{exit}    }}\n")),
            "assert_eq!(pay(5), Err(PayError::Other))",
        ),
        // One of two calls misses the guard.
        (
            "second_call_misses_guard",
            guarded(&format!("    if amount == 0 {{\n{exit}    }}\n")),
            "assert_eq!(pay(0), Err(PayError::Other));\n    let _ = pay(5)",
        ),
        // `else if`: an earlier branch may take the input.
        (
            "else_if",
            guarded(&format!(
                "    if amount > 100 {{\n        return Err(PayError::Limit);\n    }} else if amount == 0 {{\n{exit}    }}\n"
            )),
            pin,
        ),
        // Another statement before the exit inside its own block.
        (
            "exit_not_first_in_block",
            guarded(&format!(
                "    if amount == 0 {{\n        check(amount)?;\n{exit}    }}\n"
            )),
            pin,
        ),
        // The guard is nested in another block.
        (
            "nested_guard",
            guarded(&format!(
                "    if amount < 10 {{\n        if amount == 0 {{\n    {exit}        }}\n    }}\n"
            )),
            pin,
        ),
        // Something before the guard may return first.
        (
            "early_question_mark",
            guarded(&format!(
                "    prepare(amount)?;\n    if amount == 0 {{\n{exit}    }}\n"
            )),
            pin,
        ),
        // The pinned call is part of a larger expression.
        (
            "wrapped_call",
            guarded(&format!("    if amount == 0 {{\n{exit}    }}\n")),
            "assert_eq!(pay(0).or(pay(1)), Err(PayError::Other))",
        ),
    ];
    for (name, source, assertion) in shapes {
        check_leak(&mut failures, name, &source, assertion)?;
    }
    // An or-pattern also accepts the new variant.
    let source = format!("{LEAK_ENUM}{SWAP_SOURCE_BODY}");
    check_leak(
        &mut failures,
        "or_pattern",
        &source,
        "assert!(matches!(pay(0), Err(PayError::Other | PayError::Code(_))))",
    )?;
    assert!(failures.is_empty(), "{failures:#?}");
    Ok(())
}

const SWAP_SOURCE_BODY: &str = r#"pub fn pay(amount: u64) -> Result<u64, PayError> {
    if amount == 0 {
        return Err(PayError::Code(8));
    }
    Ok(amount)
}
"#;

/// The owner `pay` with `head` as everything from the first body line up to
/// and including the guard's opening brace, then the swapped exit.
fn guard_head_source(head: &str, extra: &str) -> String {
    format!(
        "{LEAK_ENUM}pub fn pay(amount: u64) -> Result<u64, PayError> {{\n{head}        return Err(PayError::Code(8));\n    }}\n    Ok(amount)\n}}\n{extra}"
    )
}

/// Asserts the fixture really carries `finding` on the line that precedes the
/// swapped exit, so a malformed fixture fails instead of passing vacuously.
fn assert_fixture_holds(source: &str, finding: &str) {
    assert!(
        source.lines().any(|line| line.contains(finding)),
        "fixture lacks the finding `{finding}`"
    );
}

#[test]
fn issue_18663_a_statement_before_the_guard_stays_below_exposed() -> Result<(), String> {
    let pin0 = "assert_eq!(pay(0), Err(PayError::Other))";
    let pin1 = "assert_eq!(pay(1), Err(PayError::Other))";
    // (name, text before the guard's brace, the finding it carries, pin).
    // Same-line preludes rebind or leave the owner on the guard's own line;
    // own-line preludes panic or abort on the entering input.
    let shapes: [(&str, &str, &str, &str); 11] = [
        (
            "same_line_rebind",
            "    let amount = 5; if amount == 0 {\n",
            "let amount = 5; if",
            pin0,
        ),
        (
            "same_line_block_rebind",
            "    let amount = { 5u64 }; if amount == 0 {\n",
            "let amount = { 5u64 }; if",
            pin0,
        ),
        (
            "same_line_tuple_rebind",
            "    let (amount, _z) = (5u64, 1u64); if amount == 0 {\n",
            "let (amount, _z)",
            pin0,
        ),
        (
            "same_line_exit",
            "    std::process::exit(3); if amount == 0 {\n",
            "exit(3); if",
            pin0,
        ),
        (
            "divides_by_the_input",
            "    let _share = 100 / amount;\n    if amount == 0 {\n",
            "100 / amount",
            pin0,
        ),
        (
            "overflows_on_the_input",
            "    let _s = amount + 18446744073709551615;\n    if amount > 0 {\n",
            "18446744073709551615",
            pin1,
        ),
        (
            "unwraps_none",
            "    let _x: u64 = None::<u64>.unwrap();\n    if amount == 0 {\n",
            "None::<u64>.unwrap()",
            pin0,
        ),
        (
            "process_exit",
            "    std::process::exit(3);\n    if amount == 0 {\n",
            "exit(3);",
            pin0,
        ),
        (
            "panicking_callee",
            "    boom();\n    if amount == 0 {\n",
            "boom();",
            pin0,
        ),
        (
            "unreachable_unchecked",
            "    unsafe { std::hint::unreachable_unchecked() };\n    if amount == 0 {\n",
            "unreachable_unchecked",
            pin0,
        ),
        // Deliberate narrowing: a harmless statement is uncredited too. The
        // guard must be the owner's first statement, because no reading of
        // the statements before it is trusted to prove they neither rebind
        // the input nor leave the owner.
        (
            "harmless_let_is_deliberately_uncredited",
            "    let _a = 1;\n    if amount == 0 {\n",
            "let _a = 1;",
            pin0,
        ),
    ];
    let mut failures = Vec::new();
    for (name, head, finding, pin) in shapes {
        let source = guard_head_source(head, "fn boom() {\n    panic!(\"boom\");\n}\n");
        assert_fixture_holds(&source, finding);
        check_leak(&mut failures, name, &source, pin)?;
    }
    assert!(failures.is_empty(), "{failures:#?}");
    Ok(())
}

#[test]
fn issue_18663_a_guard_that_is_the_first_statement_of_a_multi_line_owner_is_credited()
-> Result<(), String> {
    let pin = "assert_eq!(pay(0), Err(PayError::Other))";
    let sources = [
        // Attributes and a signature continued by a where-clause before the
        // body's brace (a wrapped parameter list is still not read); a comment between the brace and the guard.
        format!(
            "{LEAK_ENUM}#[inline]\n#[allow(clippy::needless_return)]\npub fn pay(amount: u64) -> Result<u64, PayError>\nwhere\n    PayError: Sized,\n{{\n    // the guard\n    if amount == 0 {{\n        return Err(PayError::Code(8));\n    }}\n    Ok(amount)\n}}\n"
        ),
        // The guard on the line after the body's brace.
        guard_head_source("    if amount == 0 {\n", ""),
    ];
    for source in sources {
        let (class, exposed) = leak_reading(&source, pin)?;
        assert_eq!(class, ExposureClass::Exposed, "{source}");
        assert!(!exposed.is_empty(), "{source}");
    }
    Ok(())
}

#[test]
fn issue_18663_a_different_variant_that_is_only_a_name_stays_below_exposed() -> Result<(), String> {
    let pin = "assert_eq!(pay(0), Err(PayError::Other))";
    let old_line = "        return Err(PayError::Other);";
    let body = |new: &str| {
        format!(
            "pub fn pay(amount: u64) -> Result<u64, PayError> {{\n    if amount == 0 {{\n        return Err(PayError::{new});\n    }}\n    Ok(amount)\n}}\n"
        )
    };
    let shapes = [
        // `Legacy` is an associated const aliasing `Other`, not a variant.
        (
            "assoc_const_alias",
            format!(
                "#[derive(Debug, PartialEq)]\npub enum PayError {{\n    Other,\n    Code(u8),\n}}\n\nimpl PayError {{\n    pub const Legacy: PayError = PayError::Other;\n}}\n\n{}",
                body("Legacy")
            ),
            "Legacy",
        ),
        // `PayError` is a struct whose two consts hold the same value.
        (
            "struct_with_equal_consts",
            format!(
                "#[derive(Debug, PartialEq)]\npub struct PayError(pub u32);\n\nimpl PayError {{\n    pub const Other: PayError = PayError(1);\n    pub const Alt: PayError = PayError(1);\n}}\n\n{}",
                body("Alt")
            ),
            "Alt",
        ),
        // The new name is not declared at all.
        (
            "undeclared_new_name",
            format!(
                "#[derive(Debug, PartialEq)]\npub enum PayError {{\n    Other,\n    Code(u8),\n}}\n\n{}",
                body("Missing")
            ),
            "Missing",
        ),
    ];
    for (name, source, new) in shapes {
        let new_text = format!("return Err(PayError::{new});");
        assert_fixture_holds(&source, &new_text);
        let changed_line = source
            .lines()
            .position(|line| line.contains(&new_text))
            .ok_or("no swapped exit")?
            + 1;
        let (class, _, exposed) = swap_reading(
            &source,
            changed_line,
            old_line,
            &format!("PayError::{new}"),
            pin,
        )?;
        assert!(
            class != ExposureClass::Exposed && exposed.is_empty(),
            "{name}: {class:?} {exposed:?}"
        );
    }
    Ok(())
}

#[test]
fn issue_18663_an_inequality_on_the_removed_variant_in_the_same_test_stays_below_exposed()
-> Result<(), String> {
    let source = guard_head_source("    if amount < 5 {\n", "");
    let assertion =
        "assert_eq!(pay(0), Err(PayError::Other));\n    assert_ne!(pay(1), Err(PayError::Other))";
    assert_fixture_holds(&source, "if amount < 5");
    let mut failures = Vec::new();
    check_leak(&mut failures, "assert_ne_on_removed", &source, assertion)?;
    check_leak(
        &mut failures,
        "negated_matches_on_removed",
        &source,
        "assert_eq!(pay(0), Err(PayError::Other));\n    assert!(!matches!(pay(1), Err(PayError::Other)))",
    )?;
    assert!(failures.is_empty(), "{failures:#?}");
    Ok(())
}
