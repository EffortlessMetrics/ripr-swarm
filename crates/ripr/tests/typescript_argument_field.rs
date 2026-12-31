//! #23299: a test that reads a field the function set on its argument.
//!
//! Vitest ran every row on both versions: each credited row fails on the old
//! line, and the others pass on both.
//!
//! Static evidence only: no row here claims a runtime mutation outcome.

#![cfg(feature = "lang-typescript")]

use ripr::app::{CheckInput, OutputFormat, check_workspace_with_config, render_check};
use ripr::config::RiprConfig;
use ripr::domain::LanguageId;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn with(files: &[(&str, &str)]) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-argument-field-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).map_err(|error| error.to_string())?;
        let scratch = Self(path);
        for (file, text) in files {
            let file = scratch.0.join(file);
            let folder = file.parent().unwrap_or(Path::new("."));
            std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
            std::fs::write(&file, text).map_err(|error| error.to_string())?;
        }
        Ok(scratch)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The class of `line`, made from `old`, in `src/m.ts` for a test `body`.
fn class_of(source: &str, line: &str, old: &str, body: &str) -> Result<String, String> {
    let at = source
        .lines()
        .position(|text| text == line)
        .ok_or_else(|| format!("no line {line} in {source}"))?
        + 1;
    let diff = format!(
        "diff --git a/src/m.ts b/src/m.ts\n--- a/src/m.ts\n+++ b/src/m.ts\n@@ -{at},1 +{at},1 @@\n-{old}\n+{line}\n"
    );
    let test = format!(
        "import {{ it, expect }} from 'vitest';\nimport {{ f }} from '../src/m';\n\nit('works', () => {{\n{body}}});\n"
    );
    let scratch = Scratch::with(&[
        (
            "package.json",
            "{\"name\":\"m\",\"devDependencies\":{\"vitest\":\"1\"}}\n",
        ),
        ("src/m.ts", source),
        ("test/m.test.ts", &test),
        ("change.diff", &diff),
    ])?;
    let mut config = RiprConfig::default();
    config.languages.enabled = vec![LanguageId::TypeScript];
    let report = check_workspace_with_config(
        CheckInput {
            root: scratch.0.clone(),
            diff_file: Some(scratch.0.join("change.diff")),
            format: OutputFormat::Json,
            ..CheckInput::default()
        },
        &config,
    )?;
    let json: Value = serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
        .map_err(|error| error.to_string())?;
    match json["findings"].as_array().map(Vec::as_slice) {
        Some([finding]) => finding["classification"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| "the finding has no class".to_string()),
        _ => Err(format!("expected one finding: {}", json["findings"])),
    }
}

const SET: &str = "export function f(o: any) {\n  o.b = 3;\n}\n";
const ADD: &str = "export function f(xs: number[]) {\n  xs.push(3);\n}\n";

/// One row: the source, the new line, the old line and the test body.
type Row = (&'static str, &'static str, &'static str, &'static str);

