//! Public-API controls for an assertion that reads a part of the returned value
//! the change does not feed (RIPR-SPEC-0094, #22068).
//!
//! A row that reads below `exposed` has a test that passes on the old and the
//! new code. Positive controls fail on one side of the edit. The generic
//! and statement-body controls pin where this reading must stop.

use ripr::domain::{FlowSinkKind, RelationReason, StageState};
use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(files: &[(&str, &str)], diff: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-untouched-part-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let manifest =
            "[package]\nname = \"demo\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n";
        for (name, text) in [
            ("Cargo.toml", manifest),
            ("diff.patch", diff),
            (
                "README.md",
                "```\nassert_eq!(demo::Shape::new(5, 2).grown().width, 10);\n```\n",
            ),
        ]
        .iter()
        .chain(files)
        {
            let path = root.join(name);
            let folder = path.parent().ok_or("premise: a parent folder")?;
            std::fs::create_dir_all(folder)
                .and_then(|()| std::fs::write(&path, text))
                .map_err(|error| format!("write {name} failed: {error}"))?;
        }
        Ok(Self { root })
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// The findings on the line of `lib` that holds `after`, changed from `before`.
fn findings(
    lib: &str,
    other: Option<(&str, &str)>,
    before: &str,
    after: &str,
) -> Result<Vec<Finding>, String> {
    let (index, line) = lib
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains(after))
        .ok_or_else(|| format!("premise: the source holds {after:?}"))?;
    let number = index + 1;
    let old = line.replacen(after, before, 1);
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -{number},1 +{number},1 @@
-{old}
+{line}
"
    );
    let mut files = vec![("src/lib.rs", lib)];
    files.extend(other);
    let repo = TempRepo::create(&files, &diff)?;
    let on_line: Vec<Finding> = check(&repo)?
        .into_iter()
        .filter(|finding| finding.probe.location.line == number)
        .collect();
    if on_line.is_empty() {
        return Err(format!("premise: a finding on line {number}"));
    }
    Ok(on_line)
}

