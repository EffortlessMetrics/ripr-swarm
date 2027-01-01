//! #20277: an exact pin of a call whose literal arguments take an earlier
//! return confirms nothing about a later changed return line.
//!
//! `parse("-1")` returns at `if s.starts_with('-') { return Err(..); }`, so
//! the added tail lines `.ok()` and `.ok_or(E::Other)` never run for it, and
//! `assert_eq!(parse("-1"), Err(E::Invalid(0)))` passes on both versions.
//! Those tail findings must not read `exposed`. A call that reaches the tail,
//! and a guard the arguments do not decide, keep today's reading.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok;

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        if let Ok(()) = std::fs::remove_dir_all(&self.0) {}
    }
}

fn write(root: &Path, file: &str, text: &str) -> Result<(), String> {
    let path = root.join(file);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("create {file}: {error}"))?;
    }
    std::fs::write(&path, text).map_err(|error| format!("write {file}: {error}"))
}

/// A crate with `old` as the base `src/lib.rs`, `new` as the head, and
/// `test` as `tests/t.rs`.
fn materialize(old: &str, new: &str, test: &str) -> Result<(TempDirGuard, PathBuf), String> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-tail-after-earlier-exit-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let guard = TempDirGuard(root.clone());
    write(
        &root,
        "Cargo.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    write(&root, "src/lib.rs", old)?;
    write(&root, "tests/t.rs", test)?;
    fixture_git_ok(&root, &["init", "-q", "-b", "main"])?;
    fixture_git_ok(&root, &["config", "core.autocrlf", "false"])?;
    fixture_git_ok(&root, &["config", "commit.gpgsign", "false"])?;
    fixture_git_ok(&root, &["config", "user.name", "fixture"])?;
    fixture_git_ok(&root, &["config", "user.email", "fixture@example.invalid"])?;
    fixture_git_ok(&root, &["add", "-A"])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "base"])?;
    write(&root, "src/lib.rs", new)?;
    fixture_git_ok(&root, &["add", "-A"])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "head"])?;
    Ok((guard, root))
}

