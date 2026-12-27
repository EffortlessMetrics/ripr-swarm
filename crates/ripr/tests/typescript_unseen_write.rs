//! A changed value written to an argument is credited only to a check that can
//! reach it (#21457).
//!
//! An exact check credits an effect it does not name, so `expect(m.size)`, an
//! element that was there before, and a call that has nothing to do with `m`
//! all read as a witness of a changed `m.set("a", 2)`. The rows were run on
//! both versions with Vitest. Every case runs `ripr check`, the production
//! path, once for all rows.

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::path::{Path, PathBuf};

/// `old` became `new` in `save(m)`, in front of `then`. The test runs `setup`
/// and then `check`.
struct Row {
    old: &'static str,
    new: &'static str,
    then: &'static str,
    setup: &'static str,
    check: &'static str,
}

/// These pass on both versions.
const UNSEEN: &[Row] = &[
    Row {
        old: "m.set('a', 1);",
        new: "m.set('a', 2);",
        then: "",
        setup: "const m = new Map(); save(m);",
        check: "expect(Math.max(1, 2)).toBe(2)",
    },
    Row {
        old: "m.set('a', 1);",
        new: "m.set('a', 2);",
        then: "",
        setup: "const m = new Map(); save(m);",
        check: "expect(m.size).toBe(1)",
    },
    Row {
        old: "m.set('a', 1);",
        new: "m.set('a', 2);",
        then: "",
        setup: "const m = new Map(); save(m);",
        check: "expect(m.get('b')).toBe(undefined)",
    },
    Row {
        old: "m.set('a', 1);",
        new: "m.set('a', 2);",
        then: "",
        setup: "const m = new Map(); save(m);",
        check: "expect(add(1, 2)).toBe(3)",
    },
    Row {
        old: "m.set('a', 1);",
        new: "m.set('a', 2);",
        then: "",
        setup: "const other = new Map([['a', 5]]); const m = new Map(); save(m);",
        check: "expect(other.get('a')).toBe(5)",
    },
    Row {
        old: "m.set('a', 1);",
        new: "m.set('a', 2);",
        then: "",
        setup: "const other = [1]; const m = new Map(); save(m);",
        check: "expect(other[0]).toBe(1)",
    },
    Row {
        old: "m.set('a', 1);",
        new: "m.set('a', 2);",
        then: "",
        setup: "save(new Map());",
        check: "expect(add(1, 2)).toBe(3)",
    },
    Row {
        old: "m.set('a', 1);",
        new: "m.set('a', 2);",
        then: "",
        setup: "const m = new Map(); save(m); const r = add(1, 2);",
        check: "expect(r).toBe(3)",
    },
    Row {
        old: "m.push(1);",
        new: "m.push(2);",
        then: "",
        setup: "const m = [7]; save(m);",
        check: "expect(m[0]).toBe(7)",
    },
    Row {
        old: "m.push(1);",
        new: "m.push(2);",
        then: "",
        setup: "const m = [7]; save(m);",
        check: "expect(m.at(0)).toBe(7)",
    },
    Row {
        old: "m.push(1);",
        new: "m.push(2);",
        then: "",
        setup: "const m = [7]; save(m);",
        check: "expect(m.length).toBe(2)",
    },
    Row {
        old: "m.push(1);",
        new: "m.push(2);",
        then: "",
        setup: "const m = [7]; save(m);",
        check: "expect(add(1, 2)).toBe(3)",
    },
    Row {
        old: "m.set('a', 1);",
        new: "m.set('a', 2);",
        then: "",
        setup: "const m = new Map(); save(m);",
        check: "expect(m.get('b')).toBe(7)",
    },
    Row {
        old: "m.set('a', 1);",
        new: "m.set('a', 2);",
        then: "",
        setup: "const m = new Map(); save(m);",
        check: "expect(m.has(\"b\")).toBe(false)",
    },
];

