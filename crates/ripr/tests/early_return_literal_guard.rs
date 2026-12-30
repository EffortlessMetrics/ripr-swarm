//! #19534: a changed early `return <literal>;` behind a guard built from
//! `<&str parameter>.is_empty()` is credited by an exact pin only when the
//! pinned call's string-literal arguments provably take that guard, in both
//! versions of the owner, and the pinned literal is one of the two returned
//! values. Every other shape keeps the reading it had before the rule.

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
            "ripr-early-return-literal-guard-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"literal-guard\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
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

const DIST: &str = "pub fn dist(a: &str, b: &str) -> usize {
    a.len().max(b.len())
}
";

/// `normalized` with the given guard, early return and tail (three lines
/// before the early return's line is not fixed: `pre` adds statements).
fn normalized(pre: &str, guard: &str, early: &str, tail: &str) -> String {
    format!(
        "pub fn normalized(a: &str, b: &str) -> f64 {{
{pre}    if {guard} {{
        return {early};
    }}
    {tail}
}}"
    )
}

const TAIL: &str = "1.0 - (dist(a, b) as f64) / (a.len().max(b.len()) as f64)";
const BOTH: &str = "a.is_empty() && b.is_empty()";

struct Row {
    name: &'static str,
    before: String,
    after: String,
    extra: String,
    asserts: &'static str,
    /// Extra attribute lines under `#[test]`.
    test_attrs: &'static str,
    /// The expression of the changed return on the new side.
    expression: &'static str,
}

fn plain(
    name: &'static str,
    guard: &str,
    before_lit: &str,
    after_lit: &str,
    asserts: &'static str,
) -> Row {
    Row {
        name,
        before: normalized("", guard, before_lit, TAIL),
        after: normalized("", guard, after_lit, TAIL),
        extra: DIST.to_string(),
        asserts,
        test_attrs: "",
        expression: "return",
    }
}

/// The class of the changed return's finding, or `None` when the diff
/// produced no finding for that line (a change that is not a behavior change).
fn class_of(row: &Row) -> Result<Option<ExposureClass>, String> {
    let source = lib(&row.after, &row.extra, row.test_attrs, row.asserts);
    let repo = TempRepo::create(&source, &fn_diff(&row.before, &row.after))?;
    let findings = repo.findings()?;
    let line = row
        .after
        .lines()
        .zip(row.before.lines())
        .position(|(after, before)| after != before && after.trim_start().starts_with("return "))
        .map(|at| at + 1)
        .ok_or_else(|| format!("{}: no return line", row.name))?;
    let mut on = findings.iter().filter(|f| {
        f.probe.family == ProbeFamily::ReturnValue
            && f.probe.location.line == line
            && f.probe.expression.contains(row.expression)
    });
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
    let mut rows = vec![
        plain(
            "and_both_empty_old_pin",
            BOTH,
            "1.0",
            "0.0",
            "assert_eq!(normalized(\"\", \"\"), 1.0);",
        ),
        plain(
            "and_both_empty_new_pin",
            BOTH,
            "1.0",
            "0.0",
            "assert_eq!(normalized(\"\", \"\"), 0.0);",
        ),
        plain(
            "and_both_empty_literal_first",
            BOTH,
            "1.0",
            "0.0",
            "assert_eq!(1.0, normalized(\"\", \"\"));",
        ),
        plain(
            "or_one_empty",
            "a.is_empty() || b.is_empty()",
            "1.0",
            "0.5",
            "assert_eq!(normalized(\"\", \"x\"), 1.0);",
        ),
        plain(
            "or_other_empty",
            "a.is_empty() || b.is_empty()",
            "1.0",
            "0.5",
            "assert_eq!(normalized(\"abc\", \"\"), 0.5);",
        ),
        plain(
            "negated_guard_nonempty_args_take_it",
            "!a.is_empty() && b.is_empty()",
            "1.0",
            "0.0",
            "assert_eq!(normalized(\"x\", \"\"), 1.0);",
        ),
        plain(
            "parenthesised_guard",
            "(a.is_empty() || b.is_empty()) && !(a.is_empty() && b.is_empty())",
            "1.0",
            "0.0",
            "assert_eq!(normalized(\"\", \"q\"), 1.0);",
        ),
    ];
    rows.push(Row {
        name: "single_param_integer_return",
        before: "pub fn width(s: &str) -> u32 {
    if s.is_empty() {
        return 1;
    }
    s.len() as u32
}"
        .to_string(),
        after: "pub fn width(s: &str) -> u32 {
    if s.is_empty() {
        return 0;
    }
    s.len() as u32
}"
        .to_string(),
        extra: String::new(),
        asserts: "assert_eq!(width(\"\"), 1);",
        test_attrs: "",
        expression: "return",
    });
    rows.push(Row {
        name: "bool_return",
        before: "pub fn blank(s: &str) -> bool {
    if s.is_empty() {
        return true;
    }
    s.trim().is_empty()
}"
        .to_string(),
        after: "pub fn blank(s: &str) -> bool {
    if s.is_empty() {
        return false;
    }
    s.trim().is_empty()
}"
        .to_string(),
        extra: String::new(),
        asserts: "assert_eq!(blank(\"\"), true);",
        test_attrs: "",
        expression: "return",
    });
    rows.push(Row {
        name: "string_literal_return",
        before: "pub fn label(s: &str) -> &str {
    if s.is_empty() {
        return \"none\";
    }
    s
}"
        .to_string(),
        after: "pub fn label(s: &str) -> &str {
    if s.is_empty() {
        return \"nothing\";
    }
    s
}"
        .to_string(),
        extra: String::new(),
        asserts: "assert_eq!(label(\"\"), \"none\");",
        test_attrs: "",
        expression: "return",
    });
    rows
}

