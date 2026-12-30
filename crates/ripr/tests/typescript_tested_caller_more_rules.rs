//! The step back for a tested caller, for the rules that read the changed
//! function's own assertions (#20317, #20319, #20322, #20323, #20427, #20429).
//!
//! `f(0)` is 0 for `n * 2` and for `n * 3`, but `g(5)`, which returns
//! `f(n) + 1`, is not. A rule that withdraws the credit of the first test reads
//! `static_unknown` when the second exists: neither a gap nor a credit. Every
//! case runs `ripr check`, the production path.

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

/// One edit of `src/m.ts`: `@@` in `source` stands for `old`, then `new`.
struct Edit {
    source: &'static str,
    old: &'static str,
    new: &'static str,
}

/// Files beside `src/m.ts` and `src/m.test.ts`.
type Files = &'static [(&'static str, &'static str)];

/// The one finding on the edited line when `src/m.test.ts` is `test`.
fn finding_of(edit: &Edit, test: &str, files: Files) -> Result<Value, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-tested-caller-more-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    let line = edit
        .source
        .lines()
        .position(|line| line.contains("@@"))
        .ok_or("the source has no edited line")?;
    let text = edit.source.lines().nth(line).ok_or("no edited line")?;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(root, "src/m.ts", &edit.source.replace("@@", edit.new))?;
    write_file(root, "src/m.test.ts", test)?;
    for (path, text) in files {
        write_file(root, path, text)?;
    }
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/src/m.ts b/src/m.ts\n--- a/src/m.ts\n+++ b/src/m.ts\n@@ -{at} +{at} @@\n-{}\n+{}\n",
            text.replace("@@", edit.old),
            text.replace("@@", edit.new),
            at = line + 1,
        ),
    )?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("run ripr: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "ripr check exited with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let report: Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("check output is not JSON ({error})"))?;
    // Fixture construction: one finding, on the edited line, related to the
    // test file.
    let Some([finding]) = report["findings"].as_array().map(Vec::as_slice) else {
        return Err(format!("expected one finding: {report}"));
    };
    if finding["probe"]["line"] != line + 1 || !finding.to_string().contains("src/m.test.ts") {
        return Err(format!("unexpected finding: {finding}"));
    }
    Ok(finding.clone())
}

/// Every named case reads `expected`, and its missing evidence holds `says`.
fn assert_reads(
    cases: &[(&str, &Edit, &str, Files)],
    expected: &str,
    says: &str,
) -> Result<(), String> {
    let misses: Vec<String> = cases
        .iter()
        .filter_map(|(name, edit, test, files)| {
            let finding = match finding_of(edit, test, files) {
                Ok(finding) => finding,
                Err(error) => return Some(format!("{name}: {error}")),
            };
            let class = finding["classification"].as_str().unwrap_or_default();
            let missing = finding["missing"].to_string();
            (class != expected || !missing.contains(says)).then(|| {
                format!("{name}: expected {expected} with `{says}`, got {class}: {missing}")
            })
        })
        .collect();
    if misses.is_empty() {
        Ok(())
    } else {
        Err(misses.join("\n"))
    }
}

/// A returned product: `f(0)` is 0 on both versions.
const DOUBLE: Edit = Edit {
    source: r#"export function f(n: number) {
  return @@;
}
"#,
    old: r#"n * 2"#,
    new: r#"n * 3"#,
};

/// `g` calls `f` from another file.
const CALLER: &str = r#"import { f } from "./m";
export function g(n: number) {
  return f(n) + 1;
}
"#;

/// A test that notices the edit through `g`.
const CALLER_TEST: &str = r#"import { expect, it } from "vitest";
import { g } from "./g";
it("g", () => {
  expect(g(5)).toBe(11);
});
"#;

/// One more accepted text.
const LISTED: Edit = Edit {
    source: r#"export function f(s: string) {
  return @@;
}
"#,
    old: r#"s === "a" || s === "b""#,
    new: r#"s === "a" || s === "b" || s === "c""#,
};

/// A default the tests apply.
const DEFAULT: Edit = Edit {
    source: r#"export function f(s: string, options: { upper?: boolean } = {}) {
  const upper = @@;
  return upper && s === "a" ? "A" : s;
}
"#,
    old: "options.upper ?? false",
    new: "options.upper ?? true",
};

