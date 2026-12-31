//! RIPR-SPEC-0246 rule 11 as amended for #17885: a comparison written as a
//! whole operand of a returned expression or a field value keeps `exposed`
//! only when a tested input makes the old and the new comparison differ.

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

struct Workspace(PathBuf);

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write_file(root: &Path, relative: &str, contents: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    }
    fs::write(&path, contents).map_err(|error| format!("write {}: {error}", path.display()))
}

/// One owner body with `>= BOUND` on exactly one line, the same body with
/// `> BOUND`, and the unified diff between them.
struct Change {
    old: String,
    new: String,
    diff: String,
}

fn change(body: &str) -> Result<Change, String> {
    change_with_tail(body, "")
}

/// `tail` is more module code after the owner, with no `>=` of its own.
fn change_with_tail(body: &str, tail: &str) -> Result<Change, String> {
    let old = format!("export function f(a: number, ok = true) {{\n{body}\n}}\n{tail}");
    module_change(&old)
}

/// The change that drops the `=` of the module's one `>=` or `<=`.
fn module_change(old: &str) -> Result<Change, String> {
    line_change(old, &old.replacen(">=", ">", 1).replacen("<=", "<", 1))
}

/// The change of the module's one line with `>=` or `<=` to its text in `new`.
fn line_change(old: &str, new: &str) -> Result<Change, String> {
    let (old, new) = (old.to_string(), new.to_string());
    let changed: Vec<usize> = old
        .lines()
        .enumerate()
        .filter(|(_, line)| line.contains(">=") || line.contains("<="))
        .map(|(index, _)| index)
        .collect();
    let [changed] = changed.as_slice() else {
        return Err(format!(
            "the module needs `>=` or `<=` on exactly one line: {old}"
        ));
    };
    assert_ne!(old, new, "the seeded change must differ");
    let count = old.lines().count();
    let mut diff = format!(
        "diff --git a/src/f.ts b/src/f.ts\n--- a/src/f.ts\n+++ b/src/f.ts\n@@ -1,{count} +1,{count} @@\n"
    );
    for (index, (before, after)) in old.lines().zip(new.lines()).enumerate() {
        if index == *changed {
            diff.push_str(&format!("-{before}\n+{after}\n"));
        } else {
            diff.push_str(&format!(" {before}\n"));
        }
    }
    Ok(Change { old, new, diff })
}

impl Workspace {
    fn new(change: &Change, assertion: &str) -> Result<Self, String> {
        Self::with_test_file(
            change,
            &format!(
                "import {{ expect, test }} from 'vitest';\nimport {{ f }} from '../src/f';\ntest('t', () => {{\n  {assertion}\n}});\n"
            ),
        )
    }