fn controls() -> Vec<Row> {
    let before = |guard: &str, lit: &str| normalized("", guard, lit, TAIL);
    let mut rows = vec![
        plain(
            "nonempty_args_skip_guard",
            BOTH,
            "1.0",
            "0.0",
            "assert_eq!(normalized(\"a\", \"b\"), 1.0);",
        ),
        plain(
            "and_one_empty_only",
            BOTH,
            "1.0",
            "0.0",
            "assert_eq!(normalized(\"\", \"b\"), 1.0);",
        ),
        plain(
            "negated_guard_empty_args_skip_it",
            "!a.is_empty() && b.is_empty()",
            "1.0",
            "0.0",
            "assert_eq!(normalized(\"\", \"\"), 1.0);",
        ),
        plain(
            "expected_is_neither_version",
            BOTH,
            "1.0",
            "0.0",
            "assert_eq!(normalized(\"\", \"\"), 0.25);",
        ),
        plain(
            "expected_equal_on_both_versions",
            BOTH,
            "1.0",
            "1.00",
            "assert_eq!(normalized(\"\", \"\"), 1.0);",
        ),
        // #20058 item 1: 1.0 and 1.00000001 collapse at `f32`, so a spelled
        // `f64` that is really `f32` makes the pin pass on both versions.
        plain(
            "float_literals_collapse_at_f32",
            BOTH,
            "1.0",
            "1.00000001",
            "assert_eq!(1.0, normalized(\"\", \"\"));",
        ),
        plain(
            "not_an_exact_pin",
            BOTH,
            "1.0",
            "0.0",
            "assert!(normalized(\"\", \"\") >= 1.0);",
        ),
        plain(
            "argument_is_a_variable",
            BOTH,
            "1.0",
            "0.0",
            "let e = \"\";\n        assert_eq!(normalized(e, e), 1.0);",
        ),
        plain(
            "argument_is_a_const",
            BOTH,
            "1.0",
            "0.0",
            "assert_eq!(normalized(EMPTY, EMPTY), 1.0);",
        ),
        plain(
            "argument_is_string_new",
            BOTH,
            "1.0",
            "0.0",
            "assert_eq!(normalized(&String::new(), &String::new()), 1.0);",
        ),
        plain(
            "argument_is_a_raw_string",
            BOTH,
            "1.0",
            "0.0",
            "assert_eq!(normalized(r\"\", r\"\"), 1.0);",
        ),
        plain(
            "argument_has_an_escape",
            "a.is_empty() && b.is_empty()",
            "1.0",
            "0.0",
            "assert_eq!(normalized(\"\\u{0}\", \"\"), 1.0);",
        ),
        plain(
            "assertion_inside_if",
            BOTH,
            "1.0",
            "0.0",
            "if std::env::args().count() > 99 {\n            assert_eq!(normalized(\"\", \"\"), 1.0);\n        }",
        ),
        plain(
            "assertion_inside_loop",
            BOTH,
            "1.0",
            "0.0",
            "for _ in 0..0 {\n            assert_eq!(normalized(\"\", \"\"), 1.0);\n        }",
        ),
        plain(
            "guard_with_helper_call",
            "a.is_empty() && dist(a, b) == 0",
            "1.0",
            "0.0",
            "assert_eq!(normalized(\"\", \"\"), 1.0);",
        ),
        plain(
            "guard_with_len_compare",
            "a.len() == 0 && b.is_empty()",
            "1.0",
            "0.0",
            "assert_eq!(normalized(\"\", \"\"), 1.0);",
        ),
        plain(
            "guard_with_str_equality",
            "a == b",
            "1.0",
            "0.0",
            "assert_eq!(normalized(\"\", \"\"), 1.0);",
        ),
    ];
    // #20058 item 1: a literal below `f32` range is `-0.0` there, equal to
    // `0.0`, so under the alias the pin passes on both versions.
    rows.push(Row {
        name: "f64_alias_to_f32_rounds_a_tiny_negative_to_zero",
        before: before(
            BOTH,
            "-0.00000000000000000000000000000000000000000000000001",
        ),
        after: before(BOTH, "0.0"),
        extra: format!("{DIST}#[allow(non_camel_case_types)]\npub type f64 = f32;\n"),
        asserts: "assert_eq!(normalized(\"\", \"\"), 0.0);",
        test_attrs: "",
        expression: "return",
    });
    // #20058 item 1 with the alias spelled out: the pin passes on both
    // versions at `f32` width, so it must not read `exposed`.
    rows.push(Row {
        name: "f64_alias_to_f32_collapses_the_change",
        before: before(BOTH, "1.0"),
        after: before(BOTH, "1.00000001"),
        extra: format!("{DIST}#[allow(non_camel_case_types)]\npub type f64 = f32;\n"),
        asserts: "assert_eq!(1.0, normalized(\"\", \"\"));",
        test_attrs: "",
        expression: "return",
    });
    // The guard itself changes in the same diff.
    rows.push(Row {
        name: "guard_changed_in_the_same_diff",
        before: before("a.is_empty() && b.is_empty()", "1.0"),
        after: normalized("", "a.is_empty() || b.is_empty()", "0.0", TAIL),
        extra: DIST.to_string(),
        asserts: "assert_eq!(normalized(\"\", \"x\"), 1.0);",
        test_attrs: "",
        expression: "return",
    });
    // The early return is a non-literal.
    rows.push(Row {
        name: "early_return_is_not_a_literal",
        before: before(BOTH, "a.len() as f64"),
        after: before(BOTH, "b.len() as f64 + 1.0"),
        extra: DIST.to_string(),
        asserts: "assert_eq!(normalized(\"\", \"\"), 0.0);",
        test_attrs: "",
        expression: "return",
    });
    // Statements before the guard.
    for (name, pre) in [
        ("shadowing_let_before_guard", "    let a = a.trim();\n"),
        ("macro_before_guard", "    debug_assert!(a.len() < 1000);\n"),
        ("println_before_guard", "    println!(\"x\");\n"),
        ("loop_before_guard", "    for _ in 0..1 {}\n"),
    ] {
        rows.push(Row {
            name,
            before: normalized(pre, BOTH, "1.0", TAIL),
            after: normalized(pre, BOTH, "0.0", TAIL),
            extra: DIST.to_string(),
            asserts: "assert_eq!(normalized(\"\", \"\"), 1.0);",
            test_attrs: "",
            expression: "return",
        });
    }
    // Parameter types other than `&str`.
    for (name, signature) in [
        ("string_params", "a: String, b: String"),
        ("ref_string_params", "a: &String, b: &String"),
        ("generic_params", "a: impl AsRef<str>, b: impl AsRef<str>"),
        ("byte_slice_params", "a: &[u8], b: &[u8]"),
        ("option_params", "a: Option<&str>, b: Option<&str>"),
    ] {
        let function = |early: &str| {
            format!(
                "pub fn normalized({signature}) -> f64 {{
    if a.is_empty() && b.is_empty() {{
        return {early};
    }}
    0.5
}}"
            )
        };
        let asserts = match name {
            "string_params" => "assert_eq!(normalized(String::new(), String::new()), 1.0);",
            "ref_string_params" => "assert_eq!(normalized(&String::new(), &String::new()), 1.0);",
            "generic_params" => "assert_eq!(normalized(\"\", \"\"), 1.0);",
            "byte_slice_params" => "assert_eq!(normalized(&[], &[]), 1.0);",
            _ => "assert_eq!(normalized(None, None), 1.0);",
        };
        rows.push(Row {
            name,
            before: function("1.0"),
            after: function("0.0"),
            extra: String::new(),
            asserts,
            test_attrs: "",
            expression: "return",
        });
    }
    rows.push(Row {
        name: "generic_fn_with_str_params",
        before: "pub fn normalized<T>(a: &str, b: &str, _t: T) -> f64 {
    if a.is_empty() && b.is_empty() {
        return 1.0;
    }
    0.5
}"
        .to_string(),
        after: "pub fn normalized<T>(a: &str, b: &str, _t: T) -> f64 {
    if a.is_empty() && b.is_empty() {
        return 0.0;
    }
    0.5
}"
        .to_string(),
        extra: String::new(),
        asserts: "assert_eq!(normalized(\"\", \"\", 0), 1.0);",
        test_attrs: "",
        expression: "return",
    });
    // A user trait with its own `is_empty` for `str` in the crate.
    rows.push(Row {
        name: "user_trait_is_empty_for_str",
        before: before(BOTH, "1.0"),
        after: before(BOTH, "0.0"),
        extra: format!(
            "{DIST}pub trait Emp {{
    fn is_empty(&self) -> bool;
}}
impl Emp for str {{
    fn is_empty(&self) -> bool {{
        false
    }}
}}
"
        ),
        asserts: "assert_eq!(normalized(\"\", \"\"), 1.0);",
        test_attrs: "",
        expression: "return",
    });
    // A second early return the input takes first.
    let two = |early: &str| {
        format!(
            "pub fn normalized(a: &str, b: &str) -> f64 {{
    if a.is_empty() {{
        return 0.25;
    }}
    if a.is_empty() && b.is_empty() {{
        return {early};
    }}
    {TAIL}
}}"
        )
    };
    rows.push(Row {
        name: "earlier_return_takes_the_input",
        before: two("1.0"),
        after: two("0.0"),
        extra: DIST.to_string(),
        asserts: "assert_eq!(normalized(\"\", \"\"), 1.0);",
        test_attrs: "",
        expression: "return",
    });
    // Two changed lines in the owner (the early return and the tail).
    rows.push(Row {
        name: "owner_has_two_changed_lines",
        before: normalized("", BOTH, "1.0", TAIL),
        after: normalized("", BOTH, "0.0", "0.5 - (dist(a, b) as f64)"),
        extra: DIST.to_string(),
        asserts: "assert_eq!(normalized(\"\", \"\"), 1.0);",
        test_attrs: "",
        expression: "return",
    });
    // The changed return is not a top-level guard return.
    let nested = |early: &str| {
        format!(
            "pub fn normalized(a: &str, b: &str) -> f64 {{
    if a.is_empty() && b.is_empty() {{
        if dist(a, b) == 0 {{
            return {early};
        }}
    }}
    {TAIL}
}}"
        )
    };
    rows.push(Row {
        name: "changed_return_in_nested_block",
        before: nested("1.0"),
        after: nested("0.0"),
        extra: DIST.to_string(),
        asserts: "assert_eq!(normalized(\"\", \"\"), 1.0);",
        test_attrs: "",
        expression: "return",
    });
    let in_else = |early: &str| {
        format!(
            "pub fn normalized(a: &str, b: &str) -> f64 {{
    if !a.is_empty() || !b.is_empty() {{
        return {TAIL};
    }} else {{
        return {early};
    }}
}}"
        )
    };
    rows.push(Row {
        name: "changed_return_in_else",
        before: in_else("1.0"),
        after: in_else("0.0"),
        extra: DIST.to_string(),
        asserts: "assert_eq!(normalized(\"\", \"\"), 1.0);",
        test_attrs: "",
        expression: "return",
    });
    // The real strsim `sorensen_dice` shape stays uncredited.
    let sorensen = |early: &str| {
        format!(
            "pub fn sorensen_dice(a: &str, b: &str) -> f64 {{
    let a: String = a.chars().filter(|&x| !char::is_whitespace(x)).collect();
    if a == b {{
        return {early};
    }}
    if a.len() < 2 || b.len() < 2 {{
        return 0.0;
    }}
    0.5
}}"
        )
    };
    rows.push(Row {
        name: "sorensen_dice_shape",
        before: sorensen("1.0"),
        after: sorensen("0.0"),
        extra: String::new(),
        asserts: "assert_eq!(sorensen_dice(\"\", \"\"), 1.0);",
        test_attrs: "",
        expression: "return",
    });
    // A same-named function local to the test module.
    rows.push(Row {
        name: "test_calls_a_local_same_named_function",
        before: before(BOTH, "1.0"),
        after: before(BOTH, "0.0"),
        extra: DIST.to_string(),
        asserts: "fn normalized(_a: &str, _b: &str) -> f64 {\n            1.0\n        }\n        assert_eq!(normalized(\"\", \"\"), 1.0);",
        test_attrs: "",
        expression: "return",
    });
    // `#[should_panic]` tests are handled in the dedicated test below.
    rows
}

