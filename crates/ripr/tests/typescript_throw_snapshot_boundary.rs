//! RIPR-SPEC-0097 (#18988). A positive throw assertion notices the owner
//! returning normally at the exact boundary, even with a snapshot matcher.
#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::{error::Error, fs, process::Command};

const BLOCK: &str = "if (size <= 0) {\n    throw new Error('bad');\n  }";
const INLINE: &str = "if (size <= 0) throw new Error('bad');";
const PIN: &str =
    "expect(() => chunk([1, 2, 3], 0)).toThrowErrorMatchingInlineSnapshot(`[Error: bad]`);";

fn finding(guard: &str, assertion: &str, runner: &str) -> Result<Value, Box<dyn Error>> {
    edited(guard, &guard.replacen("<=", "<", 1), assertion, runner)
}

fn edited(
    guard: &str,
    current: &str,
    assertion: &str,
    runner: &str,
) -> Result<Value, Box<dyn Error>> {
    let workspace = tempfile::tempdir()?;
    let root = workspace.path();
    fs::create_dir(root.join("src"))?;
    fs::write(
        root.join("package.json"),
        r#"{"type":"module","devDependencies":{"vitest":"^4.1.11"}}"#,
    )?;
    let head = "export function chunk<T>(arr: readonly T[], size: number): readonly T[] {";
    fs::write(
        root.join("src/index.ts"),
        format!("{head}\n  {current}\n  return arr;\n}}\n"),
    )?;
    fs::write(
        root.join("src/index.spec.ts"),
        format!(
            "import {{ it }} from 'vitest';\nimport {{ expect }} from '{runner}';\nimport {{ chunk }} from './index.js';\nit('throws', () => {{ {assertion} }});\n"
        ),
    )?;
    let count = guard.lines().count() + 3;
    let mut patch = format!(
        "diff --git a/src/index.ts b/src/index.ts\n--- a/src/index.ts\n+++ b/src/index.ts\n@@ -1,{count} +1,{count} @@\n {head}\n"
    );
    let old = format!("  {guard}");
    let new = format!("  {current}");
    for (left, right) in old.lines().zip(new.lines()) {
        if left == right {
            patch.push_str(&format!(" {right}\n"));
        } else {
            patch.push_str(&format!("-{left}\n+{right}\n"));
        }
    }
    patch.push_str("   return arr;\n }\n");
    fs::write(root.join("diff.patch"), patch)?;
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--root", ".", "--diff", "diff.patch", "--json"])
        .output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout)?;
    let [finding] = report["findings"]
        .as_array()
        .ok_or("missing findings")?
        .as_slice()
    else {
        return Err(format!("expected one finding: {}", report["summary"]).into());
    };
    Ok(finding.clone())
}

#[test]
fn a_snapshot_checks_that_the_boundary_call_throws() -> Result<(), Box<dyn Error>> {
    for (guard, assertion) in [
        (BLOCK, PIN),
        (
            BLOCK,
            "expect(() => chunk([], 0)).toThrowErrorMatchingSnapshot();",
        ),
        (BLOCK, "expect(() => chunk([], 0)).toThrow(Error);"),
        (INLINE, "expect(() => chunk([1, 2], 0)).toThrow();"),
        (
            INLINE,
            "expect(() => chunk('abc', 0)).toThrowErrorMatchingInlineSnapshot('[Error: bad]');",
        ),
        (BLOCK, "expect(() => chunk('abc', 0)).toThrowError();"),
    ] {
        let row = finding(guard, assertion, "vitest")?;
        assert_eq!(row["probe"]["family"], "predicate", "{assertion}");
        assert_eq!(
            row["classification"], "exposed",
            "{assertion}: {}",
            row["evidence_path"]
        );
        assert_eq!(row["related_tests"][0]["oracle_kind"], "exact_value");
        assert_eq!(row["related_tests"][0]["oracle_strength"], "strong");
        assert!(
            !row.to_string()
                .contains("typescript_dynamic_assertion_unresolved")
        );
    }
    Ok(())
}

