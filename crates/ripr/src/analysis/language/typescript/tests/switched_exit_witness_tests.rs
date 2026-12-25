//! #21101 / RIPR-SPEC-0243, changed-line shapes: the condition of a guard that
//! ends the function is negated or replaced by a constant.

use super::*;

/// The class of the edit from `old` to `new` in the place of `OLD`, under one
/// test body.
fn edited(
    label: &str,
    source: &str,
    (old, new): (&str, &str),
    test_body: &str,
) -> Result<ExposureClass, String> {
    let root = ts_unique_tempdir(label)?;
    let (before, _) = source
        .split_once("OLD")
        .ok_or("the source holds the edited condition")?;
    let line = before.matches('\n').count() + 1;
    let side = |text: &str| source.replacen("OLD", text, 1);
    let edit = |text: &str| -> Result<crate::analysis::diff::ChangedLine, String> {
        Ok(crate::analysis::diff::ChangedLine {
            line,
            text: side(text)
                .lines()
                .nth(line - 1)
                .ok_or("the edited line can be read")?
                .to_string(),
            new_side_line: line,
        })
    };
    ts_write_file(&root.join("src/pick.ts"), &side(new))?;
    let test = format!(
        "import {{ expect, test }} from \"vitest\";\nimport {{ pick }} from \"../src/pick\";\n\ntest(\"x\", async () => {{\n  {test_body}\n}});\n"
    );
    ts_write_file(&root.join("test/pick.test.ts"), &test)?;
    let changed = ChangedFile {
        path: PathBuf::from("src/pick.ts"),
        added_lines: vec![edit(new)?],
        removed_lines: vec![edit(old)?],
    };
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed],
    );
    let _ = std::fs::remove_dir_all(&root);
    result?
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.line == line)
        .map(|finding| finding.class)
        .ok_or_else(|| format!("{label}: expected a finding on the changed line"))
}

fn guard(arm: &str) -> String {
    format!(
        "export function pick(text: string, other: string): unknown {{\n  if (OLD) {{\n    {arm}\n  }}\n  return other + text.slice(1);\n}}\n"
    )
}

const NEGATED: (&str, &str) = ("text.startsWith(\"-\")", "!text.startsWith(\"-\")");
const ALWAYS: (&str, &str) = ("text.startsWith(\"-\")", "true");
const NEVER: (&str, &str) = ("text.startsWith(\"-\")", "false");
const PAST: &str = "expect(pick(\"ab\", \"c\")).toBe(\"cb\");";

