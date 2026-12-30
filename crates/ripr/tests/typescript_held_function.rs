//! A test that passes on both versions earns no credit when the changed
//! function sits in an object, in what a factory returns, or is itself the
//! returned function (#22824). Every case runs `ripr check`, the production
//! path, and was run with Vitest on both versions.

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

/// The class of the edited line; `@@` in `source` stands for `old`, then
/// `new`.
fn class_of(source: &str, old: &str, new: &str, test: &str) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-held-function-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    let path = "src/m.ts";
    let line = source
        .lines()
        .position(|line| line.contains("@@"))
        .ok_or("the source has no edited line")?;
    let text = source.lines().nth(line).ok_or("no edited line")?;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(root, path, &source.replace("@@", new))?;
    write_file(root, "src/m.test.ts", test)?;
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -{at} +{at} @@\n-{}\n+{}\n",
            text.replace("@@", old),
            text.replace("@@", new),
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
    // Fixture construction: the edited line has one finding, and the test
    // relates to it.
    let Some([finding]) = report["findings"].as_array().map(Vec::as_slice) else {
        return Err(format!("expected one finding: {report}"));
    };
    if finding["probe"]["line"] != line + 1 {
        return Err(format!("unexpected finding: {finding}"));
    }
    if finding["related_tests"]
        .as_array()
        .is_none_or(Vec::is_empty)
    {
        return Err(format!("no related test: {finding}"));
    }
    finding["classification"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("no class: {finding}"))
}

type Row = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
);

fn misread(rows: &[Row], credited: bool) -> Result<Vec<String>, String> {
    let mut wrong = Vec::new();
    for (name, source, old, new, test) in rows {
        let class = class_of(source, old, new, test).map_err(|error| format!("{name}: {error}"))?;
        if (class == "exposed") != credited {
            wrong.push(format!("{name}: {class}"));
        }
    }
    Ok(wrong)
}

#[test]
#[rustfmt::skip] // the sources keep their lines
fn a_same_result_earns_no_credit_through_an_object_or_a_factory() -> Result<(), String> {
    let rows: &[Row] = &[
        (
            "object same",
            r##"export const o = {
  f(x: number) {
    return @@;
  },
};
"##,
            "x * 3",
            "x * 4",
            r##"import { expect, it, vi, beforeEach } from "vitest";
import { o } from "./m";
it("a", () => {
  expect(o.f(0)).toBe(0);
});
"##,
        ),
        (
            "object calls a helper same",
            r##"const cap = (n: number, most: number) => {
  return n < most ? n : most;
};
export const o = {
  f(x: number) {
    return @@;
  },
};
"##,
            "cap(x, 3)",
            "cap(x, 4)",
            r##"import { expect, it } from "vitest";
import { o } from "./m";
it("a", () => {
  expect(o.f(1)).toBe(1);
});
"##,
        ),
        (
            "object arrow same",
            r##"export const o = {
  f: (x: number) => @@,
};
"##,
            "x * 3",
            "x * 4",
            r##"import { expect, it, vi, beforeEach } from "vitest";
import { o } from "./m";
it("a", () => {
  expect(o.f(0)).toBe(0);
});
"##,
        ),
        (
            "object ns same",
            r##"export const o = {
  f(x: number) {
    return @@;
  },
};
"##,
            "x * 3",
            "x * 4",
            r##"import { expect, it, vi, beforeEach } from "vitest";
import * as m from "./m";
it("a", () => {
  expect(m.o.f(0)).toBe(0);
});
"##,
        ),
        (
            "object renamed same",
            r##"export const o = {
  f(x: number) {
    return @@;
  },
};
"##,
            "x * 3",
            "x * 4",
            r##"import { expect, it, vi, beforeEach } from "vitest";
import { o as p } from "./m";
it("a", () => {
  expect(p.f(0)).toBe(0);
});
"##,
        ),
        (
            "object other method same",
            r##"export const o = {
  g(x: number) { return o.f(x); },
  f(x: number) {
    return @@;
  },
};
"##,
            "x * 3",
            "x * 4",
            r##"import { expect, it, vi, beforeEach } from "vitest";
import { o } from "./m";
it("a", () => {
  expect(o.g(0)).toBe(0);
});
"##,
        ),
        (
            "object nested same",
            r##"export const o = {
  a: {
    f(x: number) {
      return @@;
    },
  },
};
"##,
            "x * 3",
            "x * 4",
            r##"import { expect, it, vi, beforeEach } from "vitest";
import { o } from "./m";
it("a", () => {
  expect(o.a.f(0)).toBe(0);
});
"##,
        ),
        (
            "object beside async same",
            r##"export const o = {
  async g() { return 1; },
  f(x: number) {
    return @@;
  },
};
"##,
            "x * 3",
            "x * 4",
            r##"import { expect, it, vi, beforeEach } from "vitest";
import { o } from "./m";
it("a", () => {
  expect(o.f(0)).toBe(0);
});
"##,
        ),
        (
            "factory same",
            r##"export function make() {
  return {
    f(x: number) {
      return @@;
    },
  };
}
"##,
            "x * 3",
            "x * 4",
            r##"import { expect, it, vi, beforeEach } from "vitest";
