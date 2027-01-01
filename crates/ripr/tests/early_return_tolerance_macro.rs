//! #19534 (third slice): a changed early `return <float literal>;` of an owner
//! the `&str` or integer-guard reading established is credited through a
//! same-file tolerance macro (`assert_delta!(1.0, owner("", ""))`, strsim's
//! shape) exactly when the macro's check `(x - y).abs() > d`, computed in `f64`
//! over each version's returned literal, fails on one version and passes on the
//! other. Every other shape keeps the reading it had before the rule: the
//! `expected` table below is the class each control read on the unchanged tree.

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

/// strsim's macro (src/lib.rs, inside `mod tests`).
const MACRO: &str = r#"macro_rules! assert_delta {
        ($x:expr, $y:expr) => {
            assert_delta!($x, $y, 1e-5);
        };
        ($x:expr, $y:expr, $d:expr) => {
            if ($x - $y).abs() > $d {
                panic!(
                    "assertion failed: actual: `{}`, expected: `{}`: \
                    actual not within < {} of expected",
                    $x, $y, $d
                );
            }
        };
    }"#;

const DIST: &str = "pub fn dist(a: &str, b: &str) -> usize {
    a.len().max(b.len())
}
fn helper(n: u32) -> f64 {
    n as f64
}
";

const TAIL: &str = "1.0 - (dist(a, b) as f64) / (a.len().max(b.len()) as f64)";
const BOTH: &str = "a.is_empty() && b.is_empty()";

/// One file: the owner (after side), file-level items, the items inside
/// `mod tests` before the test, the test's attributes and body.
fn lib(row: &Row) -> String {
    format!(
        "{}
{}
{}#[cfg(test)]
mod tests {{
    use super::*;
    {}

    #[test]{}
    fn it_works() {{
        {}
    }}
{}}}
",
        row.after, row.extra, row.mod_attr, row.prelude, row.test_attrs, row.asserts, row.postlude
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
    for (before, after) in before_lines.iter().zip(&after_lines) {
        if before == after {
            hunk.push_str(&format!(" {before}\n"));
        } else {
            hunk.push_str(&format!("-{before}\n+{after}\n"));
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
            "ripr-early-return-tolerance-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"tolerance\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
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

#[derive(Clone)]
struct Row {
    name: &'static str,
    before: String,
    after: String,
    /// File-level items between the owner and `mod tests`.
    extra: String,
    /// Items inside `mod tests`, before the test.
    prelude: String,
    /// Items inside `mod tests`, after the test.
    postlude: String,
    asserts: String,
    /// Extra attribute lines under `#[test]`.
    test_attrs: &'static str,
    /// Attribute lines on `mod tests`.
    mod_attr: &'static str,
}

fn str_owner(early: &str, tail: &str) -> String {
    format!(
        "pub fn normalized(a: &str, b: &str) -> f64 {{
    if {BOTH} {{
        return {early};
    }}
    {tail}
}}"
    )
}

fn int_owner(early: &str) -> String {
    format!(
        "pub fn ratio(n: u32, d: u32) -> f64 {{
    if d == 0 {{
        return {early};
    }}
    helper(n) / helper(d)
}}"
    )
}

/// The `&str` owner `normalized` whose early return changes `early.0 ->
/// early.1`, tested by `asserts` beside strsim's macro.
fn s(name: &'static str, early: (&str, &str), asserts: &str) -> Row {
    Row {
        name,
        before: str_owner(early.0, TAIL),
        after: str_owner(early.1, TAIL),
        extra: DIST.to_string(),
        prelude: MACRO.to_string(),
        postlude: String::new(),
        asserts: asserts.to_string(),
        test_attrs: "",
        mod_attr: "",
    }
}

/// The integer-guard owner `ratio` (float return).
fn n(name: &'static str, early: (&str, &str), asserts: &str) -> Row {
    Row {
        before: int_owner(early.0),
        after: int_owner(early.1),
        ..s(name, early, asserts)
    }
}

const CALL: &str = "normalized(\"\", \"\")";

