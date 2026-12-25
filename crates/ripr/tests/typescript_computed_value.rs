//! An exact assertion that passes on one version of the changed function and
//! fails on the other (#21049).
//!
//! The changed line reads a value the function computes itself
//! (`const text = value.trim();`), so no argument of the test's call stands
//! next to it. ripr runs both versions on the test's literal inputs. Every row
//! was also run with Vitest on both versions: each credited row passes on
//! exactly one of them. Every case runs `ripr check`, the production path.

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "typescript_computed_value/classes.rs"]
mod classes;
#[path = "typescript_computed_value/tables.rs"]
mod tables;
#[path = "typescript_computed_value/throws.rs"]
mod throws;

struct Workspace(PathBuf);

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// One edit of `src/m.ts` and its test: `@@` in `source` stands for `old`,
/// then `new`.
struct Row {
    name: &'static str,
    source: &'static str,
    old: &'static str,
    new: &'static str,
    test: &'static str,
}

fn write_file(root: &Path, relative: &str, contents: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    }
    std::fs::write(&path, contents).map_err(|error| format!("write {}: {error}", path.display()))
}

/// The one finding on the edited line.
fn finding(row: &Row) -> Result<Value, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-computed-value-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    let (at, text) = row
        .source
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains("@@"))
        .ok_or("the source has no edited line")?;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(root, "src/m.ts", &row.source.replace("@@", row.new))?;
    write_file(
        root,
        "src/h.ts",
        "export const g = (s: string) => s.trim();\n",
    )?;
    write_file(
        root,
        "src/other.ts",
        "export const f = (s: string) => (s ? \"short\" : \"\");\nexport class A {\n  constructor(public n: number) {}\n  can(k: number): boolean {\n    return this.n >= k;\n  }\n}\n",
    )?;
    write_file(
        root,
        "src/patch.ts",
        "String.prototype.trim = () => \"ab\";\n",
    )?;
    write_file(root, "src/m.css", "")?;
    write_file(root, "src/m.test.ts", row.test)?;
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/src/m.ts b/src/m.ts\n--- a/src/m.ts\n+++ b/src/m.ts\n@@ -{at} +{at} @@\n-{}\n+{}\n",
            text.replace("@@", row.old),
            text.replace("@@", row.new),
            at = at + 1,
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
    let Some([finding]) = report["findings"].as_array().map(Vec::as_slice) else {
        return Err(format!("expected one finding: {report}"));
    };
    if finding["probe"]["line"] != at + 1 {
        return Err(format!("unexpected finding: {finding}"));
    }
    Ok(finding.clone())
}

/// The rows whose class is `exposed` when it should not be, or the reverse.
fn misread(rows: &[Row], credited: bool) -> Vec<String> {
    rows.iter()
        .filter_map(|row| match finding(row) {
            Ok(finding) if (finding["classification"] == "exposed") == credited => None,
            Ok(finding) => Some(format!("{}: {}", row.name, finding["classification"])),
            Err(error) => Some(format!("{}: {error}", row.name)),
        })
        .collect()
}

const CREDITED: &[Row] = &[
    Row {
        name: "trim boundary pinned old",
        source: r#"export function f(value: string): string {
  const text = value.trim();
  if (@@) {
    return "short";
  }
  return text;
}
"#,
        old: r#"text.length <= 3"#,
        new: r#"text.length < 3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f(" abc ")).toBe("short");
});
"#,
    },
    Row {
        name: "trim boundary pinned new",
        source: r#"export function f(value: string): string {
  const text = value.trim();
  if (@@) {
    return "short";
  }
  return text;
}
"#,
        old: r#"text.length <= 3"#,
        new: r#"text.length < 3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f(" abc ")).toBe("abc");
});
"#,
    },
    Row {
        name: "ternary local object",
        source: r#"export function f(p: { dir?: string; name?: string; ext?: string }): string {
  const ext = @@;
  const base = (p.name || "") + ext;
  return p.dir ? p.dir + "/" + base : base;
}
"#,
        old: r#"p.ext ? "." + p.ext : """#,
        new: r#"p.ext || """#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f({ name: "a", ext: "b" })).toBe("a.b");
});
"#,
    },
    Row {
        name: "indexOf local",
        source: r##"export function f(input: string): string {
  const at = input.indexOf("#");
  const path = @@ ? input.slice(0, at) : input;
  return path.endsWith("/") ? path.slice(0, -1) : path;
}
"##,
        old: r#"at !== -1"#,
        new: r#"at > 0"#,
        test: r##"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f("#/a/")).toBe("");
});
"##,
    },
    Row {
        name: "flag local",
        source: r#"export function f(n: number, limit: number): number {
  const scaled = n * 2;
  const over = @@;
  return over ? scaled - limit : 0;
}
"#,
        old: r#"scaled > limit"#,
        new: r#"scaled >= limit + 2"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f(3, 5)).toBe(1);
});
"#,
    },
    Row {
        name: "local holds result",
        source: r#"export function f(value: string): string {
  const text = value.trim();
  if (@@) {
    return "short";
  }
  return text;
}
"#,
        old: r#"text.length <= 3"#,
        new: r#"text.length < 3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  const got = f(" abc ");
  expect(got).toBe("short");
});
"#,
    },
    Row {
        name: "nested describe",
        source: r#"export function f(value: string): string {
  const text = value.trim();
  if (@@) {
    return "short";
  }
  return text;
}
"#,
        old: r#"text.length <= 3"#,
        new: r#"text.length < 3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
