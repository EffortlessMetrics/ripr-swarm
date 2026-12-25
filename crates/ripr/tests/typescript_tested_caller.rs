//! An edit that the changed function's own test misses, while a test of one of
//! its callers may notice it (#21048).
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
        "ripr-ts-tested-caller-{}-{}",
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

/// The same edit with a caller in the same file.
const DOUBLE_WITH_CALLER: Edit = Edit {
    source: r#"export function f(n: number) {
  return @@;
}
export function g(n: number) {
  return f(n) + 1;
}
"#,
    old: r#"n * 2"#,
    new: r#"n * 3"#,
};

/// The returned array becomes a copy, which `toEqual` cannot tell.
const COPY: Edit = Edit {
    source: r#"export function list(items: string[]) {
  return @@;
}
"#,
    old: r#"items"#,
    new: r#"[...items]"#,
};

/// `g` calls `f` from another file.
const CALLER: &str = r#"import { f } from "./m";
export function g(n: number) {
  return f(n) + 1;
}
"#;

/// The only test that calls `f` itself.
const BLIND: &str = r#"import { expect, it } from "vitest";
import { f } from "./m";
it("f", () => {
  expect(f(0)).toBe(0);
});
"#;

/// A test that notices the edit through `g`.
const CALLER_TEST: &str = r#"import { expect, it } from "vitest";
import { g } from "./g";
it("g", () => {
  expect(g(5)).toBe(11);
});
"#;

/// Both tests in one file.
const BOTH_TESTS: &str = r#"import { expect, it } from "vitest";
import { f } from "./m";
import { g } from "./g";
it("f", () => {
  expect(f(0)).toBe(0);
});
it("g", () => {
  expect(g(5)).toBe(11);
});
"#;

