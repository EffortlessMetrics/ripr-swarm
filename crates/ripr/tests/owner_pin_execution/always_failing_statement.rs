//! #19186: a statement of the test body's top level that fails whatever the
//! owner returns leaves the test failing on the old source and the changed
//! one, so a pin beside it is not a discriminator. Controls that must stay
//! `exposed` (the plain pin, a passing literal assert, a conditional panic)
//! and a `#[should_panic]` test (unchanged: read as before) are pinned too.

use super::{Scratch, run_with_env, source_runtime_control};
use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace};

const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,3 @@
 pub const fn weight(x: i32) -> i32 {
-    x * 3
+    x * 3 + 1
 }
";

/// Case name, test attribute, body, the class the changed return value reads,
/// and whether the test fails on the old source (`true`: it fails there too).
const CASES: &[(&str, &str, &str, ExposureClass, bool)] = &[
    (
        "pin_alone",
        "#[test]",
        "assert_eq!(weight(4), 12);",
        ExposureClass::Exposed,
        false,
    ),
    (
        "pin_then_passing_literal_assert",
        "#[test]",
        "assert_eq!(weight(4), 12);\n        assert_eq!(2, 2);",
        ExposureClass::Exposed,
        false,
    ),
    (
        "pin_then_conditional_panic",
        "#[test]",
        "assert_eq!(weight(4), 12);\n        let cond = std::hint::black_box(false);\n        if cond { panic!(); }",
        ExposureClass::Exposed,
        false,
    ),
    (
        "trailing_assert_eq_literals",
        "#[test]",
        "assert_eq!(weight(4), 12);\n        assert_eq!(1, 2);",
        ExposureClass::ReachableUnrevealed,
        true,
    ),
    (
        "leading_assert_eq_literals",
        "#[test]",
        "assert_eq!(1, 2);\n        assert_eq!(weight(4), 12);",
        ExposureClass::ReachableUnrevealed,
        true,
    ),
    (
        "trailing_assert_ne_literals",
        "#[test]",
        "assert_eq!(weight(4), 12);\n        assert_ne!(1, 1);",
        ExposureClass::ReachableUnrevealed,
        true,
    ),
    (
        "trailing_assert_false",
        "#[test]",
        "assert_eq!(weight(4), 12);\n        assert!(false);",
        ExposureClass::ReachableUnrevealed,
        true,
    ),
    (
        "leading_assert_false",
        "#[test]",
        "assert!(false);\n        assert_eq!(weight(4), 12);",
        ExposureClass::ReachableUnrevealed,
        true,
    ),
    (
        "trailing_panic",
        "#[test]",
        "assert_eq!(weight(4), 12);\n        panic!(\"x\");",
        ExposureClass::ReachableUnrevealed,
        true,
    ),
    (
        "trailing_todo",
        "#[test]",
        "assert_eq!(weight(4), 12);\n        todo!();",
        ExposureClass::ReachableUnrevealed,
        true,
    ),
    (
        "trailing_none_unwrap",
        "#[test]",
        "assert_eq!(weight(4), 12);\n        let _v: i32 = None.unwrap();",
        ExposureClass::WeaklyExposed,
        true,
    ),
    (
        "leading_none_unwrap",
        "#[test]",
        "let _v: i32 = None.unwrap();\n        assert_eq!(weight(4), 12);",
        ExposureClass::WeaklyExposed,
        true,
    ),
    (
        "trailing_none_expect",
        "#[test]",
        "assert_eq!(weight(4), 12);\n        let _v: i32 = None.expect(\"never\");",
        ExposureClass::WeaklyExposed,
        true,
    ),
    (
        "trailing_empty_vec_index",
        "#[test]",
        "assert_eq!(weight(4), 12);\n        let v: Vec<i32> = vec![];\n        let _ = v[0];",
        ExposureClass::ReachableUnrevealed,
        true,
    ),
    // A statement after a possible early exit may never run (#19186 review):
    // the test passes on the old source, so the pin stays a discriminator.
    (
        "pin_return_then_failing",
        "#[test]",
        "assert_eq!(weight(4), 12);\n        return;\n        #[allow(unreachable_code)]\n        assert_eq!(1, 2);",
        ExposureClass::Exposed,
        false,
    ),
    (
        "pin_conditional_return_then_failing",
        "#[test]",
        "assert_eq!(weight(4), 12);\n        if std::hint::black_box(true) { return; }\n        assert_eq!(1, 2);",
        ExposureClass::Exposed,
        false,
    ),
    (
        "pin_cfg_gated_failing",
        "#[test]",
        "assert_eq!(weight(4), 12);\n        #[cfg(any())]\n        assert_eq!(1, 2);",
        ExposureClass::Exposed,
        false,
    ),
    (
        "pin_let_else_return_then_failing",
        "#[test]",
        "assert_eq!(weight(4), 12);\n        let Some(_) = std::hint::black_box(None::<i32>) else { return; };\n        assert_eq!(1, 2);",
        ExposureClass::Exposed,
        false,
    ),
    // Runtime is skipped for this case (`?` needs a `Result` test signature).
    (
        "pin_question_mark_then_failing",
        "#[test]",
        "assert_eq!(weight(4), 12);\n        let _n = Err::<i32, i32>(1)?;\n        assert_eq!(1, 2);",
        ExposureClass::Exposed,
        false,
    ),
    // A failing statement BEFORE any early exit is certain to run.
    (
        "failing_then_return",
        "#[test]",
        "assert_eq!(weight(4), 12);\n        assert_eq!(1, 2);\n        return;",
        ExposureClass::ReachableUnrevealed,
        true,
    ),
    // A local `None` that is not `Option::None` is not read.
    (
        "shadowed_none_unwrap",
        "enum E { None }\n    impl E { fn unwrap(self) -> i32 { 0 } }\n    use E::None;\n    #[test]",
        "assert_eq!(weight(4), 12);\n        let _v = None.unwrap();",
        ExposureClass::Exposed,
        false,
    ),
    // A mutable binding may be filled before the index: not read.
    (
        "mutable_vec_index_stays",
        "#[test]",
        "assert_eq!(weight(4), 12);\n        let mut v: Vec<i32> = vec![];\n        v.push(1);\n        let _ = v[0];",
        ExposureClass::Exposed,
        false,
    ),
    // An expected panic is read as before (attribute refusal).
    // Review round 2. Each of these tests passes on the old source and fails
    // on the changed one, so none may be named an always-failing test. The
    // first three keep the earlier macro-binding and hidden-expansion
    // refusals (which name the macro, not a test defect); the exit cases stop
    // the scan, so the pin keeps its credit.
    (
        "rebound_panic_is_not_read",
        "macro_rules! panic { ($($t:tt)*) => {}; }\n    #[test]",
        "assert_eq!(weight(4), 12);\n        panic!(\"x\");",
        ExposureClass::ReachableUnrevealed,
        false,
    ),
    (
        "rebound_todo_is_not_read",
        "macro_rules! todo { ($($t:tt)*) => {}; }\n    #[test]",
        "assert_eq!(weight(4), 12);\n        todo!();",
        ExposureClass::ReachableUnrevealed,
        false,
    ),
    (
        "local_returning_macro_then_failing",
        "macro_rules! bail { () => { return; }; }\n    #[test]",
        "assert_eq!(weight(4), 12);\n        bail!();\n        assert_eq!(1, 2);",
        ExposureClass::ReachableUnrevealed,
        false,
    ),
    (
        "process_exit_then_failing",
        "#[test]",
        "assert_eq!(weight(4), 12);\n        std::process::exit(0);\n        assert_eq!(1, 2);",
        ExposureClass::Exposed,
        false,
    ),
    (
        "never_returning_function_then_failing",
        "fn stop() -> ! { std::process::exit(0) }\n    #[test]",
        "assert_eq!(weight(4), 12);\n        stop();\n        assert_eq!(1, 2);",
        ExposureClass::Exposed,
        false,
    ),
    (
        "aliased_process_exit_then_failing",
        "use std::process::exit as quit;\n    #[test]",
        "assert_eq!(weight(4), 12);\n        quit(0);\n        assert_eq!(1, 2);",
        ExposureClass::Exposed,
        false,
    ),
    (
        "helper_process_exit_then_failing",
        "fn bye() { std::process::exit(0); }\n    #[test]",
        "assert_eq!(weight(4), 12);\n        bye();\n        assert_eq!(1, 2);",
        ExposureClass::Exposed,
        false,
    ),
    // Review round 4 (PR #19209 bot findings).
    (
        "cfg_gated_empty_shadow_stays",
        "#[test]",
        "assert_eq!(weight(4), 12);\n        let v = vec![1];\n        #[cfg(any())]\n        let v: Vec<i32> = vec![];\n        let _ = v[0];",
        ExposureClass::Exposed,
        false,
    ),
    (
        "none_expect_argument_returns_stays",
        "#[test]",
        "assert_eq!(weight(4), 12);\n        let _: i32 = None.expect(if std::hint::black_box(true) { return; } else { \"missing\" });",
        ExposureClass::Exposed,
        false,
    ),
    (
        "unit_struct_none_unwrap_stays",
        "struct None;\n    impl None { fn unwrap(self) -> i32 { 1 } }\n    #[test]",
        "assert_eq!(weight(4), 12);\n        let _ = None.unwrap();",
        ExposureClass::Exposed,
        false,
    ),
    (
        "std_qualified_pin_then_assert_false",
        "#[test]",
        "std::assert_eq!(weight(4), 12);\n        assert!(false);",
        ExposureClass::ReachableUnrevealed,
        true,
    ),
    (
        "pin_then_std_qualified_panic",
        "#[test]",
        "assert_eq!(weight(4), 12);\n        std::panic!(\"x\");",
        ExposureClass::ReachableUnrevealed,
        true,
    ),
    (
        "should_panic_trailing_panic",
        "#[test]\n    #[should_panic]",
        "assert_eq!(weight(4), 12);\n        panic!(\"x\");",
        ExposureClass::ReachableUnrevealed,
        true,
    ),
];