describe("a", () => {
  describe("b", () => {
    it("c", () => {
      expect(f(" abc ")).toBe("short");
    });
  });
});
"#,
    },
    Row {
        name: "each table hit",
        source: r#"export function f(value: string): string {
  const text = value.trim();
  if (@@) {
    return "short";
  }
  return text;
}
"#,
        old: r#"text.length <= 3"#,
        new: r#"text.length < 3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test.each([[" abcd ", "abcd"], [" abc ", "short"]])("%s", (value, wanted) => {
  expect(f(value)).toBe(wanted);
});
"#,
    },
    Row {
        name: "object result",
        source: r#"export function f(n: number) {
  const half = n / 2;
  const kind = @@;
  return { half, kind };
}
"#,
        old: r#"half > 2 ? "big" : "small""#,
        new: r#"half >= 2 ? "big" : "small""#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f(4)).toEqual({ half: 2, kind: "small" });
});
"#,
    },
    Row {
        name: "async owner",
        source: r#"export async function f(value: string): Promise<string> {
  const text = value.trim();
  return @@ ? "short" : text;
}
"#,
        old: r#"text.length <= 3"#,
        new: r#"text.length < 3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", async () => {
  expect(await f(" abc ")).toBe("short");
});
"#,
    },
    Row {
        name: "namespace import",
        source: r#"export function f(value: string): string {
  const text = value.trim();
  if (@@) {
    return "short";
  }
  return text;
}
"#,
        old: r#"text.length <= 3"#,
        new: r#"text.length < 3"#,
        test: r#"import { expect, test } from "vitest";
import * as m from "./m";
test("case", () => {
  expect(m.f(" abc ")).toBe("short");
});
"#,
    },
    Row {
        name: "renamed import",
        source: r#"export function f(value: string): string {
  const text = value.trim();
  if (@@) {
    return "short";
  }
  return text;
}
"#,
        old: r#"text.length <= 3"#,
        new: r#"text.length < 3"#,
        test: r#"import { expect, test } from "vitest";
import { f as g } from "./m";
test("case", () => {
  expect(g(" abc ")).toBe("short");
});
"#,
    },
    Row {
        name: "node assert",
        source: r#"export function f(value: string): string {
  const text = value.trim();
  if (@@) {
    return "short";
  }
  return text;
}
"#,
        old: r#"text.length <= 3"#,
        new: r#"text.length < 3"#,
        test: r#"import assert from "node:assert/strict";
import { test } from "vitest";
import { f } from "./m";
test("case", () => {
  assert.equal(f(" abc "), "short");
});
"#,
    },
    Row {
        name: "one-expression callback",
        source: r#"export function f(value: string): string {
  const text = value.trim();
  if (@@) {
    return "short";
  }
  return text;
}
"#,
        old: r#"text.length <= 3"#,
        new: r#"text.length < 3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => expect(f(" abc ")).toBe("short"));
"#,
    },
    Row {
        name: "timeout option",
        source: r#"export function f(value: string): string {
  const text = value.trim();
  if (@@) {
    return "short";
  }
  return text;
}
"#,
        old: r#"text.length <= 3"#,
        new: r#"text.length < 3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", { timeout: 500 }, () => {
  expect(f(" abc ")).toBe("short");
});
"#,
    },
    Row {
        name: "title in a constant",
        source: r#"export function f(value: string): string {
  const text = value.trim();
  if (@@) {
    return "short";
  }
  return text;
}
"#,
        old: r#"text.length <= 3"#,
        new: r#"text.length < 3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
