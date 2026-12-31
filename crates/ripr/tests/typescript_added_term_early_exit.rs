//! An added (or dropped) additive term needs a witnessing call that reaches
//! the changed line (#18186, RIPR-SPEC-0248 rule 1).
//!
//! `if (n === 5) { return x; } return x + n + n;` against `... x + n;`: the
//! call `wrap(1, 5)` folds `n` to 5, yet it takes the early return, so the
//! changed line never runs and an exact assertion passes on both versions.
//! Every case runs `ripr check`, the production path. Since #18280 and #18872
//! earlier rules withhold most of these; the clause itself is pinned on the
//! unguarded exits and assertion calls that read `exposed` without it, and
//! on the `other-call` control that keeps full credit.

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

/// The classification of the owner's finding and its whole JSON text.
struct OwnerFinding {
    class: String,
    text: String,
}

/// Writes `owner` (the new side) as `src/lib.ts` and `test` as
/// `tests/lib.test.ts`, plus a diff that changes line `line` from `old` to
/// its current text, runs the check, and returns the finding for `name`.
fn owner_finding(
    label: &str,
    owner: &str,
    (line, old): (usize, &str),
    name: &str,
    test: &str,
) -> Result<OwnerFinding, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-early-exit-term-{label}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(root, "src/lib.ts", owner)?;
    write_file(root, "tests/lib.test.ts", test)?;
    let lines: Vec<&str> = owner.lines().collect();
    let new = lines
        .get(line - 1)
        .ok_or_else(|| format!("{label}: owner file has no line {line}"))?;
    if *new == old {
        return Err(format!("{label}: line {line} is unchanged"));
    }
    let mut body = String::new();
    for (index, text) in lines.iter().enumerate() {
        if index + 1 == line {
            body.push_str(&format!("-{old}\n+{new}\n"));
        } else {
            body.push_str(&format!(" {text}\n"));
        }
    }
    let count = lines.len();
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/src/lib.ts b/src/lib.ts\n--- a/src/lib.ts\n+++ b/src/lib.ts\n@@ -1,{count} +1,{count} @@\n{body}"
        ),
    )?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("{label}: run ripr: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "{label}: ripr check exited with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let report: Value = serde_json::from_slice(&output.stdout).map_err(|error| {
        format!(
            "{label}: check output is not JSON ({error}): {}",
            String::from_utf8_lossy(&output.stderr)
        )
    })?;
    let findings = report["findings"]
        .as_array()
        .ok_or_else(|| format!("{label}: no findings array"))?;
    let finding = findings
        .iter()
        .find(|finding| {
            finding["probe"]["owner"]
                .as_str()
                .is_some_and(|owner| owner.ends_with(&format!("::{name}")))
        })
        .ok_or_else(|| format!("{label}: expected a finding for `{name}` in {findings:?}"))?;
    let class = finding["classification"]
        .as_str()
        .ok_or_else(|| format!("{label}: finding has no classification"))?
        .to_string();
    Ok(OwnerFinding {
        class,
        text: finding.to_string(),
    })
}

fn test_file(call: &str, expected: &str) -> String {
    format!(
        "import {{ expect, test }} from 'vitest';\nimport {{ wrap }} from '../src/lib';\ntest('case', () => {{\n  expect({call}).toBe({expected});\n}});\n"
    )
}

const LIMITATION: &str = "may leave through a `return` or `throw` before the changed line";

/// `owner` is the new side; the old side drops the `+ n` term of its last
/// `return`. Returns the class and whether the early-exit limitation shows.
fn classify(
    label: &str,
    guard: &str,
    call: &str,
    expected: &str,
) -> Result<(String, bool), String> {
    let owner = format!(
        "export function wrap(x: number, n: number): number {{\n{guard}\n  return x + n + n;\n}}\n"
    );
    let line = guard.lines().count() + 2;
    let found = owner_finding(
        label,
        &owner,
        (line, "  return x + n;"),
        "wrap",
        &test_file(call, expected),
    )?;
    let limited = found.text.contains(LIMITATION);
    Ok((found.class, limited))
}

