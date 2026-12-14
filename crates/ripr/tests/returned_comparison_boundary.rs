//! End-to-end witness that a returned bare comparison is read at its boundary:
//! a `return_value` finding for `x > 100` changed to `x > 101` must not read
//! `exposed` when no related test input separates the two thresholds, the same
//! gap the `predicate` finding on that line already names.

use ripr::domain::StageState;
use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// Findings on line 2 of a one-function crate whose `src/lib.rs` line 2
/// changed from `old` to `new`, checked against the integration `test`.
fn findings(new: &str, old: &str, test: &str) -> Result<Vec<Finding>, String> {
    findings_after("", new, old, test)
}

/// [`findings`] with `prefix` (whole lines) ahead of the changed line, which
/// then sits on line `2 + prefix lines`.
fn findings_after(prefix: &str, new: &str, old: &str, test: &str) -> Result<Vec<Finding>, String> {
    findings_after_with(prefix, new, old, test, &[])
}

fn findings_after_with(
    prefix: &str,
    new: &str,
    old: &str,
    test: &str,
    extra: &[(&str, &str)],
) -> Result<Vec<Finding>, String> {
    findings_with_files("x: i32", prefix, "", new, old, test, extra)
}

/// [`findings_after`] with `suffix` (whole lines) after the changed line, for
/// a comparison nested in a block opened by `prefix`.
fn findings_wrapped(
    prefix: &str,
    suffix: &str,
    new: &str,
    old: &str,
    test: &str,
) -> Result<Vec<Finding>, String> {
    findings_with_parameter("x: i32", prefix, suffix, new, old, test)
}

/// [`findings_wrapped`] with the owner's parameter declared as `parameter`
/// (`mut x: i32` for an in-place mutation).
fn findings_with_parameter(
    parameter: &str,
    prefix: &str,
    suffix: &str,
    new: &str,
    old: &str,
    test: &str,
) -> Result<Vec<Finding>, String> {
    findings_with_files(parameter, prefix, suffix, new, old, test, &[])
}

fn findings_with_files(
    parameter: &str,
    prefix: &str,
    suffix: &str,
    new: &str,
    old: &str,
    test: &str,
    extra: &[(&str, &str)],
) -> Result<Vec<Finding>, String> {
    let changed_line = 2 + prefix.lines().count();
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let repo = TempRepo {
        root: std::env::temp_dir().join(format!(
            "ripr-returned-comparison-{}-{sequence}",
            std::process::id()
        )),
    };
    let root = &repo.root;
    std::fs::create_dir_all(root.join("src")).map_err(|error| format!("src dir: {error}"))?;
    std::fs::create_dir_all(root.join("tests")).map_err(|error| format!("tests dir: {error}"))?;
    let write = |path: &str, text: &str| {
        std::fs::write(root.join(path), text).map_err(|error| format!("write {path}: {error}"))
    };
    write(
        "Cargo.toml",
        "[package]\nname = \"thr\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )?;
    write(
        "src/lib.rs",
        &format!("pub fn thr({parameter}) -> bool {{\n{prefix}{new}\n{suffix}}}\n"),
    )?;
    for (path, text) in extra {
        if let Some(parent) = root.join(path).parent() {
            std::fs::create_dir_all(parent).map_err(|error| format!("extra dir: {error}"))?;
        }
        write(path, text)?;
    }
    write("tests/it.rs", test)?;
    // Fixture construction: the changed line sits where the diff says it does,
    // so an arm built from `prefix`/`suffix` is the subject being analyzed.
    let source = std::fs::read_to_string(root.join("src/lib.rs"))
        .map_err(|error| format!("read src/lib.rs: {error}"))?;
    let lines: Vec<&str> = source.lines().collect();
    if lines.get(changed_line - 1).copied() != Some(new) {
        return Err(format!(
            "changed line {changed_line} is not {new:?}: {lines:?}"
        ));
    }
    // A caller may append unchanged items after the function (an inline
    // `#[cfg(test)]` module) through `extra`; they sit outside the hunk.
    if lines.len() < changed_line + suffix.lines().count() + 1 {
        return Err(format!(
            "unexpected source length for hunk counts: {lines:?}"
        ));
    }
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\nindex 0000000..1111111 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,{n} +1,{n} @@\n pub fn thr({parameter}) -> bool {{\n{ctx}-{old}\n+{new}\n{post} }}\n",
        n = changed_line + 1 + suffix.lines().count(),
        ctx = prefix
            .lines()
            .map(|line| format!(" {line}\n"))
            .collect::<String>(),
        post = suffix
            .lines()
            .map(|line| format!(" {line}\n"))
            .collect::<String>(),
    );
    write("diff.patch", &diff)?;
    let output = check_workspace(CheckInput {
        root: root.clone(),
        base: None,
        diff_file: Some(root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })
    .map_err(|error| format!("check failed: {error}"))?;
    Ok(output
        .findings
        .into_iter()
        .filter(|finding| finding.probe.location.line == changed_line)
        .collect())
}

fn family<'a>(findings: &'a [Finding], name: &str) -> Result<&'a Finding, String> {
    findings
        .iter()
        .find(|finding| finding.probe.family.as_str() == name)
        .ok_or_else(|| format!("no {name} finding in {findings:?}"))
}

const NEW: &str = "    x > 101";
const OLD: &str = "    x > 100";

#[test]
fn inputs_far_from_the_threshold_do_not_expose_the_returned_comparison() -> Result<(), String> {
    let findings = findings(
        NEW,
        OLD,
        "use thr::thr;\n\n#[test]\nfn low() {\n    assert!(!thr(50));\n}\n\n#[test]\nfn high() {\n    assert!(thr(500));\n}\n",
    )?;
    let predicate = family(&findings, "predicate")?;
    assert_eq!(
        predicate.class,
        ExposureClass::WeaklyExposed,
        "{predicate:?}"
    );
    let return_value = family(&findings, "return_value")?;
    assert_ne!(
        return_value.class,
        ExposureClass::Exposed,
        "{return_value:?}"
    );
    assert!(
        return_value
            .ripr
            .infect
            .summary
            .contains("equality-boundary check is missing"),
        "{return_value:?}"
    );
    Ok(())
}

#[test]
fn unseen_inputs_do_not_expose_the_returned_comparison() -> Result<(), String> {
    // #13040: `x > 100` becomes `x >= 100`; only input 100 separates them.
    // Inputs ripr cannot see (env var, local helper) must not derive
    // infect=yes/exposed for return_value while predicate reads unknown.
    for (name, test) in [
        (
            "env_true",
            "use thr::thr;\n\n#[test]\nfn t() {\n    let v = std::env::var(\"X\").unwrap().len() as i32;\n    assert_eq!(thr(v), true);\n}\n",
        ),
        (
            "env_false",
            "use thr::thr;\n\n#[test]\nfn t() {\n    let v = std::env::var(\"X\").unwrap().len() as i32;\n    assert_eq!(thr(v), false);\n}\n",
        ),
        (
            "helper_true",
            "use thr::thr;\n\nfn read_input() -> i32 { 7 }\n\n#[test]\nfn t() {\n    let v = read_input();\n    assert_eq!(thr(v), true);\n}\n",
        ),
        (
            "helper_false",
            "use thr::thr;\n\nfn read_input() -> i32 { 7 }\n\n#[test]\nfn t() {\n    let v = read_input();\n    assert_eq!(thr(v), false);\n}\n",
        ),
    ] {
        let findings = findings("    x >= 100", "    x > 100", test)?;
        let predicate =
            family(&findings, "predicate").map_err(|error| format!("{name}: {error}"))?;
        assert_eq!(
            predicate.class,
            ExposureClass::InfectionUnknown,
            "{name} predicate setup must be nonempty/unknown: {predicate:?}"
        );
        let return_value =
            family(&findings, "return_value").map_err(|error| format!("{name}: {error}"))?;
        assert_eq!(
            return_value.ripr.infect.state,
            StageState::Unknown,
            "{name} return_value must not derive infect=yes from unseen input: {return_value:?}"
        );
        assert_eq!(
            return_value.class,
            ExposureClass::InfectionUnknown,
            "{name} return_value: {return_value:?}"
        );
    }
    Ok(())
}

#[test]
fn a_visible_boundary_input_keeps_the_operator_change_exposed() -> Result<(), String> {
    // Positive control for #13040: 100 is true under `>= 100`, false under
    // `> 100`, so a visible literal at the boundary separates the versions.
    let findings = findings(
        "    x >= 100",
        "    x > 100",
        "use thr::thr;\n\n#[test]\nfn at() {\n    assert!(thr(100));\n}\n\n#[test]\nfn below() {\n    assert!(!thr(99));\n}\n",
    )?;
    let return_value = family(&findings, "return_value")?;
    assert_eq!(
        return_value.class,
        ExposureClass::Exposed,
        "{return_value:?}"
    );
    Ok(())
}

#[test]
fn an_input_at_the_changed_boundary_keeps_the_returned_comparison_exposed() -> Result<(), String> {
    // Control: `thr(101)` is false changed and true before, so the boundary
    // input separates the versions.
    let findings = findings(
        NEW,
        OLD,
        "use thr::thr;\n\n#[test]\nfn at() {\n    assert!(!thr(101));\n}\n\n#[test]\nfn above() {\n    assert!(thr(102));\n}\n",
    )?;
    let return_value = family(&findings, "return_value")?;
    assert_eq!(
        return_value.class,
        ExposureClass::Exposed,
        "{return_value:?}"
    );
    Ok(())
}

#[test]
fn a_returned_compound_predicate_keeps_the_return_value_reading() -> Result<(), String> {
    // Control: only a bare comparison is read at its boundary; a compound
    // expression keeps the reading it had.
    let findings = findings(
        "    x > 101 && x < 900",
        "    x > 100 && x < 900",
        "use thr::thr;\n\n#[test]\nfn low() {\n    assert!(!thr(50));\n}\n\n#[test]\nfn high() {\n    assert!(thr(500));\n}\n",
    )?;
    let return_value = family(&findings, "return_value")?;
    assert!(
        !return_value
            .ripr
            .infect
            .summary
            .contains("equality-boundary check is missing"),
        "{return_value:?}"
    );
    Ok(())
}

#[test]
fn an_operator_change_keeps_the_return_value_reading() -> Result<(), String> {
    // Control: `x == 100` to `x > 101` is not a threshold move. `thr(100)` is
    // true before and false after, so the off-boundary input separates the
    // versions and the `x == 101` boundary gap must not be claimed.
    let findings = findings(
        "    x > 101",
        "    x == 100",
        "use thr::thr;\n\n#[test]\nfn at_old() {\n    assert!(!thr(100));\n}\n",
    )?;
    let return_value = family(&findings, "return_value")?;
    assert!(
        !return_value
            .ripr
            .infect
            .summary
            .contains("equality-boundary check is missing"),
        "{return_value:?}"
    );
    Ok(())
}

const FAR_INPUTS: &str = "use thr::thr;\n\n#[test]\nfn low() {\n    assert!(!thr(50));\n}\n\n#[test]\nfn high() {\n    assert!(thr(500));\n}\n";

