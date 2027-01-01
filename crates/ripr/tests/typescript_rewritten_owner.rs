//! One of several changed lines of a function, beside a test that compares
//! the function's whole result (#21212).
//!
//! ripr reads the line alone and cannot tie it to the assertion. That is no
//! evidence of a gap, so the line reads `infection_unknown` and names the
//! test. It stays `weakly_exposed` where the finding knows something concrete.
//! Every case runs `ripr check`, the production path.

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

struct Workspace(PathBuf);

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn write_file(root: &Path, relative: &str, contents: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    }
    std::fs::write(&path, contents).map_err(|error| format!("write {}: {error}", path.display()))
}

/// The finding on the new line that starts with `at`, after `old` became
/// `new` in `src/runs.ts`.
fn finding(old: &str, new: &str, assertion: &str, at: &str) -> Result<Value, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-rewritten-owner-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(root, "src/runs.ts", new)?;
    write_file(
        root,
        "tests/runs.test.ts",
        &format!(
            "import {{ expect, test }} from 'vitest';\nimport {{ runs }} from '../src/runs';\n\ntest('collapses runs', () => {{\n  {assertion}\n}});\n"
        ),
    )?;
    let (old, new): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    let same_start = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let same_end = old[same_start..]
        .iter()
        .rev()
        .zip(new[same_start..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let mut diff = format!(
        "diff --git a/src/runs.ts b/src/runs.ts\n--- a/src/runs.ts\n+++ b/src/runs.ts\n@@ -1,{} +1,{} @@\n",
        old.len(),
        new.len()
    );
    let mut push = |mark: char, lines: &[&str]| {
        for line in lines {
            diff.push_str(&format!("{mark}{line}\n"));
        }
    };
    push(' ', &old[..same_start]);
    push('-', &old[same_start..old.len() - same_end]);
    push('+', &new[same_start..new.len() - same_end]);
    push(' ', &old[old.len() - same_end..]);
    write_file(root, "change.diff", &diff)?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("run ripr: {error}"))?;
    let report: Value = serde_json::from_slice(&output.stdout).map_err(|error| {
        format!(
            "check output is not JSON ({error}): {}",
            String::from_utf8_lossy(&output.stderr)
        )
    })?;
    let line = new
        .iter()
        .position(|text| text.trim_start().starts_with(at))
        .ok_or_else(|| format!("no line starts with `{at}`"))?
        + 1;
    report["findings"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|finding| {
            finding["probe"]["line"].as_u64() == Some(line as u64)
                && !finding["source_currentness"]
                    .to_string()
                    .contains("base_deleted")
        })
        .cloned()
        .ok_or_else(|| format!("no finding on line {line} (`{at}`)"))
}

fn class_of(old: &str, new: &str, assertion: &str, at: &str) -> Result<String, String> {
    finding(old, new, assertion, at)?["classification"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("no class for `{at}`"))
}

const OLD: &str = "export function runs(values: number[], limit: number): number[] {
  return values.slice(0, limit);
}
";
const NEW: &str = "export function runs(values: number[], limit: number): number[] {
  const kept: number[] = [];
  let last = -1;
  for (const value of values) {
    if (last === kept.length) {
      continue;
    }
    if (Object.is(value, last)) {
      continue;
    }
    if (limit > 8) {
      break;
    }
    if (Number.isNaN(value)) {
      throw new TypeError('not a number');
    }
    kept.push(value);
    last = value;
  }
  return kept;
}
";
const WHOLE: &str = "expect(runs([1, 1, 2], 5)).toEqual([1, 2]);";

#[test]
fn a_line_ripr_cannot_read_beside_a_whole_result_check_is_unknown() -> Result<(), String> {
    for at in ["if (last ===", "if (Object.is", "let last"] {
        let finding = finding(OLD, NEW, WHOLE, at)?;
        if finding["classification"] != "infection_unknown" {
            return Err(format!("`{at}` reads {}", finding["classification"]));
        }
        let missing = finding["missing"].to_string();
        if !missing.contains("`collapses runs` (tests/runs.test.ts:5)") {
            return Err(format!("`{at}` does not name the test: {missing}"));
        }
    }
    Ok(())
}