/// These fail on the old version, or ripr cannot rule that out.
const SEEN: &[Row] = &[
    Row {
        old: "m.set('a', 1);",
        new: "m.set('a', 2);",
        then: "",
        setup: "const m = new Map(); save(m);",
        check: "expect(m).toEqual(new Map([['a', 2]]))",
    },
    Row {
        old: "m.set('a', 1);",
        new: "m.set('a', 2);",
        then: "",
        setup: "const m = new Map(); save(m);",
        check: "expect(m.get('a')).toBe(2)",
    },
    Row {
        old: "m.set('a', 1);",
        new: "m.set('a', 2);",
        then: "",
        setup: "const m = new Map(); save(m);",
        check: "expect([...m.values()][0]).toBe(2)",
    },
    Row {
        old: "m.set('a', 1);",
        new: "m.set('a', 2);",
        then: "",
        setup: "const m = new Map(); save(m);",
        check: "expect(read(m)).toBe(2)",
    },
    Row {
        old: "m.set('a', 1);",
        new: "m.set('a', 2);",
        then: "",
        setup: "const m = new Map(); save(m); const r = read(m);",
        check: "expect(r).toBe(2)",
    },
    Row {
        old: "m.set('a', 1);",
        new: "m.set('a', 2);",
        then: "",
        setup: "const m = new Map(); save(m); const r = [...m.values()];",
        check: "expect(r[0]).toBe(2)",
    },
    Row {
        old: "m.set('a', 1);",
        new: "m.set('a', 2);",
        then: "kept.push(m);",
        setup: "const m = new Map(); save(m);",
        check: "expect(first()).toBe(2)",
    },
    Row {
        old: "m.set('a', 1);",
        new: "m.set('a', 2);",
        then: "if (m.get('a') === 2) kept.push(1);",
        setup: "const m = new Map(); save(m);",
        check: "expect(kept.length).toBe(1)",
    },
    Row {
        old: "m.set('a', 1);",
        new: "m.set('a', 2);",
        then: "m.forEach((v) => { total.n = v; });",
        setup: "const m = new Map(); save(m);",
        check: "expect(total.n).toBe(2)",
    },
    Row {
        old: "m.set('a', 1);",
        new: "m.set('a', 2);",
        then: "if (m.get('a') === 2) m.set('b', 1);",
        setup: "const m = new Map(); save(m);",
        check: "expect(m.size).toBe(2)",
    },
    Row {
        old: "m.set('a', 1);",
        new: "m.set('b', 1);",
        then: "m.set('b', 3);",
        setup: "const m = new Map(); save(m);",
        check: "expect(m.size).toBe(1)",
    },
    Row {
        old: "m.set('a', 1);",
        new: "m.set('a', 2);",
        then: "",
        setup: "const m = new Spy(); save(m);",
        check: "expect(seen()).toBe(2)",
    },
    Row {
        old: "m.push(1);",
        new: "m.push(2);",
        then: "",
        setup: "const m = [7]; save(m);",
        check: "expect(m[1]).toBe(2)",
    },
    Row {
        old: "m.push(1);",
        new: "m.push(2);",
        then: "",
        setup: "const m = [7]; save(m);",
        check: "expect(m.at(-1)).toBe(2)",
    },
    Row {
        old: "m.push(1);",
        new: "m.push(1, 2);",
        then: "",
        setup: "const m = [7]; save(m);",
        check: "expect(m.length).toBe(3)",
    },
    Row {
        old: "m.push(1);",
        new: "m.push(2);",
        then: "m.reverse();",
        setup: "const m = [7]; save(m);",
        check: "expect(m[0]).toBe(2)",
    },
    Row {
        old: "m.push(1);",
        new: "m.push(2);",
        then: "",
        setup: "const m = []; save(m);",
        check: "expect(m[0]).toBe(2)",
    },
    Row {
        old: "m.push(1);",
        new: "m.push(next());",
        then: "",
        setup: "const m = [7]; save(m);",
        check: "expect(kept.length).toBe(1)",
    },
    Row {
        old: "m.set('a', 1);",
        new: "m.set('a', 2);",
        then: "",
        setup: "save(m);",
        check: "expect(m.get(key)).toBe(2)",
    },
    Row {
        old: "m.set(KEY, 1);",
        new: "m.set(KEY, 2);",
        then: "",
        setup: "save(m);",
        check: "expect(m.get('b')).toBe(2)",
    },
    Row {
        old: "localStorage.setItem('a', '1');",
        new: "localStorage.setItem('a', '2');",
        then: "",
        setup: "save(m);",
        check: "expect(localStorage.getItem('a')).toBe('2')",
    },
    Row {
        old: "m.set('a', 1);",
        new: "m.set('a', 2);",
        then: "",
        setup: "const m = new Map(); kept.push(m); save(m);",
        check: "expect(first()).toBe(2)",
    },
    Row {
        old: "m.set('a', 1);",
        new: "m.set('a', 2);",
        then: "kept.push(`${m.get('a')}`);",
        setup: "const m = new Map(); save(m);",
        check: "expect(kept.length).toBe(1)",
    },
    Row {
        old: "m.set('a', 1);",
        new: "m.set('a', 2);",
        then: "return m;",
        setup: "const m = new Map(); const r = save(m);",
        check: "expect(first(r)).toBe(2)",
    },
    Row {
        old: "m.set('X-Mode', '1');",
        new: "m.set('X-Mode', '2');",
        then: "",
        setup: "const m = new Headers(); save(m);",
        check: "expect(m.get('x-mode')).toBe('2')",
    },
    Row {
        old: "m.append('X-Mode', '1');",
        new: "m.append('X-Mode', '2');",
        then: "",
        setup: "const m = new Headers(); save(m);",
        check: "expect(m.get('x-mode')).toBe('2')",
    },
    Row {
        old: "m.set('a', 1);",
        new: "m.set('a', 2);",
        then: "m.set('b', m.get('a'));",
        setup: "const m = new Map(); save(m);",
        check: "expect(m.get('b')).toBe(2)",
    },
    Row {
        old: "m.set('a', 1);",
        new: "m.set('a', 2);",
        then: "",
        setup: "const raw = new Map(); const m = new Prefixed(raw); save(m);",
        check: "expect(raw.get('app:a')).toBe(2)",
    },
    Row {
        old: "m.set('a', 1);",
        new: "m.set('a', 2);",
        then: "",
        setup: "const m = new Sum(); save(m);",
        check: "expect(m.get('b')).toBe(2)",
    },
    Row {
        old: "m.set('a', total.n);",
        new: "m.set('a', total.n.valueOf);",
        then: "",
        setup: "const m = new Map(); save(m);",
        check: "expect(m.size).toBe(1)",
    },
    Row {
        old: "m.set('a', 1);",
        new: "m.set('a', 2);",
        then: "",
        setup: "const m = new Map(); save(m);",
        check: "expect(m.size).toBe(1);\n  expect(build()).toBe(2)",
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

const STATE: &str = r#"export const total = { n: 0 };
export const kept: any[] = [];
export const first = (m = kept[0]) => m.get('a');
export const add = (a: number, b: number) => a + b;
export const read = (m: any) => m.get('a');
export const seen = () => kept[0];
export const next = () => kept.push(1);
export class Spy { set(_key: any, value: any) { kept.push(value); } }
export class Prefixed { constructor(private raw: any) {} set(key: any, value: any) { this.raw.set('app:' + key, value); } }
export class Sum { n = 0; set(_key: any, value: any) { this.n += value; } get(_key: any) { return this.n; } }
"#;

/// The class of the changed line of every row, or what is wrong with it.
fn classes(name: &str, rows: &[Row]) -> Result<Vec<String>, String> {
    let import = "import { Prefixed, Spy, Sum } from '../src/state';";
    classes_with(name, rows, import)
}

/// These read weaker than they are, as on `main` before: a check for one value
/// says little about a changed effect (#21501).
const ONE_VALUE: &[Row] = &[
    Row {
        old: "m.set('a', 1);",
        new: "m.set('b', 1);",
        then: "",
        setup: "save(m);",
        check: "expect(m.get('a')).toBeUndefined()",
    },
    Row {
        old: "localStorage.setItem('a', '1');",
        new: "localStorage.setItem('a', '2');",
        then: "",
        setup: "save(m);",
        check: "expect(localStorage.getItem('b')).toBeNull()",
    },
    Row {
        old: "m.set('a', 1);",
        new: "m.set('b', 1);",
        then: "",
        setup: "const m = new Map(); save(m);",
        check: "expect(m.get('a')).toBeUndefined()",
    },
];

/// The same with `import` as one more import of every test file.
fn classes_with(name: &str, rows: &[Row], import: &str) -> Result<Vec<String>, String> {
    let root = std::env::temp_dir().join(format!("ripr-ts-unseen-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(root, "src/state.ts", STATE)?;
    let mut diff = String::new();
    for (index, row) in rows.iter().enumerate() {
        let Row { old, new, .. } = row;
        let file = format!("src/save{index}.ts");
        write_file(
            root,
            &file,
            &format!(
                "import {{ kept, next, total }} from './state';\n\nexport function save(m: any) {{\n  {new}\n  {}\n}}\n\nexport function build() {{\n  const m = new Map();\n  save(m);\n  return m.get('a');\n}}\n",
                row.then
            ),
        )?;
        write_file(
            root,
            &format!("test/save{index}.test.ts"),
            &format!(
                "import {{ expect, test }} from 'vitest';\nimport {{ build, save }} from '../src/save{index}';\nimport {{ add, first, kept, read, seen, total }} from '../src/state';\n{import}\n\ntest('saves', () => {{\n  {}\n  {};\n}});\n",
                row.setup.replace("; ", ";\n  "),
                row.check
            ),
        )?;
        diff.push_str(&format!(
            "diff --git a/{file} b/{file}\n--- a/{file}\n+++ b/{file}\n@@ -4,1 +4,1 @@\n-  {old}\n+  {new}\n"
        ));
    }
    write_file(root, "change.diff", &diff)?;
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
    let report: Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("parse ripr check JSON: {error}"))?;
    let findings = report["findings"].as_array().ok_or("no findings")?;
    (0..rows.len())
        .map(|index| {
            let file = format!("src/save{index}.ts");
            findings
                .iter()
                .find(|finding| {
                    finding["probe"]["line"].as_u64() == Some(4)
                        && finding["probe"]["file"]
                            .as_str()
                            .is_some_and(|path| path.replace('\\', "/").ends_with(&file))
                })
                .and_then(|finding| {
                    let class = finding["classification"].as_str()?;
                    Some(class.to_string())
                })
                .ok_or_else(|| format!("no finding in {file}"))
        })
        .collect()
}

fn assert_all(name: &str, rows: &[Row], expected: &str) -> Result<(), String> {
    let wrong: Vec<String> = classes(name, rows)?
        .into_iter()
        .zip(rows)
        .filter(|(class, _)| class != expected)
        .map(|(class, row)| {
            format!(
                "`{}` then `{}`; test `{}` `{}` reads {class}",
                row.new, row.then, row.setup, row.check
            )
        })
        .collect();
    if wrong.is_empty() {
        Ok(())
    } else {
        Err(format!("expected {expected}:\n{}", wrong.join("\n")))
    }
}

#[test]
fn a_check_that_cannot_reach_the_written_value_stays_a_gap() -> Result<(), String> {
    assert_all("gap", UNSEEN, "weakly_exposed")
}

#[test]
fn a_check_that_may_reach_the_written_value_keeps_its_credit() -> Result<(), String> {
    assert_all("credit", SEEN, "exposed")
}

#[test]
fn a_check_for_one_value_stays_a_gap_beside_a_changed_effect() -> Result<(), String> {
    assert_all("one-value", ONE_VALUE, "weakly_exposed")
}

/// `Map` is another class where the test file imports one.
#[test]
fn an_imported_map_keeps_its_credit() -> Result<(), String> {
    let row = |check| Row {
        old: "m.set('a', 1);",
        new: "m.set('a', 2);",
        then: "",
        setup: "const m = new Map(); save(m);",
        check,
    };
    let rows = [
        row("expect(m.get('b')).toBe(2)"),
        row("expect(m.size).toBe(1)"),
    ];
    let class = |import: &str, name: &str| classes_with(name, &rows, import);
    assert_eq!(
        class("import { Sum as Map } from '../src/state';", "own-map")?,
        ["exposed", "exposed"]
    );
    assert_eq!(
        class("import { Sum } from '../src/state';", "plain-map")?,
        ["weakly_exposed", "weakly_exposed"]
    );
    Ok(())
}
