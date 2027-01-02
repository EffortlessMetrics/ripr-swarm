//! #14387: an exact pin credits a changed early `return <value>;` inside a
//! guard when the closed integer subset shows that the pinned call's literal
//! arguments make the two versions return different values, and the pinned
//! value is one of them. Every other shape keeps its earlier reading.

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

fn lib(function: &str, assertions: &str) -> String {
    format!(
        "{function}

#[cfg(test)]
mod tests {{
    use super::*;

    #[test]
    fn it_works() {{
        {assertions}
    }}
}}
"
    )
}

/// A unified diff covering the whole function, with correct hunk line counts,
/// so every changed line pairs at its real source line.
fn fn_diff(before_fn: &str, after_fn: &str) -> String {
    let before_lines: Vec<&str> = before_fn.lines().collect();
    let after_lines: Vec<&str> = after_fn.lines().collect();
    assert_eq!(
        before_lines.len(),
        after_lines.len(),
        "fixture functions must align line for line"
    );
    assert!(
        before_lines
            .iter()
            .zip(after_lines.iter())
            .any(|(before, after)| before != after),
        "fixture functions must differ somewhere"
    );
    let count = before_lines.len();
    let mut hunk = String::new();
    for index in 0..count {
        match before_lines[index] == after_lines[index] {
            true => {
                hunk.push(' ');
                hunk.push_str(before_lines[index]);
                hunk.push('\n');
            }
            false => {
                hunk.push('-');
                hunk.push_str(before_lines[index]);
                hunk.push('\n');
                hunk.push('+');
                hunk.push_str(after_lines[index]);
                hunk.push('\n');
            }
        }
    }
    format!(
        "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,{count} +1,{count} @@
{hunk}"
    )
}

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(lib: &str, patch: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-guard-return-closed-pin-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src"))
            .map_err(|error| format!("create source directory failed: {error}"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"guard-return\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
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

fn finding_on_line<'a>(
    findings: &'a [Finding],
    line: usize,
    expression: &str,
) -> Result<&'a Finding, String> {
    let mut on_line = findings.iter().filter(|finding| {
        finding.probe.family == ProbeFamily::ReturnValue
            && finding.probe.location.line == line
            && finding.probe.expression.contains(expression)
    });
    match (on_line.next(), on_line.next()) {
        (Some(finding), None) => Ok(finding),
        other => Err(format!(
            "premise: exactly one return_value finding on line {line} for {expression}, got {other:?} in {findings:?}"
        )),
    }
}

const AFTER: &str = "pub fn discount(total: u32) -> u32 {
    if total > 500 {
        return 1;
    }
    if total >= 100 {
        return total / 5;
    }
    0
}";
const BEFORE: &str = "pub fn discount(total: u32) -> u32 {
    if total > 500 {
        return 1;
    }
    if total >= 100 {
        return total / 10;
    }
    0
}";

fn guard_return_class(before: &str, assertions: &str) -> Result<ExposureClass, String> {
    let findings =
        TempRepo::create(&lib(AFTER, assertions), &fn_diff(before, AFTER))?.findings()?;
    Ok(finding_on_line(&findings, 6, "total / 5")?.class.clone())
}

#[test]
fn an_exact_pin_whose_literal_takes_the_changed_guard_is_exposed() -> Result<(), String> {
    for assertions in [
        "assert_eq!(discount(200), 40);",
        // The old value pinned: the test fails on the new code instead.
        "assert_eq!(discount(200), 20);",
        "assert_eq!(40, discount(200));",
        // #23479: the path in front of the call does not matter.
        "assert_eq!(crate::discount(200), 40);",
    ] {
        assert_eq!(
            guard_return_class(BEFORE, assertions)?,
            ExposureClass::Exposed,
            "{assertions}"
        );
    }
    Ok(())
}

#[test]
fn a_pin_that_cannot_tell_the_versions_apart_stays_below_exposed() -> Result<(), String> {
    for assertions in [
        // The literal skips the changed guard: an earlier guard or the tail
        // answers on both versions.
        "assert_eq!(discount(50), 0);",
        "assert_eq!(discount(600), 1);",
        "assert_eq!(crate::discount(50), 0);",
        "assert!(crate::discount(600) == 1);",
        // The pinned value is neither version's result.
        "assert_eq!(discount(200), 99);",
        // The argument is not a literal the subset reads.
        "let n = 200;\n        assert_eq!(discount(n), 20);",
        "assert_eq!(discount(100 + 100), 20);",
        // Not an exact pin.
        "assert!(discount(200) > 0);",
        "assert_ne!(discount(200), 0);",
    ] {
        assert_ne!(
            guard_return_class(BEFORE, assertions)?,
            ExposureClass::Exposed,
            "{assertions}"
        );
    }
    // A change both versions agree on at the pinned input: `100 / 5` and
    // `100 - 80` are both 20.
    let agreeing = BEFORE.replace("return total / 10;", "return total - 80;");
    assert_ne!(
        guard_return_class(&agreeing, "assert_eq!(discount(100), 20);")?,
        ExposureClass::Exposed
    );
    Ok(())
}