/// No text the owner's own test writes shows the edit (#20427, #20429).
#[test]
fn an_input_that_hides_the_edit_steps_back_for_a_tested_caller() -> Result<(), String> {
    assert_reads(
        &[
            (
                "a text on neither list",
                &LISTED,
                r#"import { expect, it } from "vitest";
import { f } from "./m";
it("f", () => {
  expect(f("abc")).toBe(false);
});
"#,
                &[
                    (
                        "src/g.ts",
                        r#"import { f } from "./m";
export function g(s: string) {
  return f(s) ? 1 : 2;
}
"#,
                    ),
                    (
                        "src/g.test.ts",
                        r#"import { expect, it } from "vitest";
import { g } from "./g";
it("g", () => {
  expect(g("c")).toBe(2);
});
"#,
                    ),
                ],
            ),
            (
                "a default no digit shows",
                &DEFAULT,
                r#"import { expect, it } from "vitest";
import { f } from "./m";
it("f", () => {
  expect(f("1")).toBe("1");
});
"#,
                &[
                    (
                        "src/g.ts",
                        r#"import { f } from "./m";
export function g(s: string) {
  return f(s) + "!";
}
"#,
                    ),
                    (
                        "src/g.test.ts",
                        r#"import { expect, it } from "vitest";
import { g } from "./g";
it("g", () => {
  expect(g("a")).toBe("a!");
});
"#,
                    ),
                ],
            ),
        ],
        "static_unknown",
        "through its callers (`g`)",
    )
}

/// A rejected error whose message changes.
const REJECTED: Edit = Edit {
    source: r#"export async function f(): Promise<number> {
  throw new Error(@@);
}
"#,
    old: r#""bad""#,
    new: r#""worse""#,
};

/// The listed fields do not move with the edit (#20319), and a caller returns
/// the message that does.
#[test]
fn a_rejected_payload_steps_back_for_a_tested_caller() -> Result<(), String> {
    assert_reads(
        &[(
            "a payload without the message",
            &REJECTED,
            r#"import { expect, it } from "vitest";
import { f } from "./m";
it("rejects", async () => {
  await expect(f()).rejects.toMatchObject({ name: "Error" });
});
"#,
            &[
                (
                    "src/g.ts",
                    r#"import { f } from "./m";
export async function g() {
  try {
    return String(await f());
  } catch (error) {
    return (error as Error).message;
  }
}
"#,
                ),
                (
                    "src/g.test.ts",
                    r#"import { expect, it } from "vitest";
import { g } from "./g";
it("reports", async () => {
  expect(await g()).toBe("bad");
});
"#,
                ),
            ],
        )],
        "static_unknown",
        "through its callers (`g`)",
    )
}

/// A test that misses the edit, alone and beside one that
/// calls `f` where ripr does not judge it: the reading beside a tested caller
/// is the same, and no report blames a module mock (#22003).
#[test]
fn a_tested_caller_is_the_reason_the_report_gives() -> Result<(), String> {
    let zero = r#"import { expect, it } from "vitest";
import { f } from "./m";
it("f", () => {
  expect(f(0)).toBe(0);
});
"#;
    let unjudged = r#"import { expect, it } from "vitest";
import { f } from "./m";
it("f", () => {
  expect(f(0)).toBe(0);
});
it("throws", () => {
  if (f(5) !== 10) throw new Error("wrong");
});
"#;
    for test in [zero, unjudged] {
        let files: Files = &[("src/g.ts", CALLER), ("src/g.test.ts", CALLER_TEST)];
        let finding = finding_of(&DOUBLE, test, files)?;
        let class = finding["classification"].as_str().unwrap_or_default();
        let text = finding.to_string();
        if class != "static_unknown" || !text.contains("through its callers (`g`)") {
            return Err(format!("{class}: {text}"));
        }
        if text.contains("mock") {
            return Err(format!("no test mocks a module: {text}"));
        }
        // Without a test of `g` nothing else can notice the edit.
        let alone = finding_of(&DOUBLE, zero, &[("src/g.ts", CALLER)])?;
        if alone["classification"] != "weakly_exposed" {
            return Err(format!("no caller is tested: {alone}"));
        }
        // The owner's own test notices the edit.
        let seen = finding_of(
            &DOUBLE,
            &zero.replace("f(0)).toBe(0)", "f(5)).toBe(15)"),
            files,
        )?;
        if seen["classification"] != "exposed" {
            return Err(format!("the test of f sees the edit: {seen}"));
        }
    }
    Ok(())
}