fn with_test_attrs(mut row: Row, attrs: &'static str) -> Row {
    row.test_attrs = attrs;
    row
}

/// Controls whose test or owner declaration is outside what the pin may credit.
fn declaration_controls() -> Vec<Row> {
    let both = "assert_eq!(normalized(\"\", \"\"), 1.0);";
    let base = || plain("base", BOTH, "1.0", "0.0", both);
    let owner = |prefix: &str| {
        let mut row = plain("owner", BOTH, "1.0", "0.0", both);
        row.before = row.before.replacen("pub fn", prefix, 1);
        row.after = row.after.replacen("pub fn", prefix, 1);
        row
    };
    let mut rows = Vec::new();
    for (name, attrs) in [
        ("should_panic_test", "\n    #[should_panic]"),
        ("ignored_test", "\n    #[ignore]"),
        ("cfg_off_test", "\n    #[cfg(any())]"),
    ] {
        let mut row = with_test_attrs(base(), attrs);
        row.name = name;
        rows.push(row);
    }
    // A float read at another width, a file that rebinds `str`, and string
    // returns whose two spellings may be one value.
    let label = |early_before: &str, early_after: &str, asserts: &'static str| Row {
        name: "label",
        before: format!(
            "pub fn label(s: &str) -> &str {{\n    if s.is_empty() {{\n        return {early_before};\n    }}\n    s\n}}"
        ),
        after: format!(
            "pub fn label(s: &str) -> &str {{\n    if s.is_empty() {{\n        return {early_after};\n    }}\n    s\n}}"
        ),
        extra: String::new(),
        asserts,
        test_attrs: "",
        expression: "return",
    };
    let f32_owner = |early: &str| {
        format!(
            "pub fn normalized(a: &str, b: &str) -> f32 {{\n    if a.is_empty() && b.is_empty() {{\n        return {early};\n    }}\n    0.5\n}}"
        )
    };
    rows.push(Row {
        name: "f32_return",
        before: f32_owner("0.1"),
        after: f32_owner("0.10000000149011612"),
        extra: String::new(),
        asserts: "assert_eq!(normalized(\"\", \"\"), 0.1);",
        test_attrs: "",
        expression: "return",
    });
    for (name, extra) in [
        (
            "type_named_str_in_file",
            "pub struct str;\nimpl str {\n    pub fn is_empty(&self) -> bool {\n        false\n    }\n}\n",
        ),
        ("str_alias_import", "use other::Thing as str;\n"),
    ] {
        let mut row = base();
        row.name = name;
        row.extra = extra.to_string();
        rows.push(row);
    }
    for (name, before, after, asserts) in [
        // `"A"` and `"\x41"` are one value: the pin cannot tell them apart.
        (
            "escaped_string_pair",
            "\"ab\"",
            "\"a\\x62\"",
            "assert_eq!(label(\"\"), \"ab\");",
        ),
        (
            "unicode_escape_pair",
            "\"ab\"",
            "\"\\u{61}b\"",
            "assert_eq!(label(\"\"), \"ab\");",
        ),
        (
            "raw_string_pair",
            "\"ab\"",
            "r\"ab\"",
            "assert_eq!(label(\"\"), \"ab\");",
        ),
        (
            "escaped_pin",
            "\"a\"",
            "\"b\"",
            "assert_eq!(label(\"\"), \"\\x61\");",
        ),
    ] {
        let mut row = label(before, after, asserts);
        row.name = name;
        rows.push(row);
    }
    for (name, prefix) in [
        ("const_fn_owner", "pub const fn"),
        ("cfg_feature_owner", "#[cfg(feature = \"never\")]\npub fn"),
        ("attribute_macro_owner", "#[rewrite_body]\npub fn"),
        ("deprecated_owner", "#[deprecated]\npub fn"),
    ] {
        let mut row = owner(prefix);
        row.name = name;
        // An attribute line shifts the changed line by one on both sides.
        rows.push(row);
    }
    rows
}