const title = "case";
test(title, () => {
  expect(f(" abc ")).toBe("short");
});
"#,
    },
    Row {
        name: "undefined expected",
        source: r#"export function f(value: string): string | undefined {
  const text = value.trim();
  if (@@) {
    return undefined;
  }
  return text;
}
"#,
        old: r#"text.length <= 3"#,
        new: r#"text.length < 3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f(" abc ")).toBe(undefined);
});
"#,
    },
    Row {
        name: "module loads a style sheet",
        source: r#"import "./m.css";
export function f(value: string): string {
  const text = value.trim();
  if (@@) {
    return "short";
  }
  return text;
}
"#,
        old: r#"text.length <= 3"#,
        new: r#"text.length < 3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f(" abc ")).toBe("short");
});
"#,
    },
    Row {
        name: "test loads a package",
        source: r#"export function f(value: string): string {
  const text = value.trim();
  if (@@) {
    return "short";
  }
  return text;
}
"#,
        old: r#"text.length <= 3"#,
        new: r#"text.length < 3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import "vitest";
import { f } from "./m";
test("case", () => {
  expect(f(" abc ")).toBe("short");
});
"#,
    },
];

const KEPT: &[Row] = &[
    Row {
        name: "trim off boundary",
        source: r#"export function f(value: string): string {
  const text = value.trim();
  if (@@) {
    return "short";
  }
  return text;
}
"#,
        old: r#"text.length <= 3"#,
        new: r#"text.length < 3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f(" abcd ")).toBe("abcd");
});
"#,
    },
    Row {
        name: "trim wrong pin",
        source: r#"export function f(value: string): string {
  const text = value.trim();
  if (@@) {
    return "short";
  }
  return text;
}
"#,
        old: r#"text.length <= 3"#,
        new: r#"text.length < 3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f(" abc ")).toBe("other");
});
"#,
    },
    Row {
        name: "ternary other arm",
        source: r#"export function f(p: { dir?: string; name?: string; ext?: string }): string {
  const ext = @@;
  const base = (p.name || "") + ext;
  return p.dir ? p.dir + "/" + base : base;
}
"#,
        old: r#"p.ext ? "." + p.ext : """#,
        new: r#"p.ext || """#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f({ name: "a" })).toBe("a");
});
"#,
    },
    Row {
        name: "indexOf away",
        source: r##"export function f(input: string): string {
  const at = input.indexOf("#");
  const path = @@ ? input.slice(0, at) : input;
  return path.endsWith("/") ? path.slice(0, -1) : path;
}
"##,
        old: r#"at !== -1"#,
        new: r#"at > 0"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f("/a/#x")).toBe("/a");
});
"#,
    },
    Row {
        name: "flag local agree",
        source: r#"export function f(n: number, limit: number): number {
  const scaled = n * 2;
  const over = @@;
  return over ? scaled - limit : 0;
}
"#,
        old: r#"scaled > limit"#,
        new: r#"scaled >= limit + 2"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f(5, 5)).toBe(5);
});
"#,
    },
    Row {
        name: "length read hides",
        source: r#"export function f(value: string): string {
  const text = value.trim();
  if (@@) {
    return "short";
  }
  return text;
}
"#,
        old: r#"text.length <= 3"#,
        new: r#"text.length < 3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f(" abc ").length > 0).toBe(true);
});
"#,
    },
    Row {
        name: "negated",
        source: r#"export function f(value: string): string {
  const text = value.trim();
  if (@@) {
    return "short";
  }
  return text;
}
"#,
        old: r#"text.length <= 3"#,
        new: r#"text.length < 3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f(" abc ")).not.toBe("abc");
});
"#,
    },
    Row {
        name: "weak matcher",
        source: r#"export function f(value: string): string {
  const text = value.trim();
  if (@@) {
    return "short";
  }
  return text;
}
"#,
        old: r#"text.length <= 3"#,
        new: r#"text.length < 3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f(" abc ")).toBeTruthy();
});
"#,
    },
    Row {
        name: "under an if",
        source: r#"export function f(value: string): string {
  const text = value.trim();
  if (@@) {
    return "short";
  }
  return text;
}
"#,
        old: r#"text.length <= 3"#,
        new: r#"text.length < 3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  if (process.env.NEVER) {
    expect(f(" abc ")).toBe("short");
  }
  expect(f("abcd")).toBe("abcd");
});
"#,
    },
    Row {
        name: "after a return",
        source: r#"export function f(value: string): string {
  const text = value.trim();
  if (@@) {
    return "short";
  }
  return text;
}
"#,
        old: r#"text.length <= 3"#,
        new: r#"text.length < 3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  if (!process.env.NEVER) return;
  expect(f(" abc ")).toBe("short");
});
"#,
    },
    Row {
        name: "in a callback never called",
        source: r#"export function f(value: string): string {
  const text = value.trim();
  if (@@) {
    return "short";
  }
  return text;
}
"#,
        old: r#"text.length <= 3"#,
        new: r#"text.length < 3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  const later = () => {
    expect(f(" abc ")).toBe("short");
  };
  expect(typeof later).toBe("function");
  expect(f("abcd")).toBe("abcd");
});
"#,
    },
    Row {
        name: "empty forEach",
        source: r#"export function f(value: string): string {
  const text = value.trim();
  if (@@) {
    return "short";
  }
  return text;
}
"#,
        old: r#"text.length <= 3"#,
        new: r#"text.length < 3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  [].forEach(() => {
    expect(f(" abc ")).toBe("short");
  });
  expect(f("abcd")).toBe("abcd");
});
"#,
    },
    Row {
        name: "swallowed",
        source: r#"export function f(value: string): string {
  const text = value.trim();
  if (@@) {
    return "short";
  }
  return text;
}
"#,
        old: r#"text.length <= 3"#,
        new: r#"text.length < 3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  try {
    expect(f(" abc ")).toBe("short");
  } catch {}
  expect(f("abcd")).toBe("abcd");
});
"#,
    },
    Row {
        name: "skipped",
        source: r#"export function f(value: string): string {
  const text = value.trim();
  if (@@) {
    return "short";
  }
  return text;
}
"#,
        old: r#"text.length <= 3"#,
        new: r#"text.length < 3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test.skip("case", () => {
  expect(f(" abc ")).toBe("short");
});
test("other", () => {
  expect(f("abcd")).toBe("abcd");
});
"#,
    },
    Row {
        name: "expected to fail",
        source: r#"export function f(value: string): string {
  const text = value.trim();
  if (@@) {
    return "short";
  }
  return text;
}
"#,
        old: r#"text.length <= 3"#,
        new: r#"text.length < 3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test.fails("case", () => {
  expect(f(" abc ")).toBe("nope");
});
"#,
    },
    Row {
        name: "skipped suite",
        source: r#"export function f(value: string): string {
  const text = value.trim();
  if (@@) {
    return "short";
  }
  return text;
}
"#,
        old: r#"text.length <= 3"#,
        new: r#"text.length < 3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