/// A comment behind the changed `return` is not part of the statement, so the
/// line reads like the same line without it, for a good and for a bad pin.
#[test]
fn a_comment_behind_the_changed_guard_return_leaves_the_reading_alone() -> Result<(), String> {
    for comment in ["// a fifth; not a tenth", "/* a fifth */"] {
        for (assertions, credited) in [
            ("assert_eq!(discount(200), 40);", true),
            ("assert_eq!(discount(200), 20);", true),
            ("assert_eq!(discount(200), 99);", false),
            ("assert_eq!(discount(50), 0);", false),
        ] {
            let after = AFTER.replace("total / 5;", &format!("total / 5; {comment}"));
            let before = BEFORE.replace("total / 10;", &format!("total / 10; {comment}"));
            for before in [before.as_str(), BEFORE] {
                let findings =
                    TempRepo::create(&lib(&after, assertions), &fn_diff(before, &after))?
                        .findings()?;
                let changed = finding_on_line(&findings, 6, "total / 5")?;
                assert_eq!(
                    changed.class == ExposureClass::Exposed,
                    credited,
                    "{comment} {assertions}: {changed:?}"
                );
            }
        }
    }
    Ok(())
}

/// The diff also moves the guard condition, so the old owner is not the new
/// one with only the return line swapped back: `rate(300)` is 60 on both real
/// versions (the old tail, the new guard), and the pin cannot notice the
/// change.
#[test]
fn a_diff_that_also_changes_the_guard_keeps_the_pin_unproven() -> Result<(), String> {
    let after = "pub fn rate(t: u32) -> u32 {
    if t > 200 {
        return t / 5;
    }
    t * 2 / 10
}";
    let before = "pub fn rate(t: u32) -> u32 {
    if t > 500 {
        return t / 10;
    }
    t * 2 / 10
}";
    let findings = TempRepo::create(
        &lib(after, "assert_eq!(rate(300), 60);"),
        &fn_diff(before, after),
    )?
    .findings()?;
    let changed = finding_on_line(&findings, 3, "t / 5")?;
    assert_ne!(changed.class, ExposureClass::Exposed, "{changed:?}");
    // The same pin with only the return line changed tells the versions
    // apart (30 before, 60 after), so it is credited.
    let only_return = before.replace("t > 500", "t > 200");
    let findings = TempRepo::create(
        &lib(after, "assert_eq!(rate(300), 60);"),
        &fn_diff(&only_return, after),
    )?
    .findings()?;
    let changed = finding_on_line(&findings, 3, "t / 5")?;
    assert_eq!(changed.class, ExposureClass::Exposed, "{changed:?}");
    Ok(())
}

/// #19590: both versions return the value-carrying variant, so a pin naming
/// the other variant fails on either one and credits nothing. A pin on the
/// variant the owner does return keeps its reading.
#[test]
fn a_pin_on_the_variant_neither_version_returns_is_not_exposed() -> Result<(), String> {
    for (returns, wrapper, other) in [
        ("Option<u32>", "Some", "None"),
        ("Result<u32, ()>", "Ok", "Err(())"),
    ] {
        let after =
            format!("pub fn part(a: u32, b: u32) -> {returns} {{\n    {wrapper}(a / b)\n}}");
        let before = after.replace("(a / b)", "(a / b + 1)");
        let class = |assertions: &str| -> Result<ExposureClass, String> {
            let findings = TempRepo::create(&lib(&after, assertions), &fn_diff(&before, &after))?
                .findings()?;
            Ok(finding_on_line(&findings, 2, "a / b")?.class.clone())
        };
        assert_ne!(
            class(&format!("assert_eq!(part(7, 3), {other});"))?,
            ExposureClass::Exposed,
            "{returns}"
        );
        for pinned in [2, 3] {
            assert_eq!(
                class(&format!("assert_eq!(part(7, 3), {wrapper}({pinned}));"))?,
                ExposureClass::Exposed,
                "{returns}: {pinned}"
            );
        }
    }
    Ok(())
}