#[test]
fn an_explicit_return_is_read_at_its_boundary_like_the_tail_form() -> Result<(), String> {
    // #9116: `return x > 100;` to `return x > 101;` is the same threshold move
    // as the implicit tail, so far inputs must not expose it.
    let findings = findings("    return x > 101;", "    return x > 100;", FAR_INPUTS)?;
    // Fixture construction: the changed line is a parser-backed return_value
    // probe that still carries the explicit `return`.
    let return_value = family(&findings, "return_value")?;
    assert!(
        return_value.probe.expression.contains("return"),
        "{return_value:?}"
    );
    assert_ne!(
        return_value.class,
        ExposureClass::Exposed,
        "{return_value:?}"
    );
    assert!(
        return_value
            .ripr
            .infect
            .summary
            .contains("equality-boundary check is missing"),
        "{return_value:?}"
    );
    Ok(())
}

#[test]
fn an_explicit_return_followed_by_a_tab_is_read_at_its_boundary() -> Result<(), String> {
    // Any whitespace after the `return` keyword, not only a space.
    let findings = findings("    return\tx > 101;", "    return\tx > 100;", FAR_INPUTS)?;
    let return_value = family(&findings, "return_value")?;
    assert!(
        return_value.probe.expression.contains("return\t"),
        "{return_value:?}"
    );
    assert_ne!(
        return_value.class,
        ExposureClass::Exposed,
        "{return_value:?}"
    );
    assert!(
        return_value
            .ripr
            .infect
            .summary
            .contains("equality-boundary check is missing"),
        "{return_value:?}"
    );
    Ok(())
}

#[test]
fn an_explicit_return_with_a_boundary_input_stays_exposed() -> Result<(), String> {
    // Positive control: `thr(101)` separates the versions.
    let findings = findings(
        "    return x > 101;",
        "    return x > 100;",
        "use thr::thr;\n\n#[test]\nfn at() {\n    assert!(!thr(101));\n}\n\n#[test]\nfn above() {\n    assert!(thr(102));\n}\n",
    )?;
    let return_value = family(&findings, "return_value")?;
    assert!(
        return_value.probe.expression.contains("return"),
        "{return_value:?}"
    );
    assert_eq!(
        return_value.class,
        ExposureClass::Exposed,
        "{return_value:?}"
    );
    Ok(())
}

#[test]
fn an_explicit_return_operator_change_keeps_the_return_value_reading() -> Result<(), String> {
    // Control: `== 100` to `> 101` is not a threshold move.
    let findings = findings(
        "    return x > 101;",
        "    return x == 100;",
        "use thr::thr;\n\n#[test]\nfn at_old() {\n    assert!(!thr(100));\n}\n",
    )?;
    let return_value = family(&findings, "return_value")?;
    assert!(
        !return_value
            .ripr
            .infect
            .summary
            .contains("equality-boundary check is missing"),
        "{return_value:?}"
    );
    Ok(())
}

#[test]
fn an_explicit_return_of_a_compound_value_keeps_the_return_value_reading() -> Result<(), String> {
    // Control: the explicit-return strip does not broaden to `&&`/`||`.
    let findings = findings(
        "    return x > 101 && x < 900;",
        "    return x > 100 && x < 900;",
        FAR_INPUTS,
    )?;
    let return_value = family(&findings, "return_value")?;
    assert!(
        !return_value
            .ripr
            .infect
            .summary
            .contains("equality-boundary check is missing"),
        "{return_value:?}"
    );
    Ok(())
}

const INTERMEDIATE_INPUT: &str = "use thr::thr;\n\n#[test]\nfn between() {\n    assert!(!thr(101));\n}\n\n#[test]\nfn above() {\n    assert!(thr(500));\n}\n";

fn assert_gap_named(findings: &[Finding], named: bool) -> Result<(), String> {
    let return_value = family(findings, "return_value")?;
    assert_eq!(
        return_value
            .ripr
            .infect
            .summary
            .contains("equality-boundary check is missing"),
        named,
        "{return_value:?}"
    );
    Ok(())
}

#[test]
fn an_intermediate_input_separates_a_multi_value_tail_threshold_move() -> Result<(), String> {
    // #9147: `thr(101)` is true before (`> 100`) and false after (`> 102`), so
    // it discriminates even though it equals neither threshold.
    let findings = findings("    x > 102", OLD, INTERMEDIATE_INPUT)?;
    assert_gap_named(&findings, false)?;
    let return_value = family(&findings, "return_value")?;
    assert_eq!(
        return_value.class,
        ExposureClass::Exposed,
        "{return_value:?}"
    );
    Ok(())
}

#[test]
fn an_intermediate_input_separates_a_multi_value_explicit_return_threshold_move()
-> Result<(), String> {
    let findings = findings(
        "    return x > 102;",
        "    return x > 100;",
        INTERMEDIATE_INPUT,
    )?;
    let return_value = family(&findings, "return_value")?;
    assert!(
        return_value.probe.expression.contains("return"),
        "{return_value:?}"
    );
    assert_gap_named(&findings, false)?;
    assert_eq!(
        return_value.class,
        ExposureClass::Exposed,
        "{return_value:?}"
    );
    Ok(())
}

#[test]
fn far_only_inputs_keep_the_multi_value_threshold_gap() -> Result<(), String> {
    // Negative control: 50 and 500 are on the same side of both thresholds.
    for (new, old) in [
        ("    x > 102", OLD),
        ("    return x > 102;", "    return x > 100;"),
    ] {
        let findings = findings(new, old, FAR_INPUTS)?;
        assert_gap_named(&findings, true)?;
        let return_value = family(&findings, "return_value")?;
        assert_ne!(
            return_value.class,
            ExposureClass::Exposed,
            "{return_value:?}"
        );
    }
    Ok(())
}

#[test]
fn an_input_outside_the_moved_range_keeps_the_multi_value_threshold_gap() -> Result<(), String> {
    // Negative control: 99 and 103 flank the range (100, 102] without
    // landing inside it, so neither separates the versions.
    let findings = findings(
        "    x > 102",
        OLD,
        "use thr::thr;\n\n#[test]\nfn below() {\n    assert!(!thr(99));\n}\n\n#[test]\nfn above() {\n    assert!(thr(103));\n}\n",
    )?;
    assert_gap_named(&findings, true)?;
    Ok(())
}

/// #19481 controls. The owner moves `x > 100` to `x >= 100`, so 100 separates
/// the versions (false before, true after) and 500 does not (true both). The
/// boundary test feeds 100 without asserting; only `far` holds a whole-return
/// pin, which is the reported false `exposed`.
const NON_SEPARATING_SPLIT_FAR: &str = "use thr::thr;\n\n#[test]\nfn boundary() {\n    let _ = thr(100);\n    let _ = thr(90);\n}\n\n#[test]\nfn far() {\n    assert_eq!(thr(500), true);\n}\n";

fn return_value(findings: &[Finding]) -> Result<&Finding, String> {
    family(findings, "return_value")
}

fn assert_withheld(findings: &[Finding]) -> Result<(), String> {
    let returned = return_value(findings)?;
    assert_eq!(returned.class, ExposureClass::WeaklyExposed, "{returned:?}");
    assert_eq!(returned.ripr.reveal.discriminate.state, StageState::Weak);
    assert!(
        returned
            .ripr
            .reveal
            .discriminate
            .summary
            .contains("non_separating_return_pin"),
        "{returned:?}"
    );
    Ok(())
}

fn assert_not_withheld(findings: &[Finding]) -> Result<(), String> {
    let returned = return_value(findings)?;
    assert!(
        !returned
            .ripr
            .reveal
            .discriminate
            .summary
            .contains("non_separating_return_pin"),
        "{returned:?}"
    );
    Ok(())
}

#[test]
fn a_non_separating_whole_return_pin_withholds_the_split_boundary_return() -> Result<(), String> {
    // The issue's reproduction: `far` pins 500, which is true under both
    // versions, so the pin cannot see the moved boundary.
    let findings = findings("    x >= 100", "    x > 100", NON_SEPARATING_SPLIT_FAR)?;
    assert_withheld(&findings)
}

#[test]
fn a_separating_whole_return_pin_at_the_moved_boundary_keeps_the_return_exposed()
-> Result<(), String> {
    // Control: the same move, but an exact assertion pins the boundary input
    // 100, which is false before and true after.
    let findings = findings(
        "    x >= 100",
        "    x > 100",
        "use thr::thr;\n\n#[test]\nfn near() {\n    assert_eq!(thr(100), true);\n}\n\n#[test]\nfn far() {\n    assert_eq!(thr(500), true);\n}\n",
    )?;
    let returned = return_value(&findings)?;
    assert_eq!(returned.class, ExposureClass::Exposed, "{returned:?}");
    assert_not_withheld(&findings)
}

#[test]
fn an_unreadable_whole_return_pin_argument_keeps_the_return_exposed() -> Result<(), String> {
    // F1: a suffixed, hexadecimal, parenthesised or let-bound input may
    // separate the versions, so the reader must keep the credit rather than
    // claim the call returns the same value.
    for pin in [
        "assert_eq!(thr(500i32), true);",
        "assert_eq!(thr(0x1f4), true);",
        "assert_eq!(thr((500)), true);",
        "let n: i32 = 500; assert_eq!(thr(n), true);",
    ] {
        let test = format!(
            "use thr::thr;\n\n#[test]\nfn boundary() {{\n    let _ = thr(100);\n    let _ = thr(90);\n}}\n\n#[test]\nfn far() {{\n    {pin}\n}}\n"
        );
        let findings = findings("    x >= 100", "    x > 100", &test)?;
        let returned = return_value(&findings)?;
        assert_eq!(
            returned.class,
            ExposureClass::Exposed,
            "{pin}: {returned:?}"
        );
        assert_not_withheld(&findings)?;
    }
    Ok(())
}

#[test]
fn an_underscored_literal_is_read_as_the_same_input() -> Result<(), String> {
    // Tolerance control: 5_00 is the same non-separating input as 500, so the
    // guard must read it and withhold.
    let findings = findings(
        "    x >= 100",
        "    x > 100",
        "use thr::thr;\n\n#[test]\nfn boundary() {\n    let _ = thr(100);\n    let _ = thr(90);\n}\n\n#[test]\nfn far() {\n    assert_eq!(thr(5_00), true);\n}\n",
    )?;
    assert_withheld(&findings)
}

#[test]
fn a_bound_local_separating_observation_keeps_the_return_exposed() -> Result<(), String> {
    // F1: the separating call's value is asserted through a bound local, so
    // that test's assertion is not a whole-return pin this reader evaluates.
    // It may be the discriminator, so nothing is withheld.
    let findings = findings(
        "    x >= 100",
        "    x > 100",
        "use thr::thr;\n\n#[test]\nfn boundary() {\n    let _ = thr(100);\n    let _ = thr(90);\n}\n\n#[test]\nfn near() {\n    let got = thr(100);\n    assert_eq!(got, true);\n}\n\n#[test]\nfn far() {\n    assert_eq!(thr(500), true);\n}\n",
    )?;
    let returned = return_value(&findings)?;
    assert_eq!(returned.class, ExposureClass::Exposed, "{returned:?}");
    assert_not_withheld(&findings)
}