fn assert_class(
    label: &str,
    guard: &str,
    call: &str,
    expected: &str,
    want: Want,
) -> Result<(), String> {
    let (got, limited) = classify(label, guard, call, expected)?;
    want.check(label, &got, limited)
}

/// What a case must read. Since #18280 and #18872 earlier rules already
/// withhold credit for most taken exits (`reachable_unrevealed` for an
/// unentered path) and for a sum behind any conditional exit, so the
/// early-exit clause is pinned by what it must never allow.
#[derive(Clone, Copy)]
enum Want {
    /// The call may skip the changed line: never `exposed`.
    NotExposed,
    /// The call provably passes every exit: the early-exit clause must not
    /// withdraw it (other rules may still withhold credit).
    NotWithdrawn,
    /// No exit precedes the changed line: full credit.
    Exposed,
    /// Only the early-exit clause sees this exit (it read `exposed` before
    /// the clause): `weakly_exposed` naming the earlier exit.
    Withdrawn,
}

impl Want {
    fn check(self, label: &str, got: &str, limited: bool) -> Result<(), String> {
        let ok = match self {
            Want::NotExposed => got != "exposed",
            Want::NotWithdrawn => !limited,
            Want::Exposed => got == "exposed" && !limited,
            Want::Withdrawn => got == "weakly_exposed" && limited,
        };
        if ok {
            return Ok(());
        }
        Err(format!(
            "{label}: wanted {}, got {got} (early-exit limitation shown: {limited})",
            match self {
                Want::NotExposed => "not exposed",
                Want::NotWithdrawn => "no early-exit withdrawal",
                Want::Exposed => "exposed",
                Want::Withdrawn => "weakly_exposed naming the early exit",
            }
        ))
    }
}

#[test]
fn a_witnessing_call_that_takes_the_early_return_is_no_witness() -> Result<(), String> {
    for (label, guard) in [
        ("braced", "  if (n === 5) { return x; }"),
        ("braceless", "  if (n === 5) return x;"),
        ("multi-line", "  if (n === 5) {\n    return x;\n  }"),
        ("head-line", "  if (n === 5)\n    return x;"),
        ("throw", "  if (n === 5) throw new Error('five');"),
        (
            "second-exit",
            "  if (n === 9) { return 0; }\n  if (n === 5) { return x; }",
        ),
    ] {
        // `wrap(1, 5)` is 1 on both versions: the changed line never runs.
        assert_class(label, guard, "wrap(1, 5)", "1", Want::NotExposed)?;
    }
    Ok(())
}

#[test]
fn a_witnessing_call_that_passes_the_early_return_is_not_withdrawn() -> Result<(), String> {
    for (label, guard) in [
        ("braced", "  if (n === 5) { return x; }"),
        ("braceless", "  if (n === 5) return x;"),
        ("multi-line", "  if (n === 5) {\n    return x;\n  }"),
        ("throw", "  if (n === 5) throw new Error('five');"),
        (
            "second-exit",
            "  if (n === 9) { return 0; }\n  if (n === 5) { return x; }",
        ),
        // `x` is 1, so the `x > 100` exit is provably not taken.
        ("other-parameter", "  if (x > 100) { return x; }"),
    ] {
        // `wrap(1, 2)` is 3 before and 5 after.
        assert_class(label, guard, "wrap(1, 2)", "5", Want::NotWithdrawn)?;
    }
    Ok(())
}

#[test]
fn an_exit_the_reader_cannot_bound_is_no_witness() -> Result<(), String> {
    for (label, guard) in [
        // `x` is 1, so the `x === 1` exit is taken.
        ("taken-on-other-parameter", "  if (x === 1) { return x; }"),
        ("loop", "  for (const k of [x]) { return k; }"),
    ] {
        assert_class(label, guard, "wrap(1, 2)", "5", Want::NotExposed)?;
    }
    // Neither branch of the chain runs for `n` = 2, as running both versions
    // shows (#21049).
    assert_class(
        "chain",
        "  if (n === 5) { return x; } else if (n === 6) { return x; }",
        "wrap(1, 2)",
        "5",
        Want::Exposed,
    )
}

