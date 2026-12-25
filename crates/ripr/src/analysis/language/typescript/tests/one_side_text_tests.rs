//! #21141 / RIPR-SPEC-0243, changed-line shapes: a line that was added or
//! deleted, or replaced in a larger edit, writes text the other version lacks.

use super::*;

/// The class of the row that holds `row` in the edit from `old` to `new`.
/// Every row between the first and the last difference counts as changed.
fn edited(
    label: &str,
    old: &str,
    new: &str,
    row: &str,
    test_body: &str,
) -> Result<ExposureClass, String> {
    edited_beside(label, (old, new), row, test_body, None)
}

fn edited_beside(
    label: &str,
    (old, new): (&str, &str),
    row: &str,
    test_body: &str,
    other_file: Option<ChangedFile>,
) -> Result<ExposureClass, String> {
    let root = ts_unique_tempdir(label)?;
    let before: Vec<&str> = old.lines().collect();
    let after: Vec<&str> = new.lines().collect();
    let same = |pairs: &mut dyn Iterator<Item = (&&str, &&str)>| {
        pairs.take_while(|(old, new)| old == new).count()
    };
    let head = same(&mut before.iter().zip(&after));
    let tail = same(&mut before[head..].iter().rev().zip(after[head..].iter().rev()));
    let side = |rows: &[&str], new_side: Option<usize>| {
        rows[head..rows.len() - tail]
            .iter()
            .enumerate()
            .map(|(index, text)| crate::analysis::diff::ChangedLine {
                line: head + index + 1,
                text: (*text).to_string(),
                new_side_line: new_side.unwrap_or(head + index + 1),
            })
            .collect::<Vec<_>>()
    };
    let changed = ChangedFile {
        path: PathBuf::from("src/f.ts"),
        added_lines: side(&after, None),
        removed_lines: side(&before, Some(head + 1)),
    };
    ts_write_file(&root.join("src/f.ts"), new)?;
    ts_write_file(
        &root.join("test/f.test.ts"),
        &format!(
            "import {{ expect, test }} from \"vitest\";\nimport {{ f }} from \"../src/f\";\n\ntest(\"x\", () => {{\n  {test_body}\n}});\n"
        ),
    )?;
    let mut files = vec![changed];
    if let Some(other) = other_file {
        let text: Vec<&str> = other
            .added_lines
            .iter()
            .map(|line| line.text.as_str())
            .collect();
        ts_write_file(&root.join(&other.path), &text.join("\n"))?;
        files.push(other);
    }
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &files,
    );
    let _ = std::fs::remove_dir_all(&root);
    let findings = result?.findings;
    let found = findings
        .iter()
        .find(|finding| finding.probe.expression.contains(row))
        .map(|finding| finding.class.clone());
    found.ok_or_else(|| {
        let rows: Vec<&str> = findings
            .iter()
            .map(|finding| finding.probe.expression.as_str())
            .collect();
        format!("{label}: no finding holds {row}: {rows:?}")
    })
}

/// `f` with `rows` between the first statement and the return.
fn with(rows: &str) -> String {
    format!(
        "export function f(name: string, on?: boolean): string {{\n  let text = name + \"=\";\n{rows}  return text;\n}}\n"
    )
}

const BLOCK: &str = "  if (on) {\n    text += \"; HttpOnly\";\n  }\n";
const EXPECTS: &str = "expect(f(\"a\", true)).toBe(\"a=; HttpOnly\");";

#[test]
fn a_line_that_writes_new_text_is_credited_by_the_test_that_expects_it() -> Result<(), String> {
    let row = "; HttpOnly";
    for (label, old, new) in [
        ("one-side-added", with(""), with(BLOCK)),
        ("one-side-deleted", with(BLOCK), with("")),
        (
            "one-side-replaced",
            with("  text += \"!\";\n  if (!on) {\n    text += \"?\";\n  }\n"),
            with(BLOCK),
        ),
        // The label of a `case` compares its text, it does not write it.
        (
            "one-side-case",
            with("  switch (name) {\n    case \"httponly\":\n  }\n"),
            with(
                "  switch (name) {\n    case \"httponly\": {\n      text += \"; HttpOnly\";\n      break;\n    }\n  }\n",
            ),
        ),
    ] {
        let test = if label == "one-side-case" {
            "expect(f(\"httponly\")).toBe(\"httponly=; HttpOnly\");"
        } else {
            EXPECTS
        };
        assert_eq!(
            edited(label, &old, &new, row, test)?,
            ExposureClass::Exposed,
            "{label}"
        );
    }
    Ok(())
}