/// `assert_delta!(1.0, normalized("", ""))` with the pin and delta given.
fn delta(pin: &str, delta: Option<&str>) -> String {
    match delta {
        Some(d) => format!("assert_delta!({pin}, {CALL}, {d});"),
        None => format!("assert_delta!({pin}, {CALL});"),
    }
}

fn with_macro(mut row: Row, definition: &str) -> Row {
    row.prelude = definition.to_string();
    row
}

fn edited(row: Row, from: &str, to: &str) -> Row {
    assert!(MACRO.contains(from), "{from}");
    let definition = row.prelude.replacen(from, to, 1);
    with_macro(row, &definition)
}

fn class_of(row: &Row) -> Result<Option<ExposureClass>, String> {
    let repo = TempRepo::create(&lib(row), &fn_diff(&row.before, &row.after))?;
    let findings = repo.findings()?;
    let line = row
        .after
        .lines()
        .zip(row.before.lines())
        .position(|(after, before)| after != before)
        .map(|at| at + 1)
        .ok_or_else(|| format!("{}: no changed line", row.name))?;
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

/// The same row with its test body written by `asserts`.
fn rewritten(row: &Row, asserts: &str) -> Row {
    Row {
        asserts: asserts.to_string(),
        ..row.clone()
    }
}

/// Positive rows, each with the `assert_eq!` statement that reads the same
/// exact pin (the parity twin).
fn positives() -> Vec<(Row, String)> {
    let eq = |pin: &str| format!("assert_eq!({CALL}, {pin});");
    vec![
        (
            s("strsim_old_pin", ("1.0", "0.0"), &delta("1.0", None)),
            eq("1.0"),
        ),
        (
            s("strsim_new_pin", ("1.0", "0.0"), &delta("0.0", None)),
            eq("0.0"),
        ),
        (
            s("pin_near_old", ("1.0", "0.0"), &delta("1.000001", None)),
            eq("1.0"),
        ),
        (
            s("pin_near_new", ("1.0", "0.0"), &delta("0.000001", None)),
            eq("0.0"),
        ),
        (
            s(
                "three_arguments",
                ("1.0", "0.0"),
                &delta("1.0", Some("0.5")),
            ),
            eq("1.0"),
        ),
        (
            s(
                "exponent_delta",
                ("1.0", "0.0"),
                &delta("1.0", Some("1e-3")),
            ),
            eq("1.0"),
        ),
        (
            s(
                "owner_call_first",
                ("1.0", "0.0"),
                &format!("assert_delta!({CALL}, 1.0);"),
            ),
            eq("1.0"),
        ),
        (
            s(
                "negative_pin",
                ("-1.0", "0.0"),
                &format!("assert_delta!(-1.0, {CALL});"),
            ),
            eq("-1.0"),
        ),
        (
            s("rising_value", ("0.0", "1.0"), &delta("1.0", None)),
            eq("1.0"),
        ),
        (
            s(
                "wide_delta_between_versions",
                ("1.0", "0.0"),
                &delta("1.0", Some("0.999")),
            ),
            eq("1.0"),
        ),
        (
            edited(
                s("reversed_subtraction", ("1.0", "0.0"), &delta("1.0", None)),
                "($x - $y)",
                "($y - $x)",
            ),
            eq("1.0"),
        ),
        (
            {
                let mut row = s(
                    "macro_before_the_test_module",
                    ("1.0", "0.0"),
                    &delta("1.0", None),
                );
                row.extra = format!("{DIST}{MACRO}\n");
                row.prelude = String::new();
                row
            },
            eq("1.0"),
        ),
        (
            {
                let mut row = s("test_beside_a_plain_assert_eq", ("1.0", "0.0"), "");
                row.asserts = format!("{}\n        assert_eq!(1 + 1, 2);", delta("1.0", None));
                row
            },
            eq("1.0"),
        ),
        (
            n(
                "integer_guard_owner",
                ("1.0", "0.0"),
                "assert_delta!(1.0, ratio(3, 0));",
            ),
            "assert_eq!(ratio(3, 0), 1.0);".to_string(),
        ),
        (
            n(
                "integer_guard_new_pin",
                ("1.0", "0.0"),
                "assert_delta!(0.0, ratio(3, 0));",
            ),
            "assert_eq!(ratio(3, 0), 0.0);".to_string(),
        ),
    ]
}

#[test]
fn a_tolerance_check_that_tells_the_versions_apart_is_exposed() -> Result<(), String> {
    let mut missed = Vec::new();
    for (row, _) in positives() {
        let class = class_of(&row)?;
        if class != Some(ExposureClass::Exposed) {
            missed.push(format!("{}: {class:?}", row.name));
        }
    }
    assert!(missed.is_empty(), "not exposed: {missed:#?}");
    Ok(())
}

/// Each positive's exact `assert_eq!` twin reads the same class: the macro
/// adds no credit the plain pin would not have.
#[test]
fn every_positive_reads_as_its_assert_eq_twin() -> Result<(), String> {
    let mut apart = Vec::new();
    for (row, twin) in positives() {
        let eq_row = rewritten(&row, &twin);
        let (macro_class, eq_class) = (class_of(&row)?, class_of(&eq_row)?);
        if macro_class != eq_class {
            apart.push(format!("{}: {macro_class:?} vs {eq_class:?}", row.name));
        }
    }
    assert!(
        apart.is_empty(),
        "differs from its assert_eq twin: {apart:#?}"
    );
    Ok(())
}

const TWO: &str = "($x:expr, $y:expr) => { assert_delta!($x, $y, 1e-5); };";
const PANIC: &str = "panic!(\"bad {} {}\", $x, $y);";

/// A macro of the strsim shape with the three-argument arm's condition and
/// body, and the two-argument arm, given.
fn mac(two: &str, cond: &str, body: &str) -> String {
    format!(
        "macro_rules! assert_delta {{\n        {two}\n        ($x:expr, $y:expr, $d:expr) => {{ if {cond} {{ {body} }} }};\n    }}"
    )
}

const COND: &str = "($x - $y).abs() > $d";

fn base() -> Row {
    s("base", ("1.0", "0.0"), &delta("1.0", None))
}

fn named(name: &'static str, mut row: Row) -> Row {
    row.name = name;
    row
}

fn macro_row(name: &'static str, definition: &str) -> Row {
    with_macro(named(name, base()), definition)
}

fn body_row(name: &'static str, asserts: &str) -> Row {
    named(name, rewritten(&base(), asserts))
}

fn with_attrs(name: &'static str, attrs: &'static str) -> Row {
    Row {
        test_attrs: attrs,
        ..named(name, base())
    }
}

fn prefixed(name: &'static str, prefix: &str) -> Row {
    let mut row = named(name, base());
    row.prelude = format!("{prefix}\n    {MACRO}");
    row
}

fn file_level(name: &'static str, items: &str) -> Row {
    let mut row = named(name, base());
    row.extra = format!("{DIST}{items}\n");
    row
}

fn f32_owner(name: &'static str, asserts: &str) -> Row {
    let owner = |early: &str| {
        format!(
            "pub fn normalized(a: &str, b: &str) -> f32 {{\n    if {BOTH} {{\n        return {early};\n    }}\n    (dist(a, b) as f32)\n}}"
        )
    };
    Row {
        before: owner("1.0"),
        after: owner("0.0"),
        ..body_row(name, asserts)
    }
}

/// The controls and the class each read on the tree before this rule
/// (measured on the unchanged tree and pinned here; none may move).
fn controls() -> Vec<Row> {
    let call = delta("1.0", None);
    let three = |cond: &str, body: &str| mac(TWO, cond, body);
    let mut rows = vec![
        // Macro identity.
        prefixed("id_macro_export", "#[macro_export]"),
        prefixed("id_macro_use", "#[macro_use]"),
        prefixed("id_cfg_test_on_the_macro", "#[cfg(test)]"),
        prefixed("id_allow_on_the_macro", "#[allow(unused_macros)]"),
        macro_row(
            "id_second_definition_after",
            &format!("{MACRO}\n    macro_rules! assert_delta {{ ($x:expr) => {{}}; }}"),
        ),
        file_level(
            "id_second_definition_at_file_level",
            "macro_rules! assert_delta { ($x:expr) => {}; }",
        ),
        body_row(
            "id_shadowed_in_the_test",
            &format!("macro_rules! assert_delta {{ ($x:expr, $y:expr) => {{}}; }}\n        {call}"),
        ),
        Row {
            prelude: String::new(),
            postlude: format!("    {MACRO}\n"),
            ..named("id_call_before_the_definition", base())
        },
        body_row("id_self_path_call", &format!("self::{call}")),
        body_row("id_crate_path_call", &format!("crate::tests::{call}")),
        prefixed(
            "id_imported_under_the_name",
            "use std::assert_eq as assert_delta;",
        ),
        body_row(
            "id_defined_in_the_test",
            &format!("{MACRO}\n        {call}"),
        ),
        file_level("id_macro_use_module", "#[macro_use]\nmod elsewhere {}"),
        file_level("id_include_in_the_file", "include!(\"more.rs\");"),
        // A child file could hand a `panic` or a later macro of the name back
        // up through an inner `#![macro_use]`.
        file_level("id_out_of_line_module", "mod shim;"),
        file_level(
            "id_macro_use_behind_cfg_attr",
            "#[cfg_attr(test, macro_use)]\nmod inline {}",
        ),
        file_level(
            "id_raw_panic_redefined",
            "macro_rules! r#panic { ($($t:tt)*) => {}; }",
        ),
        file_level("id_raw_identifier_in_the_file", "pub fn r#loop() {}"),
        file_level(
            "id_qualified_include_in_the_file",
            "core::include!(\"more.rs\");",
        ),
        file_level(
            "id_spaced_include_in_the_file",
            "std :: include!(\"more.rs\");",
        ),
        file_level("id_renamed_include_import", "use std::include as inc;"),
        // The spelled `f64` is really `f32`: the change separates in `f64`
        // arithmetic only, and both versions pass.
        Row {
            extra: format!("{DIST}#[allow(non_camel_case_types)]\npub type f64 = f32;\n"),
            ..s(
                "width_alias_makes_the_owner_f32",
                ("1.1", "1.25000000001"),
                &delta("1.0", Some("0.25")),
            )
        },
        file_level(
            "id_panic_redefined",
            "macro_rules! panic { ($($t:tt)*) => {}; }",
        ),
        body_row(
            "id_undefined_macro",
            "assert_close!(1.0, normalized(\"\", \"\"));",
        ),
        macro_row(
            "id_std_name_redefined",
            &MACRO.replace("assert_delta", "assert_eq"),
        ),
        // The same call spelled once in a shape the reader refuses taints the
        // name for the whole test; another opaque macro keeps its refusal.
        body_row(
            "id_unverified_call_of_the_name_beside",
            &format!("{call}\n        if true {{\n            {call}\n        }}"),
        ),
        body_row(
            "id_other_opaque_macro_in_the_test",
            &format!("other_check!();\n        {call}"),
        ),
        file_level("id_file_renames_an_import", "use std::fmt as f;"),
        Row {
            mod_attr: "#[cfg(feature = \"extra\")]\n",
            ..named("id_gated_module", base())
        },
        file_level("id_imported_by_name", "use helpers::assert_delta;"),
        {
            // A local macro under a standard assertion's name.
            let standard = MACRO.replace("assert_delta", "assert_eq");
            let call = format!("assert_eq!(1.0, {CALL}, 0.1);");
            rewritten(&macro_row("id_standard_macro_name", &standard), &call)
        },
        body_row(
            "id_attribute_on_the_call",
            &format!("#[allow(unused_must_use)]\n        {call}"),
        ),
        body_row(
            "id_assert_eq_rebound_in_the_file",
            &format!("assert_eq!(1, 1);\n        {call}"),
        ),
        // Macro shape.
        macro_row(
            "shape_greater_or_equal",
            &three("($x - $y).abs() >= $d", PANIC),
        ),
        macro_row("shape_less_than", &three("($x - $y).abs() < $d", PANIC)),
        macro_row("shape_sum", &three("($x + $y).abs() > $d", PANIC)),
        macro_row("shape_no_abs", &three("($x - $y).sqrt() > $d", PANIC)),
        macro_row(
            "shape_abs_of_more",
            &three("($x - $y).abs() + 1.0 > $d", PANIC),
        ),
        macro_row(
            "shape_delta_twice",
            &three("($x - $y).abs() > $d + $d", PANIC),
        ),
        macro_row(
            "shape_extra_statement",
            &three(COND, &format!("let z = 1.0; {PANIC}")),
        ),
        macro_row(
            "shape_else_branch",
            &three(COND, &format!("{PANIC} }} else {{ 1.0;")),
        ),
        macro_row("shape_other_macro", &three(COND, "unreachable!();")),
        macro_row(
            "shape_panic_computes",
            &three(COND, "panic!(\"bad {}\", $x + 1.0);"),
        ),
        macro_row("shape_returns", &three(COND, "return;")),
        macro_row("shape_crate_path", &three(COND, "$crate::panic!(\"bad\");")),
        macro_row(
            "shape_ident_fragment",
            &MACRO.replace("$d:expr", "$d:ident"),
        ),
        macro_row(
            "shape_repetition",
            "macro_rules! assert_delta { ($($x:expr),*) => { if (1.0 - 2.0).abs() > 1.0 { panic!(\"bad\"); } }; }",
        ),
        macro_row(
            "shape_third_arm",
            &MACRO.replace("    }", "        ($x:expr) => {};\n    }"),
        ),
        macro_row(
            "shape_two_argument_arm_with_an_integer",
            &MACRO.replace("1e-5", "1"),
        ),
        macro_row(
            "shape_two_argument_arm_swaps",
            &MACRO.replace("assert_delta!($x, $y, 1e-5)", "assert_delta!($y, $x, 1e-5)"),
        ),
        macro_row(
            "shape_two_argument_arm_other_macro",
            &MACRO.replace("assert_delta!($x, $y, 1e-5)", "assert_eq!($x, $y)"),
        ),
        macro_row(
            "shape_only_the_two_argument_arm",
            &format!("macro_rules! assert_delta {{\n        {TWO}\n    }}"),
        ),
        // Call shape.
        body_row("call_integer_pin", &format!("assert_delta!(1, {CALL});")),
        body_row("call_const_pin", &format!("assert_delta!(ONE, {CALL});")),
        body_row(
            "call_expression_pin",
            &format!("assert_delta!(1.0 + 0.0, {CALL});"),
        ),
        body_row(
            "call_cast_pin",
            &format!("assert_delta!(1 as f64, {CALL});"),
        ),
        body_row(
            "call_reference_pin",
            &format!("assert_delta!(&1.0, {CALL});"),
        ),
        body_row(
            "call_method_pin",
            &format!("assert_delta!(1.0f64.abs(), {CALL});"),
        ),
        body_row(
            "call_nested_in_arithmetic",
            "assert_delta!(1.0, normalized(\"\", \"\") + 0.0);",
        ),
        body_row(
            "call_two_owner_calls",
            &format!("assert_delta!({CALL}, {CALL});"),
        ),
        body_row("call_const_delta", &delta("1.0", Some("TOLERANCE"))),
        body_row("call_negative_delta", &delta("1.0", Some("-0.5"))),
        body_row("call_integer_delta", &delta("1.0", Some("1"))),
        body_row(
            "call_trailing_comma",
            &format!("assert_delta!(1.0, {CALL}, 0.5,);"),
        ),
        body_row("call_f32_pin", &delta("1.0f32", None)),
        body_row("call_f32_delta", &delta("1.0", Some("0.5f32"))),
        body_row("call_infinite_pin", &delta("1e999", None)),
        body_row("call_one_argument", "assert_delta!(1.0);"),
        body_row(
            "call_four_arguments",
            &format!("assert_delta!(1.0, {CALL}, 0.5, 1);"),
        ),
        body_row(
            "call_variable_arguments",
            "let a = \"\";\n        assert_delta!(1.0, normalized(a, \"\"));",
        ),
        body_row(
            "call_arguments_skip_the_guard",
            "assert_delta!(1.0, normalized(\"x\", \"\"));",
        ),
        body_row(
            "call_bound_first",
            &format!("let got = {CALL};\n        assert_delta!(1.0, got);"),
        ),
        // The arithmetic.
        body_row("math_wide_delta_accepts_both", &delta("1.0", Some("2.0"))),
        body_row("math_pin_between_inside_delta", &delta("0.5", Some("0.5"))),
        body_row("math_difference_equals_delta", &delta("1.0", Some("1.0"))),
        body_row("math_pin_far_from_both", &delta("7.0", None)),
        body_row("math_pin_far_wide_delta", &delta("7.0", Some("10.0"))),
        body_row("math_pin_near_neither", &delta("0.5", None)),
        f32_owner("math_f32_owner", &delta("1.0", None)),
        {
            // The two versions' difference from the pin overflows to infinity.
            let big = |early: &str| str_owner(early, TAIL);
            Row {
                before: big("1e308"),
                after: big("-1e308"),
                ..body_row("math_difference_overflows", &delta("1e308", None))
            }
        },
        // The test's own context.
        body_row(
            "test_inside_if",
            &format!("if true {{\n            {call}\n        }}"),
        ),
        body_row(
            "test_inside_loop",
            &format!("for _ in 0..1 {{\n            {call}\n        }}"),
        ),
        body_row(
            "test_inside_closure",
            &format!("let check = || {{\n            {call}\n        }};\n        check();"),
        ),
        body_row(
            "test_inside_match",
            &format!(
                "match 1 {{\n            1 => {{\n                {call}\n            }}\n            _ => {{}}\n        }}"
            ),
        ),
        body_row(
            "test_after_an_early_return",
            &format!(
                "if std::env::var(\"X\").is_ok() {{\n            return;\n        }}\n        {call}"
            ),
        ),
        body_row(
            "test_after_a_panic",
            &format!("panic!(\"no\");\n        {call}"),
        ),
        body_row(
            "test_in_a_helper",
            &format!("fn check() {{\n            {call}\n        }}\n        check();"),
        ),
        body_row(
            "test_in_a_block",
            &format!("{{\n            {call}\n        }}"),
        ),
        with_attrs("test_should_panic", "\n    #[should_panic]"),
        with_attrs("test_ignored", "\n    #[ignore]"),
        with_attrs("test_cfg_feature", "\n    #[cfg(feature = \"extra\")]"),
        with_attrs("test_cfg_unix", "\n    #[cfg(unix)]"),
        Row {
            prelude: format!(
                "{MACRO}\n    fn normalized(_a: &str, _b: &str) -> f64 {{\n        0.5\n    }}"
            ),
            ..named("test_local_function_of_the_owner_name", base())
        },
        // The route: a changed tail, another owner, a second change.
        Row {
            before: str_owner("1.0", "0.0 + 1.0 - (dist(a, b) as f64)"),
            after: str_owner("1.0", "0.0 - (dist(a, b) as f64) + 1.0"),
            ..named("route_tail_change", base())
        },
        Row {
            before: str_owner("1.0", TAIL),
            after: str_owner("0.0", "1.0 - (dist(a, b) as f64) / (a.len() as f64)"),
            ..named("route_two_changed_lines", base())
        },
        body_row(
            "route_another_owner",
            "assert_delta!(0.0, dist(\"\", \"\") as f64);",
        ),
        body_row("route_no_owner_call", "assert_delta!(1.0, 1.0);"),
    ];
    rows.extend(more_controls());
    for row in &mut rows {
        if row.name == "id_assert_eq_rebound_in_the_file" {
            row.extra = format!("{DIST}macro_rules! assert_eq {{ ($($t:tt)*) => {{}}; }}\n");
        }
    }
    rows
}

/// Controls outside the closed guard-return route: an owner no closed reading
/// reads, and an owner whose changed line is not an early return.
fn more_controls() -> Vec<Row> {
    let owner = |lit: &str| {
        format!(
            "pub fn score(a: &str, b: &str) -> f64 {{\n    if a.len() > b.len() {{\n        return {lit};\n    }}\n    helper(1)\n}}"
        )
    };
    let opaque = |name: &'static str, asserts: &str| Row {
        before: owner("1.0"),
        after: owner("0.0"),
        ..body_row(name, asserts)
    };
    vec![
        opaque(
            "closed_no_str_guard",
            "assert_delta!(1.0, score(\"ab\", \"a\"));",
        ),
        Row {
            before: "pub fn tail(n: u32) -> f64 {\n    helper(n) + 1.0\n}".to_string(),
            after: "pub fn tail(n: u32) -> f64 {\n    helper(n) + 2.0\n}".to_string(),
            ..body_row("closed_tail_expression", "assert_delta!(2.0, tail(1));")
        },
    ]
}