#[test]
fn require_the_positive_literal_call_and_its_own_single_throw() -> Result<(), Box<dyn Error>> {
    for assertion in [
        PIN.replace(", 0)", ", 1)"),
        PIN.replace(", 0)", ", size)"),
        PIN.replace(", 0)", ", 0, ...rest)"),
        PIN.replace("[1, 2, 3]", "[read()]"),
        PIN.replace("[1, 2, 3]", "[...xs]"),
        PIN.replace("[1, 2, 3]", "[,]"),
        PIN.replace("[1, 2, 3]", "xs"),
        PIN.replace(".toThrow", ".not.toThrow"),
        PIN.replace(".toThrow", ".rejects.toThrow"),
        "expect(() => chunk([], 0)).rejects.toThrow();".to_owned(),
        PIN.replace("() => ", ""),
        PIN.replace("() => ", "async () => "),
        PIN.replace("`[Error: bad]`", "message"),
        PIN.replace("`[Error: bad]`", "`message ${n}`"),
        PIN.replace("`[Error: bad]`", ""),
        "expect(() => chunk([], 0)).toThrow(TypeError);".to_owned(),
        "expect(() => chunk([], 0)).toMatchSnapshot();".to_owned(),
        format!("const chunk = () => {{ throw new Error('bad'); }}; {PIN}"),
    ] {
        let row = finding(BLOCK, &assertion, "vitest")?;
        assert_ne!(row["classification"], "exposed", "{assertion}");
    }
    for guard in [
        BLOCK.replace("throw", "if (arr.length) throw"),
        BLOCK.replace("throw", "prepare(); throw"),
        BLOCK.replace("size <= 0", "size <= 0 && arr.length"),
        BLOCK.replace("throw", "return arr; throw"),
        format!("{BLOCK}\n  if (size === 0) throw new Error('bad');"),
        format!("size = 2;\n  {BLOCK}"),
    ] {
        let row = finding(&guard, PIN, "vitest")?;
        assert_ne!(row["classification"], "exposed", "{guard}");
    }
    let unrelated = finding(BLOCK, PIN, "./helpers")?;
    assert_ne!(unrelated["classification"], "exposed");
    Ok(())
}

/// At size zero, Array(Infinity) throws a RangeError once the first
/// throw disappears. A broad assertion passes on both sides.
const INTEGER_GUARD: &str = "if (!Number.isInteger(size) || size <= 0) {\n    throw new Error('bad');\n  }\n  const count = Math.ceil(arr.length / size);\n  const out = Array(count);";

#[test]
fn an_inline_error_snapshot_distinguishes_a_later_range_error() -> Result<(), Box<dyn Error>> {
    for assertion in [
        PIN.to_owned(),
        PIN.replace("`[Error: bad]`", "'[Error: bad]'"),
        format!("{PIN} {}", PIN.replace(", 0)", ", Math.PI)")),
    ] {
        let row = finding(INTEGER_GUARD, &assertion, "vitest")?;
        assert_eq!(
            row["classification"], "exposed",
            "{assertion}: {}",
            row["evidence_path"]
        );
        assert_eq!(row["related_tests"][0]["oracle_kind"], "exact_value");
        assert_eq!(row["related_tests"][0]["oracle_strength"], "strong");
    }
    Ok(())
}