fn check(repo: &TempRepo) -> Result<Vec<Finding>, String> {
    let output = check_workspace(CheckInput {
        root: repo.root.clone(),
        base: None,
        diff_file: Some(repo.root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    Ok(output.findings)
}

// #23718. Each pair keeps its pin on double(4) across the edit. In both
// versions the changed line runs, even when the return drops its value.
fn wrapper_position(callee: &str, tail: &str, pin: u64) -> Result<Finding, String> {
    wrapper_edit(callee, tail, 4, pin, ("x * 2", "x * 3"))
}

fn wrapper_edit(
    callee: &str,
    tail: &str,
    input: u64,
    pin: u64,
    (before, after): (&str, &str),
) -> Result<Finding, String> {
    let lib = format!(
        "{callee}
pub fn double(x: u64) -> u64 {{ helper(x) }}
fn helper(x: u64) -> u64 {{
    if x == 0 {{
        return 0;
    }}
    {tail}
}}
"
    );
    let test =
        format!("use demo::double;\n#[test] fn pins() {{ assert_eq!(double({input}), {pin}); }}\n");
    let found = findings(&lib, Some(("tests/api.rs", &test)), before, after)?;
    let finding = return_finding(found)?;
    assert!(finding.related_tests.iter().any(|test| {
        test.name == "pins" && test.relation_reason == Some(RelationReason::HelperOwnerCall)
    }));
    Ok(finding)
}

// #23527 has an additional call-deletion finding. Neither may stand in for
// the return-value finding whose propagation this test checks.
fn return_finding(found: Vec<Finding>) -> Result<Finding, String> {
    let mut found = found
        .into_iter()
        .filter(|row| row.probe.family == ProbeFamily::ReturnValue);
    let finding = found.next().ok_or("expected a return-value finding")?;
    if found.next().is_some() {
        return Err("expected exactly one return-value finding".into());
    }
    assert_eq!(finding.ripr.reach.state, StageState::Yes);
    assert_eq!(finding.ripr.infect.state, StageState::Yes);
    Ok(finding)
}

fn direct_position(parameter: &str, returned: &str, pin: i32) -> Result<Finding, String> {
    let lib = format!(
        "fn g(a: i32, {parameter}: i32) -> i32 {{
    {returned}
}}
pub fn f(x: i32) -> i32 {{
    g(x, x + 2)
}}

#[cfg(test)]
mod tests {{
    use super::*;
    #[test]
    fn t() {{
        assert_eq!(f(5), {pin});
    }}
}}
"
    );
    let found = findings(&lib, None, "x + 1", "x + 2")?;
    assert!(
        found
            .iter()
            .any(|row| row.probe.family == ProbeFamily::CallDeletion
                && row.class == ExposureClass::WeaklyExposed)
    );
    let finding = return_finding(found)?;
    assert!(finding.related_tests.iter().any(|test| {
        test.name == "t" && test.relation_reason == Some(RelationReason::DirectOwnerCall)
    }));
    Ok(finding)
}

fn check_positions(
    cases: &[(&str, Finding)],
    expected_class: ExposureClass,
    report: &str,
) -> Result<(), String> {
    let mut rows = Vec::new();
    let exposed = expected_class == ExposureClass::Exposed;
    for (id, finding) in cases {
        let credit = if exposed {
            StageState::Yes
        } else {
            StageState::Weak
        };
        assert_eq!(finding.ripr.propagate.state, credit, "{id}");
        assert_eq!(finding.ripr.reveal.observe.state, StageState::Yes, "{id}");
        assert_eq!(finding.ripr.reveal.discriminate.state, credit, "{id}");
        assert_eq!(finding.class, expected_class, "{id}");
        if !exposed {
            let reason = if *id == "second_element" {
                "different array element"
            } else {
                "different argument"
            };
            assert!(
                finding.ripr.propagate.summary.contains(reason),
                "{id}: {}",
                finding.ripr.propagate.summary
            );
        }
        assert_eq!(
            finding
                .flow_sinks
                .iter()
                .any(|sink| sink.kind == FlowSinkKind::ReturnValue),
            exposed,
            "{id}"
        );
        rows.push(serde_json::json!({
            "id": id,
            "classification": finding.class.as_str(),
            "probe": { "family": finding.probe.family.as_str() },
            "reach": finding.ripr.reach.state.as_str(),
            "propagate": finding.ripr.propagate.state.as_str(),
        }));
    }
    let expected: serde_json::Value =
        serde_json::from_str(report).map_err(|error| error.to_string())?;
    assert_eq!(
        serde_json::json!({
            "kind": "returned_position_expected_test_projection",
            "summary": { "findings": rows.len() },
            "findings": rows,
        }),
        expected
    );
    Ok(())
}

const FIRST: &str = "fn first(a: u64, _b: u64) -> u64 { a }";
const CALL: &str = "first(\n        x,\n        x * 3,\n    )";
const JOINED: &str = "first(x, x * 3,)";

#[test]
fn wrapper_pin_misses_positions_the_tail_discards() -> Result<(), String> {
    // Each test passes before and after. The unused position need not come
    // last or have an underscore. Joining the tail lines must not undo this.
    check_positions(
        &[
            ("second_argument", wrapper_position(FIRST, CALL, 4)?),
            (
                "first_argument",
                wrapper_position(
                    "fn take(y: u64, z: u64) -> u64 { z }",
                    "take(\n        x * 3,\n        x,\n    )",
                    4,
                )?,
            ),
            (
                "second_element",
                wrapper_position("", "[\n        x,\n        x * 3,\n    ][0]", 4)?,
            ),
            ("joined_argument", wrapper_position(FIRST, JOINED, 4)?),
            ("direct_argument", direct_position("_b", "a", 5)?),
        ],
        ExposureClass::WeaklyExposed,
        include_str!(
            "../../../fixtures/evidence-promotion-honesty-corpus/reports/23718-discarded-position.json"
        ),
    )
}

#[test]
fn wrapper_pin_catches_positions_the_tail_consumes() -> Result<(), String> {
    let sum = "fn first(a: u64, b: u64) -> u64 { a + b }";
    check_positions(
        &[
            // 12 before, 16 after.
            (
                "sum",
                wrapper_position(
                    "fn add(a: u64, b: u64) -> u64 { a + b }",
                    "add(\n        x,\n        x * 3,\n    )",
                    16,
                )?,
            ),
            // 8 before, 12 after, even with the same parameter names.
            (
                "underscore",
                wrapper_position("fn first(a: u64, _b: u64) -> u64 { _b }", CALL, 12)?,
            ),
            (
                "selected_element",
                wrapper_position("", "[\n        x,\n        x * 3,\n    ][1]", 12)?,
            ),
            ("joined_sum", wrapper_position(sum, JOINED, 16)?),
            // #23527 pins the old value. It fails after the edit (12 vs 11).
            ("direct_sum", direct_position("b", "a + b", 11)?),
        ],
        ExposureClass::Exposed,
        include_str!(
            "../../../fixtures/evidence-promotion-honesty-corpus/reports/23718-consumed-position.json"
        ),
    )
}

// #23527 leaves generic callees and unexamined bodies alone even if these
// particular tests pass on both sides. The parameter syntax can be generic
// without a type parameter list.
#[test]
fn a_generic_callee_or_one_with_statements_keeps_its_reading() -> Result<(), String> {
    for callee in [
        "fn first<T>(a: T, _b: T) -> T { a }",
        "fn first(a: u64, _b: impl Copy) -> u64 { a }",
        "fn first(a: u64, b: u64) -> u64 { let _ = b; a }",
    ] {
        assert_eq!(
            wrapper_position(callee, CALL, 4)?.class,
            ExposureClass::Exposed,
            "{callee}"
        );
    }
    Ok(())
}

#[test]
fn an_edit_that_also_changes_the_selection_keeps_its_credit() -> Result<(), String> {
    let both = "fn first(a: u64, _b: u64) -> u64 { a }
fn add(a: u64, b: u64) -> u64 { a + b }";
    for (callee, before, after) in [
        (both, "add(x, x * 2)", "first(x, x * 3)"),
        (FIRST, "first(1, x * 2)", "first(x, x * 3)"),
        ("", "[x, x * 2][1]", "[x, x * 3][0]"),
        // The selected x looks identical, but losing the binding changes it.
        (FIRST, "let x = 5; first(x, x * 2)", "first(x, x * 3)"),
        ("", "let x = 5; [x, x * 2][0]", "[x, x * 3][0]"),
    ] {
        // The pin sees 12, 1, 8 or 5 before, and 4 after.
        let finding = wrapper_edit(callee, after, 4, 4, (before, after))?;
        assert_eq!(finding.ripr.propagate.state, StageState::Yes, "{before}");
        assert_eq!(finding.class, ExposureClass::Exposed, "{before}");
    }
    Ok(())
}

#[test]
fn evaluating_an_unused_position_can_still_fail_or_call_another_function() -> Result<(), String> {
    // The old product overflows in a debug build, the new one fits.
    let large = 7_000_000_000_000_000_000;
    let overflow = wrapper_edit(
        FIRST,
        "first(\n        x,\n        x * 2,\n    )",
        large,
        large,
        ("x * 3", "x * 2"),
    )?;
    assert_eq!(overflow.class, ExposureClass::Exposed);
    for (callee, tail, pin) in [
        // A local shadows the selector and adds both arguments.
        (
            FIRST,
            "let first = |a: u64, b: u64| a + b;\n    first(\n        x,\n        x * 3,\n    )",
            16,
        ),
        (
            "fn first(a: u64, _b: u64) -> u64 { a }\nfn observe(v: u64) -> u64 { assert!(v > 10); v }",
            "first(\n        x,\n        observe(x * 3),\n    )",
            4,
        ),
        (
            "",
            "[\n        x,\n        x * 3,\n    ][(x == 4) as usize]",
            12,
        ),
    ] {
        assert_eq!(
            wrapper_position(callee, tail, pin)?.class,
            ExposureClass::Exposed,
            "{tail}"
        );
    }
    Ok(())
}

const SHAPE: &str = "#[derive(Debug, Clone, PartialEq)]
pub struct Shape {
    pub width: i64,
    pub height: i64,
}

impl Shape {
    pub fn new(width: i64, height: i64) -> Self {
        Self { width, height }
    }

    pub fn height(&self) -> i64 {
        self.height
    }

    pub fn area(&self) -> i64 {
        self.width * self.height
    }

    pub fn with_height(mut self, height: i64) -> Self {
        self.height = height;
        self
    }

    pub fn spread(mut self, by: i64) -> Self {
        self.height = self.width + by;
        self
    }

    pub fn grown(&self) -> Shape {
        BUILT
    }
}
";

/// Whether the changed line of `built` (its `* 2` was `* 3`) reads `exposed`
/// under a test with these statements.
fn is_exposed(lib: &str, statements: &str) -> Result<bool, String> {
    let suite = format!("use demo::*;\n\n#[test]\nfn grows() {{\n    {statements}\n}}\n");
    let found = findings(lib, Some(("tests/shapes.rs", &suite)), "* 3", "* 2")?;
    if found.is_empty() {
        return Err(format!("premise: a finding under {statements}"));
    }
    Ok(found
        .iter()
        .any(|finding| finding.class == ExposureClass::Exposed))
}

fn all_read(exposed: bool, rows: &[(String, &str)]) -> Result<(), String> {
    for (lib, statements) in rows {
        if is_exposed(lib, statements)? != exposed {
            return Err(format!(
                "expected exposed = {exposed} for {statements}\n{lib}"
            ));
        }
    }
    Ok(())
}

fn shape(built: &str) -> String {
    SHAPE.replace("BUILT", built)
}

const CONSTRUCTOR: &str = "Shape::new(self.width * 2, self.height)";
const LITERAL: &str = "Shape { width: self.width * 2, height: self.height }";

#[test]
fn a_read_of_an_unchanged_part_does_not_confirm_the_change() -> Result<(), String> {
    let several_lines = "Self::new(
            self.width * 2,
            self.height,
        )";
    let early_exit = "if self.height > 9 {
            return Shape::new(0, 0);
        }
        Shape::new(self.width * 2, self.height)";
    all_read(
        false,
        &[
            (shape(CONSTRUCTOR), "assert_eq!(Shape::new(5, 2).grown().height, 2);"),
            (shape(CONSTRUCTOR), "assert_eq!(Shape::new(5, 2).grown().height(), 2);"),
            (
                shape(CONSTRUCTOR),
                "let start = Shape::new(5, 2);\n    let end = start.grown();\n    assert_eq!(end.height, Shape::new(7, 2).height);",
            ),
            (
                shape(CONSTRUCTOR),
                "assert_eq!(Shape::new(5, 2).grown().with_height(3).height, 3);",
            ),
            (
                shape(CONSTRUCTOR),
                "let end = Shape::new(5, 2).grown();\n    assert_eq!(vec![end.height], [2]);",
            ),
            // The whole body on one line.
            (
                shape(CONSTRUCTOR).replace(
                    "{\n        Shape::new(self.width * 2, self.height)\n    }",
                    "{ Shape::new(self.width * 2, self.height) }",
                ),
                "assert_eq!(Shape::new(5, 2).grown().height, 2);",
            ),
            (shape(several_lines), "assert_eq!(Shape::new(5, 2).grown().height, 2);"),
            (shape(early_exit), "assert_eq!(Shape::new(5, 2).grown().height, 2);"),
            (
                shape(&format!("{CONSTRUCTOR} // doubled")),
                "assert_eq!(Shape::new(5, 2).grown().height, 2);",
            ),
            (
                shape("Shape::new(self.width * 2,\n            self.height)"),
                "assert_eq!(Shape::new(5, 2).grown().height, 2);",
            ),
            (
                shape("Shape::new(\n            self.width * 2, self.height,\n        )"),
                "assert_eq!(Shape::new(5, 2).grown().height, 2);",
            ),
            (
                shape("Shape::new(self.width * 2, 0).with_height(self.height)"),
                "assert_eq!(Shape::new(5, 2).grown().height, 2);",
            ),
            (
                shape(LITERAL),
                "assert_eq!(Shape { width: 5, height: 2 }.grown().height, 2);",
            ),
            (
                shape(CONSTRUCTOR).replace("Self { width, height }", "Self { width: height, height: width }"),
                "assert_eq!(Shape::new(2, 5).grown().width, 2);",
            ),
            (
                shape(&format!("Some({CONSTRUCTOR})")).replace("grown(&self) -> Shape", "grown(&self) -> Option<Shape>"),
                "assert_eq!(Shape::new(5, 2).grown().map(|shape| shape.height), Some(2));",
            ),
            (
                "pub fn split(total: i64, count: i64) -> (i64, i64) {\n    (total * 2, count)\n}\n".to_string(),
                "let total = 5;\n    let count = 2;\n    assert_eq!(split(total, count).1, count);",
            ),
            (
                "pub struct Pair(pub i64, pub i64);\n\npub fn grown(from: &Pair) -> Pair {\n    Pair(from.0 * 2, from.1)\n}\n".to_string(),
                "let end = grown(&Pair(5, 2));\n    assert_eq!(end.1, Pair(7, 2).1);",
            ),
        ],
    )
}