/// A whole `wrap` owner whose line `line` was `old`; same verdict contract
/// as `assert_class`.
fn assert_owner_class(
    label: &str,
    owner: &str,
    (line, old): (usize, &str),
    (call, expected): (&str, &str),
    want: Want,
) -> Result<(), String> {
    let found = owner_finding(
        label,
        owner,
        (line, old),
        "wrap",
        &test_file(call, expected),
    )?;
    want.check(label, &found.class, found.text.contains(LIMITATION))
}

const HEAD: &str = "export function wrap(x: number, n: number): number {\n";

#[test]
fn a_labeled_break_before_the_changed_line_is_no_witness() -> Result<(), String> {
    let exiting = format!(
        "{HEAD}  let total = x;\n  outer: {{\n    if (n === 5) break outer;\n    total = x + n + n;\n  }}\n  return total;\n}}\n"
    );
    // `wrap(1, 5)` leaves the block before the changed line: 1 on both sides.
    assert_owner_class(
        "label-break",
        &exiting,
        (5, "    total = x + n;"),
        ("wrap(1, 5)", "1"),
        Want::NotExposed,
    )?;
    // The same block without the `break` is not withdrawn.
    let plain = format!(
        "{HEAD}  let total = x;\n  outer: {{\n    if (n === 5) total = 0;\n    total = x + n + n;\n  }}\n  return total;\n}}\n"
    );
    assert_owner_class(
        "label-no-break",
        &plain,
        (5, "    total = x + n;"),
        ("wrap(1, 2)", "5"),
        Want::NotWithdrawn,
    )
}

#[test]
fn a_process_exit_before_the_changed_line_is_an_exit() -> Result<(), String> {
    for (label, guard) in [
        ("process-exit", "  if (n === 5) process.exit(1);"),
        ("deno-exit", "  if (n === 5) { Deno.exit(1); }"),
    ] {
        assert_class(label, guard, "wrap(1, 5)", "1", Want::NotExposed)?;
    }
    // An unguarded exit reads `exposed` without the clause.
    assert_class(
        "bare-exit",
        "  process.exit(1);",
        "wrap(1, 5)",
        "1",
        Want::Withdrawn,
    )?;
    // A guard the call provably misses is not withdrawn.
    assert_class(
        "process-exit-passed",
        "  if (n === 5) process.exit(1);",
        "wrap(1, 2)",
        "5",
        Want::NotWithdrawn,
    )
}

#[test]
fn an_assertion_call_before_the_changed_line_may_throw() -> Result<(), String> {
    for (label, guard) in [
        ("assert", "  assert(n !== 5);"),
        ("invariant", "  invariant(n !== 5, 'five');"),
        ("assert-ok", "  assert.ok(n !== 5);"),
    ] {
        assert_class(label, guard, "wrap(1, 2)", "5", Want::Withdrawn)?;
    }
    // An unrelated call earlier in the owner is not an assertion.
    assert_class(
        "other-call",
        "  const seen = [x].map(String);",
        "wrap(1, 2)",
        "5",
        Want::Exposed,
    )
}

#[test]
fn crlf_owners_read_their_early_exits() -> Result<(), String> {
    let crlf =
        |guard: &str| format!("{HEAD}{guard}\n  return x + n + n;\n}}\n").replace('\n', "\r\n");
    let guard = "  if (n === 5) { return x; }";
    assert_owner_class(
        "crlf-taken",
        &crlf(guard),
        (3, "  return x + n;"),
        ("wrap(1, 5)", "1"),
        Want::NotExposed,
    )?;
    assert_owner_class(
        "crlf-passed",
        &crlf(guard),
        (3, "  return x + n;"),
        ("wrap(1, 2)", "5"),
        Want::NotWithdrawn,
    )
}