/// The class a control read before this rule, measured on the unchanged tree
/// (every positive above read `reachable_unrevealed` there too: the macro was
/// an assertion-like macro ripr did not read).
fn expected(name: &str) -> Option<ExposureClass> {
    match name {
        // The test's own function of the owner's name shadows the owner.
        "test_local_function_of_the_owner_name" => Some(ExposureClass::StaticUnknown),
        // The test does not name the owner, and the macro it calls is spelled
        // out in the same file, so no call is hidden (#17339).
        "call_one_argument" | "route_another_owner" | "route_no_owner_call" => {
            Some(ExposureClass::NoStaticPath)
        }
        _ => Some(ExposureClass::ReachableUnrevealed),
    }
}

#[test]
fn every_other_shape_keeps_the_reading_it_had() -> Result<(), String> {
    let mut moved = Vec::new();
    for row in controls() {
        let class = class_of(&row)?;
        if class != expected(row.name) {
            moved.push(format!(
                "{}: {class:?} (was {:?})",
                row.name,
                expected(row.name)
            ));
        }
    }
    assert!(moved.is_empty(), "moved: {moved:#?}");
    Ok(())
}

/// `macro_rules!` scope is textual and flows from a parent file into
/// `mod tests;`, so a parent could rebind the `panic!` the macro spells. A
/// test module in its own file is therefore not read, with or without such a
/// definition in the parent.
#[test]
fn a_test_module_in_its_own_file_is_not_read() -> Result<(), String> {
    let row = s("child_file", ("1.0", "0.0"), &delta("1.0", None));
    let child = format!(
        "use super::*;\n{MACRO}\n\n#[test]\nfn it_works() {{\n    {}\n}}\n",
        row.asserts
    );
    let mut moved = Vec::new();
    for (name, parent_items) in [
        ("plain_parent", ""),
        (
            "parent_rebinds_panic",
            "macro_rules! panic { ($($t:tt)*) => {}; }\n",
        ),
    ] {
        let lib = format!(
            "{}\n{DIST}{parent_items}#[cfg(test)]\nmod tests;\n",
            row.after
        );
        let repo = TempRepo::create(&lib, &fn_diff(&row.before, &row.after))?;
        std::fs::write(repo.root.join("src/tests.rs"), &child).map_err(|e| e.to_string())?;
        let classes: Vec<ExposureClass> = repo
            .findings()?
            .into_iter()
            .filter(|f| f.probe.family == ProbeFamily::ReturnValue)
            .map(|f| f.class)
            .collect();
        if classes != [ExposureClass::ReachableUnrevealed] {
            moved.push(format!("{name}: {classes:?}"));
        }
    }
    assert!(moved.is_empty(), "moved: {moved:#?}");
    Ok(())
}
