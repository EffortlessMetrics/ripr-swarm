//! RIPR-SPEC-0027 (#18988). Only an observed mutation at the changed
//! comparison counts, including a literal case inside a table.
#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::{error::Error, fs, process::Command};

const FILL: &str = r#"export function fill(buf: Uint8Array, offset: number): Uint8Array {
  if (offset < 0 || offset + 2 > buf.length) {
    throw new RangeError("out of bounds");
  }
  buf[offset] = 1;
  buf[offset + 1] = 2;
  return buf;
}"#;
const CHECK: &str = r#"it("fills at offset zero", () => {
  const buf = new Uint8Array(4);
  fill(buf, 0);
  expect(buf).toEqual(Uint8Array.of(1, 2, 0, 0));
});"#;
const STEP: &str = r#"export function step(state: { ms: number; seq: number }, now: number) {
  if (now > state.ms) {
    state.seq = 0;
    state.ms = now;
  } else {
    state.seq = state.seq + 1;
  }
  return state;
}"#;
const TABLE: &str = r#"it("state transitions", () => {
  const cases = [
    { state: { ms: 1, seq: 5 }, now: 2, expected: { ms: 2, seq: 0 } },
    { state: { ms: 1, seq: 5 }, now: 1, expected: { ms: 1, seq: 6 } },
  ];
  for (const { state, now, expected } of cases) {
    expect(step(state, now)).toEqual(expected);
  }
});"#;
const DIRECT: &str = r#"it("same clock", () => {
  expect(step({ ms: 1, seq: 5 }, 1)).toStrictEqual({ ms: 1, seq: 6 });
});"#;

fn findings(before: &str, tests: &str) -> Result<Vec<Value>, Box<dyn Error>> {
    let workspace = tempfile::tempdir()?;
    let root = workspace.path();
    fs::create_dir(root.join("src"))?;
    fs::write(
        root.join("package.json"),
        r#"{"type":"module","devDependencies":{"vitest":"^4.1.11"}}"#,
    )?;
    let after = before
        .replace("offset < 0", "offset <= 0")
        .replace("now > state.ms", "now >= state.ms")
        .replace("state.seq = 7;", "state.seq = 0;");
    fs::write(root.join("src/ops.ts"), format!("{after}\n"))?;
    let imports = ["fill", "step"]
        .into_iter()
        .filter(|name| before.contains(&format!("function {name}(")))
        .collect::<Vec<_>>()
        .join(", ");
    fs::write(
        root.join("src/ops.test.ts"),
        format!(
            "import {{ it, expect }} from 'vitest';\nimport {{ {imports} }} from './ops';\n{tests}\n"
        ),
    )?;
    let count = before.lines().count();
    let mut patch = format!(
        "diff --git a/src/ops.ts b/src/ops.ts\n--- a/src/ops.ts\n+++ b/src/ops.ts\n@@ -1,{count} +1,{count} @@\n"
    );
    for (left, right) in before.lines().zip(after.lines()) {
        if left == right {
            patch.push_str(&format!(" {right}\n"));
        } else {
            patch.push_str(&format!("-{left}\n+{right}\n"));
        }
    }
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
    let rows = report["findings"]
        .as_array()
        .ok_or("missing findings")?
        .iter()
        .filter(|row| row["probe"]["family"] == "predicate")
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(
        rows.len(),
        before.matches("function ").count(),
        "{before} {}",
        report["summary"]
    );
    Ok(rows)
}

#[test]
fn literal_cases_discriminate_both_changed_comparisons() -> Result<(), Box<dyn Error>> {
    for (source, tests) in [
        (format!("{FILL}\n\n{STEP}"), format!("{CHECK}\n\n{TABLE}")),
        (STEP.to_string(), DIRECT.to_string()),
    ] {
        for row in findings(&source, &tests)? {
            assert_eq!(row["classification"], "exposed", "{}", row["evidence_path"]);
            assert_eq!(row["probe"]["family"], "predicate");
            assert_eq!(row["related_tests"][0]["oracle_kind"], "exact_value");
            assert!(
                !row.to_string()
                    .contains("typescript_dynamic_assertion_unresolved")
            );
        }
    }
    Ok(())
}

#[test]
fn the_call_must_fill_the_same_buffer_with_exactly_the_expected_bytes() -> Result<(), Box<dyn Error>>
{
    for test in [
        CHECK.replace("buf, 0", "buf, 1"),
        CHECK.replace("buf, 0", "buf, offset"),
        CHECK.replace("expect(buf)", "expect(other)"),
        CHECK.replace("expect(buf)", "buf[1] = 2; expect(buf)"),
        CHECK.replace("fill(buf, 0);", "if (enabled) fill(buf, 0);"),
        CHECK.replace("Array(4)", "Array(1)"),
        CHECK.replace("2, 0, 0", "2, 0, 1"),
        CHECK.replace("Array.of(", "Array.of(..."),
        CHECK.replace("Uint8Array.of", "Other.of"),
        CHECK.replace("toEqual", "not.toEqual"),
        CHECK.replace("toEqual", "toBe"),
        CHECK.replace("const buf", "const Uint8Array = Fake; const buf"),
    ] {
        assert_ne!(
            findings(FILL, &test)?[0]["classification"],
            "exposed",
            "{test}"
        );
    }
    for source in [
        FILL.replace("buf[offset]", "buf[offset + 1]"),
        FILL.replace("offset + 2", "offset + 5"),
        FILL.replace("throw new", "return new"),
        FILL.replace(" = 1;", " = other;"),
        FILL.replace("if (", "offset = 0;\n  if ("),
        FILL.replace("function", "async function"),
    ] {
        assert_ne!(
            findings(&source, CHECK)?[0]["classification"],
            "exposed",
            "{source}"
        );
    }
    Ok(())
}

#[test]
fn a_state_table_must_reach_the_boundary_and_distinguish_the_two_results()
-> Result<(), Box<dyn Error>> {
    for test in [
        TABLE.replace("now: 1", "now: 3"),
        TABLE.replace("seq: 6", "seq: 7"),
        TABLE.replace("seq: 0", "seq: 1"),
        TABLE.replace("seq: 5", "seq: 4, seq: 5"),
        TABLE.replace("seq: 5", "seq: get()"),
        TABLE.replace("seq: 5", "seq: 5, ...other"),
        TABLE.replace("const cases", "let cases"),
        TABLE.replace("for (", "cases.reverse(); for ("),
        TABLE.replace("expect(step", "if (now > 1) expect(step"),
        TABLE.replace("expect(step", "continue; expect(step"),
        TABLE.replace("toEqual", "not.toEqual"),
        TABLE.replace("step(state, now)", "step(expected, now)"),
        TABLE.replace("toEqual(expected)", "toEqual(state)"),
        DIRECT.replace("seq: 6", "seq: 7"),
        DIRECT.replace("}, 1)", "}, 2)"),
    ] {
        assert_ne!(
            findings(STEP, &test)?[0]["classification"],
            "exposed",
            "{test}"
        );
    }
    for source in [
        STEP.replace("seq + 1", "seq + 2"),
        STEP.replace("seq = 0", "seq = 6"),
        // The old version also differed outside the guard in this owner.
        STEP.replace("seq = 0", "seq = 7"),
        STEP.replace("state.seq = 0", "other.seq = 0"),
        STEP.replace("return state", "return other"),
        STEP.replace("if (", "now = 1;\n  if ("),
        STEP.replace("function", "async function"),
    ] {
        assert_ne!(
            findings(&source, TABLE)?[0]["classification"],
            "exposed",
            "{source}"
        );
    }
    Ok(())
}
