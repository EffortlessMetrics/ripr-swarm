//! Everyday shapes keep their verdicts: a test that gives the same answer
//! before and after the edit is not credited `exposed`, and a test that
//! fails on the edit is (#21212, plain-shape sweep).
//!
//! Each case is one small function, one edited line and one test. The test
//! tool's verdict was checked when the case was made: pytest, Vitest or
//! `cargo test` passes on the old line, and on the new line it passes when
//! `catches` is false and fails when it is true. These are the cases the
//! sweep already reads correctly, so a change that loses one of them
//! regresses an everyday shape. Shapes the sweep still reads wrongly are
//! tracked on #21137, #21365, #21370 and #21212, and are not pinned here.
//! The full sweep is `shape_sweep.py` under the sweep's project folder.
//!
//! Static evidence only: no case here claims a runtime mutation outcome.

#![cfg(all(
    feature = "lang-python",
    feature = "lang-typescript",
    feature = "lang-rust"
))]

use ripr::app::{CheckInput, Mode, OutputFormat, check_workspace_with_config, render_check};
use ripr::config::RiprConfig;
use ripr::domain::LanguageId;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Clone, Copy, Debug)]
enum Language {
    Python,
    TypeScript,
    Rust,
}

use Language::{Python, Rust, TypeScript};

struct Case {
    language: Language,
    /// Whether the test fails on the new line.
    catches: bool,
    /// The function before the edit.
    source: &'static str,
    old: &'static str,
    new: &'static str,
    test: &'static str,
}

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-everyday-shape-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).map_err(|error| error.to_string())?;
        Ok(Self(path))
    }

    fn write(&self, name: &str, text: &str) -> Result<(), String> {
        let path = self.0.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(path, text).map_err(|error| error.to_string())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The classifications of the findings on the edited file.
fn classifications(case: &Case) -> Result<Vec<String>, String> {
    let (owner, test_path, id) = match case.language {
        Python => ("shape.py", "tests/test_shape.py", LanguageId::Python),
        TypeScript => ("src/shape.ts", "src/shape.test.ts", LanguageId::TypeScript),
        Rust => ("src/lib.rs", "tests/shape.rs", LanguageId::Rust),
    };
    let line = case
        .source
        .lines()
        .position(|text| text == case.old)
        .map(|at| at + 1)
        .ok_or("the source must hold the old line once")?;
    let edited = case.source.replacen(case.old, case.new, 1);
    let scratch = Scratch::create()?;
    match case.language {
        Python => scratch.write("tests/__init__.py", "")?,
        TypeScript => scratch.write(
            "package.json",
            "{\"name\":\"p\",\"type\":\"module\",\"devDependencies\":{\"vitest\":\"^5.0.0\"}}\n",
        )?,
        Rust => scratch.write(
            "Cargo.toml",
            "[package]\nname = \"p\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\n",
        )?,
    }
    scratch.write(owner, &edited)?;
    scratch.write(test_path, case.test)?;
    let diff = format!(
        "diff --git a/{owner} b/{owner}\n--- a/{owner}\n+++ b/{owner}\n@@ -{line},1 +{line},1 @@\n-{}\n+{}\n",
        case.old, case.new
    );
    scratch.write("change.diff", &diff)?;
    let mut config = RiprConfig::default();
    config.languages.enabled = vec![id];
    let report = check_workspace_with_config(
        CheckInput {
            root: scratch.0.clone(),
            diff_file: Some(scratch.0.join("change.diff")),
            mode: Mode::Fast,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        },
        &config,
    )?;
    let json: Value = serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
        .map_err(|error| error.to_string())?;
    let findings = json["findings"].as_array().ok_or("missing findings")?;
    let on_owner: Vec<String> = findings
        .iter()
        .filter(|finding| {
            finding["probe"]["file"]
                .as_str()
                .is_some_and(|file| Path::new(file).ends_with(owner))
        })
        .filter_map(|finding| finding["classification"].as_str().map(str::to_string))
        .collect();
    if on_owner.is_empty() {
        return Err(format!("no finding on the edited file: {json}"));
    }
    Ok(on_owner)
}

#[test]
fn everyday_shapes_keep_their_verdicts() -> Result<(), String> {
    let mut wrong = Vec::new();
    for case in CASES {
        let found = classifications(case)?;
        let credited = found.iter().any(|class| class == "exposed");
        if credited != case.catches {
            wrong.push(format!(
                "{:?} `{}` -> `{}` (test {} the edit) reads {found:?}",
                case.language,
                case.old.trim(),
                case.new.trim(),
                if case.catches {
                    "catches"
                } else {
                    "cannot tell"
                },
            ));
        }
    }
    if wrong.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "{} of {} cases changed verdict:\n{}",
            wrong.len(),
            CASES.len(),
            wrong.join("\n")
        ))
    }
}