#[test]
fn every_related_test_pin_must_agree_before_withholding() -> Result<(), String> {
    // Both related tests hold admitted owner-return pins on inputs that return
    // the same value under the old and new comparison, so every assertion
    // agrees and the returned comparison is withheld.
    let findings = findings(
        "    x >= 100",
        "    x > 100",
        "use thr::thr;\n\n#[test]\nfn first() {\n    assert_eq!(thr(500), true);\n}\n\n#[test]\nfn second() {\n    assert_eq!(thr(600), true);\n}\n",
    )?;
    assert_withheld(&findings)
}

#[test]
fn a_further_unrelated_assertion_in_the_same_test_keeps_the_return_exposed() -> Result<(), String> {
    // F1: an assertion this reader cannot admit as a whole-return pin may be
    // the discriminator, so it keeps the credit instead of agreeing.
    let findings = findings(
        "    x >= 100",
        "    x > 100",
        "use thr::thr;\n\n#[test]\nfn boundary() {\n    let _ = thr(100);\n    let _ = thr(90);\n}\n\n#[test]\nfn far() {\n    assert_eq!(thr(500), true);\n    assert_eq!(2 + 2, 4);\n}\n",
    )?;
    let returned = return_value(&findings)?;
    assert_eq!(returned.class, ExposureClass::Exposed, "{returned:?}");
    assert_not_withheld(&findings)
}

#[test]
fn a_wrapper_pin_spelling_another_function_keeps_the_return_exposed() -> Result<(), String> {
    // The assertion names the wrapper, not the owner, so the pinned input is
    // not readable here and the pin keeps its credit.
    let findings = findings(
        "    x >= 100",
        "    x > 100",
        "use thr::thr;\n\nfn is_large(n: i32) -> bool {\n    thr(n)\n}\n\n#[test]\nfn boundary() {\n    let _ = thr(100);\n    let _ = thr(90);\n}\n\n#[test]\nfn far() {\n    assert_eq!(is_large(500), true);\n}\n",
    )?;
    assert_not_withheld(&findings)
}

#[test]
fn a_rebound_compared_parameter_keeps_the_return_value_reading() -> Result<(), String> {
    // The compared `x` is the locally rebound value, not the caller's 500, so
    // the pin's input cannot be folded through the comparison.
    let findings = findings_after(
        "    let x = x + 5;\n",
        "    x >= 100",
        "    x > 100",
        NON_SEPARATING_SPLIT_FAR,
    )?;
    assert_not_withheld(&findings)
}

#[test]
fn a_reversed_operand_order_keeps_the_return_value_reading() -> Result<(), String> {
    // The shared returned-comparison view reads the parameter on the left
    // side; `100 < x` to `101 < x` is outside it, so the pin keeps its credit.
    let findings = findings("    101 < x", "    100 < x", NON_SEPARATING_SPLIT_FAR)?;
    assert_not_withheld(&findings)
}

#[test]
fn an_operator_family_change_keeps_the_return_value_reading() -> Result<(), String> {
    // `x == 100` to `x > 101` can separate at an off-boundary input, so the
    // shape is not a threshold move this guard folds.
    let findings = findings("    x > 101", "    x == 100", NON_SEPARATING_SPLIT_FAR)?;
    assert_not_withheld(&findings)
}

#[test]
fn a_message_operand_whole_return_pin_is_read() -> Result<(), String> {
    // An `assert_eq!` message is a third operand; the pin's compared call and
    // expected value are still the first two.
    let findings = findings(
        "    x >= 100",
        "    x > 100",
        "use thr::thr;\n\n#[test]\nfn boundary() {\n    let _ = thr(100);\n    let _ = thr(90);\n}\n\n#[test]\nfn far() {\n    assert_eq!(thr(500), true, \"why\");\n}\n",
    )?;
    assert_withheld(&findings)
}

#[test]
fn a_two_owner_call_or_assert_ne_assertion_is_not_a_whole_return_pin() -> Result<(), String> {
    for pin in [
        "assert_eq!(thr(500), thr(500));",
        "assert_ne!(thr(500), false);",
    ] {
        let test = format!(
            "use thr::thr;\n\n#[test]\nfn boundary() {{\n    let _ = thr(100);\n    let _ = thr(90);\n}}\n\n#[test]\nfn far() {{\n    {pin}\n}}\n"
        );
        let findings = findings("    x >= 100", "    x > 100", &test)?;
        assert_not_withheld(&findings)?;
    }
    Ok(())
}

#[test]
fn an_explicit_return_whole_return_pin_withholds() -> Result<(), String> {
    // The explicit `return`/`;` is dropped by the shared view before the move
    // is read.
    let findings = findings(
        "    return x >= 100;",
        "    return x > 100;",
        NON_SEPARATING_SPLIT_FAR,
    )?;
    assert_withheld(&findings)
}

#[test]
fn an_if_selected_return_is_not_a_returned_comparison_probe() -> Result<(), String> {
    // A value chosen by an `if` over the changed comparison is not a
    // returned-comparison probe, so the guard has nothing to fold.
    let findings = findings(
        "    if x >= 100 { true } else { false }",
        "    if x > 100 { true } else { false }",
        NON_SEPARATING_SPLIT_FAR,
    )?;
    let families: Vec<&str> = findings
        .iter()
        .map(|finding| finding.probe.family.as_str())
        .collect();
    assert!(
        !families.contains(&"return_value"),
        "if-selected return gained a return_value probe: {families:?}"
    );
    Ok(())
}

#[test]
fn a_failure_path_beside_a_non_separating_pin_keeps_the_return_exposed() -> Result<(), String> {
    // #19481 review finding 1: a test with an admitted non-separating pin and
    // an `if`-panic that observes the separating input still discriminates the
    // change, so the returned comparison keeps its credit.
    let findings = findings(
        "    x >= 100",
        "    x > 100",
        "use thr::thr;\n\n#[test]\nfn far() {\n    assert_eq!(thr(500), true);\n    if !thr(100) { panic!(\"boundary\"); }\n}\n",
    )?;
    let returned = return_value(&findings)?;
    assert_eq!(returned.class, ExposureClass::Exposed, "{returned:?}");
    assert_not_withheld(&findings)
}

#[test]
fn a_zero_assertion_panic_test_among_related_tests_keeps_the_return_exposed() -> Result<(), String>
{
    // #19481 review finding 1: a related test with no extracted assertion is
    // not vacuous when its body can fail; its `if !thr(100)` path sees the
    // moved boundary.
    let findings = findings(
        "    x >= 100",
        "    x > 100",
        "use thr::thr;\n\n#[test]\nfn boundary() {\n    let _ = thr(100);\n    let _ = thr(90);\n}\n\n#[test]\nfn panics() {\n    if !thr(100) { panic!(\"boundary\"); }\n}\n\n#[test]\nfn far() {\n    assert_eq!(thr(500), true);\n}\n",
    )?;
    let returned = return_value(&findings)?;
    assert_eq!(returned.class, ExposureClass::Exposed, "{returned:?}");
    assert_not_withheld(&findings)
}

#[test]
fn a_bracket_comma_argument_at_the_separating_input_keeps_the_return_exposed() -> Result<(), String>
{
    // #19481 review finding 2: the compared parameter is index 1 (100), and
    // the comma inside `[1, 500, 3]` must not make the reader pick 500.
    let findings = findings_with_parameter(
        "_flag: [i32; 3], x: i32",
        "",
        "",
        "    x >= 100",
        "    x > 100",
        "use thr::thr;\n\n#[test]\nfn far() {\n    assert_eq!(thr([1, 500, 3], 100), true);\n}\n",
    )?;
    let returned = return_value(&findings)?;
    assert_eq!(returned.class, ExposureClass::Exposed, "{returned:?}");
    assert_not_withheld(&findings)
}

#[test]
fn string_and_comment_commas_and_non_ascii_arguments_keep_the_separating_input()
-> Result<(), String> {
    // #19481 review finding 2: commas inside a string and non-ASCII argument
    // text must not shift the compared argument (index 1 = 100).
    let findings = findings_with_parameter(
        "_label: &str, x: i32",
        "",
        "",
        "    x >= 100",
        "    x > 100",
        "use thr::thr;\n\n#[test]\nfn far() {\n    assert_eq!(thr(\"é, 500, b\", 100), true);\n}\n",
    )?;
    let returned = return_value(&findings)?;
    assert_eq!(returned.class, ExposureClass::Exposed, "{returned:?}");
    assert_not_withheld(&findings)
}

#[test]
fn comment_commas_do_not_withhold_the_return() -> Result<(), String> {
    // #19481 review finding 2: commas inside a block comment must not split
    // the owner call or shift the compared argument (index 1 = 100).
    let findings = findings_with_parameter(
        "_n: i32, x: i32",
        "",
        "",
        "    x >= 100",
        "    x > 100",
        "use thr::thr;\n\n#[test]\nfn far() {\n    assert_eq!(thr(500 /* a, 500, b */, 100), true);\n}\n",
    )?;
    let returned = return_value(&findings)?;
    assert!(
        !returned
            .ripr
            .reveal
            .discriminate
            .summary
            .contains("non_separating_return_pin"),
        "{returned:?}"
    );
    assert_not_withheld(&findings)
}

#[test]
fn an_unreadable_helper_assertion_keeps_the_return_exposed() -> Result<(), String> {
    // #19481: a helper call can fail even though it is not an extracted
    // whole-return pin; it keeps the credit.
    let findings = findings(
        "    x >= 100",
        "    x > 100",
        "use thr::thr;\n\nfn check(actual: bool) {\n    assert!(actual);\n}\n\n#[test]\nfn boundary() {\n    let _ = thr(100);\n    let _ = thr(90);\n}\n\n#[test]\nfn far() {\n    assert_eq!(thr(500), true);\n}\n\n#[test]\nfn helper() {\n    check(thr(100));\n}\n",
    )?;
    assert_not_withheld(&findings)
}

#[test]
fn an_extra_discarded_owner_call_still_withholds() -> Result<(), String> {
    // Control: a discarded owner call beside the non-separating pin has no
    // failure path, so the admitted pin still withholds.
    let findings = findings(
        "    x >= 100",
        "    x > 100",
        "use thr::thr;\n\n#[test]\nfn far() {\n    assert_eq!(thr(500), true);\n    let _ = thr(100);\n}\n",
    )?;
    assert_withheld(&findings)
}

#[test]
fn a_drop_path_discard_keeps_the_return_exposed() -> Result<(), String> {
    // #19481 re-review: discarding a path value can run its user-defined
    // `Drop`, which here calls the owner at the separating input 100.
    let exact = findings(
        "    x >= 100",
        "    x > 100",
        "use thr::thr;\n\nstruct Boom;\nimpl Drop for Boom {\n    fn drop(&mut self) {\n        if !thr(100) { panic!(\"old\"); }\n    }\n}\n\n#[test]\nfn far() {\n    assert_eq!(thr(500), true);\n    let _ = Boom;\n}\n",
    )?;
    let returned = return_value(&exact)?;
    assert_eq!(
        returned.ripr.reveal.discriminate.state,
        StageState::Yes,
        "{returned:?}"
    );
    assert_not_withheld(&exact)?;
    // With a related boundary feed so infection is observed, the untouched
    // reading stays exposed rather than being withheld by the pin rule.
    let with_boundary = findings(
        "    x >= 100",
        "    x > 100",
        "use thr::thr;\n\nstruct Boom;\nimpl Drop for Boom {\n    fn drop(&mut self) {\n        if !thr(100) { panic!(\"old\"); }\n    }\n}\n\n#[test]\nfn boundary() {\n    let _ = thr(100);\n    let _ = thr(90);\n}\n\n#[test]\nfn far() {\n    assert_eq!(thr(500), true);\n    let _ = Boom;\n}\n",
    )?;
    let returned = return_value(&with_boundary)?;
    assert_eq!(returned.class, ExposureClass::Exposed, "{returned:?}");
    assert_not_withheld(&with_boundary)
}