#[test]
fn a_read_of_the_changed_part_keeps_the_credit() -> Result<(), String> {
    all_read(
        true,
        &[
            (
                shape(CONSTRUCTOR),
                "assert_eq!(Shape::new(5, 2).grown().width, 10);",
            ),
            (
                shape(CONSTRUCTOR),
                "assert_eq!(Shape::new(5, 2).grown(), Shape::new(10, 2));",
            ),
            // The getter reads the changed field as well.
            (
                shape(CONSTRUCTOR),
                "assert_eq!(Shape::new(5, 2).grown().area(), 20);",
            ),
            // The closure of the setter binds the name of its parameter again.
            (
                shape("Shape::new(self.width, 0).with_height(Some(self.width * 2))").replace(
                    "height: i64) -> Self {\n        self.height = height;",
                    "height: Option<i64>) -> Self {\n        self.height = height.map(|height| height + 1).unwrap_or(0);",
                ),
                "assert_eq!(Shape::new(5, 2).grown().height, 11);",
            ),
            // One assertion compares both parts.
            (
                shape(CONSTRUCTOR),
                "let end = Shape::new(5, 2).grown();\n    assert_eq!(end.height + end.width, Shape::new(10, 2).height + 10);",
            ),
            // The changed part reaches the read through another local.
            (
                shape(CONSTRUCTOR),
                "let end = Shape::new(5, 2).grown();\n    let seen = end.width;\n    assert_eq!(seen, Shape::new(10, 2).width);",
            ),
            // A test that rewrites the result may store the changed part.
            (
                shape(CONSTRUCTOR),
                "let mut end = Shape::new(5, 2).grown();\n    end.height = end.width;\n    assert_eq!(end.height, Shape::new(1, 10).height);",
            ),
            // The constructor and the setter mix their inputs.
            (
                shape(CONSTRUCTOR).replace(
                    "Self { width, height }",
                    "Self { width, height: height + width }",
                ),
                "assert_eq!(Shape::new(5, 2).grown().height, 17);",
            ),
            (
                shape("Shape::new(self.width * 2, 0).spread(1)"),
                "assert_eq!(Shape::new(5, 2).grown().height, 11);",
            ),
            (
                shape(CONSTRUCTOR),
                "assert_eq!(Shape::new(5, 2).grown().spread(1).height, 11);",
            ),
            (
                shape(LITERAL),
                "assert_eq!(Shape { width: 5, height: 2 }.grown().width, 10);",
            ),
            // Another assertion of the same test reads the changed part.
            (
                shape(CONSTRUCTOR),
                "assert_eq!(Shape::new(5, 2).grown().height, 2);\n    assert_eq!(Shape::new(5, 2).grown().width, 10);",
            ),
        ],
    )
}