#[test]
fn a_broad_throw_or_unmatched_snapshot_does_not_distinguish_two_errors()
-> Result<(), Box<dyn Error>> {
    for assertion in [
        "expect(() => chunk([1, 2, 3], 0)).toThrow();".to_owned(),
        "expect(() => chunk([1, 2, 3], 0)).toThrow(Error);".to_owned(),
        "expect(() => chunk([1, 2, 3], 0)).toThrowErrorMatchingSnapshot();".to_owned(),
        PIN.replace("[Error:", "[RangeError:"),
        PIN.replace("bad", "other"),
        PIN.replace(", 0)", ", -1)"),
        PIN.replace(", 0)", ", offset)"),
        PIN.replace(".toThrow", ".not.toThrow"),
        PIN.replace("`[Error: bad]`", "snapshot"),
        PIN.replace("bad", "${message}"),
        PIN.replace("[1, 2, 3]", "[...xs]"),
    ] {
        let row = finding(INTEGER_GUARD, &assertion, "vitest")?;
        assert_ne!(row["classification"], "exposed", "{assertion}");
    }
    for guard in [
        INTEGER_GUARD.replace("Integer(size)", "Integer(arr)"),
        INTEGER_GUARD.replace("!Number", "Number"),
        INTEGER_GUARD.replace("||", "&&"),
        INTEGER_GUARD.replace("isInteger", "isNaN"),
        INTEGER_GUARD.replace("<= 0", "/* <= */ < 0"),
        INTEGER_GUARD.replace("'bad'", "message"),
        INTEGER_GUARD.replace("new Error", "new TypeError"),
        INTEGER_GUARD.replace("throw", "prepare(); throw"),
        format!("size = 4;\n  {INTEGER_GUARD}"),
    ] {
        let row = finding(&guard, PIN, "vitest")?;
        assert_ne!(row["classification"], "exposed", "{guard}");
    }
    for runner in ["@jest/globals", "./helpers"] {
        assert_ne!(
            finding(INTEGER_GUARD, PIN, runner)?["classification"],
            "exposed",
            "{runner}"
        );
    }
    Ok(())
}

/// The edit makes the boundary input throw: the same test now fails before the
/// change and passes after it (#21886).
#[test]
fn a_throw_check_at_an_input_that_starts_to_throw_closes_the_gap() -> Result<(), Box<dyn Error>> {
    let starts = |guard: &str, assertion: &str| {
        edited(&guard.replacen("<=", "<", 1), guard, assertion, "vitest")
    };
    for (guard, assertion) in [
        (BLOCK, "expect(() => chunk([], 0)).toThrow();"),
        (BLOCK, "expect(() => chunk([], 0)).toThrow(Error);"),
        (BLOCK, "expect(() => chunk([], 0)).toThrow('bad');"),
        (INLINE, "expect(() => chunk([], 0)).toThrow('ba');"),
        (BLOCK, "expect(() => { chunk([], 0); }).toThrow('bad');"),
        (
            BLOCK,
            "expect(() => { return chunk([], 0) }).toThrow('bad');",
        ),
        (
            BLOCK,
            "expect(chunk([], 1)).toEqual([]); expect(() => chunk([], 0)).toThrow(Error);",
        ),
    ] {
        let row = starts(guard, assertion)?;
        assert_eq!(row["classification"], "exposed", "{assertion}");
    }
    let template = starts(
        &BLOCK.replace("'bad'", "`bad`"),
        "expect(() => chunk([], 0)).toThrow('bad');",
    )?;
    assert_eq!(template["classification"], "exposed");
    // The message is read in the other direction too.
    let stops = finding(
        BLOCK,
        "expect(() => chunk([], 0)).toThrow('bad');",
        "vitest",
    )?;
    assert_eq!(stops["classification"], "exposed");

    for assertion in [
        "expect(() => chunk([], 1)).toThrow('bad');",
        "expect(() => chunk([], -1)).toThrow('bad');",
        "expect(() => chunk([], 0)).toThrow('other');",
        "expect(() => chunk([], 0)).toThrow('');",
        "expect(() => chunk([], 0)).toThrow(TypeError);",
        "expect(() => chunk([], 0)).not.toThrow('bad');",
        "expect(async () => chunk([], 0)).toThrow('bad');",
        "expect(() => { chunk([], -1); chunk([], 0); }).toThrow('bad');",
        "if (false) { expect(() => chunk([], 0)).toThrow('bad'); }",
        "expect(() => chunk([], 0)).toThrowErrorMatchingInlineSnapshot(`[Error: other]`);",
    ] {
        let row = starts(BLOCK, assertion)?;
        assert_ne!(row["classification"], "exposed", "{assertion}");
    }
    let throws = "expect(() => chunk([], 0)).toThrow('bad');";
    for guard in [
        // Whatever a class of the project does with the text is not read.
        BLOCK.replace("new Error", "new ChunkError"),
        BLOCK.replace("'bad'", "message"),
        BLOCK.replace("size <= 0", "size <= 0 && arr.length"),
        format!("size = 2;\n  {BLOCK}"),
        format!("{BLOCK}\n  if (size === 0) throw new Error('bad');"),
    ] {
        let row = starts(&guard, throws)?;
        assert_ne!(row["classification"], "exposed", "{guard}");
    }
    // A moved limit throws at the new value before the change as well.
    let moved = edited(
        &BLOCK.replace("size <= 0", "size >= 1"),
        &BLOCK.replace("size <= 0", "size >= 2"),
        "expect(() => chunk([], 2)).toThrow('bad');",
        "vitest",
    )?;
    assert_ne!(moved["classification"], "exposed");
    Ok(())
}

