//! #21009, #21141 / RIPR-SPEC-0243, changed-line shapes: an exact assertion that
//! only one version of the changed line can satisfy.

use super::*;

/// The class of the row that holds `row` in the edit from `old` to `new`, for
/// a test file with `test_body` in one `test`. Rows between the first and the
/// last difference count as changed.
fn edited(
    label: &str,
    old: &str,
    new: &str,
    row: &str,
    test_body: &str,
) -> Result<ExposureClass, String> {
    edited_with(label, (old, new), row, "", test_body)
}

fn edited_with(
    label: &str,
    (old, new): (&str, &str),
    row: &str,
    test_file_scope: &str,
    test_body: &str,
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
        &root.join("src/label.ts"),
        "export const label = (v: any) => \"Path\";\n",
    )?;
    ts_write_file(
        &root.join("test/f.test.ts"),
        &format!(
            "import {{ expect, test }} from \"vitest\";\nimport {{ f }} from \"../src/f\";\n{test_file_scope}\ntest(\"x\", () => {{\n  {test_body}\n}});\n"
        ),
    )?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed],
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

/// Wrapping the line only indents it, so the new condition is the change
/// (RIPR-SPEC-0348 Rule 8).
#[test]
fn wrapping_the_line_reports_only_the_condition() -> Result<(), String> {
    let (old, new) = (with("  text += \"; HttpOnly\";\n"), with(BLOCK));
    assert_ne!(
        edited("one-side-moved", &old, &new, "if (on)", EXPECTS)?,
        ExposureClass::Exposed
    );
    assert!(
        edited("one-side-moved", &old, &new, "HttpOnly", EXPECTS)
            .is_err_and(|reason| reason.contains("no finding holds HttpOnly"))
    );
    Ok(())
}