#[test]
fn the_cases_hold_both_directions_for_each_language() {
    for language in [Python, TypeScript, Rust] {
        let of = |catches: bool| {
            CASES
                .iter()
                .filter(|case| {
                    std::mem::discriminant(&case.language) == std::mem::discriminant(&language)
                        && case.catches == catches
                })
                .count()
        };
        assert!(
            of(true) >= 5 && of(false) >= 5,
            "{language:?} needs both kinds of case"
        );
    }
}

const CASES: &[Case] = &[
    Case {
        language: Python,
        catches: false,
        source: r#"def f(x):
    return x > 100
"#,
        old: r#"    return x > 100"#,
        new: r#"    return x >= 100"#,
        test: r#"from shape import f


def test_f():
    assert f(0) == False
"#,
    },
    Case {
        language: Python,
        catches: false,
        source: r#"def f(x):
    return x < 100
"#,
        old: r#"    return x < 100"#,
        new: r#"    return x <= 100"#,
        test: r#"from shape import f


def test_f():
    assert f(0) == True
"#,
    },
    Case {
        language: Python,
        catches: false,
        source: r#"def f(x):
    return x >= 100
"#,
        old: r#"    return x >= 100"#,
        new: r#"    return x > 100"#,
        test: r#"from shape import f


def test_f():
    assert f(0) == False
"#,
    },
    Case {
        language: Python,
        catches: false,
        source: r#"def f(x):
    return x <= 100
"#,
        old: r#"    return x <= 100"#,
        new: r#"    return x < 100"#,
        test: r#"from shape import f


def test_f():
    assert f(0) == True
"#,
    },
    Case {
        language: Python,
        catches: false,
        source: r#"def f(x):
    if x > 100:
        return 1
    return 0
"#,
        old: r#"    if x > 100:"#,
        new: r#"    if x >= 100:"#,
        test: r#"from shape import f


def test_f():
    assert f(0) == 0
"#,
    },
    Case {
        language: Python,
        catches: false,
        source: r#"def f(x, y):
    t = 0
    for i in range(y):
        t += i
    return t > 100
"#,
        old: r#"    return t > 100"#,
        new: r#"    return t >= 100"#,
        test: r#"from shape import f


def test_f():
    assert f(0, 0) == False
"#,
    },
    Case {
        language: Python,
        catches: false,
        source: r#"def f(x):
    return 'hi' if x > 100 else 'lo'
"#,
        old: r#"    return 'hi' if x > 100 else 'lo'"#,
        new: r#"    return 'hi' if x >= 100 else 'lo'"#,
        test: r#"from shape import f


def test_f():
    assert f(0) == 'lo'
"#,
    },
    Case {
        language: Python,
        catches: false,
        source: r#"def f(x):
    if x < 100:
        return 1
    return 0
"#,
        old: r#"    if x < 100:"#,
        new: r#"    if x <= 100:"#,
        test: r#"from shape import f


def test_f():
    assert f(0) == 1
"#,
    },
    Case {
        language: Python,
        catches: false,
        source: r#"def f(x, y):
    t = 0
    for i in range(y):
        t += i
    return t < 100
"#,
        old: r#"    return t < 100"#,
        new: r#"    return t <= 100"#,
        test: r#"from shape import f


def test_f():
    assert f(0, 0) == True
"#,
    },
    Case {
        language: Python,
        catches: false,
        source: r#"def f(x):
    return 'hi' if x < 100 else 'lo'
"#,
        old: r#"    return 'hi' if x < 100 else 'lo'"#,
        new: r#"    return 'hi' if x <= 100 else 'lo'"#,
        test: r#"from shape import f


def test_f():
    assert f(0) == 'hi'
"#,
    },
    Case {
        language: TypeScript,
        catches: false,
        source: r#"export function f(x: number) {
  return x > 100;
}
"#,
        old: r#"  return x > 100;"#,
        new: r#"  return x >= 100;"#,
        test: r#"import { it, expect } from 'vitest';
import { f } from './shape';

it('f', () => {
  expect(f(0)).toBe(false);
});
"#,
    },
    Case {
        language: TypeScript,
        catches: false,
        source: r#"export function f(x: number) {
  return (x) > 100;
}
"#,
        old: r#"  return (x) > 100;"#,
        new: r#"  return (x) >= 100;"#,
        test: r#"import { it, expect } from 'vitest';