#[test]
fn a_read_of_the_set_field_is_credited() -> Result<(), String> {
    let rows: &[Row] = &[
        // void-set
        (
            SET,
            "  o.b = 3;",
            "  o.b = 4;",
            "  const o: any = { a: 1 };\n  f(o);\n  expect(o.b).toBe(3);\n",
        ),
        // void-whole
        (
            SET,
            "  o.b = 3;",
            "  o.b = 4;",
            "  const o: any = { a: 1 };\n  f(o);\n  expect(o).toEqual({ a: 1, b: 3 });\n",
        ),
        // void-inc
        (
            "export function f(o: any) {\n  o.n += 1;\n}\n",
            "  o.n += 1;",
            "  o.n += 2;",
            "  const o = { n: 1 };\n  f(o);\n  expect(o.n).toBe(2);\n",
        ),
        // nested
        (
            "export function f(o: any) {\n  o.c.b = 3;\n}\n",
            "  o.c.b = 3;",
            "  o.c.b = 4;",
            "  const o: any = { c: {} };\n  f(o);\n  expect(o.c.b).toBe(3);\n",
        ),
        // cond
        (
            "export function f(o: any) {\n  if (o.a > 1) o.b = 3;\n}\n",
            "  if (o.a > 1) o.b = 3;",
            "  if (o.a > 1) o.b = 4;",
            "  const o: any = { a: 2 };\n  f(o);\n  expect(o.b).toBe(3);\n",
        ),
        // typed
        (
            "export function f(o: { a: number; b?: number }) {\n  o.b = 3;\n}\n",
            "  o.b = 3;",
            "  o.b = 4;",
            "  const o: { a: number; b?: number } = { a: 1 };\n  f(o);\n  expect(o.b).toBe(3);\n",
        ),
        // before-after
        (
            SET,
            "  o.b = 3;",
            "  o.b = 4;",
            "  const o: any = { b: 1 };\n  expect(o.b).toBe(1);\n  f(o);\n  expect(o.b).toBe(3);\n",
        ),
        // multi-whole
        (
            "export function f(o: any) {\n  o.a = 2;\n  o.b = 3;\n  o.c = 'x';\n}\n",
            "  o.b = 3;",
            "  o.b = 4;",
            "  const o: any = {};\n  f(o);\n  expect(o).toEqual({ a: 2, b: 3, c: 'x' });\n",
        ),
        // gt-hit
        (
            "export function f(o: any, n: number) {\n  o.b = n > 5;\n}\n",
            "  o.b = n > 5;",
            "  o.b = n > 7;",
            "  const o: any = {};\n  f(o, 6);\n  expect(o.b).toBe(true);\n",
        ),
        // own-field
        (
            "export function f(o: any) {\n  o.total = o.price * 2;\n}\n",
            "  o.total = o.price * 2;",
            "  o.total = o.price * 3;",
            "  const o: any = { price: 5 };\n  f(o);\n  expect(o.total).toBe(10);\n",
        ),
        // early-pass
        (
            "export function f(o: any) {\n  if (o.a) return;\n  o.b = 3;\n}\n",
            "  o.b = 3;",
            "  o.b = 4;",
            "  const o: any = { a: 0 };\n  f(o);\n  expect(o.b).toBe(3);\n",
        ),
        // arrow
        (
            "export const f = (o: any) => {\n  o.b = 3;\n};\n",
            "  o.b = 3;",
            "  o.b = 4;",
            "  const o: any = {};\n  f(o);\n  expect(o.b).toBe(3);\n",
        ),
        // push-typed
        (
            ADD,
            "  xs.push(3);",
            "  xs.push(4);",
            "  const xs: number[] = [];\n  f(xs);\n  expect(xs).toEqual([3]);\n",
        ),
    ];
    for (source, line, old, body) in rows {
        let class = class_of(source, line, old, body)?;
        if class != "exposed" {
            return Err(format!("{class}: {line} / {body}"));
        }
    }
    Ok(())
}