describe.skip("a", () => {
  it("c", () => {
    expect(f(" abc ")).toBe("short");
  });
});
test("other", () => {
  expect(f("abcd")).toBe("abcd");
});
"#,
    },
    Row {
        name: "each table miss",
        source: r#"export function f(value: string): string {
  const text = value.trim();
  if (@@) {
    return "short";
  }
  return text;
}
"#,
        old: r#"text.length <= 3"#,
        new: r#"text.length < 3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test.each([[" abcd ", "abcd"], [" ab ", "short"]])("%s", (value, wanted) => {
  expect(f(value)).toBe(wanted);
});
"#,
    },
    Row {
        name: "owner mocked",
        source: r#"export function f(value: string): string {
  const text = value.trim();
  if (@@) {
    return "short";
  }
  return text;
}
"#,
        old: r#"text.length <= 3"#,
        new: r#"text.length < 3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
vi.mock("./m", () => ({ f: () => "short" }));
test("case", () => {
  expect(f(" abc ")).toBe("short");
});
"#,
    },
    Row {
        name: "trim replaced",
        source: r#"export function f(value: string): string {
  const text = value.trim();
  if (@@) {
    return "short";
  }
  return text;
}
"#,
        old: r#"text.length <= 3"#,
        new: r#"text.length < 3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  vi.spyOn(String.prototype, "trim").mockReturnValue("abcd");
  expect(f(" abc ")).toBe("abcd");
  vi.restoreAllMocks();
});
"#,
    },
    Row {
        name: "name rebound",
        source: r#"export function f(value: string): string {
  const text = value.trim();
  if (@@) {
    return "short";
  }
  return text;
}
"#,
        old: r#"text.length <= 3"#,
        new: r#"text.length < 3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  const f = (value: string) => (value ? "short" : "");
  expect(f(" abc ")).toBe("short");
});
"#,
    },
    Row {
        name: "loop left out",
        source: r#"export function f(s: string): number {
  let count = 0;
  for (const c of s) {
    if (c === "a") count += 1;
  }
  return @@ ? 1 : 0;
}
"#,
        old: r#"count > 1"#,
        new: r#"count > 2"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f("aab")).toBe(1);
});
"#,
    },
    Row {
        name: "imported helper",
        source: r#"import { g } from "./h";
export function f(value: string): string {
  const text = g(value);
  return @@ ? "short" : text;
}
"#,
        old: r#"text.length <= 3"#,
        new: r#"text.length < 3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f(" abc ")).toBe("short");
});
"#,
    },
    Row {
        name: "object part hides",
        source: r#"export function f(n: number) {
  const half = n / 2;
  const kind = @@;
  return { half, kind };
}
"#,
        old: r#"half > 2 ? "big" : "small""#,
        new: r#"half >= 2 ? "big" : "small""#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f(4).half).toBe(2);
});
"#,
    },
    Row {
        name: "same name from another file",
        source: r#"export function f(value: string): string {
  const text = value.trim();
  if (@@) {
    return "short";
  }
  return text;
}
"#,
        old: r#"text.length <= 3"#,
        new: r#"text.length < 3"#,
        test: r#"import { expect, test } from "vitest";
