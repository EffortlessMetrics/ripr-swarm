//! RIPR-SPEC-0243 / #17392: a local bound once to the owner's own call holds
//! the owner's return value, so it is not a side channel for a changed effect.
//! #17882: the same holds for any value the test builds only from that call.

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// The owner module with `pushed` written to the module log, and the diff
/// that changes that one statement from `"a"` to `"b"`.
fn owner_source(pushed: &str, return_type: &str, returned: &str) -> String {
    format!(
        "export const log: string[] = [];\n\nexport function day(v: number): {return_type} {{\n  log.push(\"{pushed}\");\n  return {returned};\n}}\n"
    )
}

fn owner_diff(return_type: &str, returned: &str) -> String {
    format!(
        "diff --git a/src/day.ts b/src/day.ts\n--- a/src/day.ts\n+++ b/src/day.ts\n@@ -1,6 +1,6 @@\n export const log: string[] = [];\n \n export function day(v: number): {return_type} {{\n-  log.push(\"a\");\n+  log.push(\"b\");\n   return {returned};\n }}\n"
    )
}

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

impl Workspace {
    fn new(body: &str) -> Result<Self, String> {
        Self::with_owner("number", "v + 1", body)
    }

    /// `day` returns `returned` (of `return_type`) after the changed push.
    fn with_owner(return_type: &str, returned: &str, body: &str) -> Result<Self, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let parent = std::env::temp_dir();
        fs::create_dir_all(&parent)
            .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
        let root = parent.join(format!(
            "ripr-ts-effect-owner-alias-{}-{}",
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
        write_file(
            root,
            "src/day.ts",
            &owner_source("b", return_type, returned),
        )?;
        write_file(
            root,
            "test/day.test.ts",
            &format!(
                "import {{ expect, it }} from 'vitest';\nimport {{ day, log }} from '../src/day';\nimport * as d from '../src/day';\nit('day', async () => {{\n{body}\n}});\n"
            ),
        )?;
        write_file(root, "change.diff", &owner_diff(return_type, returned))?;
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
        // Fixture construction: the changed statement is the side effect on
        // line 4 and the one test relates to the owner by a direct call.
        assert_eq!(finding["probe"]["family"], "side_effect", "{finding}");
        assert_eq!(finding["probe"]["file"], "src/day.ts", "{finding}");
        assert_eq!(finding["probe"]["line"], 4, "{finding}");
        // A namespace call (`d.day(0)`) relates through the import instead.
        let relation = finding["related_tests"][0]["relation_reason"].as_str();
        assert!(
            matches!(relation, Some("direct_owner_call" | "import_path_affinity")),
            "{finding}"
        );
        assert_eq!(
            finding["related_tests"][0]["oracle_strength"], "strong",
            "extraction still sees an exact assertion: {finding}"
        );
        Ok(finding)
    }
}

fn class_of(workspace: &Workspace) -> Result<String, String> {
    let finding = workspace.finding()?;
    finding["classification"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("missing class: {finding}"))
}

fn class_for(body: &str) -> Result<String, String> {
    class_of(&Workspace::new(body)?)
}

#[test]
fn a_local_bound_to_the_owner_call_does_not_observe_its_side_effect() -> Result<(), String> {
    for body in [
        "  const result = day(0);\n  expect(result).toBe(1);",
        "  const result = await day(0);\n  expect(result).toBe(1);",
    ] {
        assert_eq!(class_for(body)?, "weakly_exposed", "{body}");
    }
    Ok(())
}

#[test]
fn the_inline_owner_call_and_the_aliased_local_read_the_same() -> Result<(), String> {
    let inline = class_for("  expect(day(0)).toBe(1);")?;
    let aliased = class_for("  const result = day(0);\n  expect(result).toBe(1);")?;
    assert_eq!(inline, aliased);
    Ok(())
}

#[test]
fn a_side_channel_local_still_observes_the_changed_effect() -> Result<(), String> {
    // Control: the changed effect is read through the module log, and a local
    // that is not initialized from the owner call keeps the side-channel
    // reading.
    assert_eq!(
        class_for("  day(0);\n  const seen = log;\n  expect(seen).toEqual(['b']);")?,
        "exposed"
    );
    Ok(())
}

#[test]
fn a_value_built_only_from_the_owner_call_does_not_observe_its_side_effect() -> Result<(), String> {
    // #17882: each of these asserts the owner's return value, which the
    // change does not touch. The real vitest suite passes with the change.
    for body in [
        "  const result = day(0);\n  const copy = result;\n  expect(copy).toBe(1);",
        "  let result;\n  result = day(0);\n  expect(result).toBe(1);",
        "  const result = day(0) as number;\n  expect(result).toBe(1);",
        "  const result = (day(0));\n  expect(result).toBe(1);",
        "  const result = d.day(0);\n  expect(result).toBe(1);",
        "  const result = [day(0)];\n  expect(result).toEqual([1]);",
        "  const result = day(0) + 0;\n  expect(result).toBe(1);",
        "  const result = { v: day(0) };\n  expect(result.v).toBe(1);",
        "  const [result] = [day(0)];\n  expect(result).toBe(1);",
        "  let result = 0;\n  result += day(0);\n  expect(result).toBe(1);",
        "  const result = day(0);\n  expect(result + 0).toBe(1);",
        "  const result = day(0)!;\n  expect(result).toBe(1);",
        "  const run = () => day(0);\n  const result = run();\n  expect(result).toBe(1);",
        "  const result = true ? day(0) : 0;\n  expect(result).toBe(1);",
        "  const result = day(0);\n  expect({ result }).toEqual({ result: 1 });",
        "  const result = day(0), other = 2;\n  expect(result).toBe(1);",
        "  const result = await day(0);\n  const copy = result as number;\n  expect(copy!).toBe(1);",
    ] {
        assert_eq!(class_for(body)?, "weakly_exposed", "{body}");
    }
    Ok(())
}

#[test]
fn a_value_the_effect_target_also_feeds_still_observes_the_changed_effect() -> Result<(), String> {
    // Controls for #17882: the asserted value reads the module log the
    // change writes, beside or instead of the owner's return value. Each of
    // these really fails with the change.
    for body in [
        "  day(0);\n  expect(log).toEqual(['b']);",
        "  day(0);\n  const seen = log[0];\n  expect(seen).toBe('b');",
        "  const result = day(0);\n  expect(log[0]).toBe('b');",
        "  const result = [day(0), log[0]];\n  expect(result[1]).toBe('b');",
        "  const result = day(0);\n  const pair = { result, log };\n  expect(pair.log).toEqual(['b']);",
        "  let seen;\n  seen = day(0) && log[0];\n  expect(seen).toBe('b');",
        // A closure writes the local.
        "  let captured = day(0);\n  const f = () => { captured = log[0]; };\n  f();\n  expect(captured).toBe('b');",
        "  let captured;\n  const result = day(0);\n  [1].forEach(() => { captured = log[0]; });\n  expect(captured).toBe('b');",
        // The test changes the local it built after the owner call.
        "  const out = [day(0)];\n  out.push(log[0]);\n  expect(out).toEqual([1, 'b']);",
        "  const out = { v: day(0) };\n  out.v = log[0];\n  expect(out.v).toBe('b');",
        "  const out = { v: day(0) };\n  Object.assign(out, { v: log[0] });\n  expect(out.v).toBe('b');",
    ] {
        assert_eq!(class_for(body)?, "exposed", "{body}");
    }
    Ok(())
}

#[test]
fn destructuring_the_owner_result_still_observes_a_returned_effect_target() -> Result<(), String> {
    // #17882 review control: the owner returns the module log it writes, so a
    // name destructured out of its result reads the changed effect. Each of
    // these really fails with the change.
    const OBJECT: (&str, &str) = ("{ log: string[]; v: number }", "{ log, v }");
    const TUPLE: (&str, &str) = ("[string[], number]", "[log, v]");
    for ((return_type, returned), body) in [
        (
            OBJECT,
            "  const { log: seen } = day(0);\n  expect(seen).toEqual(['b']);",
        ),
        (
            TUPLE,
            "  const [seen] = day(0);\n  expect(seen).toEqual(['b']);",
        ),
        (
            OBJECT,
            "  const r = day(0);\n  const { log: seen } = r;\n  expect(seen).toEqual(['b']);",
        ),
        // A nested pattern or a spread reads inside the owner's result even
        // though the initializer is a literal the test wrote.
        (
            OBJECT,
            "  const [{ log: seen }] = [day(0)];\n  expect(seen).toEqual(['b']);",
        ),
        (
            OBJECT,
            "  const { v: { log: seen } } = { v: day(0) };\n  expect(seen).toEqual(['b']);",
        ),
        (
            TUPLE,
            "  const [seen] = [...day(0)];\n  expect(seen).toEqual(['b']);",
        ),
        (
            OBJECT,
            "  const r = day(0);\n  expect(r.log).toEqual(['b']);",
        ),
    ] {
        let workspace = Workspace::with_owner(return_type, returned, body)?;
        assert_eq!(class_of(&workspace)?, "exposed", "{body}");
    }
    // A whole element of a literal the test wrote is still only the owner's
    // return value.
    for body in [
        "  const [result] = [day(0)];\n  expect(result).toBe(1);",
        "  const { v } = { v: day(0) };\n  expect(v).toBe(1);",
        "  const [first, ...rest] = [day(0), 2];\n  expect(rest).toEqual([2]);",
    ] {
        assert_eq!(class_for(body)?, "weakly_exposed", "{body}");
    }
    Ok(())
}