const MONEY_PLUS_AFTER: &str = "#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Money(pub i64);
pub fn plus(a: Money, b: Money) -> Money {
    Money(a.0 + b.0)
}";

fn money_assert_eq_op_class(assertions: &str) -> Result<ExposureClass, String> {
    money_class_with(MONEY_PLUS_AFTER, assertions)
}

fn money_class_with(after: &str, assertions: &str) -> Result<ExposureClass, String> {
    let before = after.replace("a.0 + b.0", "a.0 * b.0");
    let findings =
        TempRepo::create(&lib(after, assertions), &fn_diff(&before, after))?.findings()?;
    Ok(finding_on_line(&findings, 4, "a.0 + b.0")?.class.clone())
}

/// #19608 review: under `PartialEq<f64> for Money`, a float literal's `.0` is
/// not a tuple projection, so `let r = plus(..); assert!(r == 5.0)` binds `r`
/// to the owner call exactly as the inline `assert!(plus(..) == 5.0)` reads,
/// and neither loses the credit the unprojected reading gives.
#[test]
fn a_bound_result_compared_with_a_float_literal_reads_like_the_inline_call() -> Result<(), String> {
    let after = format!(
        "{MONEY_PLUS_AFTER}
impl PartialEq<f64> for Money {{
    fn eq(&self, other: &f64) -> bool {{
        self.0 as f64 == *other
    }}
}}"
    );
    let inline = money_class_with(&after, "assert!(plus(Money(2), Money(3)) == 5.0);")?;
    let bound = money_class_with(
        &after,
        "let r = plus(Money(2), Money(3));\n        assert!(r == 5.0);",
    )?;
    assert_eq!(inline, ExposureClass::Exposed);
    assert_eq!(bound, inline);
    Ok(())
}

/// #19608: `assert!(owner(..).0 == v)` and its bound `r.0` form read exactly
/// like their `assert_eq!` twins (RIPR-SPEC-0197): `2 + 3` is 5 and `2 * 3` is
/// 6, so a pin on 5 tells the versions apart.
#[test]
fn an_assert_equality_on_a_tuple_projection_is_exposed_like_its_assert_eq_twin()
-> Result<(), String> {
    for (assertions, twin) in [
        (
            "assert!(plus(Money(2), Money(3)).0 == 5);",
            "assert_eq!(plus(Money(2), Money(3)).0, 5);",
        ),
        (
            "assert!(5 == plus(Money(2), Money(3)).0);",
            "assert_eq!(5, plus(Money(2), Money(3)).0);",
        ),
        (
            "assert!(plus(Money(2), Money(3)).0 == 5, \"sum\");",
            "assert_eq!(plus(Money(2), Money(3)).0, 5, \"sum\");",
        ),
        (
            "let r = plus(Money(2), Money(3));\n        assert!(r.0 == 5);",
            "let r = plus(Money(2), Money(3));\n        assert_eq!(r.0, 5);",
        ),
    ] {
        assert_eq!(
            money_assert_eq_op_class(twin)?,
            ExposureClass::Exposed,
            "twin: {twin}"
        );
        assert_eq!(
            money_assert_eq_op_class(assertions)?,
            ExposureClass::Exposed,
            "{assertions}"
        );
    }
    Ok(())
}

/// Every refusal the `assert_eq!` twin has holds for the equality spelling:
/// operands both versions agree on (`2 + 2` and `2 * 2` are 4), a value
/// neither version returns, a runtime-computed operand, a bound result that is
/// reassigned or not the owner's, and a shadowing local owner. `!=`, `&&`,
/// `||` and a second owner call in the condition are not a lone top-level
/// `==` and stay below `exposed`.
#[test]
fn an_assert_equality_on_a_tuple_projection_keeps_every_twin_refusal() -> Result<(), String> {
    for assertions in [
        "assert!(plus(Money(2), Money(2)).0 == 4);",
        "assert!(plus(Money(2), Money(3)).0 == 7);",
        "assert!(plus(Money(2), Money(3)).0 == std::env::args().count() as i64);",
        "let r = plus(Money(2), Money(2));\n        assert!(r.0 == 4);",
        "let r = plus(Money(2), Money(3));\n        assert!(r.0 == 7);",
        "assert!(7 == plus(Money(2), Money(3)).0);",
        "assert!((plus(Money(2), Money(3))).0 == 7);",
        "let mut r = plus(Money(2), Money(3));\n        r = Money(5);\n        assert!(r.0 == 5);",
        "let r = Money(5);\n        assert!(r.0 == 5);",
        "assert!(plus(Money(2), Money(3)).0 != 6);",
        "assert!(plus(Money(2), Money(3)).0 == 5 && true);",
        "assert!(plus(Money(2), Money(3)).0 == 5 || false);",
        "assert!(plus(Money(2), Money(3)).0 == plus(Money(1), Money(4)).0);",
        "fn plus(a: Money, b: Money) -> Money { Money(a.0 * b.0) }\n        assert!(plus(Money(2), Money(3)).0 == 5);",
    ] {
        assert_ne!(
            money_assert_eq_op_class(assertions)?,
            ExposureClass::Exposed,
            "{assertions}"
        );
    }
    Ok(())
}