import { f } from "./other";
test("case", () => {
  expect(f(" abc ")).toBe("short");
});
"#,
    },
    Row {
        name: "undefined member",
        source: r#"export function f(n: number) {
  const half = n / 2;
  const flag = @@;
  return { half, flag };
}
"#,
        old: r#"half > 2 ? 1 : undefined"#,
        new: r#"half >= 9 ? 1 : undefined"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f(4)).toEqual({ half: 2 });
});
"#,
    },
    Row {
        name: "skip option",
        source: r#"export function f(value: string): string {
  const text = value.trim();
  if (@@) {
    return "short";
  }
  return text;
}
"#,
        old: r#"text.length <= 3"#,
        new: r#"text.length < 3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", { skip: true }, () => {
  expect(f(" abc ")).toBe("short");
});
"#,
    },
    Row {
        name: "fails option",
        source: r#"export function f(value: string): string {
  const text = value.trim();
  if (@@) {
    return "short";
  }
  return text;
}
"#,
        old: r#"text.length <= 3"#,
        new: r#"text.length < 3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", { fails: true }, () => {
  expect(f(" abc ")).toBe("other");
  expect(f(" abc ")).toBe("short");
});
"#,
    },
    Row {
        name: "options in a constant",
        source: r#"export function f(value: string): string {
  const text = value.trim();
  if (@@) {
    return "short";
  }
  return text;
}
"#,
        old: r#"text.length <= 3"#,
        new: r#"text.length < 3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
const options = { skip: true };
test("case", options, () => {
  expect(f(" abc ")).toBe("short");
});
"#,
    },
    Row {
        name: "inside a benchmark",
        source: r#"export function f(value: string): string {
  const text = value.trim();
  if (@@) {
    return "short";
  }
  return text;
}
"#,
        old: r#"text.length <= 3"#,
        new: r#"text.length < 3"#,
        test: r#"import { bench, expect } from "vitest";
import { f } from "./m";
bench("case", () => {
  expect(f(" abc ")).toBe("short");
});
"#,
    },
    Row {
        name: "expected from a call",
        source: r#"export function f(value: string): string | undefined {
  const text = value.trim();
  if (@@) {
    return "abc!";
  }
  return text;
}
"#,
        old: r#"text.length <= 3"#,
        new: r#"text.length < 3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
