//! End-to-end witness for the RIPR-SPEC-0197 short-circuit tail
//! propagation edge (#8037).
//!
//! An admitted `||` chain that is the owner's whole body completes its
//! return-value witness, so a constant-row table that runs every operand
//! exposes the return-value probe. Whether a pinned run evaluates every
//! operand stays the owner pin's run check: with the same owner and diff, a
//! table or direct calls that never evaluate the changed operand keep the
//! probe below `exposed` (the #7970 shape) while its propagation stays
//! complete, so the refusal comes from observation, not from the edge.

use ripr::domain::StageState;
use ripr::{
    CheckInput, CheckOutput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace,
};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const WEEKEND_SOURCE: &str =
    "pub fn is_weekend(day: u8) -> bool {\n    day % 7 == 6 || day % 7 == 0\n}\n";
const WEEKEND_OLD: &str = "    day % 7 == 0 || day % 7 == 6";
const WEEKEND_TAIL: &str = "day % 7 == 6 || day % 7 == 0";

const EITHER_SOURCE: &str = "pub fn either(x: u8, y: u8) -> bool {\n    x == 0 || y == 1\n}\n";
const EITHER_OLD: &str = "    x == 0 || y == 0";
const EITHER_TAIL: &str = "x == 0 || y == 1";

fn table_test(crate_name: &str, call: &str, rows: &str, pattern: &str) -> String {
    format!(
        "use {crate_name}::*;\n\n#[test]\nfn table() {{\n    let cases = [{rows}];\n    for ({pattern}, want) in cases {{\n        assert_eq!({call}, want);\n    }}\n}}\n"
    )
}

fn direct_test(crate_name: &str, asserts: &[&str]) -> String {
    let body: String = asserts
        .iter()
        .map(|assert| format!("    {assert}\n"))
        .collect();
    format!("use {crate_name}::*;\n\n#[test]\nfn direct() {{\n{body}}}\n")
}