fn one_line_shipping_findings(before: &str, assertions: &str) -> Result<Vec<Finding>, String> {
    let after = "pub fn shipping(weight: u32) -> u32 {
    if weight > 25 { 18 } else { 5 }
}";
    TempRepo::create(&lib(after, assertions), &fn_diff(before, after))?.findings()
}

/// #17440 item 12: an arm pin and a predicate boundary remain separate when
/// both tokens change on a one-line tail `if`. The old-value assertion at 30
/// catches the arm edit even though it is not the boundary input for 20/25.
#[test]
fn a_one_line_condition_and_arm_edit_credits_only_the_arm_pin() -> Result<(), String> {
    let before = "pub fn shipping(weight: u32) -> u32 {
    if weight > 20 { 15 } else { 5 }
}";
    for pinned in [15, 18] {
        let assertion = format!("assert_eq!(shipping(30), {pinned});");
        let findings = one_line_shipping_findings(before, &assertion)?;
        let arm = finding_on_line(&findings, 2, "18")?;
        if arm.class != ExposureClass::Exposed {
            return Err(format!("the arm must be exposed for {assertion}: {arm:?}"));
        }
        let predicate = findings
            .iter()
            .find(|finding| finding.probe.family == ProbeFamily::Predicate)
            .ok_or_else(|| format!("missing changed threshold: {findings:?}"))?;
        if predicate.class == ExposureClass::Exposed {
            return Err(format!(
                "the non-boundary input credited the threshold: {predicate:?}"
            ));
        }
    }
    Ok(())
}

#[test]
fn one_line_condition_and_arm_controls_keep_each_edit_and_other_arm_distinct() -> Result<(), String>
{
    let value_only = "pub fn shipping(weight: u32) -> u32 {
    if weight > 25 { 15 } else { 5 }
}";
    let value_findings = one_line_shipping_findings(value_only, "assert_eq!(shipping(30), 15);")?;
    let arm = finding_on_line(&value_findings, 2, "18")?;
    if arm.class != ExposureClass::Exposed {
        return Err(format!("uncredited value-only edit: {arm:?}"));
    }

    let condition_only = "pub fn shipping(weight: u32) -> u32 {
    if weight > 20 { 18 } else { 5 }
}";
    let findings = one_line_shipping_findings(condition_only, "assert_eq!(shipping(30), 18);")?;
    let predicate = findings
        .iter()
        .find(|finding| finding.probe.family == ProbeFamily::Predicate)
        .ok_or_else(|| format!("missing condition-only finding: {findings:?}"))?;
    if predicate.class == ExposureClass::Exposed {
        return Err(format!(
            "non-boundary input credited the condition: {predicate:?}"
        ));
    }
    if findings.iter().any(|finding| {
        finding.probe.family == ProbeFamily::ReturnValue && finding.probe.expression.trim() == "18"
    }) {
        return Err(format!(
            "condition-only edit created an arm finding: {findings:?}"
        ));
    }

    for before in [
        value_only,
        "pub fn shipping(weight: u32) -> u32 {
    if weight > 20 { 15 } else { 5 }
}",
    ] {
        let findings = one_line_shipping_findings(before, "assert_eq!(shipping(10), 5);")?;
        let arm = finding_on_line(&findings, 2, "18")?;
        if arm.class == ExposureClass::Exposed {
            return Err(format!("unreached arm was credited: {arm:?}"));
        }
    }
    Ok(())
}