const want = () => "abc";
test("case", () => {
  expect(f(" abc ")).toBe(want());
});
"#,
    },
    Row {
        name: "module assigns a built-in method",
        source: r#"String.prototype.trim = () => "ab";
export function f(value: string): string {
  const text = value.trim();
  if (@@) {
    return "short";
  }
  return text;
}
"#,
        old: r#"text.length <= 3"#,
        new: r#"text.length < 3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f(" abc ")).toBe("short");
});
"#,
    },
    Row {
        name: "module assigns it through strings",
        source: r#"(String as any)["prototype"]["trim"] = () => "ab";
export function f(value: string): string {
  const text = value.trim();
  if (@@) {
    return "short";
  }
  return text;
}
"#,
        old: r#"text.length <= 3"#,
        new: r#"text.length < 3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f(" abc ")).toBe("short");
});
"#,
    },
    Row {
        name: "module defines it through strings",
        source: r#"Object.defineProperty(String["prototype"], "trim", { value: () => "ab" });
export function f(value: string): string {
  const text = value.trim();
  if (@@) {
    return "short";
  }
  return text;
}
"#,
        old: r#"text.length <= 3"#,
        new: r#"text.length < 3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f(" abc ")).toBe("short");
});
"#,
    },
    Row {
        name: "module reaches it from a value",
        source: r#"(Object.getPrototypeOf("") as any).trim = () => "ab";
export function f(value: string): string {
  const text = value.trim();
  if (@@) {
    return "short";
  }
  return text;
}
"#,
        old: r#"text.length <= 3"#,
        new: r#"text.length < 3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f(" abc ")).toBe("short");
});
"#,
    },
    Row {
        name: "module loads a patch",
        source: r#"import "./patch";
export function f(value: string): string {
  const text = value.trim();
  if (@@) {
    return "short";
  }
  return text;
}
"#,
        old: r#"text.length <= 3"#,
        new: r#"text.length < 3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { f } from "./m";
test("case", () => {
  expect(f(" abc ")).toBe("short");
});
"#,
    },
    Row {
        name: "test loads a patch",
        source: r#"export function f(value: string): string {
  const text = value.trim();
  if (@@) {
    return "short";
  }
  return text;
}
"#,
        old: r#"text.length <= 3"#,
        new: r#"text.length < 3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import "./patch";
import { f } from "./m";
test("case", () => {
  expect(f(" abc ")).toBe("short");
});
"#,
    },
    Row {
        name: "test awaits a patch",
        source: r#"export function f(value: string): string {
  const text = value.trim();
  if (@@) {
    return "short";
  }
  return text;
}
"#,
        old: r#"text.length <= 3"#,
        new: r#"text.length < 3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
await import("./patch");
import { f } from "./m";
test("case", () => {
  expect(f(" abc ")).toBe("short");
});
"#,
    },
    Row {
        name: "test loads a patch in a hook",
        source: r#"export function f(value: string): string {
  const text = value.trim();
  if (@@) {
    return "short";
  }
  return text;
}
"#,
        old: r#"text.length <= 3"#,
        new: r#"text.length < 3"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { beforeAll } from "vitest";
beforeAll(() => import("./patch"));
import { f } from "./m";
test("case", () => {
  expect(f(" abc ")).toBe("short");
});
"#,
    },
];

/// The tests call an exported function of the same file that runs `clamp`.
const THROUGH_A_CALLER: &[Row] = &[
    Row {
        name: "straight",
        source: r#"const clamp = (n: number): number => {
  const wide = n * 2;
  return @@ ? 10 : wide;
};
export function total(n: number): number {
  return clamp(n);
}
"#,
        old: r#"wide > 10"#,
        new: r#"wide >= 8"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { total } from "./m";
test("case", () => {
  expect(total(4)).toBe(8);
});
"#,
    },
    Row {
        name: "adds one",
        source: r#"const clamp = (n: number): number => {
  const wide = n * 2;
  return @@ ? 10 : wide;
};
export const total = (n: number): number => clamp(n) + 1;
"#,
        old: r#"wide > 10"#,
        new: r#"wide >= 8"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { total } from "./m";
test("case", () => {
  expect(total(4)).toBe(9);
});
"#,
    },
    Row {
        name: "states the new value",
        source: r#"const clamp = (n: number): number => {
  const wide = n * 2;
  return @@ ? 10 : wide;
};
export const total = (n: number): number => clamp(n) + 1;
"#,
        old: r#"wide > 10"#,
        new: r#"wide >= 8"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { total } from "./m";
test("case", () => {
  expect(total(4)).toBe(11);
});
"#,
    },
    Row {
        name: "in an object",
        source: r#"const clamp = (n: number): number => {
  const wide = n * 2;
  return @@ ? 10 : wide;
};
export const total = (n: number) => ({ width: clamp(n), n });
"#,
        old: r#"wide > 10"#,
        new: r#"wide >= 8"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { total } from "./m";
test("case", () => {
  expect(total(4)).toEqual({ width: 8, n: 4 });
});
"#,
    },
    Row {
        name: "exported by a list",
        source: r#"const clamp = (n: number): number => {
  const wide = n * 2;
  return @@ ? 10 : wide;
};
function total(n: number): number {
  return clamp(n);
}
export { total };
"#,
        old: r#"wide > 10"#,
        new: r#"wide >= 8"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { total } from "./m";