#[test]
fn a_result_the_test_carries_elsewhere_keeps_the_credit() -> Result<(), String> {
    let with_helper = format!(
        "{}\npub fn width_after(shape: &Shape) -> i64 {{\n    shape.grown().width\n}}\n",
        shape(CONSTRUCTOR)
    );
    let plain = shape(CONSTRUCTOR);
    let mut rows = vec![(
        with_helper,
        "assert_eq!((Shape::new(5, 2).grown().height, width_after(&Shape::new(5, 2))), (2, 10));",
    )];
    rows.extend(
        [
            "let mut sum = 0;\n    sum += Shape::new(5, 2).grown().width;\n    assert_eq!((Shape::new(5, 2).grown().height, sum), (2, 10));",
            "let seen = std::cell::Cell::new(0);\n    seen.set(Shape::new(5, 2).grown().width);\n    assert_eq!((Shape::new(5, 2).grown().height, seen.get()), (2, 10));",
            "let wide = |shape: &Shape| shape.grown().width;\n    assert_eq!((Shape::new(5, 2).grown().height, wide(&Shape::new(5, 2))), (2, 10));",
            "let Shape { width, .. } = Shape::new(5, 2).grown();\n    assert_eq!((Shape::new(5, 2).grown().height, width), (2, 10));",
        ]
        .map(|statements| (plain.clone(), statements)),
    );
    all_read(true, &rows)
}

