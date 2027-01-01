//! An assertion that names what the changed line and another line of the
//! owner both name, on a call not shown to run the changed line (#23808; RIPR-SPEC-0159 shared-name match).
//!
//! `assert_eq!(f(2), u64::MAX)` shares `MAX` with an edited
//! `return u64::MAX;`, yet it passes before and after the edit when `f(2)`
//! leaves through another exit. Each case writes a small crate, changes one
//! line and reads the return-value finding through `check_workspace`.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-shared-name-exit-reach-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(path.join("src")).map_err(|error| error.to_string())?;
        std::fs::create_dir_all(path.join("tests")).map_err(|error| error.to_string())?;
        Ok(Self(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const MANIFEST: &str =
    "[package]\nname = \"pr\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n";

/// Where a case's one test lives.
#[derive(Clone, Copy, Debug)]
enum Form {
    /// A `mod tests` with `use super::*;` at the end of `src/lib.rs`.
    Unit,
    /// `tests/api.rs` with `use pr::*;`.
    Integration,
}

/// The class of the return-value finding when `src/lib.rs` is `lib` with the
/// line `was` turned into `now`, under one test holding `body`.
fn class_after(
    lib: &str,
    (was, now): (&str, &str),
    form: Form,
    body: &str,
) -> Result<String, String> {
    let changed = lib
        .lines()
        .position(|line| line == was)
        .ok_or_else(|| format!("premise: `{was}` is a line of {lib}"))?;
    let mut after = lib.replacen(was, now, 1);
    let mut integration = String::new();
    match form {
        Form::Unit => after.push_str(&format!(
            "\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn pins() {{\n        {body}\n    }}\n}}\n"
        )),
        Form::Integration => {
            integration = format!("use pr::*;\n\n#[test]\nfn pins() {{\n    {body}\n}}\n");
        }
    }
    let scratch = Scratch::create()?;
    let line = changed + 1;
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{line},1 +{line},1 @@\n-{was}\n+{now}\n"
    );
    for (path, text) in [
        ("Cargo.toml", MANIFEST),
        ("src/lib.rs", after.as_str()),
        ("tests/api.rs", integration.as_str()),
        ("change.diff", diff.as_str()),
    ] {
        std::fs::write(scratch.0.join(path), text).map_err(|error| error.to_string())?;
    }
    let report = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(scratch.0.join("change.diff")),
        mode: Mode::Fast,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let json: Value = serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
        .map_err(|error| error.to_string())?;
    json["findings"]
        .as_array()
        .ok_or("missing findings")?
        .iter()
        .find(|finding| finding["probe"]["family"] == "return_value")
        .and_then(|finding| finding["classification"].as_str())
        .map(str::to_string)
        .ok_or_else(|| format!("no return_value finding: {json}"))
}

type Case<'a> = (&'a str, &'a str, (&'a str, &'a str), Form, &'a str);

/// Every case has `class` when `credited` is false, or is `exposed` when true.
fn assert_cases(cases: &[Case<'_>], credited: bool) -> Result<(), String> {
    let mut wrong = Vec::new();
    for (name, lib, edit, form, body) in cases {
        let class = class_after(lib, *edit, *form, body)?;
        if (class == "exposed") != credited {
            wrong.push(format!("{name} ({form:?}): {class}"));
        }
    }
    assert!(wrong.is_empty(), "credited={credited} expected: {wrong:#?}");
    Ok(())
}

const LET_ELSE: &str = "pub fn f(a: u64) -> u64 {
    let Some(x) = a.checked_mul(3) else {
        return u64::MAX;
    };
    x.saturating_add(u64::MAX)
}
";
const GUARD: &str = "pub fn f(a: u64) -> u64 {
    if a > 10 {
        return u64::MAX;
    }
    u64::MAX
}
";
const WRAPPED: &str = "fn f(a: u64) -> u64 {
    if a > 10 {
        return u64::MAX;
    }
    u64::MAX
}

pub fn w(a: u64) -> u64 {
    f(a)
}
";
const LENGTH: &str = "pub fn f(s: &str) -> u64 {
    if s.len() > 10 {
        return u64::MAX;
    }
    u64::MAX
}
";
const MAX_EDIT: (&str, &str) = ("        return u64::MAX;", "        return u64::MAX - 1;");
const CONST_PATH: &str = "pub const K: u64 = 5;

pub fn f(a: u64) -> u64 {
    if a.count_ones() > 10 {
        return crate::K;
    }
    crate::K
}
";
const CONST_PATH_EDIT: (&str, &str) = ("        return crate::K;", "        return crate::K - 1;");
const PIN_MAX: &str = "assert_eq!(f(2), u64::MAX);";