#[test]
fn a_concrete_gap_stays_a_gap() -> Result<(), String> {
    let mut misses = Vec::new();
    for (label, assertion, at) in [
        // The missing input can be written down: `limit` at 8.
        ("parameter boundary", WHOLE, "if (limit >"),
        // No test that compares a result has entered this arm.
        ("throwing arm", WHOLE, "if (Number.isNaN"),
        // The length alone does not hold the whole result.
        (
            "partial check",
            "expect(runs([1, 1, 2], 5).length).toBe(2);",
            "if (last ===",
        ),
        (
            "membership check",
            "expect(runs([1, 1, 2], 5)).toContain(2);",
            "if (last ===",
        ),
        // An empty input never enters the loop.
        (
            "empty input",
            "expect(runs([], 5)).toEqual([]);",
            "if (last ===",
        ),
    ] {
        let class = class_of(OLD, NEW, assertion, at)?;
        if class != "weakly_exposed" {
            misses.push(format!("{label}: {class}"));
        }
    }
    // One changed line: the change-specific rules have read both versions.
    let one_line = NEW.replace("Object.is(value, last)", "Object.is(last, value)");
    let class = class_of(&one_line, NEW, WHOLE, "if (Object.is")?;
    if class != "weakly_exposed" {
        misses.push(format!("one changed line: {class}"));
    }
    if misses.is_empty() {
        Ok(())
    } else {
        Err(misses.join("; "))
    }
}

/// The review's cases: no test runs the new branch, so its lines are gaps.
#[test]
fn a_new_branch_no_test_enters_stays_a_gap() -> Result<(), String> {
    let old = "export function runs(x: number): string {
  let r = 'few';
  return r;
}
";
    let mut misses = Vec::new();
    for (body, at) in [
        (
            "const big = x > 100;\n  if (big) {\n    r = 'huge';\n  }",
            &["const big", "if (big)"][..],
        ),
        (
            "const big = x > 100;\n  if (big) return 'huge';",
            &["const big", "if (big)"],
        ),
        (
            "const size = x;\n  if (size > 100) {\n    r = 'huge';\n  }",
            &["if (size"],
        ),
        (
            "const big = check(x);\n  if (big) {\n    log(big);\n    throw new Error('big');\n  }",
            &["if (big)"],
        ),
        (
            "const big = check(x);\n  if (big)\n  {\n    throw new Error('big');\n  }",
            &["if (big)"],
        ),
        (
            "switch (Number(x)) {\n    case 7:\n      r = 'seven';\n      break;\n  }",
            &["case 7"],
        ),
        // The condition runs in every test, so ripr cannot tell about it. The
        // statements behind it run only when it holds.
        (
            "if (isHuge(x)) {\n    log(x);\n  } else if (isBig(x)) {\n    note(x);\n  }",
            &["log(x)", "note(x)"],
        ),
        (
            "if (isHuge(x))\n    log(x);\n  else\n    note(x);",
            &["log(x)", "note(x)"],
        ),
        (
            "for (const one of split(x)) {\n    if (isBig(one)) {\n      log(one);\n    }\n  }",
            &["log(one)"],
        ),
        (
            "switch (kindOf(x)) {\n    case 'few':\n      log(x);\n      break;\n  }",
            &["log(x)"],
        ),
    ] {
        let new = format!(
            "export function runs(x: number): string {{\n  let r = 'few';\n  {body}\n  return r;\n}}\n"
        );
        for at in at {
            let class = class_of(old, &new, "expect(runs(1)).toBe('few');", at)?;
            if class != "weakly_exposed" {
                misses.push(format!("`{at}` in `{body}`: {class}"));
            }
        }
    }
    if misses.is_empty() {
        Ok(())
    } else {
        Err(misses.join("\n"))
    }
}