#[test]
fn a_prefix_operator_discard_keeps_the_return_exposed() -> Result<(), String> {
    // #19481 re-review: a prefix operator can run a user-defined `Not`/`Neg`,
    // which here calls the owner at the separating input 100.
    let exact = findings(
        "    x >= 100",
        "    x > 100",
        "use std::ops::Not;\nuse thr::thr;\n\nstruct Probe;\nimpl Not for Probe {\n    type Output = bool;\n    fn not(self) -> bool {\n        if !thr(100) { panic!(\"old\"); }\n        true\n    }\n}\n\n#[test]\nfn far() {\n    assert_eq!(thr(500), true);\n    let _ = !Probe;\n}\n",
    )?;
    let returned = return_value(&exact)?;
    assert_eq!(
        returned.ripr.reveal.discriminate.state,
        StageState::Yes,
        "{returned:?}"
    );
    assert_not_withheld(&exact)?;
    let with_boundary = findings(
        "    x >= 100",
        "    x > 100",
        "use std::ops::Not;\nuse thr::thr;\n\nstruct Probe;\nimpl Not for Probe {\n    type Output = bool;\n    fn not(self) -> bool {\n        if !thr(100) { panic!(\"old\"); }\n        true\n    }\n}\n\n#[test]\nfn boundary() {\n    let _ = thr(100);\n    let _ = thr(90);\n}\n\n#[test]\nfn far() {\n    assert_eq!(thr(500), true);\n    let _ = !Probe;\n}\n",
    )?;
    let returned = return_value(&with_boundary)?;
    assert_eq!(returned.class, ExposureClass::Exposed, "{returned:?}");
    assert_not_withheld(&with_boundary)
}

#[test]
fn literal_value_discards_still_withhold() -> Result<(), String> {
    // Controls: literal and literal-container discards cannot run user code,
    // so the non-separating pin still withholds.
    for discard in [
        "let _ = 5;",
        "let _ = (1, 2);",
        "let _ = [1, 2, 3];",
        "let _ = (1, (2, [3, 4]));",
    ] {
        let test = format!(
            "use thr::thr;\n\n#[test]\nfn boundary() {{\n    let _ = thr(100);\n    let _ = thr(90);\n}}\n\n#[test]\nfn far() {{\n    assert_eq!(thr(500), true);\n    {discard}\n}}\n"
        );
        let findings = findings("    x >= 100", "    x > 100", &test)?;
        assert_withheld(&findings).map_err(|error| format!("{discard}: {error}"))?;
    }
    Ok(())
}

#[test]
fn a_non_discard_statement_beside_a_non_separating_pin_keeps_the_return_exposed()
-> Result<(), String> {
    // #19481 review finding 1: a binding local or a method call beside the
    // admitted pin could observe the change, so it keeps credit.
    for extra in [
        "    let got = thr(100);\n    let _ = got;\n",
        "    let _ = thr(100).to_string();\n",
        "    if !thr(100) { panic!(\"boundary\"); }\n",
    ] {
        let test = format!(
            "use thr::thr;\n\n#[test]\nfn far() {{\n    assert_eq!(thr(500), true);\n{extra}}}\n"
        );
        let findings = findings("    x >= 100", "    x > 100", &test)?;
        let returned = return_value(&findings)?;
        assert_eq!(
            returned.class,
            ExposureClass::Exposed,
            "{extra}: {returned:?}"
        );
        assert_not_withheld(&findings)?;
    }
    // A standalone panic has no separating owner input of its own, so the
    // finding may be weak for infection; it still must not be withheld by the
    // non-separating pin rule.
    let findings = findings(
        "    x >= 100",
        "    x > 100",
        "use thr::thr;\n\n#[test]\nfn far() {\n    assert_eq!(thr(500), true);\n    panic!(\"boundary\");\n}\n",
    )?;
    assert_not_withheld(&findings)
}

#[test]
fn a_shadowed_parameter_does_not_take_the_intermediate_input() -> Result<(), String> {
    // The compared `x` is the local 500, not the caller's 101, so 101 says
    // nothing about the moved threshold and the gap stays.
    let findings = findings_after(
        "    let x = 500;\n",
        "    x > 102",
        "    x > 100",
        INTERMEDIATE_INPUT,
    )?;
    let return_value = family(&findings, "return_value")?;
    assert_ne!(
        return_value.class,
        ExposureClass::Exposed,
        "{return_value:?}"
    );
    Ok(())
}

#[test]
fn a_mutated_parameter_does_not_take_the_intermediate_input() -> Result<(), String> {
    let findings = findings_after(
        "    x += 5;\n",
        "    x > 102",
        "    x > 100",
        INTERMEDIATE_INPUT,
    )?;
    let return_value = family(&findings, "return_value")?;
    assert_ne!(
        return_value.class,
        ExposureClass::Exposed,
        "{return_value:?}"
    );
    Ok(())
}

#[test]
fn an_equality_literal_move_is_separated_only_by_an_input_equal_to_one_literal()
-> Result<(), String> {
    // `x == 100` to `x == 102`: `thr(100)` is true before and false after, so
    // it separates the versions; 101 equals neither literal and does not.
    let separating = findings(
        "    x == 102",
        "    x == 100",
        "use thr::thr;\n\n#[test]\nfn old() {\n    assert!(!thr(100));\n}\n",
    )?;
    let separating = family(&separating, "return_value")?;
    assert_eq!(separating.class, ExposureClass::Exposed, "{separating:?}");
    let between = findings(
        "    x == 102",
        "    x == 100",
        "use thr::thr;\n\n#[test]\nfn neither() {\n    assert!(!thr(101));\n}\n",
    )?;
    let between = family(&between, "return_value")?;
    assert_ne!(between.class, ExposureClass::Exposed, "{between:?}");
    Ok(())
}

#[test]
fn a_qualified_rival_call_is_not_a_separating_input() -> Result<(), String> {
    // `rival::thr(101)` is not the owner's `thr`; only 50 and 500 reach it.
    let rival = findings(
        "    x > 102",
        OLD,
        "use thr::thr;\n\nmod rival {\n    pub fn thr(x: i32) -> bool {\n        x > 0\n    }\n}\n\n#[test]\nfn low() {\n    assert!(!thr(50));\n}\n\n#[test]\nfn high() {\n    assert!(thr(500));\n}\n\n#[test]\nfn other() {\n    assert!(rival::thr(101));\n}\n",
    )?;
    assert_identity_unresolved(&rival)?;
    let owner = family(&rival, "return_value")?;
    assert_ne!(owner.class, ExposureClass::Exposed, "{owner:?}");
    // Positive control: a plain `thr(101)` does separate.
    let plain = findings("    x > 102", OLD, INTERMEDIATE_INPUT)?;
    assert_gap_named(&plain, false)?;
    Ok(())
}

#[test]
fn pattern_and_loop_rebindings_of_the_parameter_keep_the_gap() -> Result<(), String> {
    // Each prefix rebinds `x` through a pattern, so the compared value is not
    // the caller's 101 and the intermediate input must not separate.
    for prefix in [
        "    let (x, _) = (0, 0);\n",
        "    let [x, ..] = [0, 0];\n",
        "    for x in 0..1 {}\n",
        "    if let Some(x) = Some(0) {}\n",
        "    match Some(0) {\n        Some(x) => {}\n        None => {}\n    }\n",
        "    let _f = |x: i32| x;\n",
    ] {
        let findings = findings_after(prefix, "    x > 102", "    x > 100", INTERMEDIATE_INPUT)?;
        let return_value = family(&findings, "return_value")?;
        assert_ne!(
            return_value.class,
            ExposureClass::Exposed,
            "{prefix:?} {return_value:?}"
        );
        assert_gap_named(&findings, true)?;
    }
    Ok(())
}

#[test]
fn an_unrelated_differently_named_local_keeps_the_intermediate_input_credit() -> Result<(), String>
{
    // Control (#9197): `y` is declared, `x` is untouched, so the #9147 credit
    // holds for the tail and explicit-return forms.
    for (new, old) in [
        ("    x > 102", "    x > 100"),
        ("    return x > 102;", "    return x > 100;"),
    ] {
        let findings = findings_after(
            "    let y = 7;\n    let _ = y + 1;\n",
            new,
            old,
            INTERMEDIATE_INPUT,
        )?;
        assert_gap_named(&findings, false)?;
        let return_value = family(&findings, "return_value")?;
        assert_eq!(
            return_value.class,
            ExposureClass::Exposed,
            "{return_value:?}"
        );
    }
    Ok(())
}

/// `thr(101)` equals the new threshold of `> 100` to `> 101`; `thr(50)` is far.
const AT_NEW_THRESHOLD: &str = "use thr::thr;\n\n#[test]\nfn at() {\n    assert!(thr(101));\n}\n\n#[test]\nfn below() {\n    assert!(!thr(50));\n}\n";