/// `(line, family, class)` for every `return_value` and `error_path`
/// finding on a line from `lines`.
fn findings(
    old: &str,
    new: &str,
    test: &str,
    lines: &[u64],
) -> Result<Vec<(u64, String, String)>, String> {
    let (_guard, root) = materialize(old, new, test)?;
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(&root)
        .args(["check", "--quiet", "--base", "HEAD~1", "--format", "json"])
        .output()
        .map_err(|error| format!("spawn ripr: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "check failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let json: serde_json::Value =
        serde_json::from_slice(&output.stdout).map_err(|error| format!("JSON: {error}"))?;
    let all = json["findings"]
        .as_array()
        .ok_or_else(|| format!("no findings: {json}"))?;
    let selected: Vec<(u64, String, String)> = all
        .iter()
        .filter_map(|finding| {
            let line = finding["probe"]["line"].as_u64()?;
            let family = finding["probe"]["family"].as_str()?;
            (lines.contains(&line) && matches!(family, "return_value" | "error_path")).then(|| {
                (
                    line,
                    family.to_string(),
                    finding["classification"]
                        .as_str()
                        .unwrap_or_default()
                        .to_string(),
                )
            })
        })
        .collect();
    if selected.is_empty() {
        return Err(format!("no return finding on lines {lines:?}: {json}"));
    }
    Ok(selected)
}

const ENUM: &str =
    "#[derive(Debug, PartialEq)]\npub enum E {\n    Invalid(usize),\n    Other,\n}\n\n";

fn parse_old() -> String {
    format!(
        "{ENUM}pub fn parse(s: &str) -> Result<u32, E> {{\n    s.parse().ok()\n        .ok_or(E::Invalid(0))\n}}\n"
    )
}

/// The issue's edit: a new `starts_with` guard, and two added tail lines
/// (lines 13 and 14) that turn every tail error into `E::Other`.
fn parse_new() -> String {
    format!(
        "{ENUM}pub fn parse(s: &str) -> Result<u32, E> {{\n    if s.starts_with('-') {{\n        return Err(E::Invalid(0));\n    }}\n    s.parse().ok()\n        .ok_or(E::Invalid(0))\n        .ok()\n        .ok_or(E::Other)\n}}\n"
    )
}

const TAIL_LINES: &[u64] = &[13, 14];

fn assert_withheld(found: &[(u64, String, String)], what: &str) -> Result<(), String> {
    if found.iter().any(|(_, _, class)| class == "exposed") {
        return Err(format!(
            "{what}: a pin of a call that returns before the line must not credit it: {found:?}"
        ));
    }
    Ok(())
}

#[test]
fn a_str_guard_the_call_takes_withholds_credit_from_the_added_tail() -> Result<(), String> {
    let found = findings(
        &parse_old(),
        &parse_new(),
        "use app::*;\n\n#[test]\nfn negative_is_invalid() {\n    assert_eq!(parse(\"-1\"), Err(E::Invalid(0)));\n}\n",
        TAIL_LINES,
    )?;
    assert_withheld(&found, "parse(\"-1\")")?;
    if !found.iter().all(|(_, _, class)| class == "weakly_exposed") {
        return Err(format!("the tail lines read weakly_exposed: {found:?}"));
    }
    Ok(())
}

#[test]
fn a_crate_qualified_or_let_bound_call_is_read_the_same_way() -> Result<(), String> {
    for test in [
        "#[test]\nfn negative_is_invalid() {\n    assert_eq!(app::parse(\"-1\"), Err(app::E::Invalid(0)));\n}\n",
        "use app::*;\n\n#[test]\nfn negative_is_invalid() {\n    let got = parse(\"-1\");\n    assert_eq!(got, Err(E::Invalid(0)));\n}\n",
    ] {
        let found = findings(&parse_old(), &parse_new(), test, TAIL_LINES)?;
        assert_withheld(&found, test)?;
    }
    Ok(())
}

const GUARD_OLD: &str = "#[derive(Debug, PartialEq)]\npub enum E {\n    Invalid(usize),\n    Other,\n}\n\npub fn check(n: i32) -> Result<u32, E> {\n    if n < 0 {\n        return Err(E::Invalid(0));\n    }\n    Err(E::Other)\n}\n";
const GUARD_NEW: &str = "#[derive(Debug, PartialEq)]\npub enum E {\n    Invalid(usize),\n    Other,\n}\n\npub fn check(n: i32) -> Result<u32, E> {\n    if n < 0 {\n        return Err(E::Invalid(0));\n    }\n    Err(E::Invalid(1))\n}\n";

#[test]
fn an_integer_guard_the_call_takes_withholds_credit_from_the_changed_tail() -> Result<(), String> {
    let found = findings(
        GUARD_OLD,
        GUARD_NEW,
        "use app::*;\n\n#[test]\nfn t() {\n    assert_eq!(check(-1), Err(E::Invalid(0)));\n}\n",
        &[11],
    )?;
    assert_withheld(&found, "check(-1)")
}

#[test]
fn a_call_that_reaches_the_changed_tail_keeps_its_credit() -> Result<(), String> {
    for test in [
        "use app::*;\n\n#[test]\nfn t() {\n    assert_eq!(check(5), Err(E::Invalid(1)));\n}\n",
        "use app::*;\n\n#[test]\nfn t() {\n    assert_eq!(check(0), Err(E::Invalid(1)));\n}\n",
        "use app::*;\n\n#[test]\nfn t() {\n    assert_eq!(check(-1), Err(E::Invalid(0)));\n    assert_eq!(check(5), Err(E::Invalid(1)));\n}\n",
    ] {
        let found = findings(GUARD_OLD, GUARD_NEW, test, &[11])?;
        if !found.iter().any(|(_, _, class)| class == "exposed") {
            return Err(format!(
                "{test}: a call that reaches the tail must keep credit: {found:?}"
            ));
        }
    }
    Ok(())
}

#[test]
fn a_guard_the_arguments_do_not_decide_keeps_the_reading() -> Result<(), String> {
    let old = GUARD_OLD.replace("n < 0", "n < limit()");
    let new = GUARD_NEW.replace("n < 0", "n < limit()");
    let helper = "\nfn limit() -> i32 {\n    0\n}\n";
    let found = findings(
        &format!("{old}{helper}"),
        &format!("{new}{helper}"),
        "use app::*;\n\n#[test]\nfn t() {\n    assert_eq!(check(5), Err(E::Invalid(1)));\n}\n",
        &[11],
    )?;
    if !found.iter().any(|(_, _, class)| class == "exposed") {
        return Err(format!("an undecided guard keeps credit: {found:?}"));
    }
    Ok(())
}

/// #20277 review: a taken guard that calls the owner again through a
/// same-file helper (`return h();` with `fn h() { few(10) }`) does run the
/// changed line, so the pin keeps its credit, even though the owner's own
/// body never names itself.
#[test]
fn a_guard_that_calls_the_owner_again_through_a_helper_keeps_its_credit() -> Result<(), String> {
    let head = "#[derive(Debug, PartialEq)]\npub enum E {\n    A,\n    B,\n}\n\nfn h() -> Result<i32, E> {\n    few(10)\n}\n\npub fn few(n: i32) -> Result<i32, E> {\n    if n < 0 {\n        return h();\n    }\n    Err(E::B)\n}\n";
    let found = findings(
        &head.replace("Err(E::B)\n}", "Err(E::A)\n}"),
        head,
        "use app::*;\n\n#[test]\nfn t() {\n    assert_eq!(few(-1), Err(E::B));\n}\n",
        &[15],
    )?;
    if !found.iter().any(|(_, _, class)| class == "exposed") {
        return Err(format!(
            "few(-1) runs the changed line through h: {found:?}"
        ));
    }
    // The `&str` guard of the issue, taken into a helper that parses again.
    let helper = "\nfn h() -> Result<u32, E> {\n    parse(\"x\")\n}\n";
    let found = findings(
        &format!("{}{helper}", parse_old()),
        &format!(
            "{}{helper}",
            parse_new().replace("return Err(E::Invalid(0));", "return h();")
        ),
        "use app::*;\n\n#[test]\nfn t() {\n    assert_eq!(parse(\"-1\"), Err(E::Other));\n}\n",
        TAIL_LINES,
    )?;
    if !found.iter().any(|(_, _, class)| class == "exposed") {
        return Err(format!(
            "parse(\"-1\") reaches the tail through h: {found:?}"
        ));
    }
    // The same re-entry through a `macro_rules!` body instead of a function.
    let head = "#[derive(Debug, PartialEq)]\npub enum E {\n    A,\n    B,\n}\n\nmacro_rules! h {\n    () => {\n        few(10)\n    };\n}\n\npub fn few(n: i32) -> Result<i32, E> {\n    if n < 0 {\n        return h!();\n    }\n    Err(E::B)\n}\n";
    let found = findings(
        &head.replace("Err(E::B)\n}", "Err(E::A)\n}"),
        head,
        "use app::*;\n\n#[test]\nfn t() {\n    assert_eq!(few(-1), Err(E::B));\n}\n",
        &[17],
    )?;
    if !found.iter().any(|(_, _, class)| class == "exposed") {
        return Err(format!(
            "few(-1) runs the changed line through h!: {found:?}"
        ));
    }
    Ok(())
}

/// #23526: `check(-1)` leaves at `if n < 0`, so a `matches!` pin of its
/// variant shows nothing about the error the later `if n > 100` guard
/// returns (line 12), although `check(200)` enters that guard.
fn range_check(big: &str) -> String {
    format!(
        "#[derive(Debug, PartialEq)]\npub enum E {{\n    Negative,\n    TooBig,\n}}\n\npub fn check(n: i32) -> Result<i32, E> {{\n    if n < 0 {{\n        return Err(E::Negative);\n    }}\n    if n > 100 {{\n        return Err(E::{big});\n    }}\n    Ok(n)\n}}\n"
    )
}

const CHANGED_ERROR_LINE: &[u64] = &[12];

fn range_test(body: &str) -> String {
    format!("use app::*;\n\n#[test]\nfn rejects_out_of_range() {{\n{body}}}\n")
}

#[test]
fn a_matches_pin_of_a_call_that_returns_earlier_withholds_credit() -> Result<(), String> {
    for body in [
        "    assert!(check(200).is_err());\n    assert!(matches!(check(-1), Err(E::Negative)));\n",
        "    assert!(matches!(check(200), Err(_)));\n    assert!(matches!(check(-1), Err(E::Negative)));\n",
        "    assert!(check(200).is_err());\n    let got = check(-1);\n    assert!(matches!(got, Err(E::Negative)));\n",
        "    assert!(check(200).is_err());\n    assert!(matches!(check(-1), Err(E::Negative)), \"negative\");\n",
        "    assert!(check(200).is_err());\n    assert!(std::matches!(check(-1), Err(E::Negative)));\n",
        "    assert!(check(200).is_err());\n    assert!(/* early */ matches!(check(-1), Err(E::Negative) | Err(E::Negative)));\n",
    ] {
        let found = findings(
            &range_check("TooBig"),
            &range_check("Negative"),
            &range_test(body),
            CHANGED_ERROR_LINE,
        )?;
        assert_withheld(&found, body)?;
        // The `return_value` finding may read lower still; `assert_withheld`
        // already holds it below `exposed`.
        let errors: Vec<_> = found
            .iter()
            .filter(|(_, family, _)| family == "error_path")
            .collect();
        if errors.is_empty() || !errors.iter().all(|(_, _, class)| class == "weakly_exposed") {
            return Err(format!(
                "{body}: the changed error reads weakly_exposed: {found:?}"
            ));
        }
    }
    Ok(())
}

#[test]
fn a_matches_pin_of_a_call_that_enters_the_changed_guard_keeps_its_credit() -> Result<(), String> {
    for body in [
        "    assert!(matches!(check(200), Err(E::Negative)));\n",
        "    assert!(matches!(check(200), Err(E::Negative)));\n    assert!(matches!(check(-1), Err(E::Negative)));\n",
        "    let got = check(200);\n    assert!(matches!(got, Err(E::Negative)));\n    assert!(matches!(check(-1), Err(E::Negative)));\n",
        "    assert_eq!(check(200), Err(E::Negative));\n    assert!(matches!(check(-1), Err(E::Negative)));\n",
        // A guard is code: it may check the call that enters the guard. (The
        // same guard reading a bound `let big = check(200)` is withheld by the
        // shared-error rule of #22314, not by this one, so it has no row.)
        "    assert!(matches!(check(-1), Err(E::Negative) if check(200) == Err(E::Negative)));\n",
        // The binding may hold the entering call's value by then.
        "    let mut got = check(-1);\n    got.clone_from(&check(200));\n    assert!(matches!(got, Err(E::Negative)));\n",
        "    let got = check(-1);\n    assert!(got.is_err());\n    for got in [check(200)] {\n        assert!(matches!(got, Err(E::Negative)));\n    }\n",
        // (A test-local closure named like the owner is withheld by #22314
        // on `main` already, so it has no row here either.)
    ] {
        let found = findings(
            &range_check("TooBig"),
            &range_check("Negative"),
            &range_test(body),
            CHANGED_ERROR_LINE,
        )?;
        if !found.iter().all(|(_, _, class)| class == "exposed") {
            return Err(format!(
                "{body}: a pin of the call that enters the guard keeps exposed: {found:?}"
            ));
        }
    }
    Ok(())
}