/// A condition on a parameter names the input a test would have to give.
#[test]
fn a_condition_on_a_parameter_names_its_input() -> Result<(), String> {
    let old = "export function runs(x: string, raw?: boolean, options: any = {}): string {
  let r = 'few';
  return r;
}
";
    let mut misses = Vec::new();
    for (body, expected) in [
        ("if (raw) {", "weakly_exposed"),
        ("if (!raw) {", "weakly_exposed"),
        ("if (isBig(x) && raw) {", "weakly_exposed"),
        ("if (options.deep?.raw) {", "weakly_exposed"),
        ("if (x.startsWith('data:')) {", "weakly_exposed"),
        ("if (!options.kind.includes(\"x\")) {", "weakly_exposed"),
        (
            "const isData = x.endsWith('=');\n  if (isData) {",
            "weakly_exposed",
        ),
        // The input is not in the condition.
        ("if (isBig(x)) {", "infection_unknown"),
        ("if (r) {", "infection_unknown"),
        ("if (r.startsWith('data:')) {", "infection_unknown"),
        ("if (x.startsWith(prefixOf(r))) {", "infection_unknown"),
    ] {
        let new = format!(
            "export function runs(x: string, raw?: boolean, options: any = {{}}): string {{\n  let r = 'few';\n  {body}\n    r = 'huge';\n  }}\n  return r;\n}}\n"
        );
        let class = class_of(old, &new, "expect(runs('a')).toBe('few');", "if (")?;
        if class != expected {
            misses.push(format!("`{body}`: {class}"));
        }
    }
    if misses.is_empty() {
        Ok(())
    } else {
        Err(misses.join("\n"))
    }
}

/// Other ways for a test to pass without running the changed line.
#[test]
fn a_line_the_test_may_skip_stays_a_gap() -> Result<(), String> {
    let old = "export function runs(xs: number[]): string {
  return 'few';
}
";
    let mut misses = Vec::new();
    for (body, at, assertion, expected) in [
        // The test may leave through the `return` of the same text.
        (
            "if (isSmall(xs)) return 'few';\n  const most = Math.max(...xs);\n  return named(most);",
            "const most",
            "expect(runs([1])).toBe('few');",
            "weakly_exposed",
        ),
        (
            "if (isSmall(xs)) return 'none';\n  const most = Math.max(...xs);\n  return named(most);",
            "const most",
            "expect(runs([1])).toBe('few');",
            "infection_unknown",
        ),
        // The `return` leaves the callback, not the function.
        (
            "const names = xs.map((x) => {\n    return 'few';\n  });\n  const most = Math.max(...xs);\n  return named(most, names);",
            "const most",
            "expect(runs([1])).toBe('few');",
            "infection_unknown",
        ),
        // The condition runs, its arm on the same line need not.
        (
            "let name = 'few';\n  if (isBig(xs)) name = 'huge';\n  return name;",
            "if (isBig",
            "expect(runs([1])).toBe('few');",
            "weakly_exposed",
        ),
        // Nothing to loop over: the start value is the result.
        (
            "let name = 'few';\n  for (const x of xs) {\n    if (isBig(x)) {\n      name = 'huge';\n    }\n  }\n  return name;",
            "if (isBig",
            "expect(runs([])).toBe('few');",
            "weakly_exposed",
        ),
        (
            "let name = 'few';\n  for (const x of xs) {\n    if (isBig(x)) {\n      name = 'huge';\n    }\n  }\n  return name;",
            "if (isBig",
            "expect(runs([1])).toBe('few');",
            "infection_unknown",
        ),
    ] {
        let new = format!("export function runs(xs: number[]): string {{\n  {body}\n}}\n");
        let class = class_of(old, &new, assertion, at)?;
        if class != expected {
            misses.push(format!("`{at}` in `{body}` beside `{assertion}`: {class}"));
        }
    }
    if misses.is_empty() {
        Ok(())
    } else {
        Err(misses.join("\n"))
    }
}