import { make } from "./m";
it("a", () => {
  expect(make().f(0)).toBe(0);
});
"##,
        ),
        (
            "factory const same",
            r##"export function make() {
  return {
    f(x: number) {
      return @@;
    },
  };
}
"##,
            "x * 3",
            "x * 4",
            r##"import { expect, it, vi, beforeEach } from "vitest";
import { make } from "./m";
it("a", () => {
  const m = make();
  expect(m.f(0)).toBe(0);
});
"##,
        ),
        (
            "factory local same",
            r##"export function make() {
  const f = (x: number) => {
    return @@;
  };
  return { f };
}
"##,
            "x * 3",
            "x * 4",
            r##"import { expect, it, vi, beforeEach } from "vitest";
import { make } from "./m";
it("a", () => {
  expect(make().f(0)).toBe(0);
});
"##,
        ),
        (
            "factory arrow same",
            r##"export const make = (k: number) => ({
  f: (x: number) => @@,
});
"##,
            "x * 3",
            "x * 4",
            r##"import { expect, it, vi, beforeEach } from "vitest";
import { make } from "./m";
it("a", () => {
  expect(make(2).f(0)).toBe(0);
});
"##,
        ),
        (
            "curried same",
            r##"export function curry(k: number) {
  return (x: number) => {
    return @@;
  };
}
"##,
            "x * 3",
            "x * 4",
            r##"import { expect, it, vi, beforeEach } from "vitest";
import { curry } from "./m";
it("a", () => {
  expect(curry(1)(0)).toBe(0);
});
"##,
        ),
        (
            "curried const same",
            r##"export function curry(k: number) {
  return (x: number) => {
    return @@;
  };
}
"##,
            "x * 3",
            "x * 4",
            r##"import { expect, it, vi, beforeEach } from "vitest";
import { curry } from "./m";
it("a", () => {
  const g = curry(1);
  expect(g(0)).toBe(0);
});
"##,
        ),
        (
            "curried zero factor",
            r##"export function curry(k: number) {
  return (x: number) => {
    return @@;
  };
}
"##,
            "x * k",
            "x * (k + k)",
            r##"import { expect, it, vi, beforeEach } from "vitest";
import { curry } from "./m";
it("a", () => {
  expect(curry(0)(5)).toBe(0);
});
"##,
        ),
        (
            "curried arrow same",
            r##"export const curry = (k: number) => (x: number) =>
  @@;
"##,
            "x * 3",
            "x * 4",
            r##"import { expect, it, vi, beforeEach } from "vitest";
import { curry } from "./m";
it("a", () => {
  expect(curry(1)(0)).toBe(0);
});
"##,
        ),
    ];
    assert_eq!(misread(rows, false)?, Vec::<String>::new());
    Ok(())
}

/// Each of these tests fails on the old version. Some also hold an assertion
/// that passes on both, or a state that only a run of the whole test shows.
#[test]
#[rustfmt::skip] // the sources keep their lines
fn a_test_that_notices_the_change_keeps_its_credit() -> Result<(), String> {
    let rows: &[Row] = &[
        (
            "object good",
            r##"export const o = {
  f(x: number) {
    return @@;
  },
};
"##,
            "x * 3",
            "x * 4",
            r##"import { expect, it, vi, beforeEach } from "vitest";
import { o } from "./m";
it("a", () => {
  expect(o.f(2)).toBe(8);
});
"##,
        ),
        (
            "object same+good",
            r##"export const o = {
  f(x: number) {
    return @@;
  },
};
"##,
            "x * 3",
            "x * 4",
            r##"import { expect, it, vi, beforeEach } from "vitest";
import { o } from "./m";
it("a", () => {
  expect(o.f(0)).toBe(0);
});
it("b", () => {
  expect(o.f(2)).toBe(8);
});
"##,
        ),
        (
            "object same+good through const",
            r##"export const o = {
  f(x: number) {
    return @@;
  },
};
"##,
            "x * 3",
            "x * 4",
            r##"import { expect, it, vi, beforeEach } from "vitest";
import { o } from "./m";
it("a", () => {
  expect(o.f(0)).toBe(0);
});
it("b", () => {
  const { f } = o;
  expect(f(2)).toBe(8);
});
"##,
        ),
        (
            "object same+good through alias",
            r##"export const o = {
  f(x: number) {
    return @@;
  },
};
"##,
            "x * 3",
            "x * 4",
            r##"import { expect, it, vi, beforeEach } from "vitest";
import { o } from "./m";
it("a", () => {
  expect(o.f(0)).toBe(0);
});
it("b", () => {
  const p = o;
  expect(p.f(2)).toBe(8);
});
"##,
        ),
        (
            "object this state good",
            r##"export const o = {
  rate: 3,
  set(r: number) { this.rate = r; },
  f(x: number) {
    return @@;
  },
};
"##,
            "x * o.rate",
            "x * 3",
            r##"import { expect, it, vi, beforeEach } from "vitest";