#[test]
fn a_rebound_or_mutated_parameter_does_not_satisfy_the_equality_boundary() -> Result<(), String> {
    // #9197: the observed 101 equals the new threshold only by name. The
    // owner rebinds or mutates `x` first, so the compared value is not 101 and
    // the boundary is unresolved: no missing equality value is named (no
    // input could satisfy it), and no input is listed as the compared value.
    for prefix in [
        "    let x = x * 2;\n",
        "    let mut x = x;\n    x += 5;\n",
        "    let mut x = x;\n    x = x + 5;\n",
        "    let (x, _) = (x + 5, 0);\n",
        "    for x in 0..1 {}\n",
    ] {
        for (new, old) in [
            ("    x > 101", "    x > 100"),
            ("    return x > 101;", "    return x > 100;"),
        ] {
            let findings = findings_after(prefix, new, old, AT_NEW_THRESHOLD)?;
            assert_gap_named(&findings, false).map_err(|e| format!("{prefix:?} {new}: {e}"))?;
            let return_value = family(&findings, "return_value")?;
            assert!(
                return_value.activation.missing_discriminators.is_empty(),
                "{prefix:?} {return_value:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn a_mut_parameter_with_a_receiver_call_reads_infection_unknown() -> Result<(), String> {
    // #9197: a `mut x` parameter whose owner calls `x.add_assign(5)` reads
    // infection-unknown. This is currently so because `function_parameters`
    // keeps the raw `mut x` pattern, so a `mut` parameter is not mapped to its
    // observed input at all; it does NOT exercise the receiver-call guard in
    // `owner_rebinds_operand` (that guard is pinned by the lib unit test
    // `a_receiver_call_mutates_only_a_mut_parameter` and is defense-in-depth
    // should `mut` parameters become mappable). The plain-`x` controls keep
    // their credit.
    let read = |parameter: &str, prefix: &str| -> Result<(ExposureClass, usize), String> {
        let findings = findings_with_parameter(
            parameter,
            prefix,
            "",
            "    if x > 101 { true } else { false }",
            "    if x > 100 { true } else { false }",
            AT_NEW_THRESHOLD,
        )?;
        let predicate = family(&findings, "predicate")?;
        Ok((
            predicate.class.clone(),
            predicate.activation.missing_discriminators.len(),
        ))
    };
    for prefix in ["    x.add_assign(5);\n", "    x\n        .add_assign(5);\n"] {
        let (class, missing) = read("mut x: i32", prefix)?;
        assert_eq!(class, ExposureClass::InfectionUnknown, "{prefix:?}");
        assert_eq!(missing, 0, "{prefix:?}");
    }
    for (parameter, prefix) in [
        ("x: i32", "    let _ = x.abs();\n"),
        ("x: i32", "    let _ = x.min(3);\n"),
    ] {
        let (control, _) = read(parameter, prefix)?;
        assert_ne!(control, ExposureClass::InfectionUnknown, "{prefix:?}");
    }
    Ok(())
}

#[test]
fn an_unrelated_local_keeps_the_equality_boundary_credit() -> Result<(), String> {
    // Control: `y` is declared, `x` is untouched, so `thr(101)` still sits
    // on the new threshold.
    for (new, old) in [
        ("    x > 101", "    x > 100"),
        ("    return x > 101;", "    return x > 100;"),
    ] {
        let findings = findings_after(
            "    let y = 7;\n    let _ = y + 1;\n",
            new,
            old,
            AT_NEW_THRESHOLD,
        )?;
        assert_gap_named(&findings, false)?;
        let return_value = family(&findings, "return_value")?;
        assert_eq!(
            return_value.class,
            ExposureClass::Exposed,
            "{return_value:?}"
        );
    }
    Ok(())
}

#[test]
fn a_rebound_parameter_makes_the_predicate_boundary_unresolved_not_a_named_gap()
-> Result<(), String> {
    // #9197: with the owner rebinding `x`, the observed 101 would satisfy
    // `x > 101` only by name, so the predicate reads infection-unknown with no
    // missing value to name; the unrebound control keeps its reading.
    let read = |prefix: &str| -> Result<(ExposureClass, usize), String> {
        let findings = findings_after(
            prefix,
            "    if x > 101 { true } else { false }",
            "    if x > 100 { true } else { false }",
            AT_NEW_THRESHOLD,
        )?;
        let predicate = family(&findings, "predicate")?;
        Ok((
            predicate.class.clone(),
            predicate.activation.missing_discriminators.len(),
        ))
    };
    for prefix in [
        "    let x = x * 2;\n",
        "    let mut x = x;\n    x += 5;\n",
        "    let mut x = x;\n    x = x + 5;\n",
        // A char literal holding a quote must not hide the rebinding.
        "    let _quote = '\"';\n    let x = x + 5;\n",
        "    let _quote = b'\"';\n    let mut x = x;\n    x += 5;\n",
    ] {
        let (class, missing) = read(prefix)?;
        assert_eq!(class, ExposureClass::InfectionUnknown, "{prefix:?}");
        assert_eq!(missing, 0, "{prefix:?}");
    }
    let (control, _) = read("    let y = 7;\n")?;
    assert_ne!(control, ExposureClass::InfectionUnknown);
    Ok(())
}

#[test]
fn a_match_binding_split_across_lines_makes_the_boundary_unresolved() -> Result<(), String> {
    // #9197: `x` is bound by the arm pattern `x\n =>` (a value of `y`), not the
    // caller's argument, so the observed 101 must not satisfy `x > 101`.
    let findings = findings_wrapped(
        "    match y {\n        x\n        =>\n",
        "    }\n",
        "            if x > 101 { true } else { false }",
        "            if x > 100 { true } else { false }",
        AT_NEW_THRESHOLD,
    )?;
    let predicate = family(&findings, "predicate")?;
    assert_eq!(
        predicate.class,
        ExposureClass::InfectionUnknown,
        "{predicate:?}"
    );
    assert!(predicate.activation.missing_discriminators.is_empty());
    // Control: the same shape with the scrutinee read, not bound, keeps the
    // equality credit (`x` stays the caller's argument).
    let control = findings_wrapped(
        "    match x {\n        0 =>\n            false,\n        _ =>\n",
        "    }\n",
        "            if x > 101 { true } else { false }",
        "            if x > 100 { true } else { false }",
        AT_NEW_THRESHOLD,
    )?;
    let predicate = family(&control, "predicate")?;
    assert_ne!(
        predicate.class,
        ExposureClass::InfectionUnknown,
        "{predicate:?}"
    );
    Ok(())
}

#[test]
fn a_quote_char_literal_without_a_rebinding_keeps_the_equality_credit() -> Result<(), String> {
    // Control: the quote is lexed as a char, and `x` is never rebound, so
    // `thr(101)` still satisfies `x > 101` by value.
    let findings = findings_after(
        "    let _quote = '\"';\n",
        "    if x > 101 { true } else { false }",
        "    if x > 100 { true } else { false }",
        AT_NEW_THRESHOLD,
    )?;
    let predicate = family(&findings, "predicate")?;
    assert_ne!(
        predicate.class,
        ExposureClass::InfectionUnknown,
        "{predicate:?}"
    );
    Ok(())
}

#[test]
fn a_multiline_tuple_or_array_binding_makes_the_boundary_unresolved() -> Result<(), String> {
    for opening in [
        "    let _ = x;\n    match (y, 0) {\n        (\n            x,\n            _\n        )\n        =>\n",
        "    let _ = x;\n    match [y, 0] {\n        [\n            x,\n            _\n        ]\n        =>\n",
    ] {
        let findings = findings_wrapped(
            opening,
            "    }\n",
            "            if x > 101 { true } else { false }",
            "            if x > 100 { true } else { false }",
            AT_NEW_THRESHOLD,
        )?;
        let predicate = family(&findings, "predicate")?;
        assert_eq!(
            predicate.class,
            ExposureClass::InfectionUnknown,
            "{opening:?} {predicate:?}"
        );
        // Control, same multiline shape with `x` left alone: not unresolved,
        // so the assertion above cannot come from an unparsed subject.
        let unbound = opening
            .replace("x,", "a,")
            .replace("\n            x\n", "\n            a\n");
        assert_ne!(unbound, opening);
        let control = findings_wrapped(
            &unbound,
            "    }\n",
            "            if x > 101 { true } else { false }",
            "            if x > 100 { true } else { false }",
            AT_NEW_THRESHOLD,
        )?;
        let predicate = family(&control, "predicate")?;
        assert_ne!(
            predicate.class,
            ExposureClass::InfectionUnknown,
            "{unbound:?} {predicate:?}"
        );
    }
    Ok(())
}

#[test]
fn guard_operators_ranges_and_struct_patterns_still_bind_the_name() -> Result<(), String> {
    // #9197: each arm pattern binds `x` from `y`, however the pattern and its
    // guard are spelled, so the observed 101 must not satisfy `x > 101`.
    for pattern in [
        "        Some(x) if x == 3 =>\n",
        "        Some(x) if x >= 3 =>\n",
        "        Some(\n            x\n        ) if y != 3 =>\n",
        "        (a, x) if a == 1 =>\n",
        "        Some(x)\n            if a == 1 =>\n",
        "        x @ 1..=5 =>\n",
        "        Some(x @ 1..=5) =>\n",
        "        S { f: x } =>\n",
        "        S { x } =>\n",
        "        S { x, .. } =>\n",
        "        Foo::Bar { x: 1, y: x } =>\n",
        "        Or(x)\n            if x == 3 =>\n",
    ] {
        let opening = format!("    match y {{\n{pattern}");
        let findings = findings_wrapped(
            &opening,
            "    }\n",
            "            if x > 101 { true } else { false }",
            "            if x > 100 { true } else { false }",
            AT_NEW_THRESHOLD,
        )?;
        let predicate = family(&findings, "predicate")?;
        assert_eq!(
            predicate.class,
            ExposureClass::InfectionUnknown,
            "{pattern:?} {predicate:?}"
        );
    }
    // Control: `x` only used in an earlier arm's result keeps the credit.
    let control = findings_wrapped(
        "    match y {\n        A => x_not_bound(),\n        B =>\n",
        "    }\n",
        "            if x > 101 { true } else { false }",
        "            if x > 100 { true } else { false }",
        AT_NEW_THRESHOLD,
    )?;
    let predicate = family(&control, "predicate")?;
    assert_ne!(
        predicate.class,
        ExposureClass::InfectionUnknown,
        "{predicate:?}"
    );
    Ok(())
}

#[test]
fn a_bare_arm_after_a_nontrivial_earlier_result_still_binds_the_name() -> Result<(), String> {
    // #9197: `x =>` re-binds `x` however the previous arm's result is spelled.
    for result in [
        "a + 1",
        "-1",
        "f(a)?",
        "1_u8..2",
        "if a { 1 } else { 2 }",
        "match z { Z => 1, _ => 2 }",
    ] {
        let opening = format!("    match y {{\n        0 => {result},\n        x =>\n");
        let findings = findings_wrapped(
            &opening,
            "    }\n",
            "            if x > 101 { true } else { false }",
            "            if x > 100 { true } else { false }",
            AT_NEW_THRESHOLD,
        )?;
        let predicate = family(&findings, "predicate")?;
        assert_eq!(
            predicate.class,
            ExposureClass::InfectionUnknown,
            "{result:?} {predicate:?}"
        );
    }
    // Control: the same shape binding `z`, not `x`, keeps the credit.
    let control = findings_wrapped(
        "    match y {\n        0 => a + 1,\n        z =>\n",
        "    }\n",
        "            if x > 101 { true } else { false }",
        "            if x > 100 { true } else { false }",
        AT_NEW_THRESHOLD,
    )?;
    let predicate = family(&control, "predicate")?;
    assert_ne!(
        predicate.class,
        ExposureClass::InfectionUnknown,
        "{predicate:?}"
    );
    Ok(())
}

const RIVAL_MOD: &str =
    "mod rival {\n    pub fn thr(x: i32) -> bool {\n        x > 0\n    }\n}\n\n";
const FAR_ONLY: &str = "#[test]\nfn low() {\n    assert!(!thr(50));\n}\n\n#[test]\nfn high() {\n    assert!(thr(500));\n}\n";

#[test]
fn a_qualified_rival_call_is_not_a_boundary_input() -> Result<(), String> {
    // #9218: the owner is called only with far inputs; `rival::thr(101)` is
    // another function, so it must not supply the boundary-equal input.
    let rival = findings(
        NEW,
        OLD,
        &format!(
            "use thr::thr;\n\n{RIVAL_MOD}{FAR_ONLY}\n#[test]\nfn other() {{\n    assert!(!rival::thr(101));\n}}\n"
        ),
    )?;
    assert_identity_unresolved(&rival)?;
    let owner = family(&rival, "return_value")?;
    assert_ne!(owner.class, ExposureClass::Exposed, "{owner:?}");
    // The same holds when the rival module is not defined in the test file.
    let foreign = findings(
        NEW,
        OLD,
        &format!(
            "use thr::thr;\n\n{FAR_ONLY}\n#[test]\nfn other() {{\n    assert!(!other_dep::thr(101));\n}}\n"
        ),
    )?;
    assert_identity_unresolved(&foreign)?;
    let owner = family(&foreign, "return_value")?;
    assert_ne!(owner.class, ExposureClass::Exposed, "{owner:?}");
    // Positive control: the plain owner call at the boundary still clears it.
    let plain = findings(
        NEW,
        OLD,
        &format!(
            "use thr::thr;\n\n{RIVAL_MOD}{FAR_ONLY}\n#[test]\nfn at() {{\n    assert!(!thr(101));\n}}\n"
        ),
    )?;
    assert_gap_named(&plain, false)?;
    Ok(())
}

#[test]
fn an_integration_test_crate_relative_rival_import_is_not_a_boundary_input() -> Result<(), String> {
    // #10046: in an integration test `crate::` names the test crate, so
    // `use crate::rival::thr` binds the test's own rival, never the owner.
    let rival = findings(
        NEW,
        OLD,
        &format!(
            "use crate::rival::thr;\n\n{RIVAL_MOD}{FAR_ONLY}\n#[test]\nfn other() {{\n    assert!(!thr(101));\n}}\n"
        ),
    )?;
    let owner = family(&rival, "return_value")?;
    assert_ne!(owner.class, ExposureClass::Exposed, "{owner:?}");
    Ok(())
}

#[test]
fn a_crate_qualified_owner_call_is_still_a_boundary_input() -> Result<(), String> {
    // #9218: a qualification that resolves to the owner's own module keeps
    // supplying its input (`thr::thr` names the owner crate's root `thr`).
    let findings = findings(
        NEW,
        OLD,
        &format!("{FAR_ONLY_QUALIFIED}\n#[test]\nfn at() {{\n    assert!(!thr::thr(101));\n}}\n"),
    )?;
    assert_gap_named(&findings, false)?;
    Ok(())
}

const FAR_ONLY_QUALIFIED: &str = "#[test]\nfn low() {\n    assert!(!thr::thr(50));\n}\n\n#[test]\nfn high() {\n    assert!(thr::thr(500));\n}\n";

#[test]
fn an_import_bound_owner_crate_path_is_still_a_boundary_input() -> Result<(), String> {
    // #9218: `use thr as t; t::thr(101)` is the owner through a renamed
    // import of its crate, so it keeps clearing the gap; the same spelling
    // of an unbound module keeps it.
    let bound = findings(
        NEW,
        OLD,
        &format!(
            "use thr as t;\n\n{FAR_ONLY_QUALIFIED}\n#[test]\nfn at() {{\n    assert!(!t::thr(101));\n}}\n"
        ),
    )?;
    assert_gap_named(&bound, false)?;
    let unbound = findings(
        NEW,
        OLD,
        &format!("{FAR_ONLY_QUALIFIED}\n#[test]\nfn at() {{\n    assert!(!t::thr(101));\n}}\n"),
    )?;
    assert_identity_unresolved(&unbound)?;
    Ok(())
}

/// [`findings`] for an owner `thr` that lives in `src/internal.rs`, with
/// `lib_rs` as the crate root (beside a path dependency `other_dep` that
/// also defines a `thr`).
fn findings_in_internal(
    lib_rs: &str,
    extra: &[(&str, &str)],
    new: &str,
    old: &str,
    test: &str,
) -> Result<Vec<Finding>, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let repo = TempRepo {
        root: std::env::temp_dir().join(format!(
            "ripr-returned-comparison-internal-{}-{sequence}",
            std::process::id()
        )),
    };
    let root = &repo.root;
    for dir in ["src", "tests", "other_dep/src"] {
        std::fs::create_dir_all(root.join(dir)).map_err(|error| format!("{dir}: {error}"))?;
    }
    let write = |path: &str, text: &str| {
        std::fs::write(root.join(path), text).map_err(|error| format!("write {path}: {error}"))
    };
    write(
        "Cargo.toml",
        "[package]\nname = \"thr\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[dependencies]\nother_dep = { path = \"other_dep\" }\n\n[workspace]\n",
    )?;
    write(
        "other_dep/Cargo.toml",
        "[package]\nname = \"other_dep\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
    )?;
    write(
        "other_dep/src/lib.rs",
        "pub fn thr(x: i32) -> bool {\n    x > 0\n}\n\npub fn other() {}\n",
    )?;
    write("src/lib.rs", lib_rs)?;
    for (path, text) in extra {
        write(path, text)?;
    }
    write(
        "src/internal.rs",
        &format!("pub fn thr(x: i32) -> bool {{\n{new}\n}}\n"),
    )?;
    write("tests/it.rs", test)?;
    let diff = format!(
        "diff --git a/src/internal.rs b/src/internal.rs\nindex 0000000..1111111 100644\n--- a/src/internal.rs\n+++ b/src/internal.rs\n@@ -1,3 +1,3 @@\n pub fn thr(x: i32) -> bool {{\n-{old}\n+{new}\n }}\n"
    );
    write("diff.patch", &diff)?;
    let output = check_workspace(CheckInput {
        root: root.clone(),
        base: None,
        diff_file: Some(root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })
    .map_err(|error| format!("check failed: {error}"))?;
    Ok(output
        .findings
        .into_iter()
        .filter(|finding| finding.probe.location.line == 2)
        .collect())
}

const INTERNAL_FAR_ONLY: &str = "#[test]\nfn low() {\n    assert!(!thr::internal::thr(50));\n}\n\n#[test]\nfn high() {\n    assert!(thr::internal::thr(500));\n}\n";

fn reexport_case(lib_rs: &str) -> Result<Vec<Finding>, String> {
    reexport_case_with(lib_rs, &[])
}

fn reexport_case_with(lib_rs: &str, extra: &[(&str, &str)]) -> Result<Vec<Finding>, String> {
    findings_in_internal(
        lib_rs,
        extra,
        NEW,
        OLD,
        &format!("{INTERNAL_FAR_ONLY}\n#[test]\nfn at() {{\n    assert!(!thr::thr(101));\n}}\n"),
    )
}

#[test]
fn a_genuine_reexport_of_the_owner_still_supplies_the_boundary_input() -> Result<(), String> {
    // #9218: `pub use internal::thr;` makes `thr::thr(101)` the owner.
    for lib_rs in [
        "pub mod internal;\npub use internal::thr;\n",
        "pub mod internal;\npub use internal::{thr, helper};\n",
        "pub mod internal;\npub use crate::internal::*;\n",
    ] {
        let found = reexport_case(lib_rs)?;
        assert_gap_named(&found, false).map_err(|error| format!("{lib_rs:?}: {error}"))?;
    }
    Ok(())
}

#[test]
fn a_dependency_export_of_a_same_named_function_is_not_the_owner() -> Result<(), String> {
    // #9218: the root exports `other_dep`'s `thr`, so `thr::thr(101)` is not
    // the owner whether the export is named, grouped, glob or renamed.
    for lib_rs in [
        "pub mod internal;\npub use other_dep::thr;\n",
        "pub mod internal;\npub use other_dep::{thr, other};\n",
        "pub mod internal;\npub use other_dep::*;\n",
        "pub mod internal;\npub use internal::thr as renamed;\npub use other_dep::thr;\n",
    ] {
        let found = reexport_case(lib_rs)?;
        assert_identity_unresolved(&found).map_err(|error| format!("{lib_rs:?}: {error}"))?;
        let owner = family(&found, "return_value")?;
        assert_ne!(owner.class, ExposureClass::Exposed, "{lib_rs:?} {owner:?}");
    }
    Ok(())
}

#[test]
fn a_reexport_outside_the_crate_roots_top_level_is_not_a_root_export() -> Result<(), String> {
    // #9218: the dependency's `thr` is what the root exports.
    let cases: Vec<(&str, Vec<(&str, &str)>)> = vec![
        // A glob of the owner's module inside a nested `mod tests`.
        (
            "pub mod internal;\npub use other_dep::thr;\n#[cfg(test)]\nmod tests {\n    pub use crate::internal::*;\n}\n",
            vec![],
        ),
        // A named import of the owner inside an unrelated nested module.
        (
            "pub mod internal;\npub use other_dep::thr;\nmod unrelated {\n    pub use crate::internal::thr;\n}\n",
            vec![],
        ),
        // The binary root imports the owner's module.
        (
            "pub mod internal;\npub use other_dep::thr;\n",
            vec![(
                "src/main.rs",
                "mod internal;\nuse internal::thr;\nfn main() {\n    let _ = thr(1);\n}\n",
            )],
        ),
        // `crate::thr` in a binary-root test is the binary's, not the lib's.
        (
            "pub mod internal;\npub use internal::thr;\n",
            vec![(
                "src/main.rs",
                "use other_dep::thr;\n#[cfg(test)]\nmod t {\n    #[test]\n    fn at() {\n        assert!(!crate::thr(101));\n    }\n}\nfn main() {\n    let _ = thr(1);\n}\n",
            )],
        ),
        // An explicit dependency export beats the owner's glob.
        (
            "pub mod internal;\npub use crate::internal::*;\npub use other_dep::thr;\n",
            vec![],
        ),
        // A dependency glob beside an owner glob is ambiguous.
        (
            "pub mod internal;\npub use crate::internal::*;\npub use other_dep::*;\n",
            vec![],
        ),
        // A leading `::` names an extern crate, never the local module.
        ("pub mod internal;\npub use ::internal::thr;\n", vec![]),
        // Another item renamed to `thr`.
        (
            "pub mod internal;\npub use other_dep::other as thr;\n",
            vec![],
        ),
        // A private import is no export.
        ("pub mod internal;\nuse internal::thr;\n", vec![]),
    ];
    for (lib_rs, extra) in cases {
        let found = reexport_case_with(lib_rs, &extra)?;
        let owner = family(&found, "return_value")?;
        // Refused identity withholds the boundary, including ambiguous roots.
        assert_gap_named(&found, false)?;
        if extra.is_empty() {
            assert_eq!(owner.class, ExposureClass::InfectionUnknown, "{owner:?}");
        }
        assert_ne!(owner.class, ExposureClass::Exposed, "{lib_rs:?} {owner:?}");
    }
    Ok(())
}

#[test]
fn an_explicit_owner_export_beats_a_dependency_glob() -> Result<(), String> {
    // #9218 control: the explicit named export wins over the glob.
    for lib_rs in [
        "pub mod internal;\npub use other_dep::*;\npub use internal::thr;\n",
        "pub mod internal;\npub use internal::{helper, thr};\npub use other_dep::*;\n",
    ] {
        let found = reexport_case(lib_rs)?;
        assert_gap_named(&found, false).map_err(|error| format!("{lib_rs:?}: {error}"))?;
    }
    Ok(())
}

const IDENTITY_FAR: &str = "mod owner_tests {\nuse thr::thr;\n#[test]\nfn low() { assert!(!thr(50)); }\n#[test]\nfn high() { assert!(thr(500)); }\n}\n";

fn assert_identity_unresolved(findings: &[Finding]) -> Result<(), String> {
    let owner = family(findings, "return_value")?;
    assert_eq!(owner.class, ExposureClass::InfectionUnknown, "{owner:?}");
    assert_gap_named(findings, false)?;
    assert!(
        !owner
            .activation
            .observed_values
            .iter()
            .any(|value| value.value == "x == 101"),
        "{owner:?}"
    );
    assert!(
        owner.ripr.infect.summary.contains("call identity"),
        "{owner:?}"
    );
    Ok(())
}

#[test]
fn bare_import_call_values_require_the_owner_identity() -> Result<(), String> {
    for (import, assertion, expected_owner) in [
        ("thr::thr", "!thr(101)", true),
        ("rival::thr", "thr(101)", false),
    ] {
        let results = findings(
            NEW,
            OLD,
            &format!(
                "use {import};\n{RIVAL_MOD}{IDENTITY_FAR}\n#[test]\nfn at() {{\n    assert!({assertion});\n}}\n"
            ),
        )?;
        if expected_owner {
            assert_boundary_credited(&results)?;
        } else {
            assert_identity_unresolved(&results)?;
        }
    }
    Ok(())
}

#[test]
fn workspace_sibling_call_values_require_the_owner_identity() -> Result<(), String> {
    let extra = [
        (
            "Cargo.toml",
            "[package]\nname = \"thr\"\nversion = \"0.0.0\"\nedition = \"2024\"\n[workspace]\nmembers = [\"sibling\"]\n[dependencies]\nsibling = { path = \"sibling\" }\n",
        ),
        (
            "sibling/Cargo.toml",
            "[package]\nname = \"sibling\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
        ),
        (
            "sibling/src/lib.rs",
            "pub fn thr(x: i32) -> bool { x > 0 }\n",
        ),
    ];
    for (import, assertion, expected_owner) in [
        ("thr::thr", "!thr(101)", true),
        ("sibling::thr", "thr(101)", false),
    ] {
        let results = findings_after_with(
            "",
            NEW,
            OLD,
            &format!(
                "use {import};\n{IDENTITY_FAR}\n#[test]\nfn at() {{\n    assert!({assertion});\n}}\n"
            ),
            &extra,
        )?;
        if expected_owner {
            assert_boundary_credited(&results)?;
        } else {
            assert_identity_unresolved(&results)?;
        }
    }
    Ok(())
}

#[test]
fn computed_call_values_use_the_same_owner_identity() -> Result<(), String> {
    for (import, assertion, expected_owner) in [
        ("thr::thr", "!thr(base + 1)", true),
        ("rival::thr", "thr(base + 1)", false),
    ] {
        let results = findings(
            NEW,
            OLD,
            &format!(
                "use {import};\n{RIVAL_MOD}{IDENTITY_FAR}\n#[test]\nfn at() {{\n    let base = 100;\n    assert!({assertion});\n}}\n"
            ),
        )?;
        let owner = family(&results, "return_value")?;
        assert_gap_named(&results, false)?;
        if expected_owner {
            // On current main the literal `base = 100` folds `base + 1` to the
            // exact boundary row, so an admitted owner call is credited rather
            // than left computed-unknown; a rival call must stay unresolved.
            assert_ne!(owner.class, ExposureClass::InfectionUnknown, "{owner:?}");
            assert!(
                owner
                    .activation
                    .observed_values
                    .iter()
                    .any(|value| value.value == "x == 101"),
                "{owner:?}"
            );
        } else {
            assert_eq!(owner.class, ExposureClass::InfectionUnknown, "{owner:?}");
            assert_identity_unresolved(&results)?;
            assert!(
                !owner.ripr.infect.summary.contains("computed argument"),
                "{owner:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn workspace_sibling_local_calls_require_the_owner_identity() -> Result<(), String> {
    for (call, expected_owner) in [("owner_dep::thr(101)", true), ("thr(101)", false)] {
        let sibling = format!(
            "pub fn thr(x: i32) -> bool {{ x > 0 }}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn at() {{ assert!({neg}{call}); }}\n}}\n",
            neg = if expected_owner { "!" } else { "" }
        );
        let extra = [
            (
                "Cargo.toml",
                "[package]\nname = \"thr\"\nversion = \"0.0.0\"\nedition = \"2024\"\n[workspace]\nmembers = [\"sibling\"]\n",
            ),
            (
                "sibling/Cargo.toml",
                "[package]\nname = \"sibling\"\nversion = \"0.0.0\"\nedition = \"2024\"\n[dependencies]\nowner_dep = { package = \"thr\", path = \"..\" }\n",
            ),
            ("sibling/src/lib.rs", sibling.as_str()),
        ];
        let results =
            findings_after_with("", NEW, OLD, &format!("use thr::thr;\n{FAR_ONLY}"), &extra)?;
        if expected_owner {
            assert_boundary_credited(&results)?;
        } else {
            assert_identity_unresolved(&results)?;
        }
    }
    Ok(())
}

fn assert_boundary_credited(findings: &[Finding]) -> Result<(), String> {
    let owner = family(findings, "return_value")?;
    assert_gap_named(findings, false)?;
    assert_eq!(owner.ripr.infect.state.as_str(), "yes", "{owner:?}");
    assert!(
        owner
            .activation
            .observed_values
            .iter()
            .any(|value| value.value == "x == 101"),
        "{owner:?}"
    );
    Ok(())
}

#[test]
fn computed_associated_and_method_calls_do_not_name_the_free_owner() -> Result<(), String> {
    for call in ["StaticRival::thr(base + 1)", "MethodRival.thr(base + 1)"] {
        let results = findings(
            NEW,
            OLD,
            &format!(
                "use thr as owner_crate;\nstruct StaticRival;\nimpl StaticRival {{ fn thr(x: i32) -> bool {{ x > 0 }} }}\nstruct MethodRival;\nimpl MethodRival {{ fn thr(&self, x: i32) -> bool {{ x > 0 }} }}\n{IDENTITY_FAR}\n#[test]\nfn at() {{\n    assert!(!owner_crate::thr(50));\n    let base = 100;\n    assert!({call});\n}}\n"
            ),
        )?;
        assert_gap_named(&results, true)?;
        let owner = family(&results, "return_value")?;
        assert_ne!(owner.class, ExposureClass::InfectionUnknown, "{owner:?}");
    }
    Ok(())
}

#[test]
fn returned_matches_keep_their_existing_infection_reading() -> Result<(), String> {
    for name in [
        "field_match_macro_option_shadow",
        "field_match_raw_option_shadow",
        "field_match_unexecuted_assertion",
        "human_full_shared_parse_port",
    ] {
        let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures")
            .join(name);
        let output = check_workspace(CheckInput {
            root: fixture.join("input"),
            diff_file: Some(fixture.join("diff.patch")),
            mode: Mode::Fast,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })
        .map_err(|error| format!("{name}: {error}"))?;
        let returned = output
            .findings
            .iter()
            .filter(|finding| finding.probe.family.as_str() == "return_value")
            .collect::<Vec<_>>();
        assert!(
            !returned.is_empty(),
            "{name}: missing return-value subjects"
        );
        for owner in returned {
            assert_ne!(
                owner.class,
                ExposureClass::InfectionUnknown,
                "{name}: {owner:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn nested_use_groups_keep_the_owner_leaf() -> Result<(), String> {
    for lib_rs in [
        "pub mod internal;\npub use {internal::{thr}};\n",
        "pub mod internal;\npub use crate::{internal::{thr}};\n",
        "pub mod internal;\npub use self::{internal::{thr}};\n",
        "pub mod internal;\npub use {internal::{thr}, ::other_dep::other};\n",
        "pub mod internal;\npub use {other_dep::{*}, internal::{thr}};\n",
    ] {
        let found = reexport_case(lib_rs)?;
        assert_gap_named(&found, false).map_err(|error| format!("{lib_rs:?}: {error}"))?;
        let owner = family(&found, "return_value")?;
        assert!(
            owner
                .activation
                .observed_values
                .iter()
                .any(|value| value.value == "x == 101"),
            "{lib_rs:?}: {owner:?}"
        );
    }
    Ok(())
}

#[test]
fn local_callable_bindings_cannot_supply_imported_owner_inputs() -> Result<(), String> {
    for (body, credited) in [
        ("assert!(!thr(101));", true),
        (
            "let thr: fn(i32) -> bool = |x| x > 0;\nassert!(thr(101));",
            false,
        ),
        ("let thr = |x: i32| x > 0;\nassert!(thr(101));", false),
        ("let r#thr = |x: i32| x > 0;\nassert!(thr(101));", false),
        (
            "let thr: fn(i32) -> bool;\nthr = |x| x > 0;\nassert!(thr(101));",
            false,
        ),
        ("for thr in [|x: i32| x > 0] { assert!(thr(101)); }", false),
        (
            "let picked: fn(i32) -> bool = |x| x > 0;\nmatch Some(picked) { Some(thr) => assert!(thr(101)), None => () }",
            false,
        ),
        (
            "let check = |thr: fn(i32) -> bool| { assert!(thr(101)); };\ncheck(|x| x > 0);",
            false,
        ),
        (
            "let thr = |x: i32| x > 0;\nlet base = 100;\nassert!(thr(base + 1));",
            false,
        ),
        (
            "assert!(!thr(101));\nlet thr = |x: i32| x > 0;\nassert!(thr(50));",
            true,
        ),
    ] {
        let results = findings(
            NEW,
            OLD,
            &format!("use thr::thr;\n{IDENTITY_FAR}\n#[test]\nfn at() {{\n{body}\n}}\n"),
        )?;
        if credited {
            assert_boundary_credited(&results)?;
        } else {
            assert_identity_unresolved(&results)?;
        }
    }
    // A value binding does not shadow the module-qualified crate name.
    let qualified = findings(
        NEW,
        OLD,
        &format!(
            "{IDENTITY_FAR}\n#[test]\nfn at() {{\nlet thr = |x: i32| x > 0;\nassert!(!thr::thr(101));\nassert!(thr(50));\n}}\n"
        ),
    )?;
    assert_boundary_credited(&qualified)?;
    Ok(())
}

#[test]
fn nested_use_groups_preserve_dependency_and_rename_refusals() -> Result<(), String> {
    for lib_rs in [
        "pub mod internal;\npub use {internal::{*}, other_dep::{*}};\n",
        "pub mod internal;\npub use {internal::{*}, other_dep::{thr}};\n",
        "pub mod internal;\npub use {internal::{*}, other_dep::{thr as\nthr}};\n",
        "pub mod internal;\npub use {internal::{thr as\nrenamed}, other_dep::{thr}};\n",
        "pub mod internal;\npub use ::{internal::{thr}};\n",
        "pub mod internal;\npub use internal::{thr as _};\n",
    ] {
        let found = reexport_case(lib_rs)?;
        assert_gap_named(&found, false).map_err(|error| format!("{lib_rs:?}: {error}"))?;
        let owner = family(&found, "return_value")?;
        assert_eq!(
            owner.class,
            ExposureClass::InfectionUnknown,
            "{lib_rs:?}: {owner:?}"
        );
        assert_ne!(owner.class, ExposureClass::Exposed);
        assert!(
            !owner
                .activation
                .observed_values
                .iter()
                .any(|value| value.value == "x == 101"),
            "{lib_rs:?}: {owner:?}"
        );
    }
    Ok(())
}

#[test]
fn nested_use_groups_preserve_cfg_refusals() -> Result<(), String> {
    for gate in ["#[cfg(any())]", "#[cfg_attr(all(), cfg(any()))]"] {
        let lib_rs = format!(
            "pub mod internal;\n{gate}\npub use crate::{{internal::{{thr}}}};\npub use other_dep::*;\n"
        );
        let found = reexport_case(&lib_rs)?;
        assert_gap_named(&found, false).map_err(|error| format!("{lib_rs:?}: {error}"))?;
        let owner = family(&found, "return_value")?;
        assert_eq!(
            owner.class,
            ExposureClass::InfectionUnknown,
            "{lib_rs:?}: {owner:?}"
        );
        assert_ne!(owner.class, ExposureClass::Exposed);
        assert!(
            !owner
                .activation
                .observed_values
                .iter()
                .any(|value| value.value == "x == 101"),
            "{lib_rs:?}: {owner:?}"
        );
    }
    Ok(())
}

/// An inline `#[cfg(test)] mod tests { use super::*; .. }` in the owner's own
/// file still supplies the bare-call boundary input: the identity check
/// resolves the glob import of the file's root, not only integration-test
/// imports (#10046).
#[test]
fn an_inline_unit_test_bare_call_is_still_a_boundary_input() -> Result<(), String> {
    let lib = format!(
        "pub fn thr(x: i32) -> bool {{\n{NEW}\n}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn at() {{\n        assert!(!thr(101));\n    }}\n}}\n"
    );
    let results = findings_with_files(
        "x: i32",
        "",
        "",
        NEW,
        OLD,
        "",
        &[("src/lib.rs", lib.as_str())],
    )?;
    assert_boundary_credited(&results)
}

/// A package whose `#[path]` remap leaves no placeable owner identity cannot
/// settle any bare call of the owner's name. The decline must read
/// `infection_unknown`, never a named missing discriminator, whichever
/// inputs the unplaceable calls pass (#10046).
fn remapped_package_case(test: &str) -> Result<Vec<Finding>, String> {
    let lib = format!(
        "pub fn thr(x: i32) -> bool {{\n{NEW}\n}}\n\n#[path = \"generated.rs\"]\nmod generated;\n"
    );
    findings_with_files(
        "x: i32",
        "",
        "",
        NEW,
        OLD,
        test,
        &[
            ("src/lib.rs", lib.as_str()),
            ("src/generated.rs", "pub fn unrelated() {}\n"),
        ],
    )
}

#[test]
fn a_bare_call_with_no_placeable_owner_identity_reads_infection_unknown() -> Result<(), String> {
    // Far-only and boundary-hitting inputs alike: no row is trusted, so
    // neither a named gap nor a credit may be issued.
    for test in [FAR_INPUTS, INTERMEDIATE_INPUT, AT_NEW_THRESHOLD] {
        let results = remapped_package_case(test)?;
        assert_identity_unresolved(&results)?;
    }
    Ok(())
}

#[test]
fn computed_local_boundary_and_unseen_input_delegate_unknown() -> Result<(), String> {
    let findings = findings_after(
        "    let threshold = x + 1;\n",
        "    x >= threshold",
        "    x > threshold",
        "use thr::thr;\n#[test]\nfn t() { let v = std::env::var(\"X\").unwrap().len() as i32; assert_eq!(thr(v), true); }\n",
    )?;
    let predicate = family(&findings, "predicate")?;
    assert_eq!(
        predicate.ripr.infect.state,
        StageState::Unknown,
        "{predicate:?}"
    );
    let returned = family(&findings, "return_value")?;
    assert_eq!(
        returned.ripr.infect.state,
        StageState::Unknown,
        "{returned:?}"
    );
    Ok(())
}

#[test]
fn compound_return_masks_are_not_exposed() -> Result<(), String> {
    let cases = [
        (
            "label: &str, on: bool",
            "label == \"alpha\" && on",
            "label == \"beta\" && on",
            "assert_eq!(thr(\"alpha\", false), false);\nassert_eq!(thr(\"beta\", false), false);",
        ),
        (
            "label: &str, on: bool",
            "on && label == \"alpha\"",
            "on && label == \"beta\"",
            "assert_eq!(thr(\"alpha\", false), false);\nassert_eq!(thr(\"beta\", false), false);",
        ),
        (
            "label: &str, on: bool",
            "label == \"alpha\" || on",
            "label == \"beta\" || on",
            "assert_eq!(thr(\"alpha\", true), true);\nassert_eq!(thr(\"beta\", true), true);",
        ),
        (
            "label: &str, on: bool",
            "on || label == \"alpha\"",
            "on || label == \"beta\"",
            "assert_eq!(thr(\"alpha\", true), true);\nassert_eq!(thr(\"beta\", true), true);",
        ),
        (
            "x: i32, on: bool",
            "x > 5 && on",
            "x >= 5 && on",
            "assert_eq!(thr(5, false), false);",
        ),
        (
            "x: i32, on: bool",
            "on && x > 5",
            "on && x >= 5",
            "assert_eq!(thr(5, false), false);",
        ),
        (
            "x: i32, on: bool",
            "x > 5 || on",
            "x >= 5 || on",
            "assert_eq!(thr(5, true), true);",
        ),
        (
            "x: i32, on: bool",
            "on || x > 5",
            "on || x >= 5",
            "assert_eq!(thr(5, true), true);",
        ),
    ];
    for (parameters, old, new, body) in cases {
        let test = format!("use thr::thr;\n#[test]\nfn t() {{\n{body}\n}}\n");
        let findings = findings_with_parameter(
            parameters,
            "",
            "",
            &format!("    {new}"),
            &format!("    {old}"),
            &test,
        )?;
        let predicate = family(&findings, "predicate")?;
        let returned = family(&findings, "return_value")?;
        assert_ne!(
            predicate.class,
            ExposureClass::Exposed,
            "{new}: {predicate:?}"
        );
        assert_ne!(
            returned.class,
            ExposureClass::Exposed,
            "{new}: {returned:?}"
        );
    }
    Ok(())
}

#[test]
fn compound_return_unmasked_boundary_keeps_the_baseline_reading() -> Result<(), String> {
    let cases = [
        (
            "x > 5 && on",
            "x >= 5 && on",
            "assert_eq!(thr(5, true), true);",
            ExposureClass::Exposed,
        ),
        (
            "x > 5 || on",
            "x >= 5 || on",
            "assert_eq!(thr(5, false), true);",
            ExposureClass::WeaklyExposed,
        ),
        (
            "x > 5 && on",
            "x >= 5 && on",
            "assert_eq!(thr(5, false), false);\nassert_eq!(thr(5, true), true);",
            ExposureClass::Exposed,
        ),
    ];
    for (old, new, body, expected) in cases {
        let test = format!("use thr::thr;\n#[test]\nfn t() {{\n{body}\n}}\n");
        let findings = findings_with_parameter(
            "x: i32, on: bool",
            "",
            "",
            &format!("    {new}"),
            &format!("    {old}"),
            &test,
        )?;
        let predicate = family(&findings, "predicate")?;
        let returned = family(&findings, "return_value")?;
        assert_eq!(
            predicate.class,
            ExposureClass::PropagationUnknown,
            "{new}: {predicate:?}"
        );
        assert_eq!(returned.class, expected, "{new}: {returned:?}");
    }
    Ok(())
}

#[test]
fn compound_string_return_pairs_the_reachable_qualified_call() -> Result<(), String> {
    let findings = findings_with_parameter(
        "label: &str, on: bool",
        "",
        "",
        r#"    label == "beta" && on"#,
        r#"    label == "alpha" && on"#,
        r#"#[test]
fn t() {
    assert_eq!(thr::thr("beta", false), false);
    assert_eq!(thr::thr("beta", true), true);
}
"#,
    )?;
    let returned = family(&findings, "return_value")?;
    assert_eq!(returned.class, ExposureClass::Exposed, "{returned:?}");
    Ok(())
}

#[test]
fn bare_boolean_pin_pairs_only_the_reachable_comparison() -> Result<(), String> {
    for (assertion, expected) in [
        ("assert!(thr(5, true));", ExposureClass::Exposed),
        (
            "let v = thr(5, true);\nassert_eq!(v, true);",
            ExposureClass::Exposed,
        ),
        (
            "assert!(!thr(5, false));",
            ExposureClass::PropagationUnknown,
        ),
    ] {
        let test = format!("use thr::thr;\n#[test]\nfn t() {{\n{assertion}\n}}\n");
        let findings = findings_with_parameter(
            "x: i32, on: bool",
            "",
            "",
            "    x >= 5 && on",
            "    x > 5 && on",
            &test,
        )?;
        let returned = family(&findings, "return_value")?;
        assert_eq!(returned.class, expected, "{returned:?}");
    }
    Ok(())
}

#[test]
fn masked_boundary_is_not_rescued_by_an_unmasked_non_boundary_call() -> Result<(), String> {
    let test = "use thr::thr;\n#[test]\nfn t() {\nassert_eq!(thr(5, false), false);\nassert_eq!(thr(9, true), true);\n}\n";
    let findings = findings_with_parameter(
        "x: i32, on: bool",
        "",
        "",
        "    x >= 5 && on",
        "    x > 5 && on",
        test,
    )?;
    let predicate = family(&findings, "predicate")?;
    let returned = family(&findings, "return_value")?;
    assert_ne!(predicate.class, ExposureClass::Exposed, "{predicate:?}");
    assert_ne!(returned.class, ExposureClass::Exposed, "{returned:?}");
    Ok(())
}

#[test]
fn compound_return_with_unknown_gate_does_not_claim_propagation() -> Result<(), String> {
    let test = "use thr::thr;\n#[test]\nfn t() {\nlet on = std::hint::black_box(false);\nassert_eq!(thr(5, on), false);\n}\n";
    let findings = findings_with_parameter(
        "x: i32, on: bool",
        "",
        "",
        "    x >= 5 && on",
        "    x > 5 && on",
        test,
    )?;
    let predicate = family(&findings, "predicate")?;
    let returned = family(&findings, "return_value")?;
    assert_ne!(predicate.class, ExposureClass::Exposed, "{predicate:?}");
    assert_ne!(returned.class, ExposureClass::Exposed, "{returned:?}");
    assert_ne!(
        returned.ripr.propagate.state,
        StageState::Yes,
        "{returned:?}"
    );
    Ok(())
}

#[test]
fn unobserved_discriminating_call_does_not_borrow_another_calls_oracle() -> Result<(), String> {
    let test = "use thr::thr;\n#[test]\nfn t() {\nlet _ = thr(5, true);\nassert_eq!(thr(9, true), true);\n}\n";
    let findings = findings_with_parameter(
        "x: i32, on: bool",
        "",
        "",
        "    x >= 5 && on",
        "    x > 5 && on",
        test,
    )?;
    let predicate = family(&findings, "predicate")?;
    let returned = family(&findings, "return_value")?;
    assert_ne!(predicate.class, ExposureClass::Exposed, "{predicate:?}");
    assert_ne!(returned.class, ExposureClass::Exposed, "{returned:?}");
    Ok(())
}