fn source(attribute: &str, body: &str) -> String {
    format!(
        "pub const fn weight(x: i32) -> i32 {{
    x * 3 + 1
}}
#[cfg(test)]
mod tests {{
    use super::*;
    {attribute}
    fn weighs() {{
        {body}
    }}
}}
"
    )
}

#[test]
fn an_always_failing_top_level_statement_is_not_a_discriminator() -> Result<(), String> {
    for (case, attribute, body, expected, fails_on_old) in CASES {
        let scratch = Scratch::create()?;
        std::fs::create_dir(scratch.0.join("src")).map_err(|error| error.to_string())?;
        std::fs::write(
            scratch.0.join("Cargo.toml"),
            "[package]\nname = \"always-failing-owner\"\nversion = \"0.0.0\"\nedition = \"2024\"\n[workspace]\n",
        )
        .map_err(|error| error.to_string())?;
        std::fs::write(scratch.0.join("src/lib.rs"), source(attribute, body))
            .map_err(|error| error.to_string())?;
        std::fs::write(scratch.0.join("change.diff"), DIFF).map_err(|error| error.to_string())?;
        let report = check_workspace(CheckInput {
            root: scratch.0.clone(),
            diff_file: Some(scratch.0.join("change.diff")),
            mode: Mode::Fast,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        let changed: Vec<_> = report
            .findings
            .iter()
            .filter(|finding| {
                finding.probe.family == ProbeFamily::ReturnValue && finding.probe.location.line == 2
            })
            .collect();
        assert_eq!(changed.len(), 1, "{case}: one changed return value");
        assert_eq!(
            &changed[0].class, expected,
            "{case}: {:?}",
            changed[0].evidence
        );
        // Static credit never outruns the compiled test: an `exposed` case
        // passes on the old source and fails on the changed one; the
        // always-failing cases fail on both; an expected panic passes on both.
        let expects_panic = attribute.contains("should_panic");
        let old = source(attribute, body).replace("x * 3 + 1", "x * 3");
        // `?` needs a `Result` test signature the shared harness lacks, and
        // `std::process::exit(0)` ends the test binary before libtest prints
        // the summary the harness counts (review ran both by hand: exit 0 on
        // the old source, 101 on the changed one).
        if case.contains("question_mark")
            || case.contains("process_exit")
            || case.contains("never_returning")
        {
            continue;
        }
        source_runtime_control(
            &old,
            &format!("{case} old"),
            1,
            *fails_on_old && !expects_panic,
        )?;
        source_runtime_control(
            &source(attribute, body),
            &format!("{case} changed"),
            1,
            !expects_panic,
        )?;
    }
    Ok(())
}

/// Repo-audit-only shapes from review (#19757): a pin through a local bound
/// from the owner, and a test gated on a default feature, each with its
/// control. Case name, test attribute, body and the class `check` reads.
const REPO_ONLY_CASES: &[(&str, &str, &str, ExposureClass, bool)] = &[
    (
        "local_initializer_pin_alone",
        "#[test]",
        "let actual = weight(4);\n        assert_eq!(actual, 12);",
        ExposureClass::Exposed,
        false,
    ),
    (
        "local_initializer_pin_then_assert_false",
        "#[test]",
        "let actual = weight(4);\n        assert_eq!(actual, 12);\n        assert!(false);",
        ExposureClass::ReachableUnrevealed,
        true,
    ),
    (
        "default_feature_pin_alone",
        "#[cfg(feature = \"audit\")]\n    #[test]",
        "assert_eq!(weight(4), 12);",
        ExposureClass::Exposed,
        false,
    ),
    (
        "default_feature_pin_then_assert_false",
        "#[cfg(feature = \"audit\")]\n    #[test]",
        "assert_eq!(weight(4), 12);\n        assert!(false);",
        ExposureClass::ReachableUnrevealed,
        true,
    ),
];

/// Cases `check` refuses fail-closed for a macro the audit does not read:
/// a panic-family name the workspace may rebind, and a local macro that can
/// `return` and hides its expansion. A rebinding is possible, not settled,
/// so the audit keeps its grip there for now (#19756). Each of these tests
/// does pass on the old source and fail on the changed one as written.
const REPO_READS_UNSETTLED_MACRO: &[&str] = &[
    "rebound_panic_is_not_read",
    "rebound_todo_is_not_read",
    "local_returning_macro_then_failing",
];

/// The seam grip class the full-repo audit should give the changed return
/// value when `check` reads it as `class`.
fn grip_class(class: &ExposureClass) -> Option<&'static str> {
    match class {
        ExposureClass::Exposed => Some("strongly_gripped"),
        ExposureClass::WeaklyExposed => Some("weakly_gripped"),
        ExposureClass::ReachableUnrevealed => Some("reachable_unrevealed"),
        _ => None,
    }
}

/// #19208: the full-repo audit reads the same tests as `check`, so a pin
/// beside an always-failing statement must not grip the seam there either.
/// Every case grades the changed return value's seam with the grip class
/// that matches `check`'s class, controls included.
#[test]
fn the_repo_audit_reads_an_always_failing_test_as_check_does() -> Result<(), String> {
    let mut mismatches = Vec::new();
    for (case, attribute, body, expected, _) in CASES.iter().chain(REPO_ONLY_CASES) {
        if REPO_READS_UNSETTLED_MACRO.contains(case) {
            continue;
        }
        let scratch = Scratch::create()?;
        std::fs::create_dir(scratch.0.join("src")).map_err(|error| error.to_string())?;
        std::fs::write(
            scratch.0.join("Cargo.toml"),
            "[package]\nname = \"always-failing-owner\"\nversion = \"0.0.0\"\nedition = \"2024\"\n[features]\ndefault = [\"audit\"]\naudit = []\n[workspace]\n",
        )
        .map_err(|error| error.to_string())?;
        // The audit reads the current source, so the pin holds there.
        let current = source(attribute, body).replace("x * 3 + 1", "x * 3");
        std::fs::write(scratch.0.join("src/lib.rs"), current).map_err(|error| error.to_string())?;
        let output = run_with_env(
            std::path::Path::new(env!("CARGO_BIN_EXE_ripr")),
            &[
                "check".as_ref(),
                "--root".as_ref(),
                scratch.0.as_os_str(),
                "--mode".as_ref(),
                "ready".as_ref(),
                "--format".as_ref(),
                "repo-exposure-json".as_ref(),
            ],
            &[(
                "RIPR_CACHE_DIR".into(),
                scratch.0.join("cache").into_os_string(),
            )],
        )?;
        if !output.status.success() {
            return Err(format!(
                "{case}: {}",
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        let report: serde_json::Value =
            serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
        let seams = report["seams"].as_array().ok_or("seams")?;
        let changed: Vec<_> = seams
            .iter()
            .filter(|seam| seam["line"] == 2 && seam["kind"] == "return_value")
            .collect();
        assert_eq!(changed.len(), 1, "{case}: one changed return value seam");
        let grip = changed[0]["grip_class"].as_str().unwrap_or_default();
        let want = grip_class(expected).ok_or("expected class has no grip class")?;
        if grip != want {
            mismatches.push(format!("{case}: {grip}, want {want}"));
        }
    }
    assert!(mismatches.is_empty(), "{mismatches:#?}");
    Ok(())
}
