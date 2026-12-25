//! RIPR-SPEC-0027 (#18984). A changed returned array on the same line as
//! an unchanged guard has the same value witness as the braced spelling.

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::{error::Error, fs, process::Command};

const GUARD: &str = "if (result.length === 0) return [];";
const PIN: &str = "expect(split('')).toEqual([]);";

fn finding(old: &str, new: &str, assertion: &str) -> Result<Value, Box<dyn Error>> {
    let workspace = tempfile::tempdir()?;
    let root = workspace.path();
    fs::create_dir(root.join("src"))?;
    fs::write(
        root.join("package.json"),
        r#"{"type":"module","devDependencies":{"vitest":"^3.0.9"}}"#,
    )?;
    assert_eq!(old.lines().count(), new.lines().count());
    let head = "export function split(value: string): string[] {";
    let current = new.replace('\n', "\n  ");
    fs::write(
        root.join("src/index.ts"),
        format!(
            "{head}\n  const result = value.trim();\n  {current}\n  return result.split(' ');\n}}\n"
        ),
    )?;
    fs::write(
        root.join("src/index.spec.ts"),
        format!(
            "import {{ it, expect }} from 'vitest';\nimport {{ split }} from './index.js';\nit('checks split', () => {{ {assertion} }});\n"
        ),
    )?;
    let count = new.lines().count() + 4;
    let mut patch = format!(
        "diff --git a/src/index.ts b/src/index.ts\n--- a/src/index.ts\n+++ b/src/index.ts\n@@ -1,{count} +1,{count} @@\n {head}\n   const result = value.trim();\n"
    );
    for (left, right) in old.lines().zip(new.lines()) {
        if left == right {
            patch.push_str(&format!("   {right}\n"));
        } else {
            patch.push_str(&format!("-  {left}\n+  {right}\n"));
        }
    }
    patch.push_str("   return result.split(' ');\n }\n");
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
        return Err(format!("expected one finding for {new}: {}", report["summary"]).into());
    };
    Ok(finding.clone())
}

#[test]
fn inline_guarded_array_pin_matches_the_braced_return() -> Result<(), Box<dyn Error>> {
    for guard in [GUARD, "if (result.length === 0) {\n  return [];\n}"] {
        let row = finding(guard, &guard.replace("[]", "['']"), PIN)?;
        assert_eq!(row["probe"]["family"], "return_value", "{guard}");
        assert_eq!(row["probe"]["delta"], "value", "{guard}");
        assert_eq!(
            row["classification"], "exposed",
            "{guard}: {}",
            row["evidence_path"]
        );
    }
    Ok(())
}

#[test]
fn inline_guard_needs_an_assertion_that_tells_the_arrays_apart() -> Result<(), Box<dyn Error>> {
    let current = GUARD.replace("[]", "['']");
    for assertion in [
        "expect(split('a b')).toEqual(['a', 'b']);",
        "expect(split('')).toStrictEqual(['not the previous array']);",
        "expect(split('')).not.toEqual([]);",
        "expect(split('')).toBe([]);",
        "expect(split('')).toEqual(expected);",
        "expect(normalize(split(''))).toEqual([]);",
        "expect(split(value)).toEqual([]);",
        "split(''); expect(unrelated()).toEqual([]);",
    ] {
        let row = finding(GUARD, &current, assertion)?;
        assert_ne!(row["classification"], "exposed", "{assertion}");
    }
    // The empty array and `['']` have different lengths (#21049).
    let copied = finding(GUARD, &GUARD.replace("[]", "[value]"), PIN)?;
    assert_eq!(copied["classification"], "exposed");
    let length = finding(GUARD, &current, "expect(split('').length).toEqual(0);")?;
    assert_eq!(length["classification"], "exposed");
    for replacement in ["[...other]", "[,]", "compute()"] {
        let new = GUARD.replace("[]", replacement);
        let row = finding(GUARD, &new, PIN)?;
        assert_ne!(row["classification"], "exposed", "{replacement}");
    }
    // The array rule reads neither edit; running both versions does (#21049).
    let same_length = finding(
        &GUARD.replace("[]", "['x']"),
        &current,
        "expect(split('')).toStrictEqual(['x']);",
    )?;
    assert_eq!(same_length["classification"], "exposed");
    let other = "if (value === 'a') return [];";
    let competing = finding(
        &format!("{GUARD}\n{other}"),
        &format!("{current}\n{other}"),
        PIN,
    )?;
    assert_eq!(competing["classification"], "exposed");
    let old = "if (value === 'a') return [];";
    let off_arm = finding(old, &old.replace("[]", "['']"), PIN)?;
    assert_ne!(off_arm["classification"], "exposed");
    let changed_guard = finding(GUARD, "if (result.length !== 0) return [''];", PIN)?;
    assert_eq!(changed_guard["probe"]["family"], "predicate");
    Ok(())
}