    fn with_test_file(change: &Change, test_file: &str) -> Result<Self, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let parent = std::env::temp_dir();
        fs::create_dir_all(&parent)
            .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
        let root = parent.join(format!(
            "ripr-ts-operand-comparison-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
        let workspace = Self(root);
        let root = &workspace.0;
        write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
        write_file(
            root,
            "package.json",
            r#"{"type":"module","devDependencies":{"vitest":"*"}}"#,
        )?;
        assert_ne!(change.old, change.new, "fixture construction");
        write_file(root, "src/f.ts", &change.new)?;
        write_file(root, "test/f.test.ts", test_file)?;
        write_file(root, "change.diff", &change.diff)?;
        Ok(workspace)
    }

    fn finding(&self) -> Result<Value, String> {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
            .current_dir(&self.0)
            .args(["check", "--quiet", "--format", "json", "--root"])
            .arg(&self.0)
            .arg("--diff")
            .arg(self.0.join("change.diff"))
            .output()
            .map_err(|error| format!("spawn ripr check: {error}"))?;
        if !output.status.success() {
            return Err(format!(
                "ripr check exited {}:\nstdout:\n{}\nstderr:\n{}",
                output.status,
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        let report: Value =
            serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
        let findings = report["findings"]
            .as_array()
            .ok_or_else(|| format!("missing findings: {report}"))?;
        assert_eq!(findings.len(), 1, "one changed owner: {report}");
        let finding = findings.first().ok_or("missing finding")?.clone();
        // Fixture construction: the one test calls the owner directly and
        // extraction sees a strong assertion.
        assert_eq!(finding["probe"]["file"], "src/f.ts", "{finding}");
        assert_eq!(
            finding["related_tests"][0]["relation_reason"], "direct_owner_call",
            "{finding}"
        );
        assert_eq!(
            finding["related_tests"][0]["oracle_strength"], "strong",
            "{finding}"
        );
        Ok(finding)
    }
}

fn finding_for(body: &str, assertion: &str) -> Result<Value, String> {
    Workspace::new(&change(body)?, assertion)?.finding()
}

fn class_of(finding: &Value) -> Result<&str, String> {
    finding["classification"]
        .as_str()
        .ok_or_else(|| format!("missing class: {finding}"))
}

/// `(owner body, assertion far from the boundary, assertion at the boundary)`.
/// The far assertion passes on the code before and after the change; the
/// boundary assertion fails after it.
const SHAPES: [(&str, &str, &str); 9] = [
    (
        "  return {\n    n: a,\n    ok: a >= 18,\n  };",
        "expect(f(50)).toEqual({ n: 50, ok: true });",
        "expect(f(18)).toEqual({ n: 18, ok: true });",
    ),
    (
        "  return {\n    n: a,\n    ok: a >= 18,\n  };",
        "expect(f(50)).toMatchObject({ ok: true });",
        "expect(f(18)).toMatchObject({ ok: true });",
    ),
    (
        "  return {\n    n: a,\n    ok: a >= 18,\n  };",
        "expect(f(50).ok).toBe(true);",
        "expect(f(18).ok).toBe(true);",
    ),
    (
        "  return { ok: a >= 1 };",
        "expect(f(50)).toEqual({ ok: true });",
        "expect(f(1)).toEqual({ ok: true });",
    ),
    (
        "  return a >= 1 && a < 100;",
        "expect(f(50)).toBe(true);",
        "expect(f(1)).toBe(true);",
    ),
    (
        "  return ok && a >= 1;",
        "expect(f(50)).toBe(true);",
        "expect(f(1)).toBe(true);",
    ),
    (
        "  return !(a >= 1);",
        "expect(f(50)).toBe(false);",
        "expect(f(1)).toBe(false);",
    ),
    (
        "  return Boolean(a >= 1);",
        "expect(f(50)).toBe(true);",
        "expect(f(1)).toBe(true);",
    ),
    (
        "  return [a >= 1];",
        "expect(f(50)).toEqual([true]);",
        "expect(f(1)).toEqual([true]);",
    ),
];

#[test]
fn an_input_both_comparisons_treat_alike_does_not_expose_the_operand_edit() -> Result<(), String> {
    for (body, far, _) in SHAPES {
        let finding = finding_for(body, far)?;
        assert_eq!(class_of(&finding)?, "weakly_exposed", "{body} / {far}");
        let missing = finding["missing"].to_string();
        assert!(
            missing.contains("only turns the comparison `")
                && missing.contains("the two comparisons treat alike"),
            "the limitation names the comparison: {missing}"
        );
    }
    Ok(())
}

#[test]
fn an_input_at_the_boundary_keeps_the_operand_edit_exposed() -> Result<(), String> {
    for (body, _, at_boundary) in SHAPES {
        let finding = finding_for(body, at_boundary)?;
        assert_eq!(class_of(&finding)?, "exposed", "{body} / {at_boundary}");
    }
    Ok(())
}

/// #21365: a loop that only reads the parameter, in its header or its body,
/// does not change what the comparison sees.
#[test]
fn a_loop_that_reads_the_parameter_does_not_expose_the_operand_edit() -> Result<(), String> {
    for head in [
        "  let n = 0;\n  for (let i = 0; i < a; i++) n += i;\n",
        "  let s = 'x';\n  for (let i = 0; i < a; i++) s = [s, s].join('').slice(0, 9);\n",
        "  const all = [a];\n  for (const one of all.concat(a)) one.toFixed();\n",
    ] {
        let body = format!("{head}  return ok && a >= 1;");
        let finding = finding_for(&body, "expect(f(4)).toBe(true);")?;
        assert_eq!(class_of(&finding)?, "weakly_exposed", "{body}");
        let finding = finding_for(&body, "expect(f(1)).toBe(true);")?;
        assert_eq!(class_of(&finding)?, "exposed", "{body}");
    }
    // This loop writes the parameter: `f(0)` reaches the boundary.
    let body = "  for (let i = 0; i < 1; i++) a++;\n  return ok && a >= 1;";
    let finding = finding_for(body, "expect(f(0)).toBe(true);")?;
    assert_eq!(class_of(&finding)?, "exposed", "{body}");
    Ok(())
}

#[test]
fn an_argument_the_reader_cannot_evaluate_keeps_the_ladder_result() -> Result<(), String> {
    // A computed argument is not a plain numeric literal, so the rule does
    // not know which side of the boundary it falls on and removes nothing.
    let finding = finding_for(
        "  return ok && a >= 1;",
        "expect(f(Number('1'))).toBe(true);",
    )?;
    assert_eq!(class_of(&finding)?, "exposed");
    // The two-version reading does compute it (#20427): both versions accept 50.
    let finding = finding_for(
        "  return ok && a >= 1;",
        "expect(f(Number('50'))).toBe(true);",
    )?;
    assert_eq!(class_of(&finding)?, "weakly_exposed");
    Ok(())
}

#[test]
fn a_comparison_that_is_not_a_whole_operand_keeps_the_ladder_result() -> Result<(), String> {
    // `a + 1 >= 18` compares `a + 1`, not `a`: an input of 17 separates the
    // two comparisons although 17 itself is on one side of both `a >= 18`
    // and `a > 18`.
    let finding = finding_for("  return ok && a + 1 >= 18;", "expect(f(17)).toBe(true);")?;
    assert_eq!(class_of(&finding)?, "exposed");
    Ok(())
}

#[test]
fn an_owner_that_runs_again_inside_the_tested_call_keeps_the_ladder_result() -> Result<(), String> {
    // `f(5)` also runs `f(3)` and `f(1)`, and `1` separates `a >= 1` from
    // `a > 1`: the test returns true before the change and false after it,
    // although the written argument 5 is on one side of both comparisons.
    let assertion = "expect(f(5)).toBe(true);";
    for (body, tail) in [
        // The owner calls itself.
        ("  return a >= 1 && (a < 3 || f(a - 2));", ""),
        // The owner hands itself on as a callback.
        ("  return a >= 1 && (a < 3 || [a - 2].every(f));", ""),
        // A helper in the same file calls the owner back.
        (
            "  return a >= 1 && (a < 3 || step(a));",
            "function step(a: number): boolean {\n  return f(a - 2);\n}\n",
        ),
    ] {
        let finding = Workspace::new(&change_with_tail(body, tail)?, assertion)?.finding()?;
        assert_eq!(class_of(&finding)?, "exposed", "{body}");
    }
    // Control: a helper that never calls the owner back does not make the
    // owner re-entrant, so the far input still does not expose the edit.
    let finding = Workspace::new(
        &change_with_tail(
            "  return a >= 1 && other(a);",
            "function other(a: number): boolean {\n  return a < 100;\n}\n",
        )?,
        "expect(f(50)).toBe(true);",
    )?
    .finding()?;
    assert_eq!(class_of(&finding)?, "weakly_exposed");
    Ok(())
}

#[test]
fn a_comparison_that_opens_a_continuation_line_is_read_from_the_line_above() -> Result<(), String> {
    // #19444: `ok &&` on the line above makes `a >= 18` a whole operand, and
    // `)` on the line below closes it. `f(50)` is true before and after the
    // change, so the far input does not expose the edit. This case read
    // `exposed` while the operand rule saw the changed line alone and could
    // not tell `ok &&` from `base +` above it.
    let finding = finding_for(
        "  return (\n    ok &&\n    a >= 18\n  );",
        "expect(f(50)).toBe(true);",
    )?;
    assert_eq!(class_of(&finding)?, "weakly_exposed");
    // The boundary input still exposes it.
    let finding = finding_for(
        "  return (\n    ok &&\n    a >= 18\n  );",
        "expect(f(18)).toBe(true);",
    )?;
    assert_eq!(class_of(&finding)?, "exposed");
    // `+` above the line makes the comparison `(n + a) >= 18`: `f(17)` is
    // true before the change and false after it, and the comparison-only
    // reading does not claim the line.
    let finding = finding_for(
        "  return (\n    1 +\n    a >= 18\n  );",
        "expect(f(17)).toBe(true);",
    )?;
    assert!(
        !finding
            .to_string()
            .contains("the two comparisons treat alike"),
        "{finding}"
    );
    Ok(())
}

#[test]
fn a_comparison_that_ends_the_line_is_not_read_as_an_operand() -> Result<(), String> {
    // `a >= 1` then `+ 2;` on the next line compares `a` with 3. `f(3)` is
    // true before the change and false after it, although 3 is on one side
    // of both `a >= 1` and `a > 1`. The changed line alone cannot show where
    // the number ends, so the operand rule leaves it.
    let finding = finding_for(
        "  return ok && a >= 1\n    + 2;",
        "expect(f(3)).toBe(true);",
    )?;
    assert_eq!(class_of(&finding)?, "exposed");
    // The same far input with the statement closed on the line still does
    // not expose the edit.
    let finding = finding_for("  return ok && a >= 1;", "expect(f(3)).toBe(true);")?;
    assert_eq!(class_of(&finding)?, "weakly_exposed");
    Ok(())
}

/// `(module, assertion both versions pass, assertion only the old one passes)`.
/// Each module holds `>=` or `<=` on one line, and the change drops its `=`.
const NAMED_SIDES: [(&str, &str, &str); 9] = [
    // Two parameters.
    (
        "export function f(v: number, t: number) {\n  return v <= t || `at most ${t}`;\n}\n",
        "expect(f(3, 5)).toBe(true);",
        "expect(f(5, 5)).toBe(true);",
    ),
    (
        "export function f(v: number, t: number) {\n  return { v, ok: v <= t };\n}\n",
        "expect(f(3, 5)).toEqual({ v: 3, ok: true });",
        "expect(f(5, 5)).toEqual({ v: 5, ok: true });",
    ),
    // An arrow's expression body, on its line and below it.
    (
        "export const f = (v: number, t: number) => v <= t || 'no';\n",
        "expect(f(3, 5)).toBe(true);",
        "expect(f(5, 5)).toBe(true);",
    ),
    (
        "export const f = (ready: boolean, a: number) =>\n  a >= 60 && ready;\n",
        "expect(f(true, 100)).toBe(true);",
        "expect(f(true, 60)).toBe(true);",
    ),
    (
        "export const f = (ready: boolean, a: number) => ready && a >= 60\n",
        "expect(f(true, 100)).toBe(true);",
        "expect(f(true, 60)).toBe(true);",
    ),
    // The number on the left.
    (
        "export function f(ok: boolean, a: number) {\n  return ok && 18 <= a;\n}\n",
        "expect(f(true, 50)).toBe(true);",
        "expect(f(true, 18)).toBe(true);",
    ),
    // A module constant.
    (
        "const LIMIT = 18;\nexport function f(ok: boolean, a: number) {\n  return ok && a >= LIMIT;\n}\n",
        "expect(f(true, 50)).toBe(true);",
        "expect(f(true, 18)).toBe(true);",
    ),
    // No semicolon.
    (
        "export function f(ok: boolean, a: number) {\n  return ok && a >= 18\n}\n",
        "expect(f(true, 50)).toBe(true);",
        "expect(f(true, 18)).toBe(true);",
    ),
    // An argument held in a test constant.
    (
        "export function f(v: number, t: number) {\n  return v <= t || 'no';\n}\n",
        "const v = 3;\n  expect(f(v, 5)).toBe(true);",
        "const v = 5;\n  expect(f(v, 5)).toBe(true);",
    ),
];

#[test]
fn a_named_side_is_read_from_the_tested_call_or_the_module() -> Result<(), String> {
    for (module, far, at_boundary) in NAMED_SIDES {
        for (assertion, expected) in [(far, "weakly_exposed"), (at_boundary, "exposed")] {
            let finding = Workspace::new(&module_change(module)?, assertion)?.finding()?;
            assert_eq!(class_of(&finding)?, expected, "{module}{assertion}");
        }
    }
    Ok(())
}

#[test]
fn a_name_the_reader_cannot_place_keeps_the_ladder_result() -> Result<(), String> {
    for (module, assertion) in [
        // A default fills the omitted bound.
        (
            "export function f(v: number, t = 5) {\n  return v <= t || 'no';\n}\n",
            "expect(f(5)).toBe(true);",
        ),
        // A local hides the module constant.
        (
            "const LIMIT = 18;\nexport function f(ok: boolean, a: number) {\n  const { LIMIT } = { LIMIT: 5 };\n  return ok && a >= LIMIT;\n}\n",
            "expect(f(true, 5)).toBe(true);",
        ),
        // Not the whole operand.
        (
            "export function f(a: number, b: number) {\n  return b > 0 && a - 5 <= b;\n}\n",
            "expect(f(8, 3)).toBe(true);",
        ),
    ] {
        let finding = Workspace::new(&module_change(module)?, assertion)?.finding()?;
        assert_eq!(class_of(&finding)?, "exposed", "{module}{assertion}");
    }
    Ok(())
}

#[test]
fn a_suite_titled_with_the_owner_still_reads_the_tested_inputs() -> Result<(), String> {
    let module = "export function f(ok: boolean, a: number) {\n  return ok && a >= 18;\n}\n";
    for title in ["'f'", "f.name", "f"] {
        for (input, expected) in [("50", "weakly_exposed"), ("18", "exposed")] {
            let suite = format!(
                "import {{ describe, expect, it }} from 'vitest';\nimport {{ f }} from '../src/f';\ndescribe({title}, () => {{\n  it('works', () => {{\n    expect(f(true, {input})).toBe(true);\n  }});\n}});\n"
            );
            let finding = Workspace::with_test_file(&module_change(module)?, &suite)?.finding()?;
            assert_eq!(class_of(&finding)?, expected, "{title} {input}");
        }
    }
    // Another test of the file reaches the boundary through an alias, which
    // this reader does not follow.
    let suite = "import { describe, expect, it } from 'vitest';\nimport { f } from '../src/f';\ndescribe('f', () => {\n  it('adult', () => {\n    const g = f;\n    expect(g(true, 18)).toBe(true);\n  });\n  it('works', () => {\n    expect(f(true, 50)).toBe(true);\n  });\n});\n";
    let finding = Workspace::with_test_file(&module_change(module)?, suite)?.finding()?;
    assert_eq!(class_of(&finding)?, "exposed");
    Ok(())
}

#[test]
fn a_restated_comparison_keeps_the_ladder_result() -> Result<(), String> {
    let module = "const LIMIT = 18;\nexport function f(ok: boolean, a: number) {\n  return ok && a >= 18;\n}\n";
    for (new, expected) in [
        ("18 <= a", "exposed"),
        ("a >= LIMIT", "exposed"),
        ("a > LIMIT", "weakly_exposed"),
    ] {
        let change = line_change(module, &module.replace("a >= 18", new))?;
        let finding = Workspace::new(&change, "expect(f(true, 50)).toBe(true);")?.finding()?;
        assert_eq!(class_of(&finding)?, expected, "{new}");
    }
    Ok(())
}

/// A test file importing `imports` from the changed module, then `body`.
fn suite(imports: &str, body: &str) -> String {
    format!(
        "import {{ describe, expect, it }} from 'vitest';\nimport {{ {imports} }} from '../src/f';\n{body}"
    )
}

#[test]
fn an_inline_table_is_read_row_by_row() -> Result<(), String> {
    let module = "export function f(v: number, t: number) {\n  return v <= t || 'no';\n}\n";
    for (rows, expected) in [
        ("[3, 5, true], [9, 5, 'no']", "weakly_exposed"),
        ("[3, 5, true], [5, 5, true]", "exposed"),
        // A cell the table reader cannot read as a literal.
        ("[3, 5, true], [Number('5'), 5, true]", "exposed"),
    ] {
        let body = format!(
            "it.each([{rows}])('f(%s, %s)', (v, t, want) => {{\n  expect(f(v, t)).toBe(want);\n}});\n"
        );
        let finding =
            Workspace::with_test_file(&module_change(module)?, &suite("f", &body))?.finding()?;
        assert_eq!(class_of(&finding)?, expected, "{rows}");
    }
    Ok(())
}

#[test]
fn a_method_is_read_through_the_instance_the_test_builds() -> Result<(), String> {
    let module =
        "export class C {\n  f(v: number, t: number) {\n    return v <= t || 'no';\n  }\n}\n";
    let own = "it('works', () => {\n  BODY\n});\n";
    for (body, expected) in [
        ("expect(new C().f(3, 5)).toBe(true);", "weakly_exposed"),
        ("expect(new C().f(5, 5)).toBe(true);", "exposed"),
        (
            "const c = new C();\n  expect(c.f(3, 5)).toBe(true);",
            "weakly_exposed",
        ),
        (
            "const c = new C();\n  expect(c.f(5, 5)).toBe(true);",
            "exposed",
        ),
        // The boundary is reached where this reader cannot follow: through a
        // second name, a computed member or a subclass.
        (
            "const c = new C();\n  const d = c;\n  expect(c.f(3, 5)).toBe(true);\n  expect(d.f(5, 5)).toBe(true);",
            "exposed",
        ),
        (
            "const c = new C();\n  expect(c.f(3, 5)).toBe(true);\n  expect(c['f'](5, 5)).toBe(true);",
            "exposed",
        ),
        (
            "class D extends C {\n    f(v: number, t: number) {\n      return super.f(v + 2, t);\n    }\n  }\n  expect(new C().f(3, 5)).toBe(true);\n  expect(new D().f(3, 5)).toBe(true);",
            "exposed",
        ),
    ] {
        let test = suite("C", &own.replace("BODY", body));
        let finding = Workspace::with_test_file(&module_change(module)?, &test)?.finding()?;
        assert_eq!(class_of(&finding)?, expected, "{body}");
    }
    // Another method of the class passes the method an input of its own.
    let module = module.replace(
        "class C {\n",
        "class C {\n  same(v: number) {\n    return this.f(v, v);\n  }\n",
    );
    let body = "expect(new C().f(3, 5)).toBe(true);\n  expect(new C().same(5)).toBe(true);";
    let test = suite("C", &own.replace("BODY", body));
    let finding = Workspace::with_test_file(&module_change(&module)?, &test)?.finding()?;
    assert_eq!(class_of(&finding)?, "exposed");
    Ok(())
}

/// #21415: a test that calls the owner by another name its module exports is a
/// test of the owner, at the boundary or beside it.
#[test]
fn a_call_through_a_second_exported_name_is_read() -> Result<(), String> {
    let named = "import { f, h } from '../src/f';";
    let both = |call: &str| {
        format!(
            "test('a', () => {{\n  expect(f(3, 5)).toBe(true);\n}});\ntest('b', () => {{\n  {call}\n}});"
        )
    };
    for returned in ["v <= t", "Boolean(v <= t)"] {
        let owner =
            format!("export function f(v: number, t: number) {{\n  return {returned};\n}}\n");
        for (second, head, tests, expected) in [
            (
                "export const h = f;",
                named,
                both("expect(h(5, 5)).toBe(true);"),
                "exposed",
            ),
            (
                "export const h: (v: number, t: number) => boolean = f;",
                named,
                both("expect(h(5, 5)).toBe(true);"),
                "exposed",
            ),
            (
                "export { f as h };",
                named,
                both("expect(h(5, 5)).toBe(true);"),
                "exposed",
            ),
            (
                "export const h = f;",
                named,
                "test('a', () => {\n  expect(f(3, 5)).toBe(true);\n  expect(h(5, 5)).toBe(true);\n});"
                    .to_string(),
                "exposed",
            ),
            (
                "export const h = f;",
                named,
                both("expect(h(4, 5)).toBe(true);"),
                "weakly_exposed",
            ),
            // The name is another function, or the test replaces it.
            (
                "export const h = (a: number, b: number) => a === b;",
                named,
                both("expect(h(5, 5)).toBe(true);"),
                "weakly_exposed",
            ),
            (
                "export const h = f;",
                named,
                both("const h = (a: number, b: number) => a === b;\n  expect(h(5, 5)).toBe(true);"),
                "weakly_exposed",
            ),
            (
                "export const h = f;",
                "import { vi } from 'vitest';\nimport { f, h } from '../src/f';\nvi.mock('../src/f', async (load) => ({ ...(await load() as object), h: () => true }));",
                both("expect(h(5, 5)).toBe(true);"),
                "weakly_exposed",
            ),
        ] {
            let change = module_change(&format!("{owner}{second}\n"))?;
            let test = format!("import {{ expect, test }} from 'vitest';\n{head}\n{tests}\n");
            let finding = Workspace::with_test_file(&change, &test)?.finding()?;
            assert_eq!(class_of(&finding)?, expected, "{returned} / {second}\n{test}");
        }
    }
    // A spy on the name gives its own value. The rule for `Boolean(..)` counts
    // the call whatever replaced it, as it does for the owner's own name.
    let change = module_change(
        "export function f(v: number, t: number) {\n  return v <= t;\n}\nexport const h = f;\n",
    )?;
    let test = format!(
        "import {{ expect, test, vi }} from 'vitest';\nimport * as m from '../src/f';\n{named}\nvi.spyOn(m, 'h').mockReturnValue(true);\n{}\n",
        both("expect(h(5, 5)).toBe(true);")
    );
    let finding = Workspace::with_test_file(&change, &test)?.finding()?;
    assert_eq!(class_of(&finding)?, "weakly_exposed");
    Ok(())
}
