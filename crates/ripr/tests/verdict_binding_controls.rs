//! End-to-end pairs for three edges that carry a change to a test's
//! assertion. Each control differs from the credited source in the one
//! declaration that breaks the edge.
//!
//! - A changed associated constant (RIPR-SPEC-0048): `Small::clamp(50)` runs
//!   the trait's default method, which reads the constant that
//!   `impl Limits for Small` declares. The binding holds only while `clamp`
//!   names one function in the workspace; a second one may be what
//!   `Small::clamp` calls.
//! - A changed error payload (#17227): `Err(LoadError::Full(n + 2))` hands
//!   the new value to the caller when `+` is built-in arithmetic. A
//!   user-defined `Add` may map both versions to one value.
//! - A changed guard around one mocked call (RIPR-SPEC-0305): `times(1)`
//!   notices the moved edge when the test calls the owner on both sides of
//!   it.

#![cfg(feature = "lang-rust")]

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;

/// The findings on `new_line` of `lib` after the change from `old_line`.
fn findings(
    name: &str,
    lib: &str,
    other: &str,
    old_line: &str,
    new_line: &str,
) -> Result<Vec<Finding>, String> {
    let line = lib
        .lines()
        .position(|line| line == new_line)
        .ok_or_else(|| format!("{name}: no line `{new_line}`"))?
        + 1;
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{line},1 +{line},1 @@\n-{old_line}\n+{new_line}\n"
    );
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("verdict_binding_controls")
        .join(name);
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    for (path, contents) in [
        (
            "Cargo.toml",
            "[package]\nname = \"subject\"\nversion = \"0.0.0\"\nedition = \"2024\"\n[workspace]\n",
        ),
        ("src/lib.rs", lib),
        ("src/other.rs", other),
        ("change.diff", diff.as_str()),
    ] {
        std::fs::write(root.join(path), contents).map_err(|error| format!("{path}: {error}"))?;
    }
    let report = check_workspace(CheckInput {
        root: root.clone(),
        diff_file: Some(root.join("change.diff")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    if report.findings.is_empty()
        || report
            .findings
            .iter()
            .any(|finding| finding.probe.location.line != line)
    {
        return Err(format!("{name}: expected findings on line {line} only"));
    }
    Ok(report.findings)
}

/// The one finding on the changed `const MAX`, and the tests it lists.
fn constant_verdict(
    name: &str,
    assertion: &str,
    other: &str,
) -> Result<(ExposureClass, Vec<String>), String> {
    let lib = format!(
        "pub trait Limits {{
    const MAX: u32;

    fn clamp(v: u32) -> u32 {{
        if v > Self::MAX {{ Self::MAX }} else {{ v }}
    }}
}}

pub struct Small;

impl Limits for Small {{
    const MAX: u32 = 20;
}}

pub mod other;

#[cfg(test)]
mod tests {{
    use super::*;

    #[test]
    fn pins() {{
        {assertion}
    }}
}}
"
    );
    let findings = findings(
        name,
        &lib,
        other,
        "    const MAX: u32 = 10;",
        "    const MAX: u32 = 20;",
    )?;
    let [finding] = findings.as_slice() else {
        return Err(format!("{name}: expected one finding: {findings:?}"));
    };
    let listed = finding
        .related_tests
        .iter()
        .map(|test| test.name.clone())
        .collect();
    Ok((finding.class.clone(), listed))
}

#[test]
fn a_changed_associated_constant_is_judged_through_the_default_method() -> Result<(), String> {
    for (name, assertion, class) in [
        (
            "constant_pinned",
            "assert_eq!(Small::clamp(50), 10);",
            ExposureClass::Exposed,
        ),
        (
            "constant_below_both_limits",
            "assert_eq!(Small::clamp(5), 5);",
            ExposureClass::WeaklyExposed,
        ),
    ] {
        assert_eq!(
            constant_verdict(name, assertion, "")?,
            (class, vec!["pins".to_string()]),
            "{name}: judged by its value, with the test listed once"
        );
    }
    Ok(())
}

#[test]
fn a_second_function_of_the_methods_name_withholds_the_credit() -> Result<(), String> {
    for (name, other) in [
        (
            "inherent_method_of_the_type",
            "impl crate::Small {\n    pub fn clamp(v: u32) -> u32 {\n        v\n    }\n}\n",
        ),
        (
            "method_of_another_type",
            "pub struct Wide;\n\nimpl Wide {\n    pub fn clamp(v: u32) -> u32 {\n        v\n    }\n}\n",
        ),
    ] {
        let (class, _) = constant_verdict(name, "assert_eq!(Small::clamp(50), 10);", other)?;
        assert_eq!(class, ExposureClass::StaticUnknown, "{name}");
    }
    Ok(())
}