#[test]
fn a_shared_name_on_a_call_not_shown_to_run_the_line_is_not_credited() -> Result<(), String> {
    use Form::{Integration, Unit};
    assert_cases(
        &[
            ("let-else", LET_ELSE, MAX_EDIT, Unit, PIN_MAX),
            ("let-else", LET_ELSE, MAX_EDIT, Integration, PIN_MAX),
            (
                "super:: spelling",
                GUARD,
                MAX_EDIT,
                Unit,
                "assert_eq!(super::f(2), u64::MAX);",
            ),
            (
                "crate:: spelling",
                GUARD,
                MAX_EDIT,
                Unit,
                "assert_eq!(crate::f(2), u64::MAX);",
            ),
            (
                "wrapper",
                WRAPPED,
                MAX_EDIT,
                Unit,
                "assert_eq!(w(2), u64::MAX);",
            ),
            (
                "length guard",
                LENGTH,
                MAX_EDIT,
                Unit,
                "assert_eq!(f(\"ab\"), u64::MAX);",
            ),
            (
                "const path",
                CONST_PATH,
                CONST_PATH_EDIT,
                Unit,
                "assert_eq!(f(2), crate::K);",
            ),
        ],
        false,
    )
}

#[test]
fn a_call_that_takes_the_guard_stays_credited() -> Result<(), String> {
    use Form::{Integration, Unit};
    let pin = "assert_eq!(f(20), u64::MAX);";
    assert_cases(
        &[
            ("bare", GUARD, MAX_EDIT, Unit, pin),
            ("bare", GUARD, MAX_EDIT, Integration, pin),
            (
                "super:: spelling",
                GUARD,
                MAX_EDIT,
                Unit,
                "assert_eq!(super::f(20), u64::MAX);",
            ),
            (
                "wrapper",
                WRAPPED,
                MAX_EDIT,
                Unit,
                "assert_eq!(w(20), u64::MAX);",
            ),
        ],
        true,
    )
}

#[test]
fn a_shared_name_that_still_tells_the_line_apart_stays_credited() -> Result<(), String> {
    let tail = "pub const LIMIT: u64 = 1000;

pub fn f(a: u64) -> u64 {
    let _ = a;
    return LIMIT;
}
";
    let wrapped = "pub const LIMIT: u64 = 1000;

fn f(a: u64) -> u64 {
    let _ = a;
    return LIMIT;
}

pub fn w(a: u64) -> u64 {
    f(a)
}
";
    let filled = "pub const LIMIT: u64 = 1000;

pub fn f(a: u64) -> Option<u64> {
    let y = a.checked_mul(3)?;
    Some(y + LIMIT)
}
";
    let parsed = "#[derive(Debug, PartialEq)]
pub struct Size(pub u64);

impl std::str::FromStr for Size {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if text.is_empty() {
            return Err(String::new());
        }
        let n = text.parse::<u64>().map_err(|_| String::new())?;
        Ok(Size(n))
    }
}
";
    let only_here = "pub const LIMIT: u64 = 1000;

pub fn f(a: u64) -> u64 {
    if a.count_ones() > 1 {
        return LIMIT;
    }
    0
}
";
    let edit = ("    return LIMIT;", "    return LIMIT - 1;");
    assert_cases(
        &[
            ("tail", tail, edit, Form::Unit, "assert_eq!(f(2), LIMIT);"),
            (
                "tail behind a wrapper",
                wrapped,
                edit,
                Form::Unit,
                "assert_eq!(w(2), LIMIT);",
            ),
            (
                "reached through a trait method",
                parsed,
                ("        Ok(Size(n))", "        Ok(Size(n + 1))"),
                Form::Unit,
                "assert_eq!(\"5\".parse::<Size>(), Ok(Size(5)));",
            ),
            (
                "a trait method called by its type path",
                parsed,
                ("        Ok(Size(n))", "        Ok(Size(n + 1))"),
                Form::Unit,
                "use std::str::FromStr as _;\n        assert_eq!(Size::from_str(\"5\").unwrap(), Size(5));",
            ),
            (
                "a name only the changed line spells",
                only_here,
                ("        return LIMIT;", "        return LIMIT - 1;"),
                Form::Unit,
                "assert_eq!(f(7), LIMIT);",
            ),
            (
                "filled result",
                filled,
                ("    Some(y + LIMIT)", "    Some(y + LIMIT - 1)"),
                Form::Unit,
                "assert_eq!(f(2), Some(6 + LIMIT));",
            ),
        ],
        true,
    )
}