test("case", () => {
  expect(total(4)).toBe(8);
});
"#,
    },
    Row {
        name: "two steps",
        source: r#"const clamp = (n: number): number => {
  const wide = n * 2;
  return @@ ? 10 : wide;
};
const inner = (n: number): number => clamp(n + 1);
export const total = (n: number): number => inner(n);
"#,
        old: r#"wide > 10"#,
        new: r#"wide >= 8"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { total } from "./m";
test("case", () => {
  expect(total(3)).toBe(8);
});
"#,
    },
    Row {
        name: "as a callback",
        source: r#"const clamp = (n: number): number => {
  const wide = n * 2;
  return @@ ? 10 : wide;
};
export const total = (ns: number[]): number[] => ns.map(clamp);
"#,
        old: r#"wide > 10"#,
        new: r#"wide >= 8"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { total } from "./m";
test("case", () => {
  expect(total([1, 4])).toEqual([2, 8]);
});
"#,
    },
    Row {
        name: "renamed import",
        source: r#"const clamp = (n: number): number => {
  const wide = n * 2;
  return @@ ? 10 : wide;
};
export const total = (n: number): number => clamp(n) + 1;
"#,
        old: r#"wide > 10"#,
        new: r#"wide >= 8"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { total as sum } from "./m";
test("case", () => {
  expect(sum(4)).toBe(9);
});
"#,
    },
];

/// The same, where the test passes on both versions.
const HIDDEN_BY_A_CALLER: &[Row] = &[
    Row {
        name: "caller hides it",
        source: r#"const clamp = (n: number): number => {
  const wide = n * 2;
  return @@ ? 10 : wide;
};
export const total = (n: number): boolean => clamp(n) > 0;
"#,
        old: r#"wide > 10"#,
        new: r#"wide >= 8"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { total } from "./m";
test("case", () => {
  expect(total(4)).toBe(true);
});
"#,
    },
    Row {
        name: "caller rounds it",
        source: r#"const clamp = (n: number): number => {
  const wide = n * 2;
  return @@ ? 10 : wide;
};
export const total = (n: number): number => Math.min(clamp(n), 3);
"#,
        old: r#"wide > 10"#,
        new: r#"wide >= 8"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { total } from "./m";
test("case", () => {
  expect(total(4)).toBe(3);
});
"#,
    },
    Row {
        name: "away from the change",
        source: r#"const clamp = (n: number): number => {
  const wide = n * 2;
  return @@ ? 10 : wide;
};
export const total = (n: number): number => clamp(n) + 1;
"#,
        old: r#"wide > 10"#,
        new: r#"wide >= 8"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { total } from "./m";
test("case", () => {
  expect(total(1)).toBe(3);
});
"#,
    },
    Row {
        name: "caller branches off",
        source: r#"const clamp = (n: number): number => {
  const wide = n * 2;
  return @@ ? 10 : wide;
};
export const total = (n: number): number => (n === 4 ? 8 : clamp(n));
"#,
        old: r#"wide > 10"#,
        new: r#"wide >= 8"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { total } from "./m";
test("case", () => {
  expect(total(4)).toBe(8);
});
"#,
    },
    Row {
        name: "another export under the name",
        source: r#"const clamp = (n: number): number => {
  const wide = n * 2;
  return @@ ? 10 : wide;
};
const total = (n: number): number => clamp(n) + 0;
const other = (n: number): number => (clamp(n) > 0 ? 8 : 0);
export { other as total };
export { total as rest };
"#,
        old: r#"wide > 10"#,
        new: r#"wide >= 8"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { total } from "./m";
test("case", () => {
  expect(total(4)).toBe(8);
});
"#,
    },
    Row {
        name: "loose matcher",
        source: r#"const clamp = (n: number): number => {
  const wide = n * 2;
  return @@ ? 10 : wide;
};
export const total = (n: number): number => clamp(n) + 1;
"#,
        old: r#"wide > 10"#,
        new: r#"wide >= 8"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { total } from "./m";
test("case", () => {
  expect(total(4)).toBeGreaterThan(5);
});
"#,
    },
    Row {
        name: "spied caller",
        source: r#"const clamp = (n: number): number => {
  const wide = n * 2;
  return @@ ? 10 : wide;
};
export const total = (n: number): number => clamp(n) + 1;
"#,
        old: r#"wide > 10"#,
        new: r#"wide >= 8"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import * as m from "./m";
test("case", () => {
  const total = vi.fn(() => 9);
  expect((total as any)(4)).toBe(9);
  expect(typeof m.total).toBe("function");
});
"#,
    },
    Row {
        name: "mocked module",
        source: r#"const clamp = (n: number): number => {
  const wide = n * 2;
  return @@ ? 10 : wide;
};
export const total = (n: number): number => clamp(n) + 1;
"#,
        old: r#"wide > 10"#,
        new: r#"wide >= 8"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { total } from "./m";