/// ripr cannot credit the second check of each row by itself, so the credit
/// of the first stands for it.
#[test]
fn a_check_ripr_cannot_credit_keeps_the_credit_of_another() -> Result<(), String> {
    let plain = shape(CONSTRUCTOR);
    let blind = "let start = Shape::new(5, 2);\n    assert_eq!(start.grown().height, 2);\n    ";
    let generic =
        format!("{plain}\npub fn wide<T>(shape: &Shape) -> i64 {{\n    shape.grown().width\n}}\n");
    let display = format!(
        "{plain}\nimpl std::fmt::Display for Shape {{\n    fn fmt(&self, out: &mut std::fmt::Formatter) -> std::fmt::Result {{\n        write!(out, \"{{}}\", self.grown().width)\n    }}\n}}\n"
    );
    let rows = [
        (&plain, "let wide = start.grown().width;\n    assert_eq!(wide, 10);"),
        (&plain, "assert!(start.grown().area() == 20);"),
        (&plain, "let end = start.grown();\n    assert_eq!(end.area(), 20);"),
        (&plain, "assert_eq!(vec![start.grown().width], [10]);"),
        (&plain, "assert_eq!(format!(\"{}\", start.grown().width), \"10\");"),
        (&plain, "let end = start.grown();\n    assert_eq!(format!(\"{end:?}\"), \"Shape { width: 10, height: 2 }\");"),
        (&plain, "assert_eq!(Some(&start).map(Shape::grown).unwrap().width, 10);"),
        (&plain, "}\n\n#[test]\nfn widens() {\n    let wide = Shape::new(5, 2).grown().width;\n    assert_eq!(wide, 10);"),
        (&generic, "assert_eq!(wide::<i64>(&start), 10);"),
        (&generic, "assert_eq!(Some(&start).map(wide::<i64>), Some(10));"),
        (&display, "assert_eq!(start.to_string(), \"10\");"),
    ]
    .map(|(lib, check)| (lib.clone(), format!("{blind}{check}")));
    all_read(
        true,
        &rows
            .iter()
            .map(|(lib, statements)| (lib.clone(), statements.as_str()))
            .collect::<Vec<_>>(),
    )
}