import { f } from './shape';

it('f', () => {
  expect(f(0)).toBe(false);
});
"#,
    },
    Case {
        language: TypeScript,
        catches: false,
        source: r#"export function f(x: number) {
  return x + 1 > 100;
}
"#,
        old: r#"  return x + 1 > 100;"#,
        new: r#"  return x + 1 >= 100;"#,
        test: r#"import { it, expect } from 'vitest';
import { f } from './shape';

it('f', () => {
  expect(f(0)).toBe(false);
});
"#,
    },
    Case {
        language: TypeScript,
        catches: false,
        source: r#"export function f(x: number) {
  return 2 * x > 100;
}
"#,
        old: r#"  return 2 * x > 100;"#,
        new: r#"  return 2 * x >= 100;"#,
        test: r#"import { it, expect } from 'vitest';
import { f } from './shape';

it('f', () => {
  expect(f(0)).toBe(false);
});
"#,
    },
    Case {
        language: TypeScript,
        catches: false,
        source: r#"export function f(x: number) {
  return x * x > 100;
}
"#,
        old: r#"  return x * x > 100;"#,
        new: r#"  return x * x >= 100;"#,
        test: r#"import { it, expect } from 'vitest';
import { f } from './shape';

it('f', () => {
  expect(f(0)).toBe(false);
});
"#,
    },
    Case {
        language: TypeScript,
        catches: false,
        source: r#"export function f(x: number) {
  return Math.floor(x / 2) > 100;
}
"#,
        old: r#"  return Math.floor(x / 2) > 100;"#,
        new: r#"  return Math.floor(x / 2) >= 100;"#,
        test: r#"import { it, expect } from 'vitest';
import { f } from './shape';

it('f', () => {
  expect(f(0)).toBe(false);
});
"#,
    },
    Case {
        language: TypeScript,
        catches: false,
        source: r#"export function f(x: number, y: number) {
  return x - y > 100;
}
"#,
        old: r#"  return x - y > 100;"#,
        new: r#"  return x - y >= 100;"#,
        test: r#"import { it, expect } from 'vitest';
import { f } from './shape';

it('f', () => {
  expect(f(0, 0)).toBe(false);
});
"#,
    },
    Case {
        language: TypeScript,
        catches: false,
        source: r#"export function f(x: number) {
  return x < 100;
}
"#,
        old: r#"  return x < 100;"#,
        new: r#"  return x <= 100;"#,
        test: r#"import { it, expect } from 'vitest';
import { f } from './shape';

it('f', () => {
  expect(f(0)).toBe(true);
});
"#,
    },
    Case {
        language: TypeScript,
        catches: false,
        source: r#"export function f(x: number) {
  return (x) < 100;
}
"#,
        old: r#"  return (x) < 100;"#,
        new: r#"  return (x) <= 100;"#,
        test: r#"import { it, expect } from 'vitest';
import { f } from './shape';

it('f', () => {
  expect(f(0)).toBe(true);
});
"#,
    },
    Case {
        language: TypeScript,
        catches: false,
        source: r#"export function f(x: number) {
  return x + 1 < 100;
}
"#,
        old: r#"  return x + 1 < 100;"#,
        new: r#"  return x + 1 <= 100;"#,
        test: r#"import { it, expect } from 'vitest';
import { f } from './shape';

it('f', () => {
  expect(f(0)).toBe(true);
});
"#,
    },
    Case {
        language: Rust,
        catches: false,
        source: r#"pub fn f(x: i64) -> bool {
    x > 100
}
"#,
        old: r#"    x > 100"#,
        new: r#"    x >= 100"#,
        test: r#"use p::f;

#[test]
fn test_f() {
    assert_eq!(f(0), false);
}
"#,
    },
    Case {
        language: Rust,
        catches: false,
        source: r#"pub fn f(x: i64) -> bool {
    (x) > 100
}
"#,
        old: r#"    (x) > 100"#,
        new: r#"    (x) >= 100"#,
        test: r#"use p::f;

#[test]
fn test_f() {
    assert_eq!(f(0), false);
}
"#,
    },
    Case {
        language: Rust,
        catches: false,
        source: r#"pub fn f(x: i64) -> bool {
    x + 1 > 100
}
"#,
        old: r#"    x + 1 > 100"#,
        new: r#"    x + 1 >= 100"#,
        test: r#"use p::f;

