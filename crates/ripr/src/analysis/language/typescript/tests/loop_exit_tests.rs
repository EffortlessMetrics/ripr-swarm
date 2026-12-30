//! RIPR-SPEC-0243 rule 15 and RIPR-SPEC-0027 length boundaries: a loop above
//! the changed line may end the call before the line runs (#21365).

use super::*;

/// The class of the finding on the one line of `new` that `old_line` replaces.
fn class_of(
    new: &str,
    changed: &str,
    old_line: &str,
    assertion: &str,
) -> Result<ExposureClass, String> {
    let at = new
        .lines()
        .position(|line| line == changed)
        .ok_or_else(|| format!("fixture construction: no line `{changed}`"))?
        + 1;
    let root = ts_unique_tempdir("loop-exit")?;
    ts_write_file(&root.join("src/m.ts"), new)?;
    ts_write_file(
        &root.join("tests/m.test.ts"),
        &format!(
            "import {{ test, expect }} from 'vitest';\nimport {{ f }} from '../src/m';\ntest('t', () => {{ {assertion} }});\n"
        ),
    )?;
    let line = |text: &str| crate::analysis::diff::ChangedLine {
        line: at,
        text: text.to_string(),
        new_side_line: at,
    };
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[ChangedFile {
            path: PathBuf::from("src/m.ts"),
            removed_lines: vec![line(old_line)],
            added_lines: vec![line(changed)],
        }],
    );
    let _ = std::fs::remove_dir_all(&root);
    result?
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.line == at)
        .map(|finding| finding.class)
        .ok_or_else(|| format!("no finding on `{changed}`"))
}

fn owner(head: &str, line: &str) -> String {
    format!("export function f(a: number): number {{\n{head}{line}\n}}\n")
}

/// `f(10)` leaves with `400` at `10 % 2`, so the moved threshold never runs.
#[test]
fn a_loop_exit_with_the_pinned_value_withholds_the_threshold_credit() -> Result<(), String> {
    let (new, old) = (
        "  return a > 25 ? 900 : 400;",
        "  return a > 5 ? 900 : 400;",
    );
    for (head, assertion) in [
        (
            "  for (let i = 2; i < a; i++) {\n    if (a % i === 0) return 400;\n  }\n",
            "expect(f(10)).toBe(400);",
        ),
        // The header need not name the parameter.
        (
            "  for (let i = 2; i < 9; i++) {\n    if (a % i === 0) return 400;\n  }\n",
            "expect(f(10)).toBe(400);",
        ),
        (
            "  let i = 2;\n  while (i < 9) {\n    if (a % i === 0) return 400;\n    i++;\n  }\n",
            "expect(f(10)).toBe(400);",
        ),
        (
            "  let i = 2;\n  do {\n    if (a % i === 0) return 400;\n    i++;\n  } while (i < 9);\n",
            "expect(f(10)).toBe(400);",
        ),
        // The exit gives a value the text does not show.
        (
            "  for (let i = 2; i < 9; i++) if (a % i === 0) return a * 40;\n",
            "expect(f(10)).toBe(400);",
        ),
        // A thrown error may come back as any value.
        (
            "  try {\n    for (let i = 2; i < 9; i++) if (a % i === 0) throw new Error('x');\n  } catch {\n    return 400;\n  }\n",
            "expect(f(10)).toBe(400);",
        ),
        // The search breaks, and the call leaves right after the loop.
        (
            "  let hit = false;\n  for (let i = 2; i < a; i++) {\n    if (a % i === 0) { hit = true; break; }\n  }\n  if (hit) return 400;\n",
            "expect(f(10)).toBe(400);",
        ),
        (
            "  try {\n    for (let i = 2; i < a; i++) a.toFixed();\n  } finally {\n    if (a === 10) return 400;\n  }\n",
            "expect(f(10)).toBe(400);",
        ),
    ] {
        assert_eq!(
            class_of(&owner(head, new), new, old, assertion)?,
            ExposureClass::WeaklyExposed,
            "{head}"
        );
    }
    Ok(())
}

