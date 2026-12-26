//! #19534 (second slice): a changed early `return <literal>;` behind a guard
//! built from integer comparisons of the owner's own parameters is credited by
//! an exact pin only when the pinned call's plain integer literal arguments
//! provably take that guard in both versions of the owner, whatever the
//! (opaque) tail does, and the pinned literal is one of the two returned
//! values. Every other shape keeps the reading it had before the rule: the
//! `base` table below is the class each control read on the unchanged tree.

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

fn lib(function: &str, extra: &str, test_attrs: &str, assertions: &str) -> String {
    format!(
        "{function}
{extra}
#[cfg(test)]
mod tests {{
    use super::*;

    #[test]{test_attrs}
    fn it_works() {{
        {assertions}
    }}
}}
"
    )
}

/// A unified diff covering the whole function, with correct hunk line counts.
fn fn_diff(before_fn: &str, after_fn: &str) -> String {
    let before_lines: Vec<&str> = before_fn.lines().collect();
    let after_lines: Vec<&str> = after_fn.lines().collect();
    assert_eq!(
        before_lines.len(),
        after_lines.len(),
        "fixture functions must align line for line"
    );
    assert!(
        before_lines.iter().zip(&after_lines).any(|(b, a)| b != a),
        "fixture functions must differ somewhere"
    );
    let count = before_lines.len();
    let mut hunk = String::new();
    for index in 0..count {
        if before_lines[index] == after_lines[index] {
            hunk.push(' ');
            hunk.push_str(before_lines[index]);
            hunk.push('\n');
        } else {
            hunk.push('-');
            hunk.push_str(before_lines[index]);
            hunk.push('\n');
            hunk.push('+');
            hunk.push_str(after_lines[index]);
            hunk.push('\n');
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
            "ripr-early-return-int-guard-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"int-guard\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|e| e.to_string())?;
        std::fs::write(root.join("src/lib.rs"), lib).map_err(|e| e.to_string())?;
        std::fs::write(root.join("diff.patch"), patch).map_err(|e| e.to_string())?;
        Ok(Self { root })
    }

    fn findings(&self) -> Result<Vec<Finding>, String> {
        Ok(check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?
        .findings)
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

const EXTRA: &str = "const LIMIT: i32 = 10;
fn lim() -> i32 {
    10
}
fn expensive<T>(_n: T) -> bool {
    true
}
fn helper<T>(n: T) -> T {
    n
}
";

struct Row {
    name: &'static str,
    before: String,
    after: String,
    extra: String,
    asserts: String,
    /// Extra attribute lines under `#[test]`.
    test_attrs: &'static str,
}

/// The owner `head { guards; tail }` on one side. A guard literal `a/b` reads
/// `a` before the diff and `b` after it; a literal without `/` is unchanged.
fn owner(head: &str, guards: &[(&str, &str)], tail: &str, side: usize) -> String {
    let mut text = format!("{head} {{\n");
    for (cond, lit) in guards {
        let lit = lit.split('/').nth(side).unwrap_or(lit);
        text.push_str(&format!(
            "    if {cond} {{\n        return {lit};\n    }}\n"
        ));
    }
    text.push_str(&format!("    {tail}\n}}"));
    text
}

fn row(name: &'static str, head: &str, guards: &[(&str, &str)], tail: &str, asserts: &str) -> Row {
    Row {
        name,
        before: owner(head, guards, tail, 0),
        after: owner(head, guards, tail, 1),
        extra: EXTRA.to_string(),
        asserts: asserts.to_string(),
        test_attrs: "",
    }
}

/// A bool owner `calc(n: i32)` with the guard `n <cond>`.
fn b(name: &'static str, cond: &str, asserts: &str) -> Row {
    row(
        name,
        "pub fn calc(n: i32) -> bool",
        &[(cond, "true/false")],
        "expensive(n)",
        asserts,
    )
}

/// The class of the changed return's finding, or `None` when the diff
/// produced no finding for that line (a change that is not a behavior change).
fn class_of(row: &Row) -> Result<Option<ExposureClass>, String> {
    let source = lib(&row.after, &row.extra, row.test_attrs, &row.asserts);
    let repo = TempRepo::create(&source, &fn_diff(&row.before, &row.after))?;
    let findings = repo.findings()?;
    let line = row
        .after
        .lines()
        .zip(row.before.lines())
        .position(|(after, before)| after != before && after.trim_start().starts_with("return "))
        .or_else(|| {
            row.after
                .lines()
                .zip(row.before.lines())
                .position(|(after, before)| after != before)
        })
        .map(|at| at + 1)
        .ok_or_else(|| format!("{}: no return line", row.name))?;
    let mut on = findings
        .iter()
        .filter(|f| f.probe.family == ProbeFamily::ReturnValue && f.probe.location.line == line);
    match (on.next(), on.next()) {
        (Some(f), None) => Ok(Some(f.class.clone())),
        (None, None) if findings.is_empty() => Ok(None),
        other => Err(format!(
            "{}: premise: one return_value finding on line {line}: {other:?} in {findings:?}",
            row.name
        )),
    }
}

fn positives() -> Vec<Row> {
    let bool_owner = |head: &'static str, cond: &str, asserts: &str| {
        row(
            head,
            "pub fn calc(a: i32, b: i32) -> bool",
            &[(cond, "true/false")],
            "expensive(a)",
            asserts,
        )
    };
    let mut rows = vec![
        row(
            "is_small_old_pin",
            "pub fn is_small(n: i32) -> bool",
            &[("n < 10", "true/false")],
            "expensive(n)",
            "assert_eq!(is_small(3), true);",
        ),
        row(
            "is_small_new_pin",
            "pub fn is_small(n: i32) -> bool",
            &[("n < 10", "true/false")],
            "expensive(n)",
            "assert_eq!(is_small(3), false);",
        ),
        row(
            "ratio_old_pin",
            "pub fn ratio(n: u32, d: u32) -> f64",
            &[("d == 0", "1.0/0.0")],
            "n as f64 / d as f64",
            "assert_eq!(ratio(3, 0), 1.0);",
        ),
        row(
            "ratio_new_pin",
            "pub fn ratio(n: u32, d: u32) -> f64",
            &[("d == 0", "1.0/0.0")],
            "n as f64 / d as f64",
            "assert_eq!(ratio(3, 0), 0.0);",
        ),
        row(
            "clamp_old_pin",
            "pub fn clamp(n: i64) -> i64",
            &[("n < 0", "0/1")],
            "helper(n)",
            "assert_eq!(clamp(-5), 0);",
        ),
        row(
            "clamp_new_pin",
            "pub fn clamp(n: i64) -> i64",
            &[("n < 0", "0/1")],
            "helper(n)",
            "assert_eq!(clamp(-5), 1);",
        ),
        bool_owner(
            "two_param_compare",
            "a < b",
            "assert_eq!(calc(1, 2), true);",
        ),
        b("and_guard", "n > 0 && n < 10", "assert_eq!(calc(5), true);"),
        b(
            "or_guard_first",
            "n < 0 || n > 100",
            "assert_eq!(calc(-1), true);",
        ),
        b(
            "or_guard_second",
            "n < 0 || n > 100",
            "assert_eq!(calc(200), true);",
        ),
        b("not_guard", "!(n > 5)", "assert_eq!(calc(3), true);"),
        b(
            "parenthesised_guard",
            "(n < 0 || n > 100) && n != 200",
            "assert_eq!(calc(300), true);",
        ),
        b(
            "remainder_guard",
            "n % 2 == 0",
            "assert_eq!(calc(4), true);",
        ),
        b("sum_guard", "n + 1 > 5", "assert_eq!(calc(9), true);"),
        b("literal_first", "n < 10", "assert_eq!(true, calc(3));"),
        b("plain_assert_of_the_bool", "n < 10", "assert!(calc(3));"),
        b(
            "plain_assert_eq_true",
            "n < 10",
            "assert!(calc(3) == true);",
        ),
        row(
            "second_guard_when_first_skipped",
            "pub fn calc(n: i32) -> bool",
            &[("n < 0", "true"), ("n > 100", "true/false")],
            "expensive(n)",
            "assert_eq!(calc(200), true);",
        ),
    ];
    // The six comparison operators: the argument that takes the guard.
    for (name, op, taken) in [
        ("op_lt", "<", 4),
        ("op_le", "<=", 5),
        ("op_eq", "==", 5),
        ("op_ne", "!=", 4),
        ("op_gt", ">", 6),
        ("op_ge", ">=", 5),
    ] {
        let asserts = format!("assert_eq!(calc({taken}), true);");
        rows.push(b(name, &format!("n {op} 5"), &asserts));
    }
    rows
}

/// The argument that skips the guard, for each operator.
const SKIPPING: [(&str, &str, i32); 6] = [
    ("skip_lt", "<", 5),
    ("skip_le", "<=", 6),
    ("skip_eq", "==", 4),
    ("skip_ne", "!=", 5),
    ("skip_gt", ">", 5),
    ("skip_ge", ">=", 4),
];

fn qualified(row: &mut Row, from: &str, to: &str) {
    row.before = row.before.replacen(from, to, 1);
    row.after = row.after.replacen(from, to, 1);
}

fn controls() -> Vec<Row> {
    let call = "assert_eq!(calc(3), true);";
    let mut rows = Vec::new();
    for (name, op, skipped) in SKIPPING {
        let asserts = format!("assert_eq!(calc({skipped}), true);");
        rows.push(b(name, &format!("n {op} 5"), &asserts));
    }
    rows.push(b(
        "argument_skips_guard",
        "n < 10",
        "assert_eq!(calc(30), true);",
    ));
    rows.push(row(
        "earlier_guard_taken_first",
        "pub fn calc(n: i32) -> bool",
        &[("n < 100", "false"), ("n < 10", "true/false")],
        "expensive(n)",
        "assert_eq!(calc(3), true);",
    ));
    rows.push(row(
        "unsigned_negative_argument",
        "pub fn calc(n: u32) -> bool",
        &[("n < 10", "true/false")],
        "expensive(n)",
        "assert_eq!(calc(-1), true);",
    ));
    rows.push(row(
        "argument_out_of_range",
        "pub fn calc(n: u8) -> bool",
        &[("n > 10", "true/false")],
        "expensive(n)",
        "assert_eq!(calc(300), true);",
    ));
    for (name, argument) in [
        ("argument_suffix", "3u8"),
        ("argument_const", "LIMIT"),
        ("argument_variable", "{ let x = 3; x }"),
        ("argument_cast", "3 as i32"),
        ("argument_expression", "1 + 2"),
    ] {
        let asserts = format!("assert_eq!(calc({argument}), true);");
        rows.push(b(name, "n < 10", &asserts));
    }
    rows.push(b(
        "argument_variable_binding",
        "n < 10",
        "let x = 3;\n        assert_eq!(calc(x), true);",
    ));
    for (name, cond) in [
        ("guard_method_call", "n.is_positive()"),
        ("guard_abs_call", "n.abs() < 10"),
        ("guard_cast", "(n as i64) < 10"),
        ("guard_const", "n < LIMIT"),
        ("guard_fn_call", "n < lim()"),
        ("guard_overflow", "n + 2147483647 > 5"),
        ("guard_bitand", "n & 1 == 0"),
    ] {
        rows.push(b(name, cond, call));
    }
    let mut changed = b("guard_changed_in_same_diff", "n < 10", call);
    changed.before = changed.before.replacen("n < 10", "n < 20", 1);
    rows.push(changed);
    // A changed tail is not a guard return: it keeps the reading it had.
    for (name, argument) in [
        ("tail_change_arg_skips_guard", 5),
        ("tail_change_arg_takes_guard", -5),
    ] {
        let mut tail = row(
            name,
            "pub fn calc(n: i64) -> i64",
            &[("n < 0", "0")],
            "helper(n)",
            &format!("assert_eq!(calc({argument}), {});", argument.max(0)),
        );
        tail.before = tail.before.replacen("helper(n)", "helper(n + 1)", 1);
        rows.push(tail);
    }
    let mut tail_changed = b("tail_changed_in_same_diff", "n < 10", call);
    tail_changed.before = tail_changed
        .before
        .replacen("expensive(n)", "!expensive(n)", 1);
    rows.push(tail_changed);
    let mut parameter_changed = b("parameter_type_changed_in_same_diff", "n < 10", call);
    parameter_changed.before = parameter_changed.before.replacen("n: i32", "n: i64", 1);
    rows.push(parameter_changed);
    rows.push(row(
        "two_changed_lines",
        "pub fn calc(n: i32) -> bool",
        &[("n < 0", "true/false"), ("n < 10", "true/false")],
        "expensive(n)",
        "assert_eq!(calc(-3), true);",
    ));
    rows.push(row(
        "let_before_guard",
        "pub fn calc(n: i32) -> bool",
        &[("n < 10", "true/false")],
        "expensive(n)",
        call,
    ));
    let mut let_row = rows.pop().unwrap_or_else(|| b("x", "n", call));
    qualified(&mut let_row, "{\n    if", "{\n    let n = n + 1;\n    if");
    rows.push(let_row);
    let mut macro_row = b("macro_before_guard", "n < 10", call);
    qualified(
        &mut macro_row,
        "{\n    if",
        "{\n    debug_assert!(n != 7);\n    if",
    );
    rows.push(macro_row);
    rows.push(row(
        "float_param",
        "pub fn calc(n: f64) -> bool",
        &[("n < 1.0", "true/false")],
        "expensive(n)",
        "assert_eq!(calc(0.5), true);",
    ));
    rows.push(row(
        "generic_param",
        "pub fn calc<T>(n: T) -> bool",
        &[("n < 10", "true/false")],
        "expensive(n)",
        call,
    ));
    rows.push(row(
        "reference_param",
        "pub fn calc(n: &i32) -> bool",
        &[("*n < 10", "true/false")],
        "expensive(n)",
        "assert_eq!(calc(&3), true);",
    ));
    rows.push(row(
        "mixed_int_types",
        "pub fn calc(n: i32, d: u8) -> bool",
        &[("n < 10 && d == 0", "true/false")],
        "expensive(n)",
        "assert_eq!(calc(3, 0), true);",
    ));
    rows.push(row(
        "mixed_str_and_int",
        "pub fn calc(s: &str, n: i32) -> bool",
        &[("s.is_empty() && n < 10", "true/false")],
        "expensive(n)",
        "assert_eq!(calc(\"\", 3), true);",
    ));
    rows.push(row(
        "pin_equals_neither_version",
        "pub fn clamp(n: i64) -> i64",
        &[("n < 0", "0/1")],
        "helper(n)",
        "assert_eq!(clamp(-5), 7);",
    ));
    rows.push(row(
        "float_one_to_one_point_zero_zero",
        "pub fn ratio(n: u32, d: u32) -> f64",
        &[("d == 0", "1.0/1.00")],
        "n as f64 / d as f64",
        "assert_eq!(ratio(3, 0), 1.0);",
    ));
    // #20058 item 1: 1.0 and 1.00000001 collapse at `f32`.
    rows.push(row(
        "float_literals_collapse_at_f32",
        "pub fn ratio(n: u32, d: u32) -> f64",
        &[("d == 0", "1.0/1.00000001")],
        "n as f64 / d as f64",
        "assert_eq!(ratio(3, 0), 1.0);",
    ));
    rows.push(row(
        "float_return_f32",
        "pub fn ratio(n: u32, d: u32) -> f32",
        &[("d == 0", "1.0/0.0")],
        "n as f32 / d as f32",
        "assert_eq!(ratio(3, 0), 1.0);",
    ));
    rows.push(row(
        "bool_literal_in_integer_return",
        "pub fn calc(n: i32) -> i32",
        &[("n < 10", "true/false")],
        "helper(n)",
        "assert_eq!(calc(3), true);",
    ));
    rows.push(row(
        "integer_payload_beyond_return_type",
        "pub fn calc(n: i32) -> u8",
        &[("n < 10", "1/300")],
        "helper(n) as u8",
        "assert_eq!(calc(3), 300);",
    ));
    for (name, assertion) in [
        ("assert_comparison", "assert!(calc(3) != false);"),
        ("assert_ne", "assert_ne!(calc(3), false);"),
        ("debug_assert_eq", "debug_assert_eq!(calc(3), true);"),
        ("debug_assert", "debug_assert!(calc(3) == true);"),
        (
            "assertion_inside_if",
            "if std::env::args().count() > 99 {\n            assert_eq!(calc(3), true);\n        }",
        ),
        (
            "assertion_inside_loop",
            "for _ in 0..0 {\n            assert_eq!(calc(3), true);\n        }",
        ),
        (
            "test_calls_a_local_same_named_function",
            "fn calc(_n: i32) -> bool {\n            true\n        }\n        assert_eq!(calc(3), true);",
        ),
    ] {
        rows.push(b(name, "n < 10", assertion));
    }
    for (name, attrs) in [
        ("should_panic_test", "\n    #[should_panic]"),
        ("ignored_test", "\n    #[ignore]"),
    ] {
        let mut row = b(name, "n < 10", call);
        row.test_attrs = attrs;
        rows.push(row);
    }
    rows.extend(declaration_controls());
    rows
}

/// Controls whose declaration or file is outside what the pin may credit.
fn declaration_controls() -> Vec<Row> {
    let call = "assert_eq!(calc(3), true);";
    let mut rows = Vec::new();
    for (name, qualifier) in [
        ("const_owner", "pub const fn"),
        ("async_owner", "pub async fn"),
        ("unsafe_owner", "pub unsafe fn"),
        ("extern_owner", "pub extern \"C\" fn"),
    ] {
        let mut row = b(name, "n < 10", call);
        qualified(&mut row, "pub fn", qualifier);
        rows.push(row);
    }
    let mut attributed = b("attributed_owner", "n < 10", call);
    qualified(&mut attributed, "pub fn", "#[track_caller]\npub fn");
    rows.push(attributed);
    let mut cfg_fn = b("cfg_attributed_owner", "n < 10", call);
    qualified(&mut cfg_fn, "pub fn", "#[cfg(feature = \"x\")]\npub fn");
    rows.push(cfg_fn);
    let mut cfg_module = b(
        "owner_in_cfg_module",
        "n < 10",
        "assert_eq!(m::calc(3), true);",
    );
    qualified(
        &mut cfg_module,
        "pub fn",
        "#[cfg(feature = \"x\")]\npub mod m {\npub fn",
    );
    cfg_module.before.push_str("\n}");
    cfg_module.after.push_str("\n}");
    rows.push(cfg_module);
    let method = |lit: &str| {
        format!(
            "pub struct S;\nimpl S {{\n    pub fn calc(&self, n: i32) -> bool {{\n        if n < 10 {{\n            return {lit};\n        }}\n        expensive(n)\n    }}\n}}"
        )
    };
    rows.push(Row {
        name: "method_owner",
        before: method("true"),
        after: method("false"),
        extra: EXTRA.to_string(),
        asserts: "assert_eq!(S.calc(3), true);".to_string(),
        test_attrs: "",
    });
    let mut nested = b("nested_fn_in_owner", "n < 10", call);
    qualified(
        &mut nested,
        "    expensive(n)",
        "    fn inner() {}\n    expensive(n)",
    );
    rows.push(nested);
    for (name, binding, head_from, head_to) in [
        ("rebound_integer_name", "type i32 = u8;\n", "", ""),
        ("rebound_bool_name", "type bool = u8;\n", "", ""),
        ("glob_import", "use other::*;\n", "", ""),
    ] {
        let mut row = b(name, "n < 10", call);
        row.extra.push_str(binding);
        qualified(&mut row, head_from, head_to);
        rows.push(row);
    }
    let mut rebound_float = row(
        "rebound_float_name",
        "pub fn ratio(n: u32, d: u32) -> f64",
        &[("d == 0", "1.0/0.0")],
        "n as f64 / d as f64",
        "assert_eq!(ratio(3, 0), 1.0);",
    );
    rebound_float.extra.push_str("type f64 = f32;\n");
    rows.push(rebound_float);
    rows
}

/// Owners the integer rule (#14387) reads whole, and the shapes next to them:
/// the rule must leave each class exactly as the unchanged tree read it.
fn integer_rule_rows() -> Vec<Row> {
    vec![
        row(
            "int_rule_guard_taken",
            "pub fn calc(n: i64) -> i64",
            &[("n < 0", "0/1")],
            "n",
            "assert_eq!(calc(-3), 0);",
        ),
        row(
            "int_rule_guard_skipped",
            "pub fn calc(n: i64) -> i64",
            &[("n < 0", "0/1")],
            "n",
            "assert_eq!(calc(3), 0);",
        ),
        row(
            "int_rule_remainder_guard",
            "pub fn calc(n: u32) -> u32",
            &[("n % 2 == 0", "1/2")],
            "n + 1",
            "assert_eq!(calc(4), 1);",
        ),
        row(
            "int_rule_option_return",
            "pub fn calc(n: i32) -> Option<i32>",
            &[("n < 0", "Some(1)/Some(2)")],
            "None",
            "assert_eq!(calc(-1), Some(1));",
        ),
        row(
            "int_rule_result_return",
            "pub fn calc(n: i32) -> Result<i32, i32>",
            &[("n < 0", "Ok(1)/Ok(2)")],
            "Err(n)",
            "assert_eq!(calc(-1), Ok(1));",
        ),
        row(
            "int_rule_two_params",
            "pub fn calc(a: i32, b: i32) -> i32",
            &[("a < b", "0/1")],
            "a - b",
            "assert_eq!(calc(1, 2), 0);",
        ),
        row(
            "int_rule_if_else_tail",
            "pub fn calc(n: i32) -> i32",
            &[("n < 0", "0/9")],
            "if n > 5 {\n        1\n    } else {\n        2\n    }",
            "assert_eq!(calc(-1), 0);",
        ),
        row(
            "int_rule_overflowing_guard",
            "pub fn calc(n: u8) -> u8",
            &[("n + 250 > 255", "1/2")],
            "n",
            "assert_eq!(calc(10), 1);",
        ),
        row(
            "int_rule_second_guard",
            "pub fn calc(n: i32) -> i32",
            &[("n < 0", "0"), ("n > 100", "100/101")],
            "n",
            "assert_eq!(calc(200), 100);",
        ),
    ]
}

/// The class each control and integer-rule row read on the unchanged tree
/// (measured with this rule's code absent). The rule may not move any of them.
fn base(name: &str) -> Option<ExposureClass> {
    match name {
        // The two versions are one value: no behavior change, no finding.
        "float_one_to_one_point_zero_zero" => None,
        "debug_assert_eq"
        | "debug_assert"
        | "assertion_inside_if"
        | "assertion_inside_loop"
        | "test_calls_a_local_same_named_function"
        | "should_panic_test"
        | "ignored_test" => Some(ExposureClass::ReachableUnrevealed),
        // The integer rule (#14387) reads these whole and credits them today.
        "int_rule_guard_taken"
        | "int_rule_remainder_guard"
        | "int_rule_option_return"
        | "int_rule_result_return"
        | "int_rule_two_params"
        | "int_rule_if_else_tail"
        | "int_rule_second_guard" => Some(ExposureClass::Exposed),
        // The body is read whole since #21486: both versions return 3 there,
        // so the pinned 0 is the value of neither.
        "int_rule_guard_skipped" => Some(ExposureClass::InfectionUnknown),
        _ => Some(ExposureClass::WeaklyExposed),
    }
}

#[test]
fn a_guard_the_integer_arguments_take_is_exposed_in_both_pin_directions() -> Result<(), String> {
    let mut missed = Vec::new();
    for row in positives() {
        let class = class_of(&row)?;
        if class != Some(ExposureClass::Exposed) {
            missed.push(format!("{}: {class:?}", row.name));
        }
    }
    assert!(missed.is_empty(), "not exposed: {missed:#?}");
    Ok(())
}

/// #20724: a text owner `name(n: u64) -> R` whose guard `n == 0` returns the
/// `before/after` payloads.
fn text(name: &'static str, returns: &str, payloads: &str, asserts: &str) -> Row {
    row(
        name,
        &format!("pub fn label(n: u64) -> {returns}"),
        &[("n == 0", payloads)],
        "build(n)",
        asserts,
    )
}

const PIN: &str = "assert_eq!(label(0), \"0sec\");";

#[test]
fn a_changed_owned_text_return_is_exposed_by_its_exact_pin() -> Result<(), String> {
    let owned = "\"0s\".to_string()/\"0sec\".to_string()";
    let mut missed = Vec::new();
    for row in [
        text("to_string", "String", owned, PIN),
        text("old_pin", "String", owned, "assert_eq!(label(0), \"0s\");"),
        text(
            "owned_pin",
            "String",
            owned,
            "assert_eq!(label(0), \"0sec\".to_string());",
        ),
        text(
            "from",
            "String",
            "String::from(\"0s\")/String::from(\"0sec\")",
            PIN,
        ),
        text(
            "to_owned",
            "String",
            "\"0s\".to_owned()/\"0sec\".to_owned()",
            PIN,
        ),
        text("into", "String", "\"0s\".into()/\"0sec\".into()", PIN),
        text("new", "String", "String::new()/\"0sec\".to_string()", PIN),
        text("static_str", "&'static str", "\"0s\"/\"0sec\"", PIN),
        row(
            "str_owner",
            "pub fn label(name: &str) -> String",
            &[("name.is_empty()", owned)],
            "name.to_uppercase()",
            "assert_eq!(label(\"\"), \"0sec\");",
        ),
    ] {
        let class = class_of(&row)?;
        if class != Some(ExposureClass::Exposed) {
            missed.push(format!("{}: {class:?}", row.name));
        }
    }
    assert!(missed.is_empty(), "not exposed: {missed:#?}");
    Ok(())
}

#[test]
fn a_changed_owned_text_return_stays_weak_without_a_separating_pin() -> Result<(), String> {
    let owned = "\"0s\".to_string()/\"0sec\".to_string()";
    let mut rows = vec![
        text(
            "guard_not_taken",
            "String",
            owned,
            "assert_eq!(label(3), \"0sec\");",
        ),
        text(
            "same_text",
            "String",
            "\"0sec\".to_string()/String::from(\"0sec\")",
            PIN,
        ),
        text(
            "pin_of_neither",
            "String",
            owned,
            "assert_ne!(label(0), \"x\");",
        ),
        text(
            "length_pin",
            "String",
            owned,
            "assert_eq!(label(0).is_empty(), false);",
        ),
        text(
            "changed_through_a_call",
            "String",
            "\"0s\".to_lowercase()/\"0sec\".to_lowercase()",
            PIN,
        ),
        row(
            "another_exit_with_the_same_text",
            "pub fn label(n: u64) -> String",
            &[("n == 0", owned)],
            "if n > 2 { \"0sec\".to_string() } else { n.to_string() }",
            "assert_eq!(label(3), \"0sec\");",
        ),
    ];
    for (name, binding) in [
        ("rebound_string", "pub type String = Text;\n"),
        ("imported_string", "use crate::text::String;\n"),
        ("glob_import", "use crate::text::*;\n"),
    ] {
        let mut row = text(name, "String", owned, PIN);
        row.extra.push_str(binding);
        rows.push(row);
    }
    let mut credited = Vec::new();
    for row in rows {
        let class = class_of(&row)?;
        if class == Some(ExposureClass::Exposed) {
            credited.push(row.name);
        }
    }
    assert!(credited.is_empty(), "exposed: {credited:#?}");
    Ok(())
}

/// Every other shape, and every owner the integer rule reads whole, reads the
/// class it had before the rule.
#[test]
fn every_other_shape_keeps_the_reading_it_had() -> Result<(), String> {
    let mut moved = Vec::new();
    for row in controls().into_iter().chain(integer_rule_rows()) {
        let class = class_of(&row)?;
        if class != base(row.name) {
            moved.push(format!(
                "{}: {:?} (was {:?})",
                row.name,
                class,
                base(row.name)
            ));
        }
    }
    assert!(moved.is_empty(), "moved: {moved:#?}");
    Ok(())
}

/// #19571 on this reading: a guard both versions panic on (`MIN % -1`,
/// `MIN / -1`, a zero divisor) is not credited. Both versions share their
/// conditions, so a one-version panic cannot occur in this rule.
fn panic_rows() -> Vec<(Row, ExposureClass)> {
    // (name, type, guard, a, b); the pin is `calc(a, b) == true`.
    let table = [
        ("rem_min_neg1_i8", "i8", "a % b == 0", "-128", "-1"),
        ("rem_min_neg1_i32", "i32", "a % b == 0", "-2147483648", "-1"),
        (
            "rem_min_neg1_i64",
            "i64",
            "a % b == 0",
            "-9223372036854775808",
            "-1",
        ),
        ("div_min_neg1_i32", "i32", "a / b == 1", "-2147483648", "-1"),
        ("div_zero_divisor", "i32", "a / b == 1", "5", "0"),
        ("rem_zero_divisor", "i32", "a % b == 0", "5", "0"),
        ("rem_zero_divisor_usize", "usize", "a % b == 0", "5", "0"),
        (
            "or_divides_after_zero_test",
            "i32",
            "a / b == 1 || b == 0",
            "5",
            "0",
        ),
        // Rust never runs the division; `holds` still reads both sides, so
        // the guard stays undecided (weak), not a panic.
        (
            "and_guards_the_division",
            "i32",
            "b != 0 && a / b == 1",
            "5",
            "0",
        ),
        (
            "or_skips_the_division",
            "i32",
            "b == 0 || a / b == 1",
            "5",
            "0",
        ),
        // Pointer-sized (#19591): the 32-bit minimum is not `isize::MIN`.
        (
            "rem_min_neg1_isize",
            "isize",
            "a % b == 0",
            "-2147483648",
            "-1",
        ),
    ];
    table
        .into_iter()
        .map(|(name, ty, cond, a, b)| {
            let head = format!("pub fn calc(a: {ty}, b: {ty}) -> bool");
            let asserts = format!("assert_eq!(calc({a}, {b}), true);");
            let class = if ty == "isize" {
                ExposureClass::Exposed
            } else {
                ExposureClass::WeaklyExposed
            };
            let guards = [(cond, "true/false")];
            (row(name, &head, &guards, "helper(a) == a", &asserts), class)
        })
        .collect()
}

#[test]
fn a_guard_both_versions_panic_on_is_not_credited() -> Result<(), String> {
    let mut moved = Vec::new();
    for (row, expected) in panic_rows() {
        let class = class_of(&row)?;
        if class != Some(expected.clone()) {
            moved.push(format!("{}: {class:?} (want {expected:?})", row.name));
        }
    }
    assert!(moved.is_empty(), "moved: {moved:#?}");
    Ok(())
}

/// A guard that panics, wraps or underflows before the changed return is
/// reached is not credited, also when it is an earlier guard than the changed
/// one.
#[test]
fn an_unreadable_guard_before_the_changed_return_is_not_credited() -> Result<(), String> {
    let rows = [
        row(
            "earlier_guard_divides_by_zero",
            "pub fn calc(a: i32, b: i32) -> bool",
            &[("a / b > 3", "false"), ("a > 0", "true/false")],
            "helper(a) == a",
            "assert_eq!(calc(5, 0), true);",
        ),
        row(
            "taken_guard_overflows_at_the_boundary",
            "pub fn calc(n: i32) -> bool",
            &[("n + 1 > 5", "true/false")],
            "expensive(n)",
            "assert_eq!(calc(2147483647), true);",
        ),
        row(
            "unsigned_guard_underflows",
            "pub fn calc(n: u32) -> bool",
            &[("n - 1 > 3", "true/false")],
            "expensive(n)",
            "assert_eq!(calc(0), true);",
        ),
    ];
    let mut moved = Vec::new();
    for row in rows {
        let class = class_of(&row)?;
        if class != Some(ExposureClass::WeaklyExposed) {
            moved.push(format!("{}: {class:?}", row.name));
        }
    }
    assert!(moved.is_empty(), "moved: {moved:#?}");
    Ok(())
}