/// Another test runs the owner without naming it.
#[test]
fn an_owner_that_anything_else_runs_keeps_the_credit() -> Result<(), String> {
    let plain = shape(CONSTRUCTOR);
    let blind = "assert_eq!(Shape::new(5, 2).grown().height, 2);";
    let wrapped = format!(
        "{plain}\npub fn width_after(shape: &Shape) -> i64 {{\n    shape.grown().width\n}}\n"
    );
    let stored = format!(
        "{plain}\npub static GROWN: std::sync::LazyLock<Shape> =\n    std::sync::LazyLock::new(|| Shape::new(5, 2).grown());\n"
    );
    let through_trait = format!(
        "{wrapped}\npub struct Card(pub Shape);\n\nimpl std::fmt::Display for Card {{\n    fn fmt(&self, out: &mut std::fmt::Formatter) -> std::fmt::Result {{\n        let wide = width_after(&self.0);\n        write!(out, \"{{}}\", wide)\n    }}\n}}\n"
    );
    let converted = format!(
        "{}\npub struct Seed(pub i64, pub i64);\n\nimpl From<Seed> for Shape {{\n    fn from(seed: Seed) -> Shape {{\n        Shape::new(seed.0 * 2, seed.1)\n    }}\n}}\n",
        shape("self.clone()")
    );
    let rows = [
        (
            &wrapped,
            format!("{blind}\n}}\n\n#[test]\nfn widens() {{\n    assert_eq!(width_after(&Shape::new(5, 2)), 10);"),
        ),
        (&stored, format!("{blind}\n    assert_eq!(GROWN.width, 10);")),
        (
            &through_trait,
            format!("{blind}\n    assert_eq!(Card(Shape::new(5, 2)).to_string(), \"10\");"),
        ),
        (
            &converted,
            "assert_eq!(Shape::from(Seed(5, 2)).height, Shape::new(5, 2).height);\n    let made: Shape = Seed(5, 2).into();\n    assert_eq!(made.width, 10);".to_string(),
        ),
    ];
    all_read(
        true,
        &rows
            .iter()
            .map(|(lib, statements)| ((*lib).clone(), statements.as_str()))
            .collect::<Vec<_>>(),
    )
}

/// Each row's changed part shows outside the test's own reads: in a README or
/// doc example, through a name in an attribute, on drop, or as a panic.
#[test]
fn a_mention_or_a_drop_that_may_show_the_change_keeps_the_credit() -> Result<(), String> {
    let plain = shape(CONSTRUCTOR);
    let blind = "assert_eq!(Shape::new(5, 2).grown().height, 2);";
    all_read(
        true,
        &[
            (
                format!("#![cfg_attr(doctest, doc = include_str!(\"../README.md\"))]\n{plain}"),
                blind,
            ),
            (
                format!(
                    "{plain}\n#[derive(Debug)] #[doc = \"```\\nassert_eq!(demo::Shape::new(5, 2).grown().width, 10);\\n```\"]\npub struct Guide;\n"
                ),
                blind,
            ),
            (
                format!(
                    "{plain}\nimpl Drop for Shape {{\n    fn drop(&mut self) {{\n        assert!(self.width != 15);\n    }}\n}}\n"
                ),
                blind,
            ),
            (
                plain.replace("i64", "u8"),
                "assert_eq!(Shape::new(100, 2).grown().height, 2);",
            ),
            (
                plain.clone(),
                "assert_eq!(Shape::new(4_000_000_000_000_000_000, 2).grown().height, 2);",
            ),
        ],
    )
}

/// The old code still holds the shared value, which its count shows.
#[test]
fn a_shared_value_the_change_lets_go_keeps_the_credit() -> Result<(), String> {
    let lib = "use std::rc::Rc;

pub struct Slot {
    pub data: Option<Rc<i64>>,
    pub page: i64,
}

impl Slot {
    pub fn new(data: Option<Rc<i64>>, page: i64) -> Slot {
        Slot { data, page }
    }
}

pub fn released(from: Slot) -> Slot {
    Slot::new(None, from.page)
}
";
    let suite = "use demo::*;
use std::rc::Rc;

#[test]
fn releases() {
    let data = Rc::new(1);
    let slot = released(Slot::new(Some(data.clone()), 3));
    assert_eq!(slot.page, Slot::new(None, 3).page);
    assert_eq!(Rc::strong_count(&data), 1);
}
";
    let found = findings(
        lib,
        Some(("tests/slots.rs", suite)),
        "new(from.data",
        "new(None",
    )?;
    if found
        .iter()
        .all(|finding| finding.class != ExposureClass::Exposed)
    {
        return Err(format!("the count shows the change: {found:?}"));
    }
    Ok(())
}