/// A jump to a label passes over the threshold: `f(10)` never compares.
#[test]
fn a_labelled_jump_past_the_threshold_withholds_its_credit() -> Result<(), String> {
    let (new, old) = (
        "    return a > 25 ? 900 : 400;",
        "    return a > 5 ? 900 : 400;",
    );
    for (before, after) in [
        (
            "  out: {\n    for (let i = 2; i < a; i++) {\n      if (a % i === 0) break out;\n    }\n",
            "\n  }\n  return 400;",
        ),
        (
            "  next: for (const _ of [1]) {\n    for (let i = 2; i < a; i++) {\n      if (a % i === 0) continue next;\n    }\n",
            "\n  }\n  return 400;",
        ),
    ] {
        assert_eq!(
            class_of(
                &owner(before, &format!("{new}{after}")),
                new,
                old,
                "expect(f(10)).toBe(400);"
            )?,
            ExposureClass::WeaklyExposed,
            "{before}"
        );
    }
    Ok(())
}

/// An assertion the loop exit would fail shows that the call got past it.
#[test]
fn a_loop_exit_with_another_value_keeps_the_threshold_credit() -> Result<(), String> {
    let (new, old) = (
        "  return a > 25 ? 900 : 400;",
        "  return a > 5 ? 900 : 400;",
    );
    for (head, assertion) in [
        (
            "  for (let i = 2; i < a; i++) {\n    if (a % i === 0) return 900;\n  }\n",
            "expect(f(11)).toBe(400);",
        ),
        (
            "  for (let i = 2; i < 9; i++) {\n    if (i === a) return null;\n  }\n",
            "expect(f(11)).toBe(400);",
        ),
        (
            "  for (let i = 2; i < 9; i++) if (i === a) throw new Error('x');\n",
            "expect(f(11)).toBe(400);",
        ),
        // No exit, and an exit before the first loop, read as before.
        (
            "  let n = 0;\n  for (let i = 0; i < a; i++) n += i;\n",
            "expect(f(10)).toBe(400);",
        ),
        (
            "  if (a === 3) return 400;\n  for (let i = 0; i < a; i++) a.toFixed();\n",
            "expect(f(10)).toBe(400);",
        ),
        // The labelled loop ends above the line, so the jump leads on to it.
        (
            "  let n = 0;\n  row: for (let i = 1; i < 4; i++) {\n    for (let j = 1; j < 4; j++) {\n      if (j === i) continue row;\n      n += j;\n    }\n  }\n",
            "expect(f(10)).toBe(400);",
        ),
        (
            "  let n = 0;\n  row: for (let i = 1; i < 4; i++) {\n    for (let j = 1; j < 4; j++) {\n      if (j === i) break row;\n      n += j;\n    }\n  }\n",
            "expect(f(10)).toBe(400);",
        ),
    ] {
        assert_eq!(
            class_of(&owner(head, new), new, old, assertion)?,
            ExposureClass::Exposed,
            "{head}"
        );
    }
    Ok(())
}

#[test]
fn a_loop_exit_with_the_pinned_value_withholds_the_arm_credit() -> Result<(), String> {
    let (new, old) = ("  return a > 5 ? 900 : 400;", "  return a > 5 ? 901 : 400;");
    let head = |value: &str| {
        format!("  for (let i = 2; i < a; i++) {{\n    if (a % i === 0) return {value};\n  }}\n")
    };
    let class = |value: &str, input: u8| {
        class_of(
            &owner(&head(value), new),
            new,
            old,
            &format!("expect(f({input})).toBe(900);"),
        )
    };
    assert_ne!(class("900", 10)?, ExposureClass::Exposed);
    assert_eq!(class("0", 11)?, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn a_loop_exit_withholds_the_length_credit() -> Result<(), String> {
    let source = "export function f(s: string): string {\n  for (const c of s) {\n    if (c < '0' || c > '9') return 'bad';\n  }\n  if (s.length >= 3) {\n    return 'long';\n  }\n  return 'short';\n}\n";
    let class = |assertion: &str| {
        class_of(
            source,
            "  if (s.length >= 3) {",
            "  if (s.length > 3) {",
            assertion,
        )
    };
    assert_eq!(
        class("expect(f('abc')).toBe('bad');")?,
        ExposureClass::WeaklyExposed
    );
    assert_eq!(
        class("expect(f('123')).toBe('long');")?,
        ExposureClass::Exposed
    );
    Ok(())
}