#[test]
fn test_f() {
    assert_eq!(f(0), false);
}
"#,
    },
    Case {
        language: Rust,
        catches: false,
        source: r#"pub fn f(x: i64) -> bool {
    2 * x > 100
}
"#,
        old: r#"    2 * x > 100"#,
        new: r#"    2 * x >= 100"#,
        test: r#"use p::f;

#[test]
fn test_f() {
    assert_eq!(f(0), false);
}
"#,
    },
    Case {
        language: Rust,
        catches: false,
        source: r#"pub fn f(x: i64) -> bool {
    x * x > 100
}
"#,
        old: r#"    x * x > 100"#,
        new: r#"    x * x >= 100"#,
        test: r#"use p::f;

#[test]
fn test_f() {
    assert_eq!(f(0), false);
}
"#,
    },
    Case {
        language: Rust,
        catches: false,
        source: r#"pub fn f(x: i64) -> bool {
    x / 2 > 100
}
"#,
        old: r#"    x / 2 > 100"#,
        new: r#"    x / 2 >= 100"#,
        test: r#"use p::f;

#[test]
fn test_f() {
    assert_eq!(f(0), false);
}
"#,
    },
    Case {
        language: Rust,
        catches: false,
        source: r#"pub fn f(x: i64, y: i64) -> bool {
    x - y > 100
}
"#,
        old: r#"    x - y > 100"#,
        new: r#"    x - y >= 100"#,
        test: r#"use p::f;

#[test]
fn test_f() {
    assert_eq!(f(0, 0), false);
}
"#,
    },
    Case {
        language: Rust,
        catches: false,
        source: r#"pub fn f(x: i64) -> bool {
    x < 100
}
"#,
        old: r#"    x < 100"#,
        new: r#"    x <= 100"#,
        test: r#"use p::f;

#[test]
fn test_f() {
    assert_eq!(f(0), true);
}
"#,
    },
    Case {
        language: Rust,
        catches: false,
        source: r#"pub fn f(x: i64) -> bool {
    (x) < 100
}
"#,
        old: r#"    (x) < 100"#,
        new: r#"    (x) <= 100"#,
        test: r#"use p::f;

#[test]
fn test_f() {
    assert_eq!(f(0), true);
}
"#,
    },
    Case {
        language: Rust,
        catches: false,
        source: r#"pub fn f(x: i64) -> bool {
    x + 1 < 100
}
"#,
        old: r#"    x + 1 < 100"#,
        new: r#"    x + 1 <= 100"#,
        test: r#"use p::f;

#[test]
fn test_f() {
    assert_eq!(f(0), true);
}
"#,
    },
    Case {
        language: Python,
        catches: true,
        source: r#"def f(x):
    return x > 100
"#,
        old: r#"    return x > 100"#,
        new: r#"    return x >= 100"#,
        test: r#"from shape import f


def test_f():
    assert f(100) == False
"#,
    },
    Case {
        language: Python,
        catches: true,
        source: r#"def f(x):
    return (x) > 100
"#,
        old: r#"    return (x) > 100"#,
        new: r#"    return (x) >= 100"#,
        test: r#"from shape import f


def test_f():
    assert f(100) == False
"#,
    },
    Case {
        language: Python,
        catches: true,
        source: r#"def f(x):
    return x + 1 > 100
"#,
        old: r#"    return x + 1 > 100"#,
        new: r#"    return x + 1 >= 100"#,
        test: r#"from shape import f


def test_f():
    assert f(99) == False
"#,
    },
    Case {
        language: Python,
        catches: true,
        source: r#"def f(x):
    return 2 * x > 100
"#,
        old: r#"    return 2 * x > 100"#,
        new: r#"    return 2 * x >= 100"#,
        test: r#"from shape import f


def test_f():
    assert f(50) == False
"#,
    },
    Case {
        language: Python,
        catches: true,
        source: r#"def f(x):
    return x * x > 100
"#,
        old: r#"    return x * x > 100"#,
        new: r#"    return x * x >= 100"#,
        test: r#"from shape import f


def test_f():
    assert f(10) == False
"#,
    },
    Case {
        language: Python,
        catches: true,
        source: r#"def f(x):
    return x // 2 > 100
"#,
        old: r#"    return x // 2 > 100"#,
        new: r#"    return x // 2 >= 100"#,
        test: r#"from shape import f


def test_f():
    assert f(200) == False
"#,
    },
    Case {
        language: Python,
        catches: true,
        source: r#"def f(x, y):
    return x - y > 100
"#,
        old: r#"    return x - y > 100"#,
        new: r#"    return x - y >= 100"#,
        test: r#"from shape import f


def test_f():
    assert f(100, 0) == False
"#,
    },
    Case {
        language: Python,
        catches: true,
        source: r#"def f(x):
    return x < 100
"#,
        old: r#"    return x < 100"#,
        new: r#"    return x <= 100"#,
        test: r#"from shape import f


def test_f():
    assert f(100) == False
"#,
    },
    Case {
        language: Python,
        catches: true,
        source: r#"def f(x):
    return (x) < 100
"#,
        old: r#"    return (x) < 100"#,
        new: r#"    return (x) <= 100"#,
        test: r#"from shape import f


def test_f():
    assert f(100) == False
"#,
    },
    Case {
        language: Python,
        catches: true,
        source: r#"def f(x):
    return x + 1 < 100
"#,
        old: r#"    return x + 1 < 100"#,
        new: r#"    return x + 1 <= 100"#,
        test: r#"from shape import f


def test_f():
    assert f(99) == False
"#,
    },
    Case {
        language: TypeScript,
        catches: true,
        source: r#"export function f(x: number) {
  return x > 100;
}
"#,
        old: r#"  return x > 100;"#,
        new: r#"  return x >= 100;"#,
        test: r#"import { it, expect } from 'vitest';