#[test]
fn the_added_condition_keeps_its_own_reading() -> Result<(), String> {
    assert_ne!(
        edited("one-side-if", &with(""), &with(BLOCK), "if (on)", EXPECTS)?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn text_that_can_come_from_elsewhere_is_not_credited() -> Result<(), String> {
    let row = "HttpOnly";
    for (label, old, new, test) in [
        // The edit only moved the text, or spelled it another way.
        (
            "one-side-moved",
            &with("  text += \"; HttpOnly\";\n"),
            &with(BLOCK),
            EXPECTS,
        ),
        (
            "one-side-spelled",
            &with("  text += attr(\"HttpOnly\");\n"),
            &with(BLOCK),
            EXPECTS,
        ),
        // An imported helper may have written it.
        (
            "one-side-inlined",
            &format!(
                "import {{ flags }} from \"./flags\";\n{}",
                with("  text += flags(on);\n")
            ),
            &format!("import {{ flags }} from \"./flags\";\n{}", with(BLOCK)),
            EXPECTS,
        ),
        (
            "one-side-import-row",
            &format!(
                "import {{ flags }} from \"./flags\";\n{}",
                with("  text += flags(on);\n")
            ),
            &with(BLOCK),
            EXPECTS,
        ),
        // An unchanged line writes it too.
        (
            "one-side-twice",
            &with("  if (name) text += \"; HttpOnly\";\n"),
            &with(&format!("{BLOCK}  if (name) text += \"; HttpOnly\";\n")),
            EXPECTS,
        ),
        // The test hands the text in.
        (
            "one-side-input",
            &with(""),
            &with(BLOCK),
            "expect(f(\"; HttpOnly\")).toBe(\"; HttpOnly=\");",
        ),
        // The line writes the text only sometimes.
        (
            "one-side-choice",
            &with(""),
            &with("  text += on ? \"; HttpOnly\" : \"\";\n"),
            EXPECTS,
        ),
        (
            "one-side-guarded",
            &with(""),
            &with("  if (on) text += \"; HttpOnly\";\n"),
            EXPECTS,
        ),
        // The expected value lacks the text, or is not exact.
        (
            "one-side-lacks",
            &with(""),
            &with(BLOCK),
            "expect(f(\"a\")).toBe(\"a=\");",
        ),
        (
            "one-side-loose",
            &with(""),
            &with(BLOCK),
            "expect(f(\"a\", true)).toBeTruthy();",
        ),
    ] {
        assert_ne!(
            edited(label, old, new, row, test)?,
            ExposureClass::Exposed,
            "{label}"
        );
    }
    Ok(())
}

#[test]
fn text_a_changed_line_of_another_module_held_is_not_credited() -> Result<(), String> {
    let line = |text: &str| crate::analysis::diff::ChangedLine {
        line: 1,
        text: text.to_string(),
        new_side_line: 1,
    };
    let other = |removed: &str| ChangedFile {
        path: PathBuf::from("src/parts.ts"),
        added_lines: vec![line("export const size = 2;")],
        removed_lines: vec![line(removed)],
    };
    for (removed, credited) in [
        ("export const flag = \"; HttpOnly\";", false),
        ("export const size = 1;", true),
    ] {
        let class = edited_beside(
            "one-side-other-file",
            (&with(""), &with(BLOCK)),
            "; HttpOnly",
            EXPECTS,
            Some(other(removed)),
        )?;
        assert_eq!(class == ExposureClass::Exposed, credited, "{removed}");
    }
    Ok(())
}