#[test]
fn a_test_that_passes_on_both_lines_is_not_credited() -> Result<(), String> {
    let rows: &[Row] = &[
        // void-other
        (
            SET,
            "  o.b = 3;",
            "  o.b = 4;",
            "  const o: any = { a: 1 };\n  f(o);\n  expect(o.a).toBe(1);\n",
        ),
        // cond-not
        (
            "export function f(o: any) {\n  if (o.a > 1) o.b = 3;\n}\n",
            "  if (o.a > 1) o.b = 3;",
            "  if (o.a > 1) o.b = 4;",
            "  const o: any = { a: 1, b: 9 };\n  f(o);\n  expect(o.b).toBe(9);\n",
        ),
        // overwrite
        (
            SET,
            "  o.b = 3;",
            "  o.b = 4;",
            "  const o: any = {};\n  f(o);\n  o.b = 5;\n  expect(o.b).toBe(5);\n",
        ),
        // gt-miss
        (
            "export function f(o: any, n: number) {\n  o.b = n > 5;\n}\n",
            "  o.b = n > 5;",
            "  o.b = n > 7;",
            "  const o: any = {};\n  f(o, 10);\n  expect(o.b).toBe(true);\n",
        ),
        // before-only
        (
            SET,
            "  o.b = 3;",
            "  o.b = 4;",
            "  const o: any = { b: 1 };\n  expect(o.b).toBe(1);\n  f(o);\n",
        ),
        // same-twice: the write through the other name covers the edit
        (
            "export function f(a: any, o: any) {\n  o.b = 2;\n  a.b = 3;\n}\n",
            "  o.b = 2;",
            "  o.b = 1;",
            "  const o: any = {};\n  f(o, o);\n  expect(o.b).toBe(3);\n",
        ),
        // later-over
        (
            "export function f(o: any) {\n  o.b = 3;\n  o.b = 5;\n}\n",
            "  o.b = 3;",
            "  o.b = 4;",
            "  const o: any = {};\n  f(o);\n  expect(o.b).toBe(5);\n",
        ),
        // later-help
        (
            "function g(o: any) {\n  o.b = 5;\n}\nexport function f(o: any) {\n  o.b = 3;\n  g(o);\n}\n",
            "  o.b = 3;",
            "  o.b = 4;",
            "  const o: any = {};\n  f(o);\n  expect(o.b).toBe(5);\n",
        ),
        // alias
        (
            "export function f(o: any) {\n  const p = o;\n  o.b = 3;\n  p.b = 5;\n}\n",
            "  o.b = 3;",
            "  o.b = 4;",
            "  const o: any = {};\n  f(o);\n  expect(o.b).toBe(5);\n",
        ),
        // test-helper
        (
            SET,
            "  o.b = 3;",
            "  o.b = 4;",
            "  const o: any = {};\n  const fix = (x: any) => { x.b = 5; };\n  f(o);\n  fix(o);\n  expect(o.b).toBe(5);\n",
        ),
        // setter
        (
            SET,
            "  o.b = 3;",
            "  o.b = 4;",
            "  const o: any = { _b: 0, get b() { return Math.min(this._b, 3); }, set b(v: number) { this._b = v; } };\n  f(o);\n  expect(o.b).toBe(3);\n",
        ),
        // mul0
        (
            "export function f(o: any, n: number) {\n  o.b = n * 2;\n}\n",
            "  o.b = n * 2;",
            "  o.b = n * 3;",
            "  const o: any = {};\n  f(o, 0);\n  expect(o.b).toBe(0);\n",
        ),
        // early
        (
            "export function f(o: any) {\n  if (o.a) return;\n  o.b = 3;\n}\n",
            "  o.b = 3;",
            "  o.b = 4;",
            "  const o: any = { a: 1, b: 9 };\n  f(o);\n  expect(o.b).toBe(9);\n",
        ),
        // nullish-set
        (
            "export function f(o: any) {\n  o.b ??= 3;\n}\n",
            "  o.b ??= 3;",
            "  o.b ??= 4;",
            "  const o: any = { b: 9 };\n  f(o);\n  expect(o.b).toBe(9);\n",
        ),
        // ret-val
        (
            "export function f(o: any) {\n  o.b = 3;\n  return true;\n}\n",
            "  o.b = 3;",
            "  o.b = 4;",
            "  const o: any = {};\n  expect(f(o)).toBe(true);\n",
        ),
        // push-other
        (
            ADD,
            "  xs.push(3);",
            "  xs.push(4);",
            "  const xs: number[] = [7];\n  f(xs);\n  expect(xs[0]).toBe(7);\n",
        ),
        // map-typed-size
        (
            "export function f(m: Map<string, number>) {\n  m.set('a', 3);\n}\n",
            "  m.set('a', 3);",
            "  m.set('a', 4);",
            "  const m: Map<string, number> = new Map();\n  f(m);\n  expect(m.size).toBe(1);\n",
        ),
    ];
    for (source, line, old, body) in rows {
        let class = class_of(source, line, old, body)?;
        if class == "exposed" {
            return Err(format!("credited: {line} / {body}"));
        }
    }
    Ok(())
}