/// `C::CODE` reads the changed argument through its type, not its name.
#[test]
fn a_part_fed_through_a_type_keeps_the_credit() -> Result<(), String> {
    let lib = "pub trait Currency {
    const CODE: &'static str;
}

pub struct Usd;
pub struct Eur;

impl Currency for Usd {
    const CODE: &'static str = \"USD\";
}

impl Currency for Eur {
    const CODE: &'static str = \"EUR\";
}

pub struct Price {
    pub cents: i64,
    pub code: &'static str,
}

impl Price {
    pub fn new<C: Currency>(cents: i64, _currency: C) -> Self {
        Self { cents, code: C::CODE }
    }
}

pub fn list_price(cents: i64) -> Price {
    Price::new(cents, Usd)
}
";
    let suite = "use demo::*;

#[test]
fn lists() {
    assert_eq!(list_price(300).code, Price::new(1, Usd).code);
}
";
    let found = findings(
        lib,
        Some(("tests/prices.rs", suite)),
        "new(cents, Eur",
        "new(cents, Usd",
    )?;
    if found
        .iter()
        .all(|finding| finding.class != ExposureClass::Exposed)
    {
        return Err(format!("the test compares the changed code: {found:?}"));
    }
    Ok(())
}

/// Another spelling of a parameter, and a `Some` that is not the standard one.
#[test]
fn a_part_fed_under_an_unusual_name_keeps_the_credit() -> Result<(), String> {
    let grown = "assert_eq!(Shape::new(5, 2).grown().height, 10);";
    all_read(
        true,
        &[
            (
                shape(CONSTRUCTOR)
                    .replace("Self { width, height }", "Self { width, height: r#width }"),
                grown,
            ),
            (
                format!(
                    "{}\n#[allow(non_snake_case)]\npub fn Some(shape: Shape) -> Shape {{\n    Shape {{ width: shape.width, height: shape.width }}\n}}\n",
                    shape(CONSTRUCTOR)
                        .replace("Self { width, height }", "Some(Self { width, height })")
                ),
                grown,
            ),
        ],
    )
}

/// A closure or an import hides the free function of its name and mixes the
/// inputs.
#[test]
fn a_part_built_by_another_item_of_a_functions_name_keeps_the_credit() -> Result<(), String> {
    let suite = "use demo::*;

#[test]
fn squares() {
    assert_eq!(squared(&size(5, 2)).high, size(1, 10).high);
}
";
    for hides in [
        "let size = |wide: i64, high: i64| size(wide, if high > 0 { wide } else { high });",
        "use squares::square as size;",
    ] {
        let lib = format!(
            "pub struct Size {{
    pub wide: i64,
    pub high: i64,
}}

pub fn size(wide: i64, high: i64) -> Size {{
    Size {{ wide, high }}
}}

pub mod squares {{
    pub fn square(wide: i64, high: i64) -> super::Size {{
        super::Size {{ wide, high: if high > 0 {{ wide }} else {{ high }} }}
    }}
}}

pub fn squared(from: &Size) -> Size {{
    {hides}
    size(from.wide * 2, from.high)
}}
"
        );
        let found = findings(
            &lib,
            Some(("tests/sizes.rs", suite)),
            "size(from.wide * 3",
            "size(from.wide * 2",
        )?;
        if found
            .iter()
            .all(|finding| finding.class != ExposureClass::Exposed)
        {
            return Err(format!("{hides}: the height shows the change: {found:?}"));
        }
    }
    Ok(())
}

/// A deleted line leaves its finding on a line that may hold only a comment.
#[test]
fn a_finding_on_a_comment_line_is_read_without_a_crash() -> Result<(), String> {
    let lib = "pub struct Pair(pub i64, pub i64);

pub fn grown(from: &Pair) -> Pair {
    // no early return

    Pair(from.0 * 2, from.1)
}
";
    let diff = "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -4,4 +4,3 @@
-    if from.0 == 7 { return Pair(1, from.1); }
     // no early return
\x20
     Pair(from.0 * 2, from.1)
";
    let suite =
        "use demo::*;\n\n#[test]\nfn grows() {\n    assert_eq!(grown(&Pair(7, 2)).1, 2);\n}\n";
    let repo = TempRepo::create(&[("src/lib.rs", lib), ("tests/shapes.rs", suite)], diff)?;
    let output = check(&repo)?;
    if output.is_empty() {
        return Err("premise: a finding for the deleted line".to_string());
    }
    if output
        .iter()
        .any(|finding| format!("{finding:?}").contains("internal error"))
    {
        return Err(format!("the reader crashed: {output:?}"));
    }
    Ok(())
}

