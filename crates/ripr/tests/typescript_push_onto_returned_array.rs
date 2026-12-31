//! RIPR-SPEC-0243 / #20484: a changed `push` into the array the owner returns
//! is observed by an exact assertion on the returned value, and only by one
//! that passes on exactly one of the old and new versions.

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const PATHS: &str = r#"export function toPath(s: string): string[] {
  const result: string[] = [];
  for (const part of s.split(".")) {
    if (part.startsWith("[")) {
      result.push(...toPath(part.slice(1, -1)));
      continue;
    }
    result.push(part);
  }
  return result;
}
"#;
const PATHS_OLD: &str = "result.push(...toPath(part.slice(1, -1)));";
const PATHS_NEW: &str = "result.push(part.slice(1, 3));";
const STRICT: &str = r#"expect(toPath("a.[b]")).toStrictEqual(["a", "b"]);"#;

const FLAT: &str = r#"export function build(a: string): string[] {
  const result: string[] = [];
  result.push(a);
  return result;
}
"#;
const FLAT_OLD: &str = "result.push(a);";
const FLAT_NEW: &str = r#"result.push(a + "!");"#;
const FLAT_ASSERT: &str = r#"expect(build("x")).toStrictEqual(["x"]);"#;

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

/// The classification of the one changed line of `source`, rewritten from
/// `old` to `new`, under a test whose body is `body`.
fn classification(source: &str, old: &str, new: &str, body: &str) -> Result<String, String> {
    let tests = format!("test('t', () => {{\n{body}\n}});\n");
    classification_of(source, old, new, &tests)
}