#[test]
fn an_expected_value_the_guard_cannot_return_is_credited() -> Result<(), String> {
    for arm in [
        "return null;",
        "return \"none\";",
        "return;",
        "return text;",
        "throw new Error(\"bad\");",
        "console.log(text);\n    return 0;",
    ] {
        for edit in [NEGATED, ALWAYS] {
            assert_eq!(
                edited("exit-past", &guard(arm), edit, PAST)?,
                ExposureClass::Exposed,
                "{arm} {edit:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn an_expected_value_the_guard_can_return_is_not_credited() -> Result<(), String> {
    for (arm, edit, test) in [
        // With `false` the tested call goes the same way.
        ("return null;", NEVER, PAST),
        // The guard gives the expected value too.
        ("return \"cb\";", ALWAYS, PAST),
        (
            "return other;",
            ALWAYS,
            "expect(pick(\"a\", \"c\")).toBe(\"c\");",
        ),
        // What the arm returns is not read.
        ("return text.trim();", ALWAYS, PAST),
        ("text = \"cb\";\n    return text;", ALWAYS, PAST),
        // The arm need not end the function.
        ("if (other) return null;", ALWAYS, PAST),
        // A rejected or partial check does not show the returned value.
        (
            "throw \"bad\";",
            ALWAYS,
            "await expect(pick(\"ab\", \"c\")).rejects.toBe(\"cb\");",
        ),
        (
            "return null;",
            ALWAYS,
            "expect(pick(\"ab\", \"c\")).toBeDefined();",
        ),
    ] {
        assert_ne!(
            edited("exit-same", &guard(arm), edit, test)?,
            ExposureClass::Exposed,
            "{arm} {edit:?} {test}"
        );
    }
    Ok(())
}

/// The separations read from an edit of `OLD` in `source`.
fn read(source: &str, (old, new): (&str, &str)) -> Result<Option<Vec<String>>, String> {
    let (before, _) = source
        .split_once("OLD")
        .ok_or("the source holds the edited condition")?;
    let line = before.matches('\n').count() + 1;
    let side = |text: &str| source.replacen("OLD", text, 1);
    let (was, now) = (side(old), side(new));
    let owners = extract_owners(Path::new("src/pick.ts"), &now);
    let owner = owners
        .iter()
        .find(|owner| owner.name == "pick")
        .ok_or("the source declares pick")?;
    let row = |text: &str| text.lines().nth(line - 1).map(str::to_string);
    let (was, row_now) = (
        row(&was).ok_or("the old line can be read")?,
        row(&now).ok_or("the new line can be read")?,
    );
    Ok(
        super::switched_exit_witness::separations(owner, &now, line, &was, &row_now)
            .map(|found| found.iter().map(|one| format!("{one:?}")).collect()),
    )
}

#[test]
fn only_a_constant_no_other_return_gives_names_the_arm() -> Result<(), String> {
    let body = |rest: &str| {
        format!(
            "export function pick(n: number): unknown {{\n  for (const i of [1, 2]) {{\n    if (OLD) {{\n      return \"low\";\n    }}\n  }}\n  {rest}\n}}\n"
        )
    };
    let edit = ("n < 0", "false");
    let only = Some(vec!["Only([Text(\"low\")])".to_string()]);
    assert_eq!(read(&body("return \"high\";"), edit)?, only);
    assert_eq!(read(&body(""), edit)?, only);
    for rest in ["return \"low\";", "return String(n);"] {
        assert_eq!(read(&body(rest), edit)?, None, "{rest}");
    }
    // In a loop, the negated condition can take the arm in both versions.
    assert_eq!(
        read(&body("return \"high\";"), ("n === i", "n !== i"))?,
        None
    );
    Ok(())
}

#[test]
fn a_guard_that_does_not_decide_the_result_alone_is_not_read() -> Result<(), String> {
    for (label, source) in [
        (
            "an earlier return of an unread value",
            "export function pick(a: string) {\n  if (a.length > 9) return a.trim();\n  if (OLD) throw new Error(a);\n  return a;\n}\n",
        ),
        (
            "a callback inside the function",
            "export function pick(a: string[]) {\n  return a.map((one) => {\n    if (OLD) return 1;\n    return one;\n  });\n}\n",
        ),
        (
            "a generator",
            "export function* pick(a: string) {\n  if (OLD) return 1;\n  yield a;\n  return a;\n}\n",
        ),
        (
            "a guard inside another branch",
            "export function pick(a: string) {\n  if (a) {\n    if (OLD) return 1;\n  }\n  return a;\n}\n",
        ),
        (
            "a default parameter",
            "export function pick(a: string = \"z\") {\n  if (OLD) return a;\n  return a + a;\n}\n",
        ),
    ] {
        assert_eq!(read(source, ("a.on", "true"))?, None, "{label}");
    }
    let kept = "let seen = false;\nexport function pick(a: string) {\n  if (OLD) return 1;\n  seen = true;\n  return a;\n}\n";
    assert_eq!(read(kept, ("seen", "!seen"))?, None);
    assert!(read(kept, ("seen", "true"))?.is_some());
    // An earlier constant only rules out its own value.
    let earlier = "export function pick(a: string) {\n  if (a.length > 9) return \"long\";\n  if (OLD) throw new Error(a);\n  return a;\n}\n";
    assert_eq!(
        read(earlier, ("a.on", "true"))?,
        Some(vec![
            "Past { exit: Throws, earlier: [Text(\"long\")] }".to_string()
        ])
    );
    Ok(())
}