#[test]
fn switching_arms_cannot_credit_the_arm_value_edit() -> Result<(), String> {
    for (before_threshold, input, pinned) in [(20, 22, 15), (30, 28, 18)] {
        let before = format!(
            "pub fn shipping(weight: u32) -> u32 {{\n    if weight > {before_threshold} {{ 15 }} else {{ 5 }}\n}}"
        );
        let assertion = format!("assert_eq!(shipping({input}), {pinned});");
        let findings = one_line_shipping_findings(&before, &assertion)?;
        let arm = finding_on_line(&findings, 2, "18")?;
        if arm.class == ExposureClass::Exposed {
            return Err(format!(
                "input {input} switches branches and cannot isolate the changed arm: {:?}",
                arm.class
            ));
        }
    }
    Ok(())
}

/// The exact same shipping change can share the line with the signature.
#[test]
fn a_single_line_owner_credits_only_a_reached_arm() -> Result<(), String> {
    let owner = |threshold: u32, charge: u32| {
        format!(
            "pub fn shipping(weight: u32) -> u32 {{ if weight > {threshold} {{ {charge} }} else {{ 5 }} }}"
        )
    };
    let after = owner(25, 18);
    for (old_threshold, input, expected, exposed) in [
        (20, 30, 15, true),
        (20, 30, 18, true),
        (25, 30, 15, true),
        (20, 10, 5, false),
        (20, 22, 15, false),
        (30, 28, 18, false),
    ] {
        let before = owner(old_threshold, 15);
        let assertion = format!("assert_eq!(shipping({input}), {expected});");
        let findings =
            TempRepo::create(&lib(&after, &assertion), &fn_diff(&before, &after))?.findings()?;
        let arm = finding_on_line(&findings, 1, "18")?;
        if (arm.class == ExposureClass::Exposed) != exposed {
            return Err(format!(
                "compact owner at {input} with pin {expected}: {arm:?}"
            ));
        }
        if old_threshold != 25
            && !findings
                .iter()
                .any(|finding| finding.probe.family == ProbeFamily::Predicate)
        {
            return Err(format!(
                "missing compact owner's changed threshold: {findings:?}"
            ));
        }
    }
    // Both new arms spell 18. The parser column includes the visibility
    // and indentation stripped from the indexed function body.
    let before =
        "    pub(crate) fn shipping(weight: u32) -> u32 { if weight > 20 { 15 } else { 18 } }";
    let after =
        "    pub(crate) fn shipping(weight: u32) -> u32 { if weight > 25 { 18 } else { 18 } }";
    let findings = TempRepo::create(
        &lib(after, "assert_eq!(shipping(30), 15);"),
        &fn_diff(before, after),
    )?
    .findings()?;
    let arm = finding_on_line(&findings, 1, "18")?;
    if arm.class != ExposureClass::Exposed {
        return Err(format!(
            "visibility or indentation displaced the changed arm: {arm:?}"
        ));
    }
    Ok(())
}

/// The subset reads `Some(..)` and `None` by spelling, so a file that binds
/// one of those names keeps the pin unproven (#14786 review). The same owner
/// without the rival binding is the control.
#[test]
fn a_file_that_rebinds_a_prelude_variant_keeps_the_pin_unproven() -> Result<(), String> {
    let owner = |rival: &str, divisor: &str| {
        format!(
            "pub fn pick(total: u32) -> Option<u32> {{
    if total >= 100 {{
        return Some(total / {divisor});
    }}
    None
}}
{rival}"
        )
    };
    for (rival, expected_exposed) in [
        ("", true),
        (
            "#[allow(non_upper_case_globals)]\nconst None: Option<u32> = Some(7);",
            false,
        ),
    ] {
        let after = owner(rival, "5");
        let before = owner(rival, "10");
        let findings = TempRepo::create(
            &lib(&after, "assert_eq!(pick(200), Some(40));"),
            &fn_diff(&before, &after),
        )?
        .findings()?;
        let changed = finding_on_line(&findings, 3, "total / 5")?;
        assert_eq!(
            changed.class == ExposureClass::Exposed,
            expected_exposed,
            "rival {rival:?}: {changed:?}"
        );
    }
    Ok(())
}