/// The old line of each row panics or writes, so a test of another part fails.
#[test]
fn a_changed_part_that_may_panic_or_write_keeps_the_credit() -> Result<(), String> {
    all_read(
        true,
        &[
            (
                shape("Shape::new([4, 6][self.width as usize * 2 - 1], self.height)"),
                "assert_eq!(Shape::new(1, 2).grown().height, 2);",
            ),
            // Three times the input overflows.
            (
                shape(CONSTRUCTOR),
                "assert_eq!(Shape::new(i64::MAX / 2, 2).grown().height, 2);",
            ),
            // The same through a function the test names.
            (
                format!(
                    "{}\npub fn widest() -> Shape {{\n    Shape::new(0x3000_0000_0000_0000, 2)\n}}\n",
                    shape(CONSTRUCTOR)
                ),
                "assert_eq!(widest().grown().height, 2);",
            ),
            // A product of ordinary numbers does not fit 32 bits.
            (
                shape("Shape::new(self.width * 2 * 24 * 3600 * 1000, self.height)")
                    .replace("i64", "i32"),
                "assert_eq!(Shape::new(9, 2).grown().height, 2);",
            ),
            // The owner has made the number large before the changed line.
            (
                shape("let wide = self.width * 1024 * 1024;\n        Shape::new(wide * 2, self.height)")
                    .replace("i64", "u32"),
                "assert_eq!(Shape::new(1100, 2).grown().height, 2);",
            ),
            (
                format!(
                    "{}\nimpl Shape {{\n    pub fn parse(text: &str) -> Shape {{\n        Shape::new(text.parse().unwrap(), 2)\n    }}\n}}\n",
                    shape(CONSTRUCTOR).replace("i64", "u32")
                ),
                "assert_eq!(Shape::parse(\"2000000000\").grown().height, 2);",
            ),
            // The type's own `from_str` does not vouch for that of a number.
            (
                format!(
                    "{}\nimpl std::str::FromStr for Shape {{\n    type Err = String;\n    fn from_str(text: &str) -> Result<Self, String> {{\n        Err(text.to_string())\n    }}\n}}\n",
                    shape(CONSTRUCTOR).replace("i64", "u32")
                ),
                "use std::str::FromStr;\n    let wide = u32::from_str(\"2000000000\").unwrap();\n    assert_eq!(Shape::new(wide, 2).grown().height, 2);",
            ),
            (
                shape(CONSTRUCTOR).replace("i64", "u32"),
                "let wide = Some(\"2000000000\").map(str::parse::<u32>).unwrap().unwrap();\n    assert_eq!(Shape::new(wide, 2).grown().height, 2);",
            ),
            // The type's own `map` takes that function as well.
            (
                format!(
                    "{}\nimpl Shape {{\n    pub fn map(self, change: fn(u32) -> u32) -> Shape {{\n        Shape::new(change(self.width), self.height)\n    }}\n}}\n",
                    shape(CONSTRUCTOR).replace("i64", "u32")
                ),
                "let wide = Some(\"2000000000\").map(str::parse::<u32>).unwrap().unwrap();\n    assert_eq!(Shape::new(wide, 2).grown().height, 2);",
            ),
            // A loop repeats an earlier step.
            (
                shape("let mut wide = self.width;\n        for _ in 0..9 {\n            wide = wide * 10;\n        }\n        Shape::new(wide * 2, self.height)").replace("i64", "u32"),
                "assert_eq!(Shape::new(1, 2).grown().height, 2);",
            ),
            // The input is computed.
            (
                shape(CONSTRUCTOR).replace("i64", "u32"),
                "assert_eq!(Shape::new(-1i32 as u32 / 2, 2).grown().height, 2);",
            ),
            // A constant that is not written as one.
            (
                format!(
                    "{}\n#[allow(non_upper_case_globals)]\npub const large_width: u32 = 2_000_000_000;\n",
                    shape(CONSTRUCTOR).replace("i64", "u32")
                ),
                "assert_eq!(Shape::new(large_width, 2).grown().height, 2);",
            ),
            (
                format!(
                    "{}\npub const _WIDEST: u32 = 2_000_000_000;\n",
                    shape(CONSTRUCTOR).replace("i64", "u32")
                ),
                "assert_eq!(Shape::new(_WIDEST, 2).grown().height, 2);",
            ),
            // `3 - 4` of an unsigned type.
            (
                shape("Shape::new(self.width - 2 * 2, self.height)").replace("i64", "u64"),
                "assert_eq!(Shape::new(5, 2).grown().height, 2);",
            ),
            (
                shape("Shape::new(self.width / (self.height * 2 - 6), self.height)"),
                "assert_eq!(Shape::new(5, 2).grown().height, 2);",
            ),
            (
                shape(CONSTRUCTOR).replace(
                    "Self { width, height }",
                    "Self { width: 60 / (width - 15), height }",
                ),
                "assert_eq!(Shape::new(5, 2).grown().height, 2);",
            ),
        ],
    )
}