fn single_line_diff(source: &str, old_line: &str) -> String {
    let lines: Vec<&str> = source.lines().collect();
    let mut body = String::new();
    for (index, line) in lines.iter().enumerate() {
        if index == 1 {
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
            "ripr-short-circuit-or-tail-{}-{sequence}",
            std::process::id()
        ));
        std::fs::create_dir_all(root.join("src"))
            .map_err(|error| format!("create source directory failed: {error}"))?;
        std::fs::create_dir_all(root.join("tests"))
            .map_err(|error| format!("create test directory failed: {error}"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"short-circuit-or-tail\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|error| format!("write Cargo.toml failed: {error}"))?;
        std::fs::write(root.join("src/lib.rs"), source)
            .map_err(|error| format!("write source failed: {error}"))?;
        std::fs::write(root.join("tests/table.rs"), test_source)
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

/// The class and propagation state of the single current return-value
/// finding on line 2, after asserting the fixture produced it from the
/// changed tail.
fn return_value_class(
    source: &str,
    old_line: &str,
    tail: &str,
    test_source: &str,
) -> Result<(ExposureClass, StageState), String> {
    let repo = TempRepo::create(source, test_source, &single_line_diff(source, old_line))?;
    let output = repo.check()?;
    let mut matches = output.findings.iter().filter(|finding| {
        finding.probe.family == ProbeFamily::ReturnValue
            && finding.probe.location.line == 2
            && finding.probe.after.is_some()
    });
    let finding = matches
        .next()
        .ok_or_else(|| "missing return_value finding at line 2".to_string())?;
    if matches.next().is_some() {
        return Err("duplicate return_value findings at line 2".to_string());
    }
    if finding.probe.expression.trim() != tail {
        return Err(format!(
            "return_value finding is `{}`, not the changed tail",
            finding.probe.expression
        ));
    }
    Ok((finding.class.clone(), finding.ripr.propagate.state.clone()))
}

#[test]
fn an_or_tail_run_to_its_end_by_a_table_is_exposed() -> Result<(), String> {
    let test = table_test(
        "short_circuit_or_tail",
        "is_weekend(day)",
        "(0, true), (1, false), (5, false), (6, true), (13, true)",
        "day",
    );
    let (class, propagate) = return_value_class(WEEKEND_SOURCE, WEEKEND_OLD, WEEKEND_TAIL, &test)?;
    assert_eq!(class, ExposureClass::Exposed);
    assert_eq!(propagate, StageState::Yes);
    // The same owner and diff the refusals below use: `x == 1` lets the
    // changed `y == 1` run in every row.
    let test = table_test(
        "short_circuit_or_tail",
        "either(x, y)",
        "(1, 1, true), (1, 0, false)",
        "x, y",
    );
    let (class, _) = return_value_class(EITHER_SOURCE, EITHER_OLD, EITHER_TAIL, &test)?;
    assert_eq!(class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn an_or_tail_whose_changed_operand_never_runs_stays_below_exposed() -> Result<(), String> {
    // Every row has `x == 0`, so `||` returns before the changed `y == 1`
    // runs (#7970), though the rows hit its boundary values: the witness
    // completes, and the pin's run check refuses.
    let table = table_test(
        "short_circuit_or_tail",
        "either(x, y)",
        "(0, 1, true), (0, 0, true), (0, 2, true)",
        "x, y",
    );
    let direct = direct_test(
        "short_circuit_or_tail",
        &[
            "assert_eq!(either(0, 1), true);",
            "assert_eq!(either(0, 2), true);",
        ],
    );
    for test in [table, direct] {
        let (class, propagate) = return_value_class(EITHER_SOURCE, EITHER_OLD, EITHER_TAIL, &test)?;
        assert_ne!(class, ExposureClass::Exposed, "{test}");
        assert_eq!(propagate, StageState::Yes, "{test}");
    }
    Ok(())
}

// #8361 (`benchmarks/stub_quality/cases/D_unsafe_const`): the edit drops or
// adds one whole guard operand. On a pinned call whose literal argument
// leaves that operand at its chain's identity value (`true` for `&&`), both
// versions return the same value, so the pin cannot notice the edit.
const POW2_SOURCE: &str = "pub fn is_pow2(n: u32) -> bool {\n    n & (n - 1) == 0\n}\n";
const POW2_OLD: &str = "    n != 0 && n & (n - 1) == 0";
const POW2_TAIL: &str = "n & (n - 1) == 0";

const EVEN_SOURCE: &str = "pub fn is_even(n: u32) -> bool {\n    n != 0 && n % 2 == 0\n}\n";
const EVEN_OLD: &str = "    n % 2 == 0";
const EVEN_TAIL: &str = "n != 0 && n % 2 == 0";

// The same owner with the guard dropped. The substituted-call regression
// needs a deletion: an added guard is refused by the short-circuit run check
// before the agreement gate, so the helper case would pass without ever
// reading the derived call (#14194 review).
const EVEN_DROPPED_SOURCE: &str = "pub fn is_even(n: u32) -> bool {\n    n % 2 == 0\n}\n";
const EVEN_DROPPED_OLD: &str = "    n != 0 && n % 2 == 0";
const EVEN_DROPPED_TAIL: &str = "n % 2 == 0";

#[test]
fn a_dropped_guard_no_pinned_call_makes_decide_stays_below_exposed() -> Result<(), String> {
    let agreeing = direct_test(
        "short_circuit_or_tail",
        &["assert!(is_pow2(4));", "assert!(!is_pow2(6));"],
    );
    let (class, _) = return_value_class(POW2_SOURCE, POW2_OLD, POW2_TAIL, &agreeing)?;
    assert_ne!(class, ExposureClass::Exposed, "{agreeing}");
    let table = table_test(
        "short_circuit_or_tail",
        "is_pow2(n)",
        "(4, true), (6, false), (1, true)",
        "n",
    );
    let (class, _) = return_value_class(POW2_SOURCE, POW2_OLD, POW2_TAIL, &table)?;
    assert_ne!(class, ExposureClass::Exposed, "{table}");
    Ok(())
}

#[test]
fn a_dropped_guard_a_pinned_call_makes_decide_keeps_its_exposure() -> Result<(), String> {
    // `is_pow2(0)` is where the dropped `n != 0` was `false`: the old
    // version returned `false` there, so this pin tells the versions apart.
    for asserts in [
        &["assert!(is_pow2(0));"][..],
        &["assert!(is_pow2(4));", "assert!(is_pow2(0));"][..],
    ] {
        let test = direct_test("short_circuit_or_tail", asserts);
        let (class, _) = return_value_class(POW2_SOURCE, POW2_OLD, POW2_TAIL, &test)?;
        assert_eq!(class, ExposureClass::Exposed, "{test}");
    }
    // An argument ripr cannot read keeps today's reading: the agreement is
    // shown, never assumed.
    let unread = "use short_circuit_or_tail::*;\n\n#[test]\nfn direct() {\n    let n = 4;\n    assert!(is_pow2(n));\n}\n";
    let (class, _) = return_value_class(POW2_SOURCE, POW2_OLD, POW2_TAIL, unread)?;
    assert_eq!(class, ExposureClass::Exposed, "{unread}");
    Ok(())
}

/// A test-local `check` helper that compares two of its own `String`
/// parameters, so its assertion names no owner. The owner call reaches it
/// through the two `let` bindings, and the substitution reads the rendered
/// call from `actual`'s initializer rather than from the assertion text
/// (#14194 review: the substituted-pin path, not a direct assertion).
fn helper_test(call: &str, expected: &str) -> String {
    format!(
        "use short_circuit_or_tail::*;\n\nfn check(actual: String, expected: String) {{\n    assert_eq!(actual, expected);\n}}\n\n#[test]\nfn helper() {{\n    let actual = format!(\"{{}}\", {call});\n    let expected = String::from(\"{expected}\");\n    check(actual, expected);\n}}\n"
    )
}

#[test]
fn a_wrapper_pin_reaches_the_same_verdict_as_the_direct_pin() -> Result<(), String> {
    // #14194 review: the invariant is parity between the wrapper and direct
    // forms for the same owner edit, not the direct form alone. An agreeing
    // input must keep credit in every form, and a deciding input must
    // withhold it in every form. Before the derived-call-text repair the
    // wrapper forms silently kept credit in both, and the `helper` form is
    // the one whose assertion text names no owner at all, so it fails on the
    // old `walk_site = call_text.unwrap_or(assertion.text)` reading even
    // though the other three already found the call.
    let agreeing = [
        (
            "direct",
            direct_test(
                "short_circuit_or_tail",
                &["assert!(is_pow2(4));", "assert!(!is_pow2(6));"],
            ),
        ),
        (
            "indexed",
            direct_test(
                "short_circuit_or_tail",
                &[
                    "assert_eq!(vec![is_pow2(4)][0], true);",
                    "assert_eq!(vec![is_pow2(6)][0], false);",
                ],
            ),
        ),
        (
            "rendered",
            direct_test(
                "short_circuit_or_tail",
                &[
                    "assert_eq!(format!(\"{}\", is_pow2(4)), \"true\");",
                    "assert_eq!(format!(\"{}\", is_pow2(6)), \"false\");",
                ],
            ),
        ),
        ("helper", helper_test("is_pow2(4)", "true")),
    ];
    let deciding = [
        (
            "direct",
            direct_test("short_circuit_or_tail", &["assert!(is_pow2(0));"]),
        ),
        (
            "indexed",
            direct_test(
                "short_circuit_or_tail",
                &["assert_eq!(vec![is_pow2(0)][0], false);"],
            ),
        ),
        (
            "rendered",
            direct_test(
                "short_circuit_or_tail",
                &["assert_eq!(format!(\"{}\", is_pow2(0)), \"false\");"],
            ),
        ),
        ("helper", helper_test("is_pow2(0)", "false")),
    ];
    for (name, test) in agreeing {
        let (class, _) = return_value_class(POW2_SOURCE, POW2_OLD, POW2_TAIL, &test)
            .map_err(|error| format!("{name} agreeing: {error}"))?;
        assert_ne!(
            class,
            ExposureClass::Exposed,
            "{name} agreeing input must keep the agreement, not expose: {test}"
        );
    }
    for (name, test) in deciding {
        let (class, _) = return_value_class(POW2_SOURCE, POW2_OLD, POW2_TAIL, &test)
            .map_err(|error| format!("{name} deciding: {error}"))?;
        assert_eq!(
            class,
            ExposureClass::Exposed,
            "{name} deciding input must withhold credit: {test}"
        );
    }
    Ok(())
}

#[test]
fn the_substituted_rendered_call_withholds_exactly_like_the_direct_pin() -> Result<(), String> {
    // The shape the Reviewer named: the owner drops `n != 0` from
    // `n != 0 && n % 2 == 0`, and the pin reaches it through a borrowed
    // helper whose assertion names only its parameters
    // (`assert_eq!(actual, expected)`), so the assertion text holds no call.
    // A deletion, not an addition: an added guard is refused by the
    // short-circuit run check before the agreement gate, so the helper case
    // would pass without ever reading the derived call (#14194 review).
    for (name, test) in [
        ("helper", helper_test("is_even(4)", "true")),
        (
            "direct",
            direct_test("short_circuit_or_tail", &["assert!(is_even(4));"]),
        ),
    ] {
        let (class, _) = return_value_class(
            EVEN_DROPPED_SOURCE,
            EVEN_DROPPED_OLD,
            EVEN_DROPPED_TAIL,
            &test,
        )
        .map_err(|error| format!("{name}: {error}"))?;
        assert_ne!(
            class,
            ExposureClass::Exposed,
            "{name} pin must withhold the credit, not expose: {test}"
        );
    }
    // The deciding helper input is the positive control: `is_even(0)` is
    // where the dropped `n != 0` was false, so the edit changes the result.
    for (name, test) in [
        ("helper", helper_test("is_even(0)", "false")),
        (
            "direct",
            direct_test("short_circuit_or_tail", &["assert!(!is_even(0));"]),
        ),
    ] {
        let (class, _) = return_value_class(
            EVEN_DROPPED_SOURCE,
            EVEN_DROPPED_OLD,
            EVEN_DROPPED_TAIL,
            &test,
        )
        .map_err(|error| format!("{name} deciding: {error}"))?;
        assert_eq!(
            class,
            ExposureClass::Exposed,
            "{name} deciding input must keep the credit: {test}"
        );
    }
    Ok(())
}

#[test]
fn a_substituted_call_reads_the_tests_scope_not_a_same_named_helper_parameter() -> Result<(), String>
{
    // The helper's third parameter is also named `n`. The substituted call
    // `is_even(n)` must not read the helper's `4`: with the loan withheld the
    // test's `let n = 0` is unreadable (a plain identifier argument is read
    // only from a constant-row `for` table), so agreement cannot be established and
    // the pin stays exposed. Without the filter the helper's `4` is read, the
    // dropped guard agrees, and the class drops to weakly_exposed — that is
    // the discrimination this test pins (#14194 review).
    let collision = "use short_circuit_or_tail::*;\n\nfn check(actual: String, expected: String, n: u32) {\n    assert_eq!(actual, expected);\n    let _ = n;\n}\n\n#[test]\nfn helper() {\n    let n = 0;\n    let actual = format!(\"{}\", is_even(n));\n    let expected = String::from(\"false\");\n    check(actual, expected, 4);\n}\n";
    let (class, _) = return_value_class(
        EVEN_DROPPED_SOURCE,
        EVEN_DROPPED_OLD,
        EVEN_DROPPED_TAIL,
        collision,
    )
    .map_err(|error| format!("collision: {error}"))?;
    assert_eq!(class, ExposureClass::Exposed, "{collision}");
    // The literal control reads the same deciding value without the loan.
    let literal = "use short_circuit_or_tail::*;\n\nfn check(actual: String, expected: String, n: u32) {\n    assert_eq!(actual, expected);\n    let _ = n;\n}\n\n#[test]\nfn helper() {\n    let actual = format!(\"{}\", is_even(0));\n    let expected = String::from(\"false\");\n    check(actual, expected, 4);\n}\n";
    let (class, _) = return_value_class(
        EVEN_DROPPED_SOURCE,
        EVEN_DROPPED_OLD,
        EVEN_DROPPED_TAIL,
        literal,
    )
    .map_err(|error| format!("literal: {error}"))?;
    assert_eq!(class, ExposureClass::Exposed, "{literal}");
    Ok(())
}

#[test]
fn an_added_guard_follows_the_same_agreement_rule() -> Result<(), String> {
    let agreeing = direct_test(
        "short_circuit_or_tail",
        &["assert!(is_even(4));", "assert!(!is_even(3));"],
    );
    let (class, _) = return_value_class(EVEN_SOURCE, EVEN_OLD, EVEN_TAIL, &agreeing)?;
    assert_ne!(class, ExposureClass::Exposed, "{agreeing}");
    // A table whose `(0, false)` row makes the added `n != 0` decide keeps
    // the credit its `(4, true)` row earns under item 2's run check: the
    // agreement must hold on every run of the call. (A lone
    // `assert!(!is_even(0))` stops at the guard and was never a pin.)
    let deciding = table_test(
        "short_circuit_or_tail",
        "is_even(n)",
        "(4, true), (0, false)",
        "n",
    );
    let (class, _) = return_value_class(EVEN_SOURCE, EVEN_OLD, EVEN_TAIL, &deciding)?;
    assert_eq!(class, ExposureClass::Exposed, "{deciding}");
    Ok(())
}

// #15149: the retained operand is compared as a token sequence. Dropping the
// guard and merging `a as u8` into the separate parameter `aasu8` is a
// rewrite, not a dropped guard, so the agreement rule must not read it: on
// `f(1, 0, 5)` the old code returns `true` and the new `false`.
const MERGED_SOURCE: &str = "pub fn f(n: u32, a: u32, aasu8: u8) -> bool {\n    aasu8 == 0\n}\n";
const MERGED_OLD: &str = "    n != 0 && a as u8 == 0";
const MERGED_TAIL: &str = "aasu8 == 0";
// The layout-only control: the old retained operand `aasu8==0` has the same
// tokens as the new `aasu8 == 0`, so the dropped guard is read.
const MERGED_LAYOUT_OLD: &str = "    n != 0 && aasu8==0";

#[test]
fn a_word_merged_across_a_space_is_a_rewritten_operand_not_a_dropped_guard() -> Result<(), String> {
    let test = direct_test(
        "short_circuit_or_tail",
        &["assert!(f(1, 0, 0));", "assert!(!f(1, 0, 5));"],
    );
    let (class, _) = return_value_class(MERGED_SOURCE, MERGED_OLD, MERGED_TAIL, &test)?;
    assert_eq!(class, ExposureClass::Exposed, "{test}");
    // Same tests and new code, and an old line that differs from the new
    // tail only by layout in the retained operand: every run leaves
    // `n != 0` true, so the withholding rule applies.
    let (class, _) = return_value_class(MERGED_SOURCE, MERGED_LAYOUT_OLD, MERGED_TAIL, &test)?;
    assert_ne!(class, ExposureClass::Exposed, "{test}");
    Ok(())
}

// #17328: a chain whose operands read fields and call methods
// (`self.major >= 1 && self.pre.is_empty()`) is outside the parameter
// reader above. `&&` returns `true` only after evaluating every operand, so
// an exact pin of a call at `true` shows the changed chain ran to its end on
// that call; a pin at `false` may have stopped at the first operand. The
// audit's shape: the diff adds `is_stable` whole.
const SETTLED_HEAD: &str = "pub struct Version {\n    pub major: u64,\n    pub patch: u64,\n    pub pre: String,\n}\n\nimpl Version {\n    pub fn new(major: u64) -> Self {\n        Version { major, patch: 0, pre: String::new() }\n    }\n";
const SETTLED_TAIL: &str = "self.major >= 1 && self.pre.is_empty()";
const SETTLED_LINE: usize = 13;

fn settled_source(name: &str, tail: &str) -> String {
    format!("{SETTLED_HEAD}\n    pub fn {name}(&self) -> bool {{\n        {tail}\n    }}\n}}\n")
}

/// The diff that adds the whole `name` method (its blank line included).
fn settled_added_diff(name: &str, tail: &str) -> String {
    format!(
        "diff --git a/src/lib.rs b/src/lib.rs\nindex 1111111..2222222 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -10,2 +10,6 @@\n     }}\n+\n+    pub fn {name}(&self) -> bool {{\n+        {tail}\n+    }}\n }}\n"
    )
}

/// The diff that changes only the tail line of `name`, from `old`.
fn settled_line_diff(old: &str, tail: &str) -> String {
    format!(
        "diff --git a/src/lib.rs b/src/lib.rs\nindex 1111111..2222222 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{SETTLED_LINE},1 +{SETTLED_LINE},1 @@\n-        {old}\n+        {tail}\n"
    )
}

fn settled_test(body: &str) -> String {
    format!("use short_circuit_or_tail::*;\n\n#[test]\nfn stable() {{\n{body}}}\n")
}

/// The class of the one return-value finding on the chain's line.
fn settled_class(
    source: &str,
    diff: &str,
    tail: &str,
    test: &str,
) -> Result<ExposureClass, String> {
    let repo = TempRepo::create(source, test, diff)?;
    let output = repo.check()?;
    let mut matches = output.findings.iter().filter(|finding| {
        finding.probe.family == ProbeFamily::ReturnValue
            && finding.probe.location.line == SETTLED_LINE
    });
    let finding = matches
        .next()
        .ok_or_else(|| format!("missing return_value finding at line {SETTLED_LINE}"))?;
    if matches.next().is_some() {
        return Err(format!(
            "duplicate return_value findings at line {SETTLED_LINE}"
        ));
    }
    if finding.probe.expression.trim() != tail {
        return Err(format!(
            "return_value finding is `{}`, not the changed tail",
            finding.probe.expression
        ));
    }
    Ok(finding.class.clone())
}

#[test]
fn an_exact_pin_at_the_settled_value_exposes_a_new_field_chain() -> Result<(), String> {
    let source = settled_source("is_stable", SETTLED_TAIL);
    let diff = settled_added_diff("is_stable", SETTLED_TAIL);
    for body in [
        // The audit's three test shapes, one statement per line.
        "    let v = Version::new(1);\n    assert_eq!(v.is_stable(), true);\n    let w = Version::new(0);\n    assert_eq!(w.is_stable(), false);\n",
        "    assert!(Version::new(1).is_stable());\n    assert!(!Version::new(0).is_stable());\n",
        "    let s = Version::new(1).is_stable();\n    assert_eq!(s, true);\n",
        // The expected value first.
        "    assert_eq!(true, Version::new(2).is_stable());\n",
    ] {
        let test = settled_test(body);
        let class = settled_class(&source, &diff, SETTLED_TAIL, &test)?;
        assert_eq!(class, ExposureClass::Exposed, "{test}");
    }
    // An `||` chain settles at `false`.
    let tail = "self.major == 0 || !self.pre.is_empty()";
    let source = settled_source("is_unstable", tail);
    let diff = settled_added_diff("is_unstable", tail);
    let test = settled_test("    assert_eq!(Version::new(1).is_unstable(), false);\n");
    let class = settled_class(&source, &diff, tail, &test)?;
    assert_eq!(class, ExposureClass::Exposed, "{test}");
    Ok(())
}

#[test]
fn a_pin_that_may_stop_early_or_misses_the_owner_value_stays_below_exposed() -> Result<(), String> {
    let source = settled_source("is_stable", SETTLED_TAIL);
    let diff = settled_added_diff("is_stable", SETTLED_TAIL);
    for body in [
        // `false` may come from `self.major >= 1` alone.
        "    assert_eq!(Version::new(0).is_stable(), false);\n",
        "    assert!(!Version::new(0).is_stable());\n",
        // `assert_ne!` pins nothing.
        "    assert_ne!(Version::new(1).is_stable(), false);\n",
        // The owner's value is dropped; the assertion reads another field.
        "    let v = Version::new(1);\n    let _ = v.is_stable();\n    assert_eq!(v.patch, 0);\n",
        // A same-named method of another type is not the owner.
        "    struct Other;\n    impl Other {\n        fn is_stable(&self) -> bool {\n            true\n        }\n    }\n    let _ = Version::new(1).is_stable();\n    assert_eq!(Other.is_stable(), true);\n",
    ] {
        let test = settled_test(body);
        let class = settled_class(&source, &diff, SETTLED_TAIL, &test)?;
        assert_ne!(class, ExposureClass::Exposed, "{test}");
    }
    // An `||` chain at `true` may have stopped at its first operand.
    let tail = "self.major == 0 || !self.pre.is_empty()";
    let source = settled_source("is_unstable", tail);
    let diff = settled_added_diff("is_unstable", tail);
    let test = settled_test("    assert_eq!(Version::new(0).is_unstable(), true);\n");
    let class = settled_class(&source, &diff, tail, &test)?;
    assert_ne!(class, ExposureClass::Exposed, "{test}");
    // An operand with a closure may skip the changed part even at `true`.
    let tail = "self.major >= 1 && self.pre.chars().all(|c| c != '-')";
    let source = settled_source("is_stable", tail);
    let diff = settled_added_diff("is_stable", tail);
    let test = settled_test("    assert_eq!(Version::new(1).is_stable(), true);\n");
    let class = settled_class(&source, &diff, tail, &test)?;
    assert_ne!(class, ExposureClass::Exposed, "{test}");
    Ok(())
}

#[test]
fn a_changed_line_needs_the_same_chain_on_its_old_side() -> Result<(), String> {
    let source = settled_source("is_stable", SETTLED_TAIL);
    let test = settled_test("    assert_eq!(Version::new(1).is_stable(), true);\n");
    // A rewritten operand of the same chain: the `true` run evaluated it.
    let rewritten = settled_line_diff("self.major >= 2 && self.pre.is_empty()", SETTLED_TAIL);
    let class = settled_class(&source, &rewritten, SETTLED_TAIL, &test)?;
    assert_eq!(class, ExposureClass::Exposed, "{test}");
    // An added guard is `true` on exactly that run, where both versions
    // return the same value (#8361).
    let added = settled_line_diff("self.pre.is_empty()", SETTLED_TAIL);
    let class = settled_class(&source, &added, SETTLED_TAIL, &test)?;
    assert_ne!(class, ExposureClass::Exposed, "{test}");
    Ok(())
}

/// The diff that moves `is_stable` from above `new` to below it in
/// `src/lib.rs` and, in the same edit, changes its tail from `old`.
fn settled_moved_diff(old: &str, tail: &str) -> String {
    format!(
        "diff --git a/src/lib.rs b/src/lib.rs\nindex 1111111..2222222 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -7,9 +7,9 @@\n impl Version {{\n-    pub fn is_stable(&self) -> bool {{\n-        {old}\n-    }}\n-\n     pub fn new(major: u64) -> Self {{\n         Version {{ major, patch: 0, pre: String::new() }}\n     }}\n+\n+    pub fn is_stable(&self) -> bool {{\n+        {tail}\n+    }}\n }}\n"
    )
}

/// `lib` followed by a section of `path` that removes `removed` after one
/// kept context line, or deletes the whole file when `deleted`.
fn settled_other_file_diff(lib: &str, path: &str, removed: &[&str], deleted: bool) -> String {
    let body: String = removed.iter().map(|line| format!("-{line}\n")).collect();
    let count = removed.len();
    if deleted {
        format!(
            "{lib}diff --git a/{path} b/{path}\ndeleted file mode 100644\nindex 3333333..0000000\n--- a/{path}\n+++ /dev/null\n@@ -1,{count} +0,0 @@\n{body}"
        )
    } else {
        format!(
            "{lib}diff --git a/{path} b/{path}\nindex 3333333..4444444 100644\n--- a/{path}\n+++ b/{path}\n@@ -1,{} +1,1 @@\n // kept\n{body}",
            count + 1
        )
    }
}

// #17328 review: a moved owner has an old version even when every line of
// it is added and no removed line falls inside it. Moving `is_stable` and
// adding the guard `self.major >= 1` in the same edit is the #8361 added
// guard: `assert_eq!(Version::new(1).is_stable(), true)` holds on both
// versions, so it must not credit.
#[test]
fn a_moved_owner_with_an_added_guard_stays_below_exposed() -> Result<(), String> {
    let source = settled_source("is_stable", SETTLED_TAIL);
    let test = settled_test("    assert_eq!(Version::new(1).is_stable(), true);\n");
    let added = settled_added_diff("is_stable", SETTLED_TAIL);
    // Moved within its file.
    let moved = settled_moved_diff("self.pre.is_empty()", SETTLED_TAIL);
    let class = settled_class(&source, &moved, SETTLED_TAIL, &test)?;
    assert_eq!(class, ExposureClass::WeaklyExposed, "{moved}");
    // Moved from another file, under its own name or a renamed one, out of
    // a file that stays or one the diff deletes (whose removed lines the
    // diff reader never registers).
    for old_name in ["is_stable", "was_stable"] {
        let declaration = format!("    pub fn {old_name}(&self) -> bool {{");
        let old_block = [
            "impl Version {",
            declaration.as_str(),
            "        self.pre.is_empty()",
            "    }",
            "}",
        ];
        for deleted in [false, true] {
            let moved = settled_other_file_diff(&added, "src/old.rs", &old_block, deleted);
            let class = settled_class(&source, &moved, SETTLED_TAIL, &test)?;
            assert_eq!(class, ExposureClass::WeaklyExposed, "{moved}");
        }
    }
    // Control: a removal elsewhere that neither names the owner nor
    // declares a function leaves the added owner new.
    let unrelated = settled_other_file_diff(
        &added,
        "README.md",
        &["Notes on is_stable_now.", "STABLE_MAJOR is 1."],
        false,
    );
    let class = settled_class(&source, &unrelated, SETTLED_TAIL, &test)?;
    assert_eq!(class, ExposureClass::Exposed, "{unrelated}");
    Ok(())
}