/// The subset checks arithmetic in each integer type's built-in range, so a
/// file that may rebind an integer type name keeps the pin unproven (#14786
/// review). Under `type u32 = u8;` both real versions overflow at `n * 4`, so
/// the pin passes on neither. The same owner without the alias is the control.
#[test]
fn a_file_that_may_rebind_an_integer_type_keeps_the_pin_unproven() -> Result<(), String> {
    let owner = |rival: &str, factor: &str| {
        format!(
            "pub fn f(n: u32) -> u32 {{
    if n >= 100 {{
        return n * {factor} / 10;
    }}
    0
}}
{rival}"
        )
    };
    for (rival, expected_exposed) in [
        ("", true),
        ("#[allow(non_camel_case_types)]\ntype u32 = u8;", false),
        ("pub use std::num::*;", false),
    ] {
        let after = owner(rival, "4");
        let before = owner(rival, "3");
        let findings = TempRepo::create(
            &lib(&after, "assert_eq!(f(100), 40);"),
            &fn_diff(&before, &after),
        )?
        .findings()?;
        let changed = finding_on_line(&findings, 3, "n * 4 / 10")?;
        assert_eq!(
            changed.class == ExposureClass::Exposed,
            expected_exposed,
            "rival {rival:?}: {changed:?}"
        );
    }
    Ok(())
}

/// #19592: a tuple-struct owner returns 1 before (`3 - 2`) and 5 after
/// (`2 + 3`) for the pinned call, so a pin of any other integer fails on both
/// versions and credits nothing; a pin of either value keeps its credit.
#[test]
fn a_tuple_owner_pin_of_a_value_neither_version_returns_is_not_exposed() -> Result<(), String> {
    let after = "use std::ops::Add;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Money(pub i64);

impl Add for Money {
    type Output = Money;
    fn add(self, other: Money) -> Money {
        Self(other.0 + self.0)
    }
}";
    let before = after.replace("other.0 + self.0", "other.0 - self.0");
    let class = |assertions: &str| -> Result<ExposureClass, String> {
        let findings =
            TempRepo::create(&lib(after, assertions), &fn_diff(&before, after))?.findings()?;
        Ok(finding_on_line(&findings, 9, "other.0 + self.0")?
            .class
            .clone())
    };
    for assertions in [
        "assert_eq!(Money(2).add(Money(3)).0, 99);",
        "assert_eq!(Money(2).add(Money(3)), Money(99));",
    ] {
        assert_ne!(class(assertions)?, ExposureClass::Exposed, "{assertions}");
    }
    for assertions in [
        "assert_eq!(Money(2).add(Money(3)).0, 5);",
        "assert_eq!(Money(2).add(Money(3)), Money(1));",
    ] {
        assert_eq!(class(assertions)?, ExposureClass::Exposed, "{assertions}");
    }
    // A hand-written `==` (equal modulo 10) matches 15 on the new version
    // only, so the whole-value pin tells the versions apart and keeps credit.
    let modular = after
        .replace(
            "#[derive(Debug, Clone, Copy, PartialEq)]",
            "#[derive(Debug, Clone, Copy)]",
        )
        .replace(
            "impl Add for Money {",
            "impl PartialEq for Money {
    fn eq(&self, other: &Money) -> bool {
        self.0 % 10 == other.0 % 10
    }
}

impl Add for Money {",
        );
    let modular_before = modular.replace("other.0 + self.0", "other.0 - self.0");
    let findings = TempRepo::create(
        &lib(&modular, "assert_eq!(Money(2).add(Money(3)), Money(15));"),
        &fn_diff(&modular_before, &modular),
    )?
    .findings()?;
    assert_eq!(
        finding_on_line(&findings, 15, "other.0 + self.0")?.class,
        ExposureClass::Exposed
    );
    Ok(())
}

/// #14387: a changed value in a tail `if`/`else` branch (#14385's probe) is
/// credited the same way: the pin's literal takes the changed branch and the
/// two versions return different values there.
#[test]
fn an_exact_pin_on_a_changed_tail_branch_value_is_exposed_only_where_it_runs() -> Result<(), String>
{
    let owner = |value: &str| {
        format!(
            "pub fn rate(t: u32) -> u32 {{
    if t > 500 {{
        1
    }} else if t >= 100 {{
        {value}
    }} else {{
        0
    }}
}}"
        )
    };
    let (after, before) = (owner("t / 5"), owner("t / 10"));
    for (assertion, expected_exposed) in [
        ("assert_eq!(rate(200), 40);", true),
        ("assert_eq!(rate(200), 20);", true),
        ("assert_eq!(rate(600), 1);", false),
        ("assert_eq!(rate(50), 0);", false),
        ("assert_eq!(rate(200), 99);", false),
    ] {
        let findings =
            TempRepo::create(&lib(&after, assertion), &fn_diff(&before, &after))?.findings()?;
        let changed = finding_on_line(&findings, 5, "t / 5")?;
        assert_eq!(
            changed.class == ExposureClass::Exposed,
            expected_exposed,
            "{assertion}: {changed:?}"
        );
    }
    Ok(())
}

