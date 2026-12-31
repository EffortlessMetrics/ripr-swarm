//! A changed argument of a callback is credited only to a check that can see it,
//! whatever the test calls its mock (#21918, #21920, #21921).
//!
//! An exact check credits an effect it does not name, so another argument of the
//! same mock, a call that has nothing to do with it, and an input for which both
//! versions hand over the same value all read as a witness. The rows were run on
//! both versions with Vitest. Every case runs `ripr check`, the production path,
//! once for all rows.
//!
//! A mock under a name of the test's own is credited only when ripr can show
//! that the test hands it another call than before.

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::path::{Path, PathBuf};

const HEAD: &str = "export function f(n: number, cb: any, out?: any) {";
const CALL: [&str; 2] = ["cb(n * 2, 'x');", "cb(n * 3, 'x');"];
const METHOD: [&str; 2] = ["cb.info(n * 2, 'x');", "cb.info(n * 3, 'x');"];

/// `change[0]` became `change[1]` between `before` and `after` in `f`. The
/// test runs `body`.
struct Row {
    before: &'static str,
    change: [&'static str; 2],
    after: &'static str,
    body: &'static str,
}

const fn row(change: [&'static str; 2], body: &'static str) -> Row {
    Row {
        before: "",
        change,
        after: "",
        body,
    }
}

/// These pass on both versions.
const UNSEEN: &[Row] = &[
    row(
        ["cb(Math.max(n, -n));", "cb(Math.abs(n));"],
        "const spy = vi.fn(); f(0, spy); expect(spy).toHaveBeenCalledWith(0);",
    ),
    row(
        CALL,
        "const cb = vi.fn(); f(0, cb); expect(cb).toHaveBeenCalledWith(0, 'x');",
    ),
    row(
        CALL,
        "const spy = vi.fn(); f(0, spy); expect(spy).toHaveBeenCalledWith(0, 'x');",
    ),
    row(
        CALL,
        "const n = 0; const cb = vi.fn(); f(n, cb); expect(cb).toHaveBeenCalledWith(0, 'x');",
    ),
    row(
        ["cb(n > 1 ? 'a' : 'b');", "cb(n > 2 ? 'a' : 'b');"],
        "const cb = vi.fn(); f(5, cb); expect(cb).toHaveBeenCalledWith('a');",
    ),
    row(
        CALL,
        "const cb = vi.fn(); f(2, cb); expect(cb.mock.calls[0][1]).toBe('x');",
    ),
    row(
        CALL,
        "const cb = vi.fn(); f(2, cb); expect(cb.mock.calls[0]?.[1]).toBe('x');",
    ),
    row(
        CALL,
        "const cb = vi.fn(); f(2, cb); expect(cb.mock.calls.at(-1)?.[1]).toBe('x');",
    ),
    row(
        CALL,
        "const cb = vi.fn(); f(2, cb); expect(cb.mock.lastCall[1]).toBe('x');",
    ),
    row(
        CALL,
        "const cb = vi.fn(); f(2, cb); expect(cb).toHaveBeenCalledTimes(1); expect(Math.max(1, 2)).toBe(2);",
    ),
    row(
        CALL,
        "let seen = ''; f(2, (_a, b) => { seen = b; }); expect(seen).toBe('x');",
    ),
    row(
        CALL,
        "let a = 0; let b = ''; f(2, (x, y) => { a = x; b = y; }); expect(b).toBe('x');",
    ),
    row(
        CALL,
        "const seen = []; f(2, (_, b) => seen.push(b)); expect(seen).toEqual(['x']);",
    ),
    row(CALL, "f(2, () => {}); expect(Math.max(1, 2)).toBe(2);"),
    row(
        ["cb({ v: n * 2 }, 'x');", "cb({ v: n * 3 }, 'x');"],
        "const cb = vi.fn(); f(2, cb); expect(cb.mock.calls[0][1]).toBe('x');",
    ),
    row(
        ["cb(n);", "cb(n, 'x');"],
        "const cb = vi.fn(); f(2, cb); expect(cb.mock.calls[0][0]).toBe(2);",
    ),
    row(
        METHOD,
        "const log = { info: vi.fn() }; f(0, log); expect(log.info).toHaveBeenCalledWith(0, 'x');",
    ),
    row(
        METHOD,
        "const info = vi.fn(); f(0, { info }); expect(info).toHaveBeenCalledWith(0, 'x');",
    ),
    row(
        METHOD,
        "f(2, { info: () => {} }); expect(Math.max(1, 2)).toBe(2);",
    ),
    // The input is not a literal ripr can read, so nothing shows a difference.
    row(
        CALL,
        "const spy = vi.fn(); f(Number('0'), spy); expect(spy).toHaveBeenCalledWith(0, 'x');",
    ),
    row(
        CALL,
        "const o = { n: 0 }; const spy = vi.fn(); f(o.n, spy); expect(spy).toHaveBeenCalledWith(0, 'x');",
    ),
    row(
        ["cb(Math.sign(n * 2));", "cb(Math.sign(n * 3));"],
        "const spy = vi.fn(); f(2, spy); expect(spy).toHaveBeenCalledWith(1);",
    ),
    Row {
        before: "if (cb) {",
        change: CALL,
        after: "}",
        body: "const cb = vi.fn(); f(Number('0'), cb); expect(cb).toHaveBeenCalledWith(0, 'x');",
    },
    // The function gives the parameter another value first.
    Row {
        before: "out = n * 2;",
        change: ["cb(out);", "cb(n * 2);"],
        after: "",
        body: "const spy = vi.fn(); f(3, spy, 0); expect(spy).toHaveBeenCalledWith(6);",
    },
    Row {
        before: "(n as any) = 0;",
        change: CALL,
        after: "",
        body: "const spy = vi.fn(); f(2, spy); expect(spy).toHaveBeenCalledWith(0, 'x');",
    },
    Row {
        before: "{ const [n]: any = out;",
        change: CALL,
        after: "}",
        body: "const spy = vi.fn(); f(2, spy, [0]); expect(spy).toHaveBeenCalledWith(0, 'x');",
    },
    // `notif(cb)` is not an `if (cb)`: it calls the mock too.
    Row {
        before: "const notif = (c: any) => c(6, 'x'); notif(cb);",
        change: CALL,
        after: "",
        body: "const spy = vi.fn(); f(2, spy); expect(spy).toHaveBeenCalledWith(6, 'x');",
    },
];

/// These pass on the new version only.
const SEEN: &[Row] = &[
    // The old code gives -0.
    row(
        ["cb(Math.min(n, 0));", "cb(0);"],
        "const cb = vi.fn(); f(-0, cb); expect(cb).toHaveBeenCalledWith(0);",
    ),
    // Reading `first` writes `observed`.
    row(
        [
            "cb(out.first, out.observed);",
            "cb(out.second, out.observed);",
        ],
        "const o = { observed: 0, get first() { o.observed = 1; return 5; }, second: 5 }; const cb = vi.fn(); f(0, cb, o); expect(cb.mock.calls[0][1]).toBe(0);",
    ),
    row(
        CALL,
        "const cb = vi.fn(); f(2, cb); expect(cb).toHaveBeenCalledWith(6, 'x');",
    ),
    row(
        CALL,
        "const spy = vi.fn(); f(2, spy); expect(spy).toHaveBeenCalledWith(6, 'x');",
    ),
    row(
        METHOD,
        "const log = { info: vi.fn() }; f(2, log); expect(log.info).toHaveBeenCalledWith(6, 'x');",
    ),
    row(
        ["cb?.(n * 2, 'x');", "cb?.(n * 3, 'x');"],
        "const spy = vi.fn(); f(2, spy); expect(spy).toHaveBeenCalledWith(6, 'x');",
    ),
    row(
        CALL,
        "const cb = vi.fn(); f(2, cb); expect(cb.mock.calls[0][0]).toBe(6);",
    ),
    row(
        CALL,
        "const cb = vi.fn(); f(0, cb); f(2, cb); expect(cb.mock.calls[1][0]).toBe(6);",
    ),
    row(
        CALL,
        "let seen = 0; f(2, (a) => { seen = a; }); expect(seen).toBe(6);",
    ),
    row(
        CALL,
        "let s = 0; const cb = vi.fn((a) => { s = a; }); f(2, cb); expect(s).toBe(6);",
    ),
    row(
        CALL,
        "let all = []; f(2, (...rest) => { all = rest; }); expect(all).toEqual([6, 'x']);",
    ),
    row(
        CALL,
        "const box = { list: [] }; const list = box.list; f(2, (a) => { list.push(a); }); expect(box.list[0]).toBe(6);",
    ),
    row(
        CALL,
        "let seen = ''; f(2, (a, b) => { if (a !== 6) return; seen = b; }); expect(seen).toBe('x');",
    ),
    row(
        CALL,
        "let seen = ''; f(2, (a, b) => { seen = a === 6 ? b : ''; }); expect(seen).toBe('x');",
    ),
    row(
        CALL,
        "f(2, (a) => { expect(a).toBe(6); }); expect(Math.max(1, 2)).toBe(2);",
    ),
    row(
        CALL,
        "const cb = vi.fn(); f(2, cb); if (cb.mock.calls[0][0] !== 6) throw new Error('no'); expect(Math.max(1, 2)).toBe(2);",
    ),
    row(CALL, "f(2, () => {}); expect(via(2)).toBe(6);"),
    row(
        METHOD,
        "const log = { v: 0, info(a) { this.v = a; } }; f(2, log); expect(log.v).toBe(6);",
    ),
    Row {
        before: "if (cb) {",
        change: CALL,
        after: "}",
        body: "const spy = vi.fn(); f(2, spy); expect(spy).toHaveBeenCalledWith(6, 'x');",
    },
    Row {
        before: "n = n + 1;",
        change: CALL,
        after: "",
        body: "const cb = vi.fn(); f(0, cb); expect(cb).toHaveBeenCalledWith(3, 'x');",
    },
    Row {
        before: "",
        change: ["cb(n * 2);", "cb(n * 3);"],
        after: "return cb(0);",
        body: "const all = []; const r = f(2, (a) => { all.push(a); return all; }); expect(r[0]).toBe(6);",
    },
    Row {
        before: "",
        change: ["cb(n * 2);", "cb(n * 3);"],
        after: "return cb;",
        body: "const r = f(2, vi.fn()); expect(r.mock.calls[0][0]).toBe(6);",
    },
    // A default of the callback, or another callback, hands the value on.
    row(
        CALL,
        "const seen = []; f(2, (a, b, label = `n=${a}`) => { seen.push(label); }); expect(seen).toEqual(['n=6']);",
    ),
    row(
        CALL,
        "let a = 0; let b = 0; f(2, (v) => { a = v; }); f(1, () => { b = a; }); expect(b).toBe(6);",
    ),
    // The callback writes into an object that the test or the function holds.
    row(
        ["cb(n * 2, out);", "cb(n * 3, out);"],
        "const res = { body: 0 }; f(2, (a, r) => { r.body = a; }, res); expect(res.body).toBe(6);",
    ),
    row(
        ["cb(out.a);", "cb(out.b);"],
        "const tree = { a: { on: 0 }, b: { on: 0 } }; f(2, (node) => { node.on = 1; }, tree); expect(tree.b.on).toBe(1);",
    ),
    Row {
        before: "",
        change: METHOD,
        after: "cb.end();",
        body: "let buf = 0; let all = 0; f(2, { info: (a) => { buf = a; }, end: () => { all = buf; } }); expect(all).toBe(6);",
    },
    Row {
        before: "",
        change: ["cb(n * 2);", "cb(n * 3);"],
        after: "return cb(0);",
        body: "const all = []; const view = all; const r = f(2, (a) => { all.push(a); return view; }); expect(r[0]).toBe(6);",
    },
    row(
        ["cb(n > 1 ? null : { v: 1 });", "cb({ v: n });"],
        "f(2, ({ v }) => {}); expect(Math.max(1, 2)).toBe(2);",
    ),
    Row {
        before: "out = n * 2;",
        change: ["cb(out);", "cb(n);"],
        after: "",
        body: "const cb = vi.fn(); f(3, cb, 3); expect(cb).toHaveBeenCalledWith(3);",
    },
    Row {
        before: "[out, n, out] = [1, 2, 3];",
        change: CALL,
        after: "",
        body: "const cb = vi.fn(); f(0, cb); expect(cb).toHaveBeenCalledWith(6, 'x');",
    },
];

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

/// The JSON report of `ripr check` on `change.diff` in `root`.
fn check(root: &Path) -> Result<Value, String> {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .env("RIPR_CHECK_FINDINGS_BYTES", "0")
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("run ripr: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "ripr check failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("parse ripr check JSON: {error}"))
}

/// The finding on the changed line of every row.
fn findings(name: &str, rows: &[Row]) -> Result<Vec<Value>, String> {
    let root = std::env::temp_dir().join(format!("ripr-ts-callback-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    let mut diff = String::new();
    for (index, row) in rows.iter().enumerate() {
        let [old, new] = row.change;
        let file = format!("src/m{index}.ts");
        write_file(
            root,
            &file,
            &format!(
                "{HEAD}\n  {}\n  {new}\n  {}\n}}\n\nexport function via(n: number) {{ let s = 0; f(n, (a: number) => {{ s = a; }}); return s; }}\n",
                row.before, row.after
            ),
        )?;
        write_file(
            root,
            &format!("test/m{index}.test.ts"),
            &format!(
                "import {{ expect, test, vi }} from 'vitest';\nimport {{ f, via }} from '../src/m{index}';\n\ntest('calls back', () => {{\n  {}\n}});\n",
                row.body.replace("; ", ";\n  ")
            ),
        )?;
        diff.push_str(&format!(
            "diff --git a/{file} b/{file}\n--- a/{file}\n+++ b/{file}\n@@ -3,1 +3,1 @@\n-  {old}\n+  {new}\n"
        ));
    }
    write_file(root, "change.diff", &diff)?;
    let report = check(root)?;
    let findings = report["findings"].as_array().ok_or("no findings")?;
    (0..rows.len())
        .map(|index| {
            let file = format!("src/m{index}.ts");
            findings
                .iter()
                .find(|finding| {
                    finding["probe"]["line"].as_u64() == Some(3)
                        && finding["probe"]["file"]
                            .as_str()
                            .is_some_and(|path| path.replace('\\', "/").ends_with(&file))
                })
                .cloned()
                .ok_or_else(|| format!("no finding in {file}"))
        })
        .collect()
}

fn assert_all(name: &str, rows: &[Row], expected: &str) -> Result<(), String> {
    let wrong: Vec<String> = findings(name, rows)?
        .iter()
        .map(|finding| finding["classification"].as_str().unwrap_or_default())
        .zip(rows)
        .filter(|(class, _)| *class != expected)
        .map(|(class, row)| format!("`{}`; test `{}` reads {class}", row.change[1], row.body))
        .collect();
    if wrong.is_empty() {
        Ok(())
    } else {
        Err(format!("expected {expected}:\n{}", wrong.join("\n")))
    }
}

#[test]
fn a_check_that_cannot_see_the_changed_argument_stays_a_gap() -> Result<(), String> {
    assert_all("gap", UNSEEN, "weakly_exposed")
}

/// The advice for a check of a mock is about that check. It must not ask for a
/// value assertion.
#[test]
fn a_mock_check_that_cannot_see_the_change_is_named_as_one() -> Result<(), String> {
    let rows = [
        row(
            CALL,
            "const out = vi.fn(); f(0, out); expect(out).toHaveBeenCalledWith(0, 'x');",
        ),
        row(
            CALL,
            "const out = vi.fn(); f(0, out); expect(out).toHaveBeenCalledTimes(1);",
        ),
        // A second test sees the change, by a check that is not read as exact.
        row(
            CALL,
            "const out = vi.fn(); f(0, out); expect(out).toHaveBeenCalledWith(0, 'x'); }); test('other', () => { const out = vi.fn(); f(1, out); expect(out).toHaveBeenNthCalledWith(1, 3, 'x');",
        ),
    ];
    let texts: Vec<String> = findings("words", &rows)?
        .iter()
        .map(Value::to_string)
        .collect();
    let named = |text: &String| text.contains("add an input on which they differ");
    if !named(&texts[0]) || named(&texts[2]) {
        return Err(format!("wrong advice: {}\n{}", texts[0], texts[2]));
    }
    match texts.iter().find(|text| text.contains("exact_value")) {
        Some(text) => Err(format!("a mock check is called a value check: {text}")),
        None => Ok(()),
    }
}

#[test]
fn a_check_that_sees_the_changed_argument_is_credited() -> Result<(), String> {
    assert_all("credit", SEEN, "exposed")
}

/// Runs `ripr check` on one change of the whole of `src/m.ts`, and returns the
/// class of the line that calls `send`.
fn class_of_change(name: &str, old: &str, new: &str, body: &str) -> Result<String, String> {
    let root = std::env::temp_dir().join(format!("ripr-ts-callback-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(root, "src/m.ts", &format!("{new}}}\n"))?;
    write_file(
        root,
        "test/m.test.ts",
        &format!(
            "import {{ expect, test, vi }} from 'vitest';\nimport {{ f }} from '../src/m';\n\ntest('sends', () => {{\n  {body}\n}});\n"
        ),
    )?;
    let lines = |text: &str, sign: &str| -> String {
        text.lines().map(|line| format!("{sign}{line}\n")).collect()
    };
    let diff = format!(
        "diff --git a/src/m.ts b/src/m.ts\n--- a/src/m.ts\n+++ b/src/m.ts\n@@ -1,{} +1,{} @@\n{}{} }}\n",
        old.lines().count() + 1,
        new.lines().count() + 1,
        lines(old, "-"),
        lines(new, "+")
    );
    write_file(root, "change.diff", &diff)?;
    let report = check(root)?;
    let line = new
        .lines()
        .position(|line| line.trim_start().starts_with("send("))
        .ok_or("no call of send")?;
    report["findings"]
        .as_array()
        .ok_or("no findings")?
        .iter()
        .find(|finding| finding["probe"]["line"].as_u64() == Some(line as u64 + 1))
        .and_then(|finding| Some(finding["classification"].as_str()?.to_string()))
        .ok_or_else(|| format!("no finding on line {}", line + 1))
}

/// What the function did before is read from the old file. The diff can place
/// its old lines in another function, or pair the call with another one.
#[test]
fn the_old_call_comes_from_the_old_version_of_the_function() -> Result<(), String> {
    let test = "const out = vi.fn(); f(3, out); expect(out).toHaveBeenCalledWith(6);";
    let head = "export function f(n: number, send: any) {\n";
    let typed = "/** Sends. */\nexport function f(n: number, send: (x: number) => void) {\n";
    let rows = [
        // The call is new.
        (
            head.to_string(),
            format!("{typed}  send(n * 2);\n"),
            "exposed",
        ),
        (
            "export function f(n: number) {\n".to_string(),
            format!("{head}  send(n * 2);\n"),
            "exposed",
        ),
        // The call was there in another form, or on another input.
        (
            format!("{head}  send(n * 2);\n  console.log(n);\n"),
            format!(
                "function log(n: number) {{\n  console.log(n);\n}}\n\n{typed}  send(n + 3);\n  log(n);\n"
            ),
            "weakly_exposed",
        ),
        (
            format!("{head}  send(\n    n + n,\n  );\n"),
            format!("{typed}  send(n * 2);\n"),
            "weakly_exposed",
        ),
        (
            format!("{head}  n = n * 2;\n  send(n);\n"),
            format!("{typed}  send(n * 2);\n"),
            "weakly_exposed",
        ),
        (
            "export function f(n: number, a: any, send: any) {\n".to_string(),
            "export function f(n: number, send: any, a: any) {\n  send(n * 2);\n".to_string(),
            "weakly_exposed",
        ),
        // The function had another name.
        (
            "export function g(n: number, send: any) {\n  send(n + 3);\n".to_string(),
            format!("{head}  send(n * 2);\n"),
            "weakly_exposed",
        ),
        // The line above it in the diff belongs to another function.
        (
            format!(
                "function g(n: number, send: any) {{\n  send(n + 5);\n}}\n{head}  send(n + 3);\n"
            ),
            format!(
                "{head}  send(n * 2);\n}}\nfunction g(n: number, send: any) {{\n  send(n + 6);\n"
            ),
            "weakly_exposed",
        ),
    ];
    let mut wrong = Vec::new();
    for (index, (old, new, expected)) in rows.iter().enumerate() {
        let class = class_of_change(&format!("change{index}"), old, new, test)?;
        if class != *expected {
            wrong.push(format!("{old}->\n{new}reads {class}, not {expected}"));
        }
    }
    if wrong.is_empty() {
        Ok(())
    } else {
        Err(wrong.join("\n"))
    }
}

/// A renamed mock is credited for what the test hands over, and for what the
/// functions of the file really give.
#[test]
fn a_literal_input_decides_only_where_its_place_and_the_reader_are_right() -> Result<(), String> {
    let head = "export function f(send: any, label: string, n: number, extra?: number) {\n";
    let own =
        "const Math = { floor: (_: number) => 0 };\nexport function f(n: number, send: any) {\n";
    let built_in = "export function f(n: number, send: any) {\n";
    let floor = [
        "  send(Math.floor(n * 2));\n",
        "  send(Math.floor(n * 3));\n",
    ];
    let double = ["  send(n * 2, 'x');\n", "  send(n * 3, 'x');\n"];
    let rows = [
        // `n` is 0, from the spread.
        (
            head,
            double,
            "const out = vi.fn(); f(out, ...(['label', 0] as const), 2); expect(out).toHaveBeenCalledWith(0, 'x');",
            "weakly_exposed",
        ),
        (
            head,
            double,
            "const out = vi.fn(); f(out, 'label', 2, ...[1]); expect(out).toHaveBeenCalledWith(6, 'x');",
            "exposed",
        ),
        (
            own,
            floor,
            "const out = vi.fn(); f(2, out); expect(out).toHaveBeenCalledWith(0);",
            "weakly_exposed",
        ),
        (
            "const unused = 1.5;\nexport function f(n: number, send: any) {\n",
            ["  send(unused * 2);\n", "  send(3);\n"],
            "const out = vi.fn(); f(2, out); expect(out).toHaveBeenCalledWith(3);",
            "weakly_exposed",
        ),
        (
            "export function f(n: number, send: any) {\n  try { throw 0; } catch  (n) {\n",
            ["  send(n * 2, 'x'); }\n", "  send(n * 3, 'x'); }\n"],
            "const out = vi.fn(); f(2, out); expect(out).toHaveBeenCalledWith(0, 'x');",
            "weakly_exposed",
        ),
        (
            built_in,
            floor,
            "const out = vi.fn(); f(2, out); expect(out).toHaveBeenCalledWith(6);",
            "exposed",
        ),
    ];
    let mut wrong = Vec::new();
    for (index, (head, [old, new], test, expected)) in rows.iter().enumerate() {
        let class = class_of_change(
            &format!("input{index}"),
            &format!("{head}{old}"),
            &format!("{head}{new}"),
            test,
        )?;
        if class != *expected {
            wrong.push(format!("{head}{new}`{test}` reads {class}, not {expected}"));
        }
    }
    if wrong.is_empty() {
        Ok(())
    } else {
        Err(wrong.join("\n"))
    }
}