fn expected_control_class(name: &str) -> Option<ExposureClass> {
    match name {
        // The two versions are one value: no behavior change, no finding.
        "expected_equal_on_both_versions"
        | "escaped_string_pair"
        | "unicode_escape_pair"
        | "raw_string_pair" => None,
        "assertion_inside_if"
        | "assertion_inside_loop"
        | "test_calls_a_local_same_named_function"
        | "should_panic_test"
        | "ignored_test" => Some(ExposureClass::ReachableUnrevealed),
        "cfg_off_test" => Some(ExposureClass::NoStaticPath),
        _ => Some(ExposureClass::WeaklyExposed),
    }
}

#[test]
fn a_guard_the_literal_arguments_take_is_exposed_in_both_pin_directions() -> Result<(), String> {
    for row in positives() {
        assert_eq!(
            class_of(&row)?,
            Some(ExposureClass::Exposed),
            "{}",
            row.name
        );
    }
    Ok(())
}

/// The unfixed tree's class for every control, measured before the rule and
/// pinned here: the rule must not move any of them.
#[test]
fn every_other_shape_keeps_the_reading_it_had() -> Result<(), String> {
    for row in controls().into_iter().chain(declaration_controls()) {
        let class = class_of(&row)?;
        assert_ne!(class, Some(ExposureClass::Exposed), "{}", row.name);
        assert_eq!(class, expected_control_class(row.name), "{}", row.name);
    }
    Ok(())
}