/// The owner's one `return_value` class for `assertions`, with `new` on the
/// changed line where the old version had `old`.
fn arithmetic_class(
    after: &str,
    new: &str,
    old: &str,
    assertions: &str,
) -> Result<ExposureClass, String> {
    let before = after.replace(new, old);
    let findings =
        TempRepo::create(&lib(after, assertions), &fn_diff(&before, after))?.findings()?;
    let mut classes = findings
        .iter()
        .filter(|finding| finding.probe.family == ProbeFamily::ReturnValue);
    match (classes.next(), classes.next()) {
        (Some(finding), None) => Ok(finding.class.clone()),
        other => Err(format!(
            "premise: one return_value finding, got {other:?} in {findings:?}"
        )),
    }
}

const GUARDED_REM: &str = "pub fn rem(a: i32, b: i32) -> i32 {
    if b < 0 {
        return a % b;
    }
    0
}";
const TAIL_REM: &str = "pub fn rem(a: i32, b: i32) -> i32 {
    a % b
}";
const TAIL_DIV: &str = "pub fn rem(a: i32, b: i32) -> i32 {
    a / b
}";

/// #19571: `i32::MIN % -1`, `i32::MIN / -1` and a zero divisor panic in Rust
/// on both versions, so the test has one outcome whichever version runs and
/// no pinned literal credits the change. The closed reader evaluated the
/// remainder in `i128` as an in-range `0` and read the pin as telling the
/// versions apart.
#[test]
fn a_call_both_versions_panic_on_credits_no_pin() -> Result<(), String> {
    for (after, new, old) in [
        (GUARDED_REM, "return a % b;", "return a % b + 1;"),
        (TAIL_REM, "    a % b", "    a % b + 1"),
        (TAIL_DIV, "    a / b", "    a / b + 1"),
    ] {
        for call in ["rem(-2147483648, -1)", "rem(5, 0)"] {
            // The guarded owner returns its tail `0` for a zero divisor.
            if after == GUARDED_REM && call == "rem(5, 0)" {
                continue;
            }
            for pinned in ["0", "1", "7"] {
                let assertions = format!("assert_eq!({call}, {pinned});");
                assert_ne!(
                    arithmetic_class(after, new, old, &assertions)?,
                    ExposureClass::Exposed,
                    "{new}: {assertions}"
                );
            }
        }
    }
    Ok(())
}

/// Controls for #19571: one step from the minimum both versions return, and
/// the pin of either value still credits; a value neither returns does not.
#[test]
fn a_call_beside_the_signed_minimum_keeps_its_pin() -> Result<(), String> {
    for (after, new, old) in [
        (GUARDED_REM, "return a % b;", "return a % b + 1;"),
        (TAIL_REM, "    a % b", "    a % b + 1"),
    ] {
        for pinned in ["0", "1"] {
            let assertions = format!("assert_eq!(rem(-2147483647, -1), {pinned});");
            assert_eq!(
                arithmetic_class(after, new, old, &assertions)?,
                ExposureClass::Exposed,
                "{new}: {assertions}"
            );
        }
        assert_ne!(
            arithmetic_class(after, new, old, "assert_eq!(rem(-2147483647, -1), 7);")?,
            ExposureClass::Exposed,
            "{new}"
        );
    }
    // A version that returns where the other panics is told apart by the pin
    // of the returned value: the old tail guarded nothing, the new one does.
    let after = "pub fn rem(a: i32, b: i32) -> i32 {
    a / (b + 1)
}";
    assert_eq!(
        arithmetic_class(
            after,
            "    a / (b + 1)",
            "    a / b",
            "assert_eq!(rem(5, 0), 5);"
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}

/// #19591 review: one version panics on `i32::MIN` by `-1` and the other
/// returns a value. A test without `should_panic` fails on the panic, so a
/// pin of a value the returning version does not compute fails on both
/// versions; main withheld it only because it read `MIN % -1` as `0`. The
/// pin of the returned value still credits.
#[test]
fn a_call_one_version_panics_on_credits_only_the_returned_value() -> Result<(), String> {
    for (after, new, old, returned) in [
        (
            "pub fn rem(a: i32, b: i32) -> i32 {
    a % (b - 1)
}",
            "    a % (b - 1)",
            "    a % b",
            "0",
        ),
        (
            "pub fn rem(a: i32, b: i32) -> i32 {
    a / (b - 1)
}",
            "    a / (b - 1)",
            "    a / b",
            "1073741824",
        ),
    ] {
        assert_ne!(
            arithmetic_class(after, new, old, "assert_eq!(rem(-2147483648, -1), 7);")?,
            ExposureClass::Exposed,
            "{new}"
        );
        let assertions = format!("assert_eq!(rem(-2147483648, -1), {returned});");
        assert_eq!(
            arithmetic_class(after, new, old, &assertions)?,
            ExposureClass::Exposed,
            "{new}: {assertions}"
        );
    }
    Ok(())
}