/// The owner's own test misses the edit, and a test of its caller may not.
#[test]
fn a_tested_caller_makes_a_blind_direct_test_unknown() -> Result<(), String> {
    assert_reads(
        &[
            (
                "a caller in another file with its own test",
                &DOUBLE,
                BLIND,
                &[("src/g.ts", CALLER), ("src/g.test.ts", CALLER_TEST)],
            ),
            (
                "both tests in one file",
                &DOUBLE,
                BOTH_TESTS,
                &[("src/g.ts", CALLER)],
            ),
            (
                "a caller in the owner's file",
                &DOUBLE_WITH_CALLER,
                BLIND,
                &[(
                    "src/g.test.ts",
                    r#"import { expect, it } from "vitest";
import { g } from "./m";
it("g", () => {
  expect(g(5)).toBe(11);
});
"#,
                )],
            ),
            (
                "names behind a barrel",
                &DOUBLE,
                r#"import { expect, it } from "vitest";
import { f } from "./index";
it("f", () => {
  expect(f(0)).toBe(0);
});
"#,
                &[
                    ("src/g.ts", CALLER),
                    (
                        "src/index.ts",
                        r#"export * from "./m";
export * from "./g";
"#,
                    ),
                    (
                        "src/g.test.ts",
                        r#"import { expect, it } from "vitest";
import { g } from "./index";
it("g", () => {
  expect(g(5)).toBe(11);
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

/// The same for a rule that withdraws credit the ladder gave: a copied array.
#[test]
fn a_rule_after_the_ladder_steps_back_for_a_tested_caller() -> Result<(), String> {
    assert_reads(
        &[(
            "a caller that compares by identity",
            &COPY,
            r#"import { expect, it } from "vitest";
import { list } from "./m";
it("lists", () => {
  expect(list(["a"])).toEqual(["a"]);
});
"#,
            &[
                (
                    "src/same.ts",
                    r#"import { list } from "./m";
export function same(items: string[]) {
  return list(items) === items;
}
"#,
                ),
                (
                    "src/same.test.ts",
                    r#"import { expect, it } from "vitest";
import { same } from "./same";
it("keeps the array", () => {
  expect(same(["a"])).toBe(true);
});
"#,
                ),
            ],
        )],
        "static_unknown",
        "through its callers (`same`)",
    )
}

/// No test asserts through a caller, so the finding still names the gap.
#[test]
fn without_a_tested_caller_the_gap_stays() -> Result<(), String> {
    assert_reads(
        &[
            ("no caller", &DOUBLE, BLIND, &[]),
            (
                "a caller no test calls",
                &DOUBLE,
                BLIND,
                &[("src/g.ts", CALLER)],
            ),
            (
                "a caller test without an assertion",
                &DOUBLE,
                BLIND,
                &[
                    ("src/g.ts", CALLER),
                    (
                        "src/g.test.ts",
                        r#"import { it } from "vitest";
import { g } from "./g";
it("g", () => {
  g(5);
});
"#,
                    ),
                ],
            ),
            (
                "a caller test whose assertion names nothing",
                &DOUBLE,
                BLIND,
                &[
                    ("src/g.ts", CALLER),
                    (
                        "src/g.test.ts",
                        r#"import { expect, it } from "vitest";
import { g } from "./g";
it("g", () => {
  g(5);
  expect(1 + 1).toBe(2);
});
"#,
                    ),
                ],
            ),
            (
                "a caller test that replaces the owner's module",
                &DOUBLE,
                BLIND,
                &[
                    ("src/g.ts", CALLER),
                    (
                        "src/g.test.ts",
                        r#"import { expect, it, vi } from "vitest";
import { g } from "./g";
vi.mock("./m", () => ({ f: () => 1 }));
it("g", () => {
  expect(g(5)).toBe(2);
});
"#,
                    ),
                ],
            ),
            (
                "a copied array without a caller",
                &COPY,
                r#"import { expect, it } from "vitest";
import { list } from "./m";
it("lists", () => {
  expect(list(["a"])).toEqual(["a"]);
});
"#,
                &[],
            ),
        ],
        "weakly_exposed",
        "",
    )
}

/// The guard gives no credit and takes none.
#[test]
fn a_direct_test_that_notices_keeps_its_credit() -> Result<(), String> {
    assert_reads(
        &[(
            "a direct test at an input that differs",
            &DOUBLE,
            r#"import { expect, it } from "vitest";
import { f } from "./m";
it("f", () => {
  expect(f(2)).toBe(4);
});
"#,
            &[("src/g.ts", CALLER), ("src/g.test.ts", CALLER_TEST)],
        )],
        "exposed",
        "",
    )
}

/// A caller's test can read the edit through the state the caller leaves.
#[test]
fn a_caller_test_that_reads_state_makes_the_gap_unknown() -> Result<(), String> {
    assert_reads(
        &[(
            "a total the caller adds to",
            &DOUBLE,
            BLIND,
            &[
                (
                    "src/g.ts",
                    r#"import { f } from "./m";
export const totals = { sum: 0 };
export function g(n: number): void {
  totals.sum = f(n) + 1;
}
"#,
                ),
                (
                    "src/g.test.ts",
                    r#"import { expect, it } from "vitest";
import { g, totals } from "./g";
it("g", () => {
  g(5);
  expect(totals.sum).toBe(11);
});
"#,
                ),
            ],
        )],
        "static_unknown",
        "through its callers (`g`)",
    )
}

/// A returned comparison replaced by the literal that the assertion expects.
const PINNED: Edit = Edit {
    source: r#"export function f(n: number): boolean {
  return @@;
}
"#,
    old: "n > 0",
    new: "true",
};

const PINNED_TEST: &str = r#"import { expect, it } from "vitest";
import { f } from "./m";
it("f", () => {
  expect(f(5)).toBe(true);
});
"#;

const PINNED_CALLER: &str = r#"import { f } from "./m";
export function g(n: number): string {
  return f(n) ? "up" : "down";
}
"#;

const PINNED_CALLER_TEST: &str = r#"import { expect, it } from "vitest";
import { g } from "./g";
it("g", () => {
  expect(g(-1)).toBe("down");
});
"#;

/// The reading of a returned literal that every assertion expects (#18936)
/// comes first, and a tested caller makes it unknown.
#[test]
fn an_expected_literal_steps_back_for_a_tested_caller() -> Result<(), String> {
    assert_reads(
        &[(
            "a caller tested at an input that differs",
            &PINNED,
            PINNED_TEST,
            &[
                ("src/g.ts", PINNED_CALLER),
                ("src/g.test.ts", PINNED_CALLER_TEST),
            ],
        )],
        "static_unknown",
        "through its callers (`g`)",
    )?;
    assert_reads(
        &[(
            "no tested caller",
            &PINNED,
            PINNED_TEST,
            &[("src/g.ts", PINNED_CALLER)],
        )],
        "weakly_exposed",
        "",
    )
}

/// A greeting's text, written as a constant or as a function's result, and the
/// function that uses it.
const GREETING: Edit = Edit {
    source: r#"export const GREETING = @@;
export function greet(name: string): string {
  return `${GREETING}, ${name}`;
}
"#,
    old: "'hello'",
    new: "'hi'",
};

const GREETING_CALL: Edit = Edit {
    source: r#"export function greeting(): string {
  return @@;
}
export function greet(name: string): string {
  return `${greeting()}, ${name}`;
}
"#,
    old: "'hello'",
    new: "'hi'",
};

/// A constant has readers and no callers: a test that already expects its new
/// value keeps the gap and the remedy that names the value.
#[test]
fn a_pinned_constant_keeps_its_gap_beside_a_tested_reader() -> Result<(), String> {
    assert_reads(
        &[(
            "a constant and a tested reader",
            &GREETING,
            r#"import { expect, it } from "vitest";
import { GREETING, greet } from "./m";
it("reads", () => {
  expect(GREETING).toBe("hi");
  expect(greet("bob")).toContain("bob");
});
"#,
            &[],
        )],
        "weakly_exposed",
        "pin the previous value",
    )?;
    assert_reads(
        &[(
            "a function that returns the text and a tested caller",
            &GREETING_CALL,
            r#"import { expect, it } from "vitest";
import { greeting, greet } from "./m";
it("reads", () => {
  expect(greeting()).toBe("hi");
});
it("greets", () => {
  expect(greet("bob")).toContain("bob");
});
"#,
            &[],
        )],
        "static_unknown",
        "through its callers (`greet`)",
    )
}

/// `Math.round` hides the edit from the owner's own test (#20317).
#[test]
fn a_projected_read_steps_back_for_a_tested_caller() -> Result<(), String> {
    assert_reads(
        &[(
            "a rounded result",
            &DOUBLE,
            r#"import { expect, it } from "vitest";
import { f } from "./m";
it("f", () => {
  expect(Math.round(f(0.1))).toBeLessThan(2);
  expect(Math.min(f(5), 3)).toBe(3);
});
"#,
            &[("src/g.ts", CALLER), ("src/g.test.ts", CALLER_TEST)],
        )],
        "static_unknown",
        "through its callers (`g`)",
    )
}

/// One more accepted text.
const LISTED: Edit = Edit {
    source: r#"export function f(s: string) {
  return @@;
}
"#,
    old: r#"["a", "b"].includes(s)"#,
    new: r#"["a", "b", "c"].includes(s)"#,
};

/// A default the tests apply.
const DEFAULT: Edit = Edit {
    source: r#"export function f(s: string, options: { upper?: boolean } = {}) {
  const upper = @@;
  return upper ? s.toUpperCase() : s;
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

/// An assertion that a binding makes weak (#20322) hides the edit too.
#[test]
fn an_assertion_read_weak_steps_back_for_a_tested_caller() -> Result<(), String> {
    assert_reads(
        &[(
            "a result compared with itself",
            &DOUBLE,
            r#"import { expect, it } from "vitest";
import { f } from "./m";
it("f", () => {
  const first = f(5);
  expect(f(5)).toBe(first);
});
"#,
            &[("src/g.ts", CALLER), ("src/g.test.ts", CALLER_TEST)],
        )],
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