/// A one-guard owner `calc(<sig>` whose guard `return` changes.
fn shape(
    name: &'static str,
    sig: &str,
    guard: &str,
    tail: &str,
    (before, after): (&str, &str),
    asserts: &'static str,
) -> Row {
    let owner = |lit: &str| {
        format!(
            "pub fn calc({sig} {{\n    if {guard} {{\n        return {lit};\n    }}\n    {tail}\n}}"
        )
    };
    Row {
        name,
        before: owner(before),
        after: owner(after),
        extra: String::new(),
        asserts,
        test_attrs: "",
        expression: "return",
    }
}

const STR2: &str = "a: &str, b: &str) -> f64";
const STR_LEN: &str = "a.len() as f64";

/// Shapes outside the rule, and the class each read on the tree before it
/// (measured with the rule's code removed). The `&str` rule, the integer rule
/// it reuses and the witness extension may not move any of them: a debug
/// assertion is never credited (it is compiled out of release test profiles),
/// an integer-guard owner is not read as a `&str` owner whatever it returns,
/// and every unproven case keeps the reading it had.
fn base_parity_rows() -> Vec<(Row, ExposureClass)> {
    use ExposureClass::{Exposed, ReachableUnrevealed, WeaklyExposed};
    let both = "assert_eq!(calc(\"\", \"\"), 1.0);";
    let mut rows = vec![
        (
            shape(
                "debug_assert_eq",
                STR2,
                "a.is_empty()",
                STR_LEN,
                ("1.0", "0.0"),
                "debug_assert_eq!(calc(\"\", \"\"), 1.0);",
            ),
            ReachableUnrevealed,
        ),
        (
            shape(
                "debug_assert",
                STR2,
                "a.is_empty()",
                STR_LEN,
                ("1.0", "0.0"),
                "debug_assert!(calc(\"\", \"\") == 1.0);",
            ),
            ReachableUnrevealed,
        ),
        (
            shape(
                "debug_assert_ne",
                STR2,
                "a.is_empty()",
                STR_LEN,
                ("1.0", "0.0"),
                "debug_assert_ne!(calc(\"\", \"\"), 1.0);",
            ),
            ReachableUnrevealed,
        ),
        // Integer guards with float, bool and string returns: only the
        // integer-guard reading (#19534, `early_return_int_guard.rs`) reads
        // these payloads; neither other reading does.
        (
            shape(
                "int_guard_f64",
                "n: i32) -> f64",
                "n == 0",
                "n as f64",
                ("1.0", "0.0"),
                "assert_eq!(calc(0), 1.0);",
            ),
            Exposed,
        ),
        (
            shape(
                "int_guard_f64_new_pin",
                "n: i32) -> f64",
                "n == 0",
                "n as f64",
                ("1.0", "0.0"),
                "assert_eq!(calc(0), 0.0);",
            ),
            Exposed,
        ),
        (
            shape(
                "int_guard_f64_debug",
                "n: i32) -> f64",
                "n == 0",
                "n as f64",
                ("1.0", "0.0"),
                "debug_assert_eq!(calc(0), 1.0);",
            ),
            ReachableUnrevealed,
        ),
        (
            shape(
                "int_guard_bool",
                "n: i32) -> bool",
                "n == 0",
                "n > 5",
                ("true", "false"),
                "assert_eq!(calc(0), true);",
            ),
            Exposed,
        ),
        // Text returns of an integer guard are credited since #20724.
        (
            shape(
                "int_guard_static_str",
                "n: i32) -> &'static str",
                "n == 0",
                "\"x\"",
                ("\"a\"", "\"b\""),
                "assert_eq!(calc(0), \"a\");",
            ),
            Exposed,
        ),
        // The integer rule's own credit is unchanged.
        (
            shape(
                "int_guard_int",
                "n: i32) -> i32",
                "n == 0",
                "n + 1",
                ("1", "2"),
                "assert_eq!(calc(0), 1);",
            ),
            Exposed,
        ),
        (
            shape(
                "mixed_params_int_guard_f64",
                "a: &str, n: i32) -> f64",
                "n == 0",
                STR_LEN,
                ("1.0", "0.0"),
                "assert_eq!(calc(\"\", 0), 1.0);",
            ),
            WeaklyExposed,
        ),
        (
            shape(
                "mixed_params_str_guard_f64",
                "a: &str, n: i32) -> f64",
                "a.is_empty()",
                "n as f64",
                ("1.0", "0.0"),
                "assert_eq!(calc(\"\", 0), 1.0);",
            ),
            WeaklyExposed,
        ),
        (
            shape(
                "mixed_params_int_guard_int",
                "a: &str, n: i32) -> i32",
                "n == 0",
                "n + 1",
                ("1", "2"),
                "assert_eq!(calc(\"\", 0), 1);",
            ),
            // The entered `if` arm is read beside a string parameter too.
            Exposed,
        ),
        (
            shape(
                "float_guard_f64",
                "x: f64) -> f64",
                "x == 0.0",
                "x",
                ("1.0", "0.0"),
                "assert_eq!(calc(0.0), 1.0);",
            ),
            WeaklyExposed,
        ),
        (
            shape(
                "bool_guard_f64",
                "x: bool) -> f64",
                "x",
                "2.0",
                ("1.0", "0.0"),
                "assert_eq!(calc(true), 1.0);",
            ),
            WeaklyExposed,
        ),
        (
            shape(
                "bool_guard_bool",
                "x: bool) -> bool",
                "x",
                "false",
                ("true", "false"),
                "assert_eq!(calc(true), true);",
            ),
            // Both versions run: `calc(true)` was `true` and is `false`.
            Exposed,
        ),
        // `&str` guards outside the reading.
        (
            shape(
                "str_guard_static_str_return",
                "a: &str) -> &'static str",
                "a.is_empty()",
                "\"t\"",
                ("\"a\"", "\"b\""),
                "assert_eq!(calc(\"\"), \"a\");",
            ),
            WeaklyExposed,
        ),
        (
            shape(
                "str_guard_char_return",
                "a: &str) -> char",
                "a.is_empty()",
                "'z'",
                ("'a'", "'b'"),
                "assert_eq!(calc(\"\"), 'a');",
            ),
            WeaklyExposed,
        ),
        // So is owned text behind a `&str` guard (#20724).
        (
            shape(
                "str_guard_string_return",
                "a: &str) -> String",
                "a.is_empty()",
                "String::new()",
                ("\"a\".to_string()", "\"b\".to_string()"),
                "assert_eq!(calc(\"\"), \"a\".to_string());",
            ),
            Exposed,
        ),
        (
            shape(
                "str_guard_static_param",
                "a: &'static str) -> f64",
                "a.is_empty()",
                STR_LEN,
                ("1.0", "0.0"),
                both,
            ),
            WeaklyExposed,
        ),
        (
            shape(
                "str_guard_mut_param",
                "a: &mut str) -> f64",
                "a.is_empty()",
                "1.5",
                ("1.0", "0.0"),
                "assert_eq!(calc(&mut String::new()), 1.0);",
            ),
            WeaklyExposed,
        ),
        (
            shape(
                "str_guard_other_exit_pin",
                STR2,
                "a.is_empty()",
                STR_LEN,
                ("1.0", "0.0"),
                "assert_eq!(calc(\"x\", \"\"), 1.0);",
            ),
            WeaklyExposed,
        ),
        (
            shape(
                "str_guard_variable_argument",
                STR2,
                "a.is_empty()",
                STR_LEN,
                ("1.0", "0.0"),
                "let e = \"\"; assert_eq!(calc(e, e), 1.0);",
            ),
            WeaklyExposed,
        ),
        // Not a `&str` reading of its own on the tree before the rule.
        (
            shape(
                "str_guard_option_return",
                "a: &str) -> Option<f64>",
                "a.is_empty()",
                "None",
                ("Some(1.0)", "Some(0.0)"),
                "assert_eq!(calc(\"\"), Some(1.0));",
            ),
            Exposed,
        ),
    ];
    for (name, qualifier) in [
        ("async_owner", "pub async fn"),
        ("unsafe_owner", "pub unsafe fn"),
    ] {
        let mut row = shape(name, STR2, "a.is_empty()", STR_LEN, ("1.0", "0.0"), both);
        row.before = row.before.replacen("pub fn", qualifier, 1);
        row.after = row.after.replacen("pub fn", qualifier, 1);
        rows.push((row, WeaklyExposed));
    }
    let mut generic = shape(
        "generic_owner",
        STR2,
        "a.is_empty()",
        STR_LEN,
        ("1.0", "0.0"),
        both,
    );
    generic.before = generic.before.replacen("calc(", "calc<T>(", 1);
    generic.after = generic.after.replacen("calc(", "calc<T>(", 1);
    rows.push((generic, WeaklyExposed));
    let method = |lit: &str| {
        format!(
            "pub struct S;\nimpl S {{\n    pub fn calc(&self, a: &str) -> f64 {{\n        if a.is_empty() {{\n            return {lit};\n        }}\n        2.0\n    }}\n}}"
        )
    };
    rows.push((
        Row {
            name: "method_owner",
            before: method("1.0"),
            after: method("0.0"),
            extra: String::new(),
            asserts: "assert_eq!(S.calc(\"\"), 1.0);",
            test_attrs: "",
            expression: "return",
        },
        WeaklyExposed,
    ));
    let mut user_trait = shape(
        "user_trait_is_empty",
        STR2,
        "a.is_empty()",
        STR_LEN,
        ("1.0", "0.0"),
        both,
    );
    user_trait.extra = "pub trait Emptyish {\n    fn is_empty(&self) -> bool;\n}\n".to_string();
    rows.push((user_trait, WeaklyExposed));
    rows
}