/// [`classification`] under `tests`, the whole test file after its imports.
fn classification_of(source: &str, old: &str, new: &str, tests: &str) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-returned-push-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    let (index, line) = source
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains(old))
        .ok_or_else(|| format!("`{old}` is not in the fixture"))?;
    let changed = line.replacen(old, new, 1);
    let name = if source.contains("toPath") {
        "toPath"
    } else {
        "build"
    };
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(
        root,
        "package.json",
        r#"{"type":"module","devDependencies":{"vitest":"*"}}"#,
    )?;
    write_file(root, "src/m.ts", &source.replacen(line, &changed, 1))?;
    write_file(
        root,
        "test/m.test.ts",
        &format!(
            "import {{ test, expect, describe, beforeEach }} from 'vitest';\nimport {{ {name} }} from '../src/m';\n{tests}"
        ),
    )?;
    let at = index + 1;
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/src/m.ts b/src/m.ts\n--- a/src/m.ts\n+++ b/src/m.ts\n@@ -{at},1 +{at},1 @@\n-{line}\n+{changed}\n"
        ),
    )?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("spawn ripr check: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "ripr check exited {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let report: Value =
        serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
    let findings = report["findings"]
        .as_array()
        .ok_or_else(|| format!("missing findings: {report}"))?;
    let [finding] = findings.as_slice() else {
        return Err(format!("expected one finding: {report}"));
    };
    if finding["probe"]["family"] != "side_effect" {
        return Err(format!("expected a side_effect probe: {finding}"));
    }
    finding["classification"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("missing classification: {finding}"))
}

#[test]
fn an_exact_return_assertion_observes_a_push_into_the_returned_array() -> Result<(), String> {
    for body in [
        STRICT,
        r#"expect(toPath("a.[b]")).toEqual(["a", "b"]);"#,
        "const got = toPath(\"a.[b]\");\nexpect(got).toStrictEqual([\"a\", \"b\"]);",
    ] {
        assert_eq!(
            classification(PATHS, PATHS_OLD, PATHS_NEW, body)?,
            "exposed",
            "{body}"
        );
    }
    assert_eq!(
        classification(FLAT, FLAT_OLD, FLAT_NEW, FLAT_ASSERT)?,
        "exposed"
    );
    let unshift = FLAT.replace("result.push(a)", "result.unshift(a)");
    assert_eq!(
        classification(
            &unshift,
            "result.unshift(a);",
            r#"result.unshift(a + "!");"#,
            FLAT_ASSERT
        )?,
        "exposed"
    );
    let arrow = FLAT.replace(
        "export function build(a: string): string[] {",
        "export const build = (a: string): string[] => {",
    );
    assert_eq!(
        classification(&arrow, FLAT_OLD, FLAT_NEW, FLAT_ASSERT)?,
        "exposed"
    );
    Ok(())
}

#[test]
fn an_assertion_that_cannot_tell_the_versions_apart_earns_no_credit() -> Result<(), String> {
    for body in [
        // The input never enters the changed branch.
        r#"expect(toPath("a.b")).toStrictEqual(["a", "b"]);"#,
        r#"expect(toPath("a.[b]")).toHaveLength(2);"#,
        r#"expect(toPath("a.[b]")).toContain("a");"#,
        r#"expect(toPath("a.[b]")[0]).toBe("a");"#,
        r#"expect(toPath("a.[b]").length).toBe(2);"#,
        r#"expect(toPath("a.[b]")).toEqual(expect.arrayContaining(["a"]));"#,
        r#"expect(toPath("a.[b]")).toBeTruthy();"#,
        r#"expect(toPath("a.[b]")).toMatchObject(["a"]);"#,
        r#"expect(toPath("a.[b]")).not.toStrictEqual(["zzz"]);"#,
        // Passes on neither version.
        r#"expect(toPath("a.[b]")).toStrictEqual(["q"]);"#,
        "toPath(\"a.[b]\");\nexpect([\"a\", \"b\"]).toStrictEqual([\"a\", \"b\"]);",
        "const want = [\"a\", \"b\"];\nwant.push(\"c\");\nexpect(toPath(\"a.[b]\")).toStrictEqual(want);",
    ] {
        assert_eq!(
            classification(PATHS, PATHS_OLD, PATHS_NEW, body)?,
            "weakly_exposed",
            "{body}"
        );
    }
    assert_eq!(
        classification(FLAT, FLAT_OLD, "result.push(a.slice(0));", FLAT_ASSERT)?,
        "weakly_exposed"
    );
    Ok(())
}

#[test]
fn a_push_outside_the_returned_array_earns_no_credit() -> Result<(), String> {
    let cases = [
        ("return result;", "return [a];"),
        (
            "return result;",
            "if (a === \"x\") {\n    return [a];\n  }\n  return result;",
        ),
        ("return result;", "result = [a];\n  return result;"),
        ("return result;", "result.pop();\n  return result;"),
        (
            "result.push(a);",
            "if (a) {\n    const result: string[] = [];\n    result.push(a);\n  }",
        ),
        (
            "result.push(a);",
            "const inner = () => {\n    const result: string[] = [];\n    result.push(a);\n  };\n  inner();",
        ),
    ];
    for (from, to) in cases {
        let source = FLAT.replace(from, to);
        for body in [FLAT_ASSERT, r#"expect(build("x")).toStrictEqual([]);"#] {
            // `[]` is what the shadowed and nested shapes really return.
            assert_ne!(
                classification(&source, FLAT_OLD, FLAT_NEW, body)?,
                "exposed",
                "{source}\n{body}"
            );
        }
    }
    let patched = format!("{FLAT}Array.prototype.push = function () {{ return 0; }};\n");
    assert_ne!(
        classification(&patched, FLAT_OLD, FLAT_NEW, FLAT_ASSERT)?,
        "exposed"
    );
    Ok(())
}

#[test]
fn a_var_rebinding_of_a_parameter_earns_no_credit() -> Result<(), String> {
    let source = FLAT.replace(
        "result.push(a);",
        "for (var a of [\"z\"]) {\n  }\n  result.push(a);",
    );
    let pushed = r#"result.push("z");"#;
    let assert_z = r#"expect(build("x")).toStrictEqual(["z"]);"#;
    assert_eq!(classification(FLAT, FLAT_OLD, pushed, assert_z)?, "exposed");
    // `var` rebinds the parameter, so both versions return `["z"]`.
    assert_eq!(
        classification(&source, FLAT_OLD, pushed, assert_z)?,
        "weakly_exposed"
    );
    Ok(())
}

#[test]
fn an_assertion_in_a_branch_that_never_runs_earns_no_credit() -> Result<(), String> {
    assert_eq!(
        classification(FLAT, FLAT_OLD, FLAT_NEW, FLAT_ASSERT)?,
        "exposed"
    );
    for body in [
        format!("const slow = false;\nif (slow) {{\n  {FLAT_ASSERT}\n}}"),
        format!("if (!process.env.NOPE) return;\n{FLAT_ASSERT}"),
    ] {
        assert_ne!(
            classification(FLAT, FLAT_OLD, FLAT_NEW, &body)?,
            "exposed",
            "{body}"
        );
    }
    Ok(())
}

#[test]
fn an_edit_on_a_line_that_starts_or_ends_inside_a_string_earns_no_credit() -> Result<(), String> {
    // Each pair of versions returns the same array, so no assertion can tell
    // them apart.
    let cases = [
        (
            "result.push(`p\n   q`); result.push(a);",
            r#"q`); result.push(a);"#,
            r#"q`); result.push(a.slice(0));"#,
            r#"expect(build("x")).toStrictEqual(["p\n   q", "x"]);"#,
        ),
        (
            "result.push(a); result.push(`p   \nq`);",
            "result.push(a); result.push(`p   ",
            "result.push(a.slice(0)); result.push(`p   ",
            r#"expect(build("x")).toStrictEqual(["x", "p   \nq"]);"#,
        ),
        (
            "result.push(\"p\\\n   q\"); result.push(a);",
            r#"q"); result.push(a);"#,
            r#"q"); result.push(a.slice(0));"#,
            r#"expect(build("x")).toStrictEqual(["p   q", "x"]);"#,
        ),
    ];
    for (statement, old, new, body) in cases {
        let source = FLAT.replace("result.push(a);", statement);
        for source in [source.replace('\n', "\r\n"), source] {
            assert_eq!(
                classification(&source, old, new, body)?,
                "weakly_exposed",
                "{source}"
            );
        }
    }
    Ok(())
}

#[test]
fn a_test_that_may_skip_itself_or_redefine_its_matcher_earns_no_credit() -> Result<(), String> {
    let run = |tests: &str| classification_of(FLAT, FLAT_OLD, FLAT_NEW, tests);
    let plain = format!("test('t', () => {{\n  {FLAT_ASSERT}\n}});\n");
    for kept in [
        plain.clone(),
        format!("describe('d', () => {{\n{plain}}});\n"),
        format!("beforeEach(() => {{}});\n{plain}"),
        format!("expect.assertions(1);\n{plain}"),
    ] {
        assert_eq!(run(&kept)?, "exposed", "{kept}");
    }
    for refused in [
        format!("test('t', ({{ skip }}) => {{\n  skip();\n  {FLAT_ASSERT}\n}});\n"),
        format!(
            "test('t', (context) => {{\n  const {{ skip }} = context;\n  skip();\n  {FLAT_ASSERT}\n}});\n"
        ),
        format!("beforeEach((ctx) => ctx.skip());\n{plain}"),
        format!("beforeEach((ctx) => ctx['sk' + 'ip']());\n{plain}"),
        format!("const e = expect;\ne.extend({{}});\n{plain}"),
        format!("const {{ extend }} = expect;\nextend({{}});\n{plain}"),
        format!("expect['ex' + 'tend']({{}});\n{plain}"),
        format!("process.exit(0);\n{plain}"),
        format!("import './setup';\n{plain}"),
        format!("test('o', () => {{\n  process.abort();\n}});\n{plain}"),
    ] {
        assert_ne!(run(&refused)?, "exposed", "{refused}");
    }
    Ok(())
}