import { f } from './shape';

it('f', () => {
  expect(f(100)).toBe(false);
});
"#,
    },
    Case {
        language: TypeScript,
        catches: true,
        source: r#"export function f(x: number) {
  return x < 100;
}
"#,
        old: r#"  return x < 100;"#,
        new: r#"  return x <= 100;"#,
        test: r#"import { it, expect } from 'vitest';
import { f } from './shape';

it('f', () => {
  expect(f(100)).toBe(false);
});
"#,
    },
    Case {
        language: TypeScript,
        catches: true,
        source: r#"export function f(x: number) {
  return x >= 100;
}
"#,
        old: r#"  return x >= 100;"#,
        new: r#"  return x > 100;"#,
        test: r#"import { it, expect } from 'vitest';
import { f } from './shape';

it('f', () => {
  expect(f(100)).toBe(true);
});
"#,
    },
    Case {
        language: TypeScript,
        catches: true,
        source: r#"export function f(x: number) {
  return x <= 100;
}
"#,
        old: r#"  return x <= 100;"#,
        new: r#"  return x < 100;"#,
        test: r#"import { it, expect } from 'vitest';
import { f } from './shape';

it('f', () => {
  expect(f(100)).toBe(true);
});
"#,
    },
    Case {
        language: TypeScript,
        catches: true,
        source: r#"export function f(x: number, flag: boolean) {
  return x > 100 && flag;
}
"#,
        old: r#"  return x > 100 && flag;"#,
        new: r#"  return x >= 100 && flag;"#,
        test: r#"import { it, expect } from 'vitest';
import { f } from './shape';

it('f', () => {
  expect(f(100, true)).toBe(false);
});
"#,
    },
    Case {
        language: TypeScript,
        catches: true,
        source: r#"export function f(x: number, flag: boolean) {
  return !(x > 100) && flag;
}
"#,
        old: r#"  return !(x > 100) && flag;"#,
        new: r#"  return !(x >= 100) && flag;"#,
        test: r#"import { it, expect } from 'vitest';
import { f } from './shape';

it('f', () => {
  expect(f(100, true)).toBe(true);
});
"#,
    },
    Case {
        language: TypeScript,
        catches: true,
        source: r#"export function f(x: number, flag: boolean) {
  return x < 100 && flag;
}
"#,
        old: r#"  return x < 100 && flag;"#,
        new: r#"  return x <= 100 && flag;"#,
        test: r#"import { it, expect } from 'vitest';
import { f } from './shape';

it('f', () => {
  expect(f(100, true)).toBe(false);
});
"#,
    },
    Case {
        language: TypeScript,
        catches: true,
        source: r#"export function f(x: number, flag: boolean) {
  return !(x < 100) && flag;
}
"#,
        old: r#"  return !(x < 100) && flag;"#,
        new: r#"  return !(x <= 100) && flag;"#,
        test: r#"import { it, expect } from 'vitest';
import { f } from './shape';