#[test]
fn shapes_outside_the_rule_read_as_they_did_before_it() -> Result<(), String> {
    for (row, base) in base_parity_rows() {
        assert_eq!(class_of(&row)?, Some(base), "{}", row.name);
    }
    Ok(())
}

/// The credit reaches `&str` owners with integer and bool returns too: each reads `weakly_exposed` on the tree before the rule.
#[test]
fn the_str_rule_credits_integer_and_bool_returns_of_a_str_owner() -> Result<(), String> {
    for row in [
        shape(
            "str_guard_i32_return",
            "a: &str) -> i32",
            "a.is_empty()",
            "a.len() as i32",
            ("1", "2"),
            "assert_eq!(calc(\"\"), 1);",
        ),
        shape(
            "str_guard_u8_return",
            "a: &str) -> u8",
            "a.is_empty()",
            "a.len() as u8",
            ("1", "2"),
            "assert_eq!(calc(\"\"), 1);",
        ),
        shape(
            "str_guard_bool_return",
            "a: &str) -> bool",
            "a.is_empty()",
            "a.len() > 3",
            ("true", "false"),
            "assert_eq!(calc(\"\"), true);",
        ),
        shape(
            "str_guard_plain_assert",
            STR2,
            "a.is_empty()",
            STR_LEN,
            ("1.0", "0.0"),
            "assert!(calc(\"\", \"\") == 1.0);",
        ),
    ] {
        assert_eq!(
            class_of(&row)?,
            Some(ExposureClass::Exposed),
            "{}",
            row.name
        );
    }
    Ok(())
}