/// `true` and `null` tell too little about the lines that led to them.
#[test]
fn a_result_of_one_plain_value_does_not_make_a_line_unknown() -> Result<(), String> {
    let old = "export function runs(values: number[]): boolean {
  return values.length > 1;
}
";
    let new = "export function runs(values: number[]): boolean {
  let last = -1;
  for (const value of values) {
    last = Math.max(last, value);
  }
  return hasRun(last, values);
}
";
    let class = class_of(old, new, "expect(runs([1, 1])).toBe(true);", "let last")?;
    if class != "weakly_exposed" {
        return Err(format!("`toBe(true)`: {class}"));
    }
    let class = class_of(old, new, "expect(runs([1, 1])).toBe(7);", "let last")?;
    if class != "infection_unknown" {
        return Err(format!("`toBe(7)`: {class}"));
    }
    Ok(())
}

/// A signature spread over several lines beside one edited line of the body.
#[test]
fn a_reflowed_signature_does_not_rewrite_the_function() -> Result<(), String> {
    let old = "export function runs(values: number[], limit: number): number[] {
  const last = values.length;
  return values.slice(0, limit);
}
";
    let new = "export function runs(
  values: number[],
  limit: number,
): number[] {
  const last = Math.min(values.length, 9);
  return values.slice(0, limit);
}
";
    let assertion = "expect(runs([1, 1, 2], 5)).toEqual([1, 1, 2]);";
    let class = class_of(old, new, assertion, "const last")?;
    if class == "weakly_exposed" {
        Ok(())
    } else {
        Err(format!("`const last` reads {class}"))
    }
}

#[test]
fn a_new_case_label_is_unknown_only_when_a_test_names_it() -> Result<(), String> {
    let old = "export function runs(kind: string): number {
  switch (kind) {
    default:
      return 0;
  }
}
";
    let new = "export function runs(kind: string): number {
  switch (kind) {
    case 'iso_time':
    case 'iso_date':
      return Number(1);
    default:
      return 0;
  }
}
";
    let assertion = "expect(runs(isoTime())).toBe(1);";
    let named = class_of(old, new, assertion, "case 'iso_time'")?;
    let unnamed = class_of(old, new, assertion, "case 'iso_date'")?;
    if (named.as_str(), unnamed.as_str()) == ("infection_unknown", "weakly_exposed") {
        Ok(())
    } else {
        Err(format!("named {named}, not named {unnamed}"))
    }
}

/// A list no test fills never enters the loop, whichever way its header is
/// written, so a line of its body is a gap. A filled one runs the line.
#[test]
fn an_empty_list_enters_no_kind_of_loop() -> Result<(), String> {
    let mut misses = Vec::new();
    for header in [
        "for (const value of values) {",
        "for (let i = 0; i < values.length; i++) {\n    const value = values[i];",
        "for (let i = 0, of = () => { log(i); return values[i]; }; i < values.length; i++) {\n    const value = of();",
        "for (const { value } of values.map((value) => ({ value }))) {",
        "for (const value of values.filter((one) => { return one > 0; })) {",
    ] {
        let new = NEW.replace("for (const value of values) {", header);
        for (assertion, expected) in [
            ("expect(runs([], 5)).toEqual([]);", "weakly_exposed"),
            (WHOLE, "infection_unknown"),
        ] {
            let class = class_of(OLD, &new, assertion, "if (last ===")?;
            if class != expected {
                misses.push(format!("{header}: {assertion}: {class}"));
            }
        }
    }
    if misses.is_empty() {
        Ok(())
    } else {
        Err(misses.join("; "))
    }
}