fn sum_owner(ty: &str, op: &str) -> String {
    format!("pub fn sum(a: {ty}, b: {ty}) -> {ty} {{\n    a {op} b\n}}")
}

/// #19611: operands that overflow the owner's integer type panic on a version
/// under the default test profile, so a pin that is neither version's in-range
/// result nor either version's wrapped result fails on both versions and
/// credits nothing, in every profile.
#[test]
fn an_overflowing_call_credits_no_pin_neither_version_computes() -> Result<(), String> {
    for (ty, call, new_op, old_op, pins) in [
        ("u8", "sum(250, 10)", "+", "*", ["77", "0", "255"]),
        ("i8", "sum(100, 100)", "+", "*", ["0", "7", "-128"]),
        (
            "i32",
            "sum(2000000000, 2000000000)",
            "+",
            "*",
            ["77", "0", "2000000000"],
        ),
        // The old version returns in range and the new one overflows.
        ("u8", "sum(250, 10)", "+", "-", ["77", "0", "255"]),
    ] {
        let after = sum_owner(ty, new_op);
        let (new, old) = (format!("    a {new_op} b"), format!("    a {old_op} b"));
        for pinned in pins {
            let assertions = format!("assert_eq!({call}, {pinned});");
            assert_ne!(
                arithmetic_class(&after, &new, &old, &assertions)?,
                ExposureClass::Exposed,
                "{ty} {old_op} -> {new_op}: {assertions}"
            );
        }
    }
    // The guarded return spells the same overflow.
    let guarded = "pub fn sum(a: u8, b: u8) -> u8 {
    if a > 5 {
        return a + b;
    }
    0
}";
    for pinned in ["77", "0"] {
        let assertions = format!("assert_eq!(sum(250, 10), {pinned});");
        assert_ne!(
            arithmetic_class(guarded, "return a + b;", "return a * b;", &assertions)?,
            ExposureClass::Exposed,
            "{assertions}"
        );
    }
    Ok(())
}

/// Controls for #19611: a pin of a value some version returns, in range or
/// wrapped (it tells the versions apart under `--release`), keeps its credit,
/// as does a call that does not overflow and a pointer-sized owner.
#[test]
fn an_overflowing_call_keeps_the_pin_of_a_value_a_version_returns() -> Result<(), String> {
    for (ty, call, new_op, old_op, kept) in [
        // `250 + 10` wraps to 4; `250 * 10` wraps to 196.
        ("u8", "sum(250, 10)", "+", "*", vec!["4", "196"]),
        // `250 - 10` is 240 in range.
        ("u8", "sum(250, 10)", "+", "-", vec!["240", "4"]),
        // `100 + 100` wraps to -56; `100 * 100` wraps to 16.
        ("i8", "sum(100, 100)", "+", "*", vec!["-56", "16"]),
        (
            "i32",
            "sum(2000000000, 2000000000)",
            "+",
            "*",
            vec!["-294967296"],
        ),
        // No overflow: the pin of either version's value credits, another
        // does not (checked below).
        ("u8", "sum(20, 10)", "+", "-", vec!["30", "10"]),
    ] {
        let after = sum_owner(ty, new_op);
        let (new, old) = (format!("    a {new_op} b"), format!("    a {old_op} b"));
        for pinned in kept {
            let assertions = format!("assert_eq!({call}, {pinned});");
            assert_eq!(
                arithmetic_class(&after, &new, &old, &assertions)?,
                ExposureClass::Exposed,
                "{ty} {old_op} -> {new_op}: {assertions}"
            );
        }
    }
    // A pointer-sized owner is not read: its range here is the 32-bit one, so
    // the overflow is not known and its reading is the one it had.
    let after = sum_owner("usize", "+");
    assert_eq!(
        arithmetic_class(
            &after,
            "    a + b",
            "    a * b",
            "assert_eq!(sum(4000000000, 4000000000), 77);"
        )?,
        ExposureClass::InfectionUnknown
    );
    Ok(())
}