it('f', () => {
  expect(f(100, true)).toBe(true);
});
"#,
    },
    Case {
        language: TypeScript,
        catches: true,
        source: r#"export function f(x: number, flag: boolean) {
  return x > 100 || flag;
}
"#,
        old: r#"  return x > 100 || flag;"#,
        new: r#"  return x >= 100 || flag;"#,
        test: r#"import { it, expect } from 'vitest';
import { f } from './shape';

it('f', () => {
  expect(f(100, false)).toBe(false);
});
"#,
    },
    Case {
        language: TypeScript,
        catches: true,
        source: r#"export function f(x: number, flag: boolean) {
  return !(x > 100) || flag;
}
"#,
        old: r#"  return !(x > 100) || flag;"#,
        new: r#"  return !(x >= 100) || flag;"#,
        test: r#"import { it, expect } from 'vitest';
import { f } from './shape';

it('f', () => {
  expect(f(100, false)).toBe(true);
});
"#,
    },
    Case {
        language: Rust,
        catches: true,
        source: r#"pub fn f(x: i64) -> bool {
    x > 100
}
"#,
        old: r#"    x > 100"#,
        new: r#"    x >= 100"#,
        test: r#"use p::f;

#[test]
fn test_f() {
    assert_eq!(f(100), false);
}
"#,
    },
    Case {
        language: Rust,
        catches: true,
        source: r#"pub fn f(x: i64) -> bool {
    x + 1 > 100
}
"#,
        old: r#"    x + 1 > 100"#,
        new: r#"    x + 1 >= 100"#,
        test: r#"use p::f;

#[test]
fn test_f() {
    assert_eq!(f(99), false);
}
"#,
    },
    Case {
        language: Rust,
        catches: true,
        source: r#"pub fn f(x: i64) -> bool {
    2 * x > 100
}
"#,
        old: r#"    2 * x > 100"#,
        new: r#"    2 * x >= 100"#,
        test: r#"use p::f;

#[test]
fn test_f() {
    assert_eq!(f(50), false);
}
"#,
    },
    Case {
        language: Rust,
        catches: true,
        source: r#"pub fn f(x: i64) -> bool {
    x * x > 100
}
"#,
        old: r#"    x * x > 100"#,
        new: r#"    x * x >= 100"#,
        test: r#"use p::f;

#[test]
fn test_f() {
    assert_eq!(f(10), false);
}
"#,
    },
    Case {
        language: Rust,
        catches: true,
        source: r#"pub fn f(x: i64) -> bool {
    x / 2 > 100
}
"#,
        old: r#"    x / 2 > 100"#,
        new: r#"    x / 2 >= 100"#,
        test: r#"use p::f;

#[test]
fn test_f() {
    assert_eq!(f(200), false);
}
"#,
    },
    Case {
        language: Rust,
        catches: true,
        source: r#"pub fn f(x: i64, y: i64) -> bool {
    x - y > 100
}
"#,
        old: r#"    x - y > 100"#,
        new: r#"    x - y >= 100"#,
        test: r#"use p::f;

#[test]
fn test_f() {
    assert_eq!(f(100, 0), false);
}
"#,
    },
    Case {
        language: Rust,
        catches: true,
        source: r#"pub fn f(x: i64) -> bool {
    x < 100
}
"#,
        old: r#"    x < 100"#,
        new: r#"    x <= 100"#,
        test: r#"use p::f;

#[test]
fn test_f() {
    assert_eq!(f(100), false);
}
"#,
    },
    Case {
        language: Rust,
        catches: true,
        source: r#"pub fn f(x: i64) -> bool {
    x + 1 < 100
}
"#,
        old: r#"    x + 1 < 100"#,
        new: r#"    x + 1 <= 100"#,
        test: r#"use p::f;

#[test]
fn test_f() {
    assert_eq!(f(99), false);
}
"#,
    },
    Case {
        language: Rust,
        catches: true,
        source: r#"pub fn f(x: i64) -> bool {
    2 * x < 100
}
"#,
        old: r#"    2 * x < 100"#,
        new: r#"    2 * x <= 100"#,
        test: r#"use p::f;

#[test]
fn test_f() {
    assert_eq!(f(50), false);
}
"#,
    },
    Case {
        language: Rust,
        catches: true,
        source: r#"pub fn f(x: i64) -> bool {
    x * x < 100
}
"#,
        old: r#"    x * x < 100"#,
        new: r#"    x * x <= 100"#,
        test: r#"use p::f;

#[test]
fn test_f() {
    assert_eq!(f(10), false);
}
"#,
    },
];