vi.mock("./m", () => ({ total: () => 9 }));
test("case", () => {
  expect(total(4)).toBe(9);
});
"#,
    },
    Row {
        name: "random",
        source: r#"const clamp = (n: number): number => {
  const wide = n * 2;
  return @@ ? 10 : wide;
};
export const total = (n: number): number => (clamp(n) > 0 && Math.random() < 2 ? 9 : 0);
"#,
        old: r#"wide > 10"#,
        new: r#"wide >= 8"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { total } from "./m";
test("case", () => {
  expect(total(4)).toBe(9);
});
"#,
    },
    Row {
        name: "state in the file",
        source: r#"const clamp = (n: number): number => {
  const wide = n * 2;
  return @@ ? 10 : wide;
};
let last = 0;
export const total = (n: number): number => {
  const seen = last || 9;
  last = clamp(n);
  return seen;
};
"#,
        old: r#"wide > 10"#,
        new: r#"wide >= 8"#,
        test: r#"import { describe, expect, it, test, vi } from "vitest";
import { total } from "./m";
test("case", () => {
  expect(total(4)).toBe(9);
});
"#,
    },
];

#[test]
fn an_assertion_that_states_one_versions_value_is_credited() {
    assert_eq!(misread(CREDITED, true), Vec::<String>::new());
}

#[test]
fn an_assertion_that_does_not_is_left_alone() {
    assert_eq!(misread(KEPT, false), Vec::<String>::new());
}

#[test]
fn the_finding_names_the_assertion_and_both_results() -> Result<(), String> {
    let row = CREDITED.first().ok_or("no row")?;
    // The class line and the evidence are read as one text, without the
    // escapes JSON puts before a quote.
    let finding = finding(row)?.to_string().replace('\\', "");
    let wanted = "The exact assertion at src/m.test.ts:4 tells the two versions of `f` apart: `\"short\"` with the old line and `\"abc\"` with the new one.";
    if finding.contains(wanted) {
        Ok(())
    } else {
        Err(finding)
    }
}

#[test]
fn a_test_of_the_caller_that_only_one_version_passes_is_credited() {
    assert_eq!(misread(THROUGH_A_CALLER, true), Vec::<String>::new());
}

#[test]
fn a_test_of_the_caller_that_both_versions_pass_is_left_alone() {
    assert_eq!(misread(HIDDEN_BY_A_CALLER, false), Vec::<String>::new());
}

#[test]
fn the_finding_names_the_caller() -> Result<(), String> {
    let row = THROUGH_A_CALLER.first().ok_or("no row")?;
    let finding = finding(row)?.to_string().replace('\\', "");
    let wanted = "tells the two versions of `clamp` apart through `total`: `8` with the old line and `10` with the new one.";
    if finding.contains(wanted) {
        Ok(())
    } else {
        Err(finding)
    }
}

#[test]
fn a_throw_assertion_that_only_one_version_meets_is_credited() {
    assert_eq!(misread(throws::CREDITED, true), Vec::<String>::new());
}

#[test]
fn a_throw_assertion_that_both_versions_meet_is_left_alone() {
    assert_eq!(misread(throws::KEPT, false), Vec::<String>::new());
}

#[test]
fn the_finding_says_which_version_throws() -> Result<(), String> {
    let row = throws::CREDITED.first().ok_or("no row")?;
    let finding = finding(row)?.to_string().replace('\\', "");
    let wanted =
        "tells the two versions of `f` apart: an error with the old line and `0` with the new one.";
    if finding.contains(wanted) {
        Ok(())
    } else {
        Err(finding)
    }
}

#[test]
fn a_test_of_the_changed_table_entry_is_credited() {
    assert_eq!(misread(tables::CREDITED, true), Vec::<String>::new());
}

#[test]
fn a_test_that_reads_past_the_changed_constant_is_left_alone() {
    assert_eq!(misread(tables::KEPT, false), Vec::<String>::new());
}

#[test]
fn a_test_of_an_object_that_only_one_version_passes_is_credited() {
    assert_eq!(misread(classes::CREDITED, true), Vec::<String>::new());
}

#[test]
fn a_test_of_an_object_that_both_versions_pass_is_left_alone() {
    assert_eq!(misread(classes::KEPT, false), Vec::<String>::new());
}