import { o } from "./m";
it("a", () => {
  o.set(5);
  expect(o.f(2)).toBe(6);
});
"##,
        ),
        (
            "object written by test good",
            r##"export const o = {
  rate: 3,
  set(r: number) { this.rate = r; },
  f(x: number) {
    return @@;
  },
};
"##,
            "x * o.rate",
            "x * 3",
            r##"import { expect, it, vi, beforeEach } from "vitest";
import { o } from "./m";
it("a", () => {
  o.rate = 5;
  expect(o.f(2)).toBe(6);
});
"##,
        ),
        (
            "object written by hook good",
            r##"export const o = {
  rate: 3,
  set(r: number) { this.rate = r; },
  f(x: number) {
    return @@;
  },
};
"##,
            "x * o.rate",
            "x * 3",
            r##"import { expect, it, vi, beforeEach } from "vitest";
import { o } from "./m";
beforeEach(() => { o.rate = 5; });
it("a", () => {
  expect(o.f(2)).toBe(6);
});
"##,
        ),
        (
            "object module state good",
            r##"let rate = 3;
export const o = {
  set(r: number) { rate = r; },
  f(x: number) {
    return @@;
  },
};
"##,
            "x * rate",
            "x * 3",
            r##"import { expect, it, vi, beforeEach } from "vitest";
import { o } from "./m";
it("a", () => {
  o.set(5);
  expect(o.f(2)).toBe(6);
});
"##,
        ),
        (
            "object spied good",
            r##"export const o = {
  f(x: number) {
    return @@;
  },
};
"##,
            "x * 3",
            "x * 4",
            r##"import { expect, it, vi, beforeEach } from "vitest";
import { o } from "./m";
it("a", () => {
  vi.spyOn(o, "f");
  expect(o.f(2)).toBe(8);
});
"##,
        ),
        (
            "object other method good",
            r##"export const o = {
  g(x: number) { return o.f(x + 1); },
  f(x: number) {
    return @@;
  },
};
"##,
            "x * 3",
            "x * 4",
            r##"import { expect, it, vi, beforeEach } from "vitest";
import { o } from "./m";
it("a", () => {
  expect(o.f(0)).toBe(0);
  expect(o.g(1)).toBe(8);
});
"##,
        ),
        (
            "object handed on good",
            r##"export const o = {
  f(x: number) {
    return @@;
  },
};
"##,
            "x * 3",
            "x * 4",
            r##"import { expect, it, vi, beforeEach } from "vitest";
import { o } from "./m";
const run = (p: typeof o) => p.f(2);
it("a", () => {
  expect(o.f(0)).toBe(0);
  expect(run(o)).toBe(8);
});
"##,
        ),
        (
            "factory good",
            r##"export function make() {
  return {
    f(x: number) {
      return @@;
    },
  };
}
"##,
            "x * 3",
            "x * 4",
            r##"import { expect, it, vi, beforeEach } from "vitest";
import { make } from "./m";
it("a", () => {
  expect(make().f(2)).toBe(8);
});
"##,
        ),
        (
            "factory destructured good",
            r##"export function make() {
  return {
    f(x: number) {
      return @@;
    },
  };
}
"##,
            "x * 3",
            "x * 4",
            r##"import { expect, it, vi, beforeEach } from "vitest";
import { make } from "./m";
it("a", () => {
  expect(make().f(0)).toBe(0);
  const { f } = make();
  expect(f(2)).toBe(8);
});
"##,
        ),
        (
            "factory hook same+good",
            r##"export function make() {
  return {
    f(x: number) {
      return @@;
    },
  };
}
"##,
            "x * 3",
            "x * 4",
            r##"import { expect, it, vi, beforeEach } from "vitest";
import { make } from "./m";
let m: ReturnType<typeof make>;
beforeEach(() => { m = make(); });
it("a", () => {
  expect(make().f(0)).toBe(0);
});
it("b", () => {
  expect(m.f(2)).toBe(8);
});
"##,
        ),
        (
            "factory local good",
            r##"export function make() {
  const f = (x: number) => {
    return @@;
  };
  return { f };
}
"##,
            "x * 3",
            "x * 4",
            r##"import { expect, it, vi, beforeEach } from "vitest";
import { make } from "./m";
it("a", () => {
  expect(make().f(2)).toBe(8);
});
"##,
        ),
        (
            "curried good",
            r##"export function curry(k: number) {
  return (x: number) => {
    return @@;
  };
}
"##,
            "x * 3",
            "x * 4",
            r##"import { expect, it, vi, beforeEach } from "vitest";
import { curry } from "./m";
it("a", () => {
  expect(curry(1)(2)).toBe(8);
});
"##,
        ),
        (
            "curried other good",
            r##"export function curry(k: number) {
  return (x: number) => {
    return @@;
  };
}
"##,
            "x * k",
            "x * (k + k)",
            r##"import { expect, it, vi, beforeEach } from "vitest";
import { curry } from "./m";
it("a", () => {
  expect(curry(0)(5)).toBe(0);
  expect(curry(2)(5)).toBe(20);
});
"##,
        ),
    ];
    assert_eq!(misread(rows, true)?, Vec::<String>::new());
    Ok(())
}