#[test]
fn text_that_can_come_from_elsewhere_is_not_credited() -> Result<(), String> {
    let row = "HttpOnly";
    for (label, old, new, test) in [
        // The edit only spelled the text another way.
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

/// `f` returns its first value, or `other` when it gets a truthy argument.
fn either(module: &str, first: &str, other: &str) -> String {
    format!(
        "{module}export function f(v?: any, w?: any): any {{\n  let out = \"{first}\"; // changed\n  if (v) {{\n    out = {other};\n  }}\n  return out;\n}}\n"
    )
}

fn first_value(
    label: &str,
    module: &str,
    (literal, other): (&str, &str),
    test_file_scope: &str,
    test_body: &str,
) -> Result<ExposureClass, String> {
    edited_with(
        label,
        (
            &either(module, literal, other),
            &either(module, "other", other),
        ),
        "let out",
        test_file_scope,
        test_body,
    )
}

/// Each test passes on both versions in Vitest: the text comes from another
/// place than the changed literal.
#[test]
fn text_the_call_can_get_elsewhere_is_not_credited() -> Result<(), String> {
    let named =
        "function named(): string {\n  const names = { a: \"path\" };\n  return names.a;\n}\n";
    let parts = "function parts(): string {\n  const list: string[] = [];\n  list.push(\"pa\");\n  list.push(\"th\");\n  return list.join(\"\");\n}\n";
    let store = "const store = { name: \"x\" };\nstore.name = \"path\";\n";
    let label = "import { label } from \"./label\";\n";
    for (case, module, literal, other, scope, test) in [
        (
            "typeof",
            "",
            "number",
            "typeof v",
            "",
            "expect(f(5)).toBe(\"number\");",
        ),
        (
            "case",
            "",
            "HELLO",
            "v.toUpperCase()",
            "",
            "expect(f(\"hello\")).toBe(\"HELLO\");",
        ),
        (
            "const",
            "",
            "hello",
            "v",
            "const INPUT = \"hello\";",
            "expect(f(INPUT)).toBe(\"hello\");",
        ),
        (
            "keys",
            "",
            "path",
            "Object.keys(v)[0]",
            "const OBJ = { path: 1 };",
            "expect(f(OBJ)).toBe(\"path\");",
        ),
        (
            "own-keys",
            "",
            "path",
            "Object.keys({ path: v })[0]",
            "",
            "expect(f(1)).toBe(\"path\");",
        ),
        (
            "argument-keys",
            "",
            "path",
            "Object.keys(v)[0]",
            "",
            "expect(f({ path: 1 })).toBe(\"path\");",
        ),
        (
            "json",
            "",
            "path",
            "JSON.stringify({ path: v }).slice(2, 6)",
            "",
            "expect(f(1)).toBe(\"path\");",
        ),
        (
            "literals",
            "",
            "path",
            "\"pa\" + \"th\"",
            "",
            "expect(f(1)).toBe(\"path\");",
        ),
        (
            "arguments",
            "",
            "path",
            "v + w",
            "",
            "expect(f(\"pa\", \"th\")).toBe(\"path\");",
        ),
        (
            "join",
            "",
            "a-b",
            "v.join(\"-\")",
            "",
            "expect(f([\"a\", \"b\"])).toBe(\"a-b\");",
        ),
        (
            "replace",
            "",
            "path",
            "v.replace(\"x\", \"a\")",
            "",
            "expect(f(\"pxth\")).toBe(\"path\");",
        ),
        (
            "pattern",
            "",
            "path",
            "/path/.source",
            "",
            "expect(f(1)).toBe(\"path\");",
        ),
        (
            "number",
            "",
            "500",
            "String(v * 100)",
            "",
            "expect(f(5)).toBe(\"500\");",
        ),
        (
            "sum",
            "",
            "12",
            "v + w",
            "",
            "expect(f(7, 5)).toBe(\"12\");",
        ),
        (
            "missing",
            "",
            "undefined",
            "`${w}`",
            "",
            "expect(f(1)).toBe(\"undefined\");",
        ),
        (
            "imported",
            label,
            "Path",
            "label(v)",
            "",
            "expect(f(1)).toBe(\"Path\");",
        ),
        (
            "local-function",
            named,
            "path",
            "named()",
            "",
            "expect(f(1)).toBe(\"path\");",
        ),
        (
            "pushed",
            parts,
            "path",
            "parts()",
            "",
            "expect(f(1)).toBe(\"path\");",
        ),
        (
            "stored",
            store,
            "path",
            "store.name",
            "",
            "expect(f(1)).toBe(\"path\");",
        ),
        (
            "codes",
            "",
            "path",
            "String.fromCharCode(112) + \"ath\"",
            "",
            "expect(f(1)).toBe(\"path\");",
        ),
        (
            "date",
            "",
            "Thu",
            "new Date(v).toUTCString().slice(0, 3)",
            "",
            "expect(f(1)).toBe(\"Thu\");",
        ),
        (
            "callback",
            "",
            "path",
            "v()",
            "",
            "expect(f(() => \"path\")).toBe(\"path\");",
        ),
        (
            "length",
            "",
            "path",
            "v.length",
            "",
            "expect(f({ length: \"path\" })).toBe(\"path\");",
        ),
        (
            "exported",
            "export const box = { n: \"x\" };\n",
            "path",
            "box.n",
            "import { box } from \"../src/f\";\nbox.n = \"path\";",
            "expect(f(1)).toBe(\"path\");",
        ),
        // The assertion never runs.
        (
            "dead",
            "",
            "path",
            "out + \"!\"",
            "",
            "if (1 > 2) { expect(f(0)).toBe(\"path\"); }",
        ),
        (
            "left",
            "",
            "path",
            "out + \"!\"",
            "",
            "if (f(1)) return;\n  expect(f(0)).toBe(\"path\");",
        ),
    ] {
        assert_ne!(
            first_value(
                &format!("reach-{case}"),
                module,
                (literal, other),
                scope,
                test
            )?,
            ExposureClass::Exposed,
            "{case}"
        );
    }
    Ok(())
}

/// The controls of the table above: the same functions, where only the changed
/// literal can give the expected text.
#[test]
fn text_only_the_changed_literal_can_give_is_credited() -> Result<(), String> {
    let named = "function named(v: string): string {\n  return v.trim();\n}\n";
    for (case, module, other, test) in [
        ("literal", "", "\"or\"", "expect(f(0)).toBe(\"path\");"),
        (
            "appended",
            "",
            "out + \"!\"",
            "expect(f(1)).toBe(\"path!\");",
        ),
        (
            "argument",
            "",
            "out + v",
            "expect(f(\"/x\")).toBe(\"path/x\");",
        ),
        (
            "recased",
            "",
            "v.toUpperCase()",
            "expect(f(\"\")).toBe(\"path\");",
        ),
        (
            "local-function",
            named,
            "out + named(v)",
            "expect(f(\" 1\")).toBe(\"path1\");",
        ),
        (
            "table",
            "const names: any = { a: \"zz\" };\n",
            "names[v]",
            "expect(f(0)).toBe(\"path\");",
        ),
        ("typed", "", "typeof v", "expect(f()).toBe(\"path\");"),
    ] {
        assert_eq!(
            first_value(
                &format!("reach-only-{case}"),
                module,
                ("path", other),
                "",
                test
            )?,
            ExposureClass::Exposed,
            "{case}"
        );
    }
    Ok(())
}

#[test]
fn a_condition_turned_off_is_credited_by_the_text_of_its_arm() -> Result<(), String> {
    let off = with("  if (false) {\n    text += \"; HttpOnly\";\n  }\n");
    assert_eq!(
        edited("reach-off", &with(BLOCK), &off, "if (false)", EXPECTS)?,
        ExposureClass::Exposed
    );
    // Without the text, the test may not have entered the arm.
    assert_ne!(
        edited(
            "reach-off-missed",
            &with(BLOCK),
            &off,
            "if (false)",
            "expect(f(\"a\")).toBe(\"a=\");"
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}

/// Each test passes on both versions in Vitest: the text is a position, a
/// length, a flag, a list, or what a function gives when it ends.
#[test]
fn text_no_literal_spells_is_not_credited() -> Result<(), String> {
    let help = "function help(x: any) {\n  if (x) {\n    return \"x\";\n  }\n}\n";
    let bare =
        "const help = (x: any): any => {\n  if (x) {\n    return \"x\";\n  }\n  return;\n};\n";
    let whole = "const whole = () => \"a path\";\n";
    let later = "async function later() {\n  return \"x\";\n}\n";
    for (case, module, literal, other, call) in [
        ("array-position", "", "0", "Object.keys(v)[0]", "f([\"a\"])"),
        ("text-position", "", "1", "Object.keys(v)[1]", "f(\"ab\")"),
        (
            "entries",
            "",
            "0,a",
            "Object.entries(v).join(\"\")",
            "f([\"a\"])",
        ),
        ("spread", "", "0", "Object.keys({ ...v })[0]", "f([\"a\"])"),
        (
            "for-in",
            "",
            "0",
            "out; for (const i in v) { out = i; }",
            "f([\"a\"])",
        ),
        (
            "exec-index",
            "",
            "1",
            "String(/b/.exec(v)!.index)",
            "f(\"ab\")",
        ),
        (
            "match-index",
            "",
            "1",
            "`${v.match(/b/).index}`",
            "f(\"ab\")",
        ),
        ("last-index", "", "0", "String(/a/g.lastIndex)", "f(1)"),
        ("flag", "", "true", "String(/a/g.global)", "f(1)"),
        (
            "computed-length",
            "",
            "2",
            "String(v[\"length\"])",
            "f(\"ab\")",
        ),
        (
            "destructured-length",
            "",
            "2",
            "out; const { length } = v; out = String(length)",
            "f(\"ab\")",
        ),
        ("json-null", "", "null", "JSON.stringify(v / 0)", "f(1)"),
        ("list", "", "a,b", "String(v.split(\"\"))", "f(\"ab\")"),
        ("key-list", "", "0,1", "String(Object.keys(v))", "f(\"ab\")"),
        ("end", help, "undefined", "String(help(w))", "f(1)"),
        ("bare-return", bare, "undefined!", "`${help(w)}!`", "f(1)"),
        ("cut-helper", whole, "path", "whole().slice(2)", "f(1)"),
        (
            "promise",
            later,
            "[object Promise]",
            "String(later())",
            "f(1)",
        ),
        (
            "constructor",
            "",
            "String",
            "v[\"constructor\"].name",
            "f(\"ab\")",
        ),
        (
            "destructured-constructor",
            "",
            "String",
            "out; const { constructor: made } = v; out = made.name",
            "f(\"ab\")",
        ),
    ] {
        assert_ne!(
            first_value(
                &format!("reach-{case}"),
                module,
                (literal, other),
                "",
                &format!("expect({call}).toBe(\"{literal}\");"),
            )?,
            ExposureClass::Exposed,
            "{case}"
        );
    }
    Ok(())
}

/// The class of a changed `"other"` in `let out`, for a function that sets
/// `out` again in `rest`.
fn first_text(case: &str, module: &str, rest: &str, test: &str) -> Result<ExposureClass, String> {
    let with = |text: &str| {
        format!(
            "{module}export function f(v?: any, w?: any): any {{\n  let out: any = \"{text}\";\n  {rest}\n  return out;\n}}\n"
        )
    };
    edited(case, &with("zip"), &with("other"), "let out", test)
}

/// Each test passes on both versions in Vitest: the text is written into a
/// list that a text was cut into.
#[test]
fn text_put_into_a_list_made_from_a_text_is_not_credited() -> Result<(), String> {
    let set = "if (v) { const p = v.split(\"-\"); p[0] = \"zip\"; out = p[0]; }";
    for (case, rest) in [
        (
            "push",
            "if (v) { const p = v.split(\"-\"); p.push(\"zip\"); out = p.pop(); }",
        ),
        ("index", set),
        (
            "match",
            "if (v) { const p = v.match(/a/g); p.push(\"zip\"); out = p.pop(); }",
        ),
        (
            "exec",
            "if (v) { const p: any = /a/.exec(v); p.tag = \"zip\"; out = p.tag; }",
        ),
        (
            "keys",
            "if (v) { const p = Object.keys(v); p.push(\"zip\"); out = p.pop(); }",
        ),
        (
            "from",
            "if (v) { const p = Array.from(v); p.push(\"zip\"); out = p.pop(); }",
        ),
    ] {
        let label = format!("reach-list-{case}");
        assert_ne!(
            first_text(&label, "", rest, "expect(f(\"a\")).toBe(\"zip\");")?,
            ExposureClass::Exposed,
            "{case}"
        );
    }
    // The same list without the text.
    assert_eq!(
        first_text(
            "reach-list-kept",
            "",
            "if (v) { out += v.split(\"-\").join(\"+\"); }",
            "expect(f(\"1-2\")).toBe(\"zip1+2\");"
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}

/// A name that a block declares again is the module's name next to the block.
#[test]
fn a_block_does_not_hide_the_module_name_beside_it() -> Result<(), String> {
    let module = "const unit = \"zip\";\n";
    for (case, module, rest) in [
        (
            "constant",
            module,
            "if (w) { const unit = \"k\"; out = unit; } else if (v) { out = unit; }",
        ),
        (
            "loop",
            module,
            "for (const unit of [\"k\"]) { out = unit; }\n  if (v) { out = unit; }",
        ),
        (
            "function",
            "const unit = () => \"zip\";\n",
            "if (w) { const unit = () => \"k\"; out = unit(); } else if (v) { out = unit(); }",
        ),
    ] {
        let label = format!("reach-block-{case}");
        assert_ne!(
            first_text(&label, module, rest, "expect(f(1)).toBe(\"zip\");")?,
            ExposureClass::Exposed,
            "{case}"
        );
    }
    assert_ne!(
        first_text(
            "reach-block-global",
            "",
            "if (w) { const String = (x: any) => \"k\"; out = String(v); } else if (v) { out = String(v); }",
            "expect(f(\"zip\")).toBe(\"zip\");"
        )?,
        ExposureClass::Exposed
    );
    // The body's own name does hide it, and a block may be the only one.
    for (case, rest) in [
        ("body", "const unit = \"k\";\n  if (v) { out += unit; }"),
        ("var", "if (v) { var unit = \"k\"; out += unit; }"),
    ] {
        let label = format!("reach-hidden-{case}");
        assert_eq!(
            first_text(&label, module, rest, "expect(f(1)).toBe(\"zipk\");")?,
            ExposureClass::Exposed,
            "{case}"
        );
    }
    assert_eq!(
        first_text(
            "reach-block-only",
            "",
            "if (v) { const unit = \"k\"; out += unit; }",
            "expect(f(1)).toBe(\"zipk\");"
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}

/// Property names that the function reads: a group of a pattern, the members
/// of a match, and an argument of a call of itself.
#[test]
fn property_names_the_call_writes_are_not_credited() -> Result<(), String> {
    for (case, rest, call) in [
        (
            "group",
            "if (v) { out = Object.keys(v.match(/(?<zip>a)/).groups)[0]; }",
            "f(\"a\")",
        ),
        (
            "exec-group",
            "if (v) { out = Object.keys(/(?<zip>a)/.exec(v)!.groups!)[0]; }",
            "f(\"a\")",
        ),
        (
            "itself",
            "if (v === 1) { return f({ zip: 1 }); }\n  if (v) { out = Object.keys(v)[0]; }",
            "f(1)",
        ),
    ] {
        let label = format!("reach-names-{case}");
        let test = format!("expect({call}).toBe(\"zip\");");
        assert_ne!(
            first_text(&label, "", rest, &test)?,
            ExposureClass::Exposed,
            "{case}"
        );
    }
    // JSON spells a control character in hexadecimal.
    let with = |text: &str| {
        format!(
            "export function f(v?: any): any {{\n  let out: any = \"{text}\";\n  if (v) {{ out = JSON.stringify(v); }}\n  return out;\n}}\n"
        )
    };
    assert_ne!(
        edited(
            "reach-json-control",
            &with("\\\"\\\\u001a\\\""),
            &with("other"),
            "let out",
            "expect(f(\"\\u001a\")).toBe(\"\\\"\\\\u001a\\\"\");"
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}

/// Vitest and Mocha let a test skip itself from inside.
#[test]
fn a_test_that_may_skip_itself_credits_nothing() -> Result<(), String> {
    let old = "export function f(v?: any) {\n  let out = \"a\";\n  if (v) {\n    out += \"zip\";\n  }\n  return out;\n}\n";
    // `edited` writes a test around the body, so this closes it and opens one
    // with a parameter.
    let class = |case: &str, params: &str, before: &str| {
        edited(
            &format!("reach-skip-{case}"),
            old,
            &old.replace("zip", "other"),
            "other",
            &format!(
                "}});\ntest(\"y\", ({params}) => {{\n  {before}\n  expect(f(1)).toBe(\"azip\");"
            ),
        )
    };
    for (case, params, before) in [
        ("member", "context", "context.skip();"),
        ("picked", "{ skip }", "skip();"),
        ("renamed", "{ skip: leave }", "leave();"),
        ("taken", "context", "const { skip } = context; skip();"),
        ("handed-on", "context", "leave(context);"),
    ] {
        assert_ne!(
            class(case, params, before)?,
            ExposureClass::Exposed,
            "{case}"
        );
    }
    assert_eq!(
        class("none", "context", "context.task;")?,
        ExposureClass::Exposed
    );
    Ok(())
}