/// Where the boundary input passes the guard, the code after it may throw as
/// well. Only a check that names this error then tells the versions apart.
#[test]
fn a_check_of_any_error_needs_plain_code_after_the_guard() -> Result<(), Box<dyn Error>> {
    let read = |guard: &str, starts: bool, assertion: &str| {
        let other = guard.replacen("<=", "<", 1);
        if starts {
            edited(&other, guard, assertion, "vitest")
        } else {
            edited(guard, &other, assertion, "vitest")
        }
    };
    let any = [
        "expect(() => chunk([], 0)).toThrow();",
        "expect(() => { chunk([], 0); }).toThrow(Error);",
    ];
    for spelling in [BLOCK, INLINE] {
        for starts in [true, false] {
            for rest in [
                "const slots = new Array(size - 1);",
                "const { a } = arr;",
                "const known = size in arr;",
                "const known = arr instanceof size;",
                "const first = arr[size].id;",
                "const text = `${read(size)}`;",
                "const other = LIMIT;",
                "if (size < 3) { prepare(); }",
            ] {
                let guard = format!("{spelling}\n  {rest}");
                for assertion in any {
                    let row = read(&guard, starts, assertion)?;
                    assert_ne!(row["classification"], "exposed", "{guard}: {assertion}");
                }
            }
            let guard = format!("{spelling}\n  const slots = new Array(size - 1);");
            for assertion in ["expect(() => chunk([], 0)).toThrow('bad');", PIN] {
                let row = read(&guard, starts, assertion)?;
                assert_eq!(row["classification"], "exposed", "{guard}: {assertion}");
            }
            // A read of a missing value throws a `TypeError`, a call may throw
            // any class.
            for (rest, class, counts) in [
                ("const { a } = arr;", "RangeError", true),
                ("const { a } = arr;", "TypeError", false),
                ("const slots = new Array(size - 1);", "RangeError", false),
            ] {
                let guard = format!("{}\n  {rest}", spelling.replace("Error", class));
                let row = read(
                    &guard,
                    starts,
                    &format!("expect(() => chunk([], 0)).toThrow({class});"),
                )?;
                assert_eq!(
                    row["classification"] == "exposed",
                    counts,
                    "{guard}: {class}"
                );
            }
            let guard = format!(
                "{spelling}\n  const half = size / 2;\n  if (half > 3 || !size) {{ return `${{half}}`; }}"
            );
            for assertion in any {
                let row = read(&guard, starts, assertion)?;
                assert_eq!(row["classification"], "exposed", "{guard}: {assertion}");
            }
        }
    }
    Ok(())
}