/// The classes of the findings on the changed `Err(..)` payload, whose type
/// is `payload`.
fn payload_verdicts(
    name: &str,
    declarations: &str,
    payload: &str,
    (limit, input, expected): (&str, &str, &str),
) -> Result<Vec<ExposureClass>, String> {
    let lib = format!(
        "{declarations}
#[derive(Debug, PartialEq)]
pub enum LoadError {{
    Full({payload}),
}}

pub fn load(n: {payload}) -> Result<(), LoadError> {{
    if n > {limit} {{
        return Err(LoadError::Full(n + 2));
    }}
    Ok(())
}}

#[cfg(test)]
mod tests {{
    use super::*;

    #[test]
    fn full() {{
        assert_eq!(load({input}), Err(LoadError::Full({expected})));
    }}
}}
"
    );
    Ok(findings(
        name,
        &lib,
        "",
        "        return Err(LoadError::Full(n + 1));",
        "        return Err(LoadError::Full(n + 2));",
    )?
    .into_iter()
    .map(|finding| finding.class)
    .collect())
}

#[test]
fn a_changed_error_payload_is_credited_only_through_built_in_arithmetic() -> Result<(), String> {
    let built_in = payload_verdicts("payload_built_in", "", "usize", ("3", "5", "7"))?;
    assert!(
        built_in.contains(&ExposureClass::Exposed),
        "`load(5)` is 6 before and 7 after: {built_in:?}"
    );

    // This `Add` ignores the step, so the test passes on both versions.
    let absorbing = "#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
pub struct Count(pub usize);

impl std::ops::Add<usize> for Count {
    type Output = Count;

    fn add(self, _step: usize) -> Count {
        Count(9)
    }
}
";
    let user_defined = payload_verdicts(
        "payload_user_defined",
        absorbing,
        "Count",
        ("Count(3)", "Count(5)", "Count(9)"),
    )?;
    assert!(
        !user_defined.contains(&ExposureClass::Exposed),
        "{user_defined:?}"
    );
    Ok(())
}

/// The class of the changed guard `if days <new> {` around the one mocked
/// call, in a test that expects `times` calls for the inputs `sent` and
/// `skipped`.
fn mock_count_verdict(
    name: &str,
    (old, new): (&str, &str),
    times: usize,
    (sent, skipped): (u32, u32),
) -> Result<ExposureClass, String> {
    let lib = format!(
        "#[cfg_attr(test, mockall::automock)]
pub trait Mailer {{
    fn send(&self, to: &str) -> bool;
}}

pub const GRACE_DAYS: u32 = 30;

pub fn remind(mailer: &dyn Mailer, user: &str, days: u32) -> bool {{
    if days {new} {{
        return mailer.send(user);
    }}
    false
}}

#[cfg(test)]
mod tests {{
    use super::*;

    #[test]
    fn reminds_on_one_side() {{
        let mut mailer = MockMailer::new();
        mailer.expect_send().times({times}).return_const(true);
        assert!(remind(&mailer, \"ann\", {sent}));
        assert!(!remind(&mailer, \"ann\", {skipped}));
    }}
}}
"
    );
    let findings = findings(
        name,
        &lib,
        "",
        &format!("    if days {old} {{"),
        &format!("    if days {new} {{"),
    )?;
    let [finding] = findings.as_slice() else {
        return Err(format!("{name}: expected one finding: {findings:?}"));
    };
    Ok(finding.class.clone())
}

#[test]
fn a_mock_count_exposes_a_guard_only_when_called_on_both_sides_of_its_edge() -> Result<(), String> {
    for (name, change, inputs) in [
        ("mock_gt", (">= GRACE_DAYS", "> GRACE_DAYS"), (31, 30)),
        ("mock_ge", ("> GRACE_DAYS", ">= GRACE_DAYS"), (30, 29)),
        ("mock_lt", ("<= GRACE_DAYS", "< GRACE_DAYS"), (29, 30)),
        ("mock_le", ("< GRACE_DAYS", "<= GRACE_DAYS"), (30, 31)),
    ] {
        assert_eq!(
            mock_count_verdict(name, change, 1, inputs)?,
            ExposureClass::Exposed,
            "{name}"
        );
    }
    let moved = (">= GRACE_DAYS", "> GRACE_DAYS");
    for (name, change, times, inputs) in [
        ("mock_far_input", moved, 1, (40, 30)),
        ("mock_count_the_code_does_not_meet", moved, 2, (31, 30)),
        // The old guard took the other input, so it also sent once.
        (
            "mock_inverted_guard",
            ("<= GRACE_DAYS", "> GRACE_DAYS"),
            1,
            (31, 30),
        ),
    ] {
        assert_eq!(
            mock_count_verdict(name, change, times, inputs)?,
            ExposureClass::WeaklyExposed,
            "{name}"
        );
    }
    Ok(())
}
