//! A TypeScript edit that swaps the class of a `throw`, where the tests check
//! only its message, starts a repair that adds the class to one of them
//! (#22006). Each closing case follows the printed repair to a closed gap.

#![cfg(feature = "lang-typescript")]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/mod.rs"]
mod common;

use common::fixture_git::fixture_git_ok;

struct TempRoot(PathBuf);

impl Drop for TempRoot {
    fn drop(&mut self) {
        if let Ok(()) = fs::remove_dir_all(&self.0) {}
    }
}

static COUNTER: AtomicU64 = AtomicU64::new(0);

const OLD: &str = "throw new RangeError(\"width is below zero\");";
const NEW: &str = "throw new TypeError(\"width is below zero\");";
const PACKAGE: &str = "{\"name\":\"p\",\"type\":\"module\",\"scripts\":{\"test\":\"vitest run\"},\"devDependencies\":{\"vitest\":\"^3.0.0\"}}";
/// One test that checks the value, and one that checks the message.
const TESTS: &str = "import { expect, test } from \"vitest\";\nimport { area } from \"../src\";\n\ntest(\"area\", () => {\n  expect(area(2, 3)).toBe(6);\n});\n\ntest(\"below zero\", () => {\n  expect(() => area(-1, 2)).toThrow(\"width is below zero\");\n});\n";
const SHAPE: &str = "expect(() => area(-1, 2)).toThrow(TypeError)";

/// `area` with one guard clause that runs `statement`.
fn guarded(statement: &str) -> String {
    format!(
        "export function area(w: number, h: number): number {{\n  if (w < 0) {{\n    {statement}\n  }}\n  return w * h;\n}}\n"
    )
}

struct Case<'a> {
    base: String,
    head: String,
    tests: String,
    /// Files both commits hold; one named here replaces the default.
    extra: &'a [(&'a str, &'a str)],
    /// Files the second commit writes as well.
    head_extra: &'a [(&'a str, &'a str)],
    /// Files the second commit deletes.
    deleted: &'a [&'a str],
    /// The folder of the package, empty or ending in `/`.
    package: &'a str,
}

impl Default for Case<'_> {
    fn default() -> Self {
        Self {
            base: guarded(OLD),
            head: guarded(NEW),
            tests: TESTS.to_string(),
            extra: &[],
            head_extra: &[],
            deleted: &[],
            package: "",
        }
    }
}

fn write(root: &Path, relative: &str, text: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| format!("{}: {error}", parent.display()))?;
    }
    fs::write(&path, text).map_err(|error| format!("{}: {error}", path.display()))
}

fn repository(case: &Case<'_>) -> Result<TempRoot, String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-throw-class-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&root).map_err(|error| format!("{}: {error}", root.display()))?;
    let guard = TempRoot(root);
    let root = guard.0.as_path();
    let at = |path: &str| format!("{}{path}", case.package);
    write(root, ".gitignore", "node_modules/\ntarget/\n")?;
    write(root, &at("package.json"), PACKAGE)?;
    write(root, &at("src/index.ts"), "export * from \"./area\";\n")?;
    write(root, &at("src/area.ts"), &case.base)?;
    write(root, &at("test/area.test.ts"), &case.tests)?;
    for (path, text) in case.extra {
        write(root, path, text)?;
    }
    fixture_git_ok(root, &["init", "-q", "-b", "main"])?;
    fixture_git_ok(root, &["config", "user.name", "RIPR test"])?;
    fixture_git_ok(root, &["config", "user.email", "ripr@example.invalid"])?;
    fixture_git_ok(root, &["add", "."])?;
    fixture_git_ok(root, &["commit", "-q", "-m", "base"])?;
    write(root, &at("src/area.ts"), &case.head)?;
    for (path, text) in case.head_extra {
        write(root, path, text)?;
    }
    for path in case.deleted {
        fs::remove_file(root.join(path)).map_err(|error| format!("{path}: {error}"))?;
    }
    fixture_git_ok(root, &["commit", "-q", "-am", "change"])?;
    Ok(guard)
}

fn ripr(root: &Path, args: &[&str]) -> Result<Output, String> {
    Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(args)
        .current_dir(root)
        .output()
        .map_err(|error| format!("ripr {args:?}: {error}"))
}

fn text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// The gap ID of the start `ripr check` prints, and its whole output.
fn printed_start(root: &Path) -> Result<(Option<String>, String), String> {
    let human = text(&ripr(root, &["check", "--root", ".", "--base", "HEAD~1"])?);
    if !human.contains("src/area.ts") {
        return Err(format!("the change got no finding:\n{human}"));
    }
    let gap = human
        .split_once("ripr agent repair --gap-id ")
        .and_then(|(_, rest)| rest.split_whitespace().next())
        .map(str::to_string);
    Ok((gap, human))
}

/// The file of the test to edit, and the verify command, of the one packet.
fn packet(root: &Path) -> Result<(String, String), String> {
    let output = ripr(
        root,
        &[
            "check", "--root", ".", "--base", "HEAD~1", "--format", "json",
        ],
    )?;
    let json: serde_json::Value =
        serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
    let packet = json["findings"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|finding| &finding["typescript_repair_packet"])
        .find(|packet| packet.is_object())
        .ok_or_else(|| format!("no packet:\n{json:#}"))?;
    let field = |name: &str| packet[name].as_str().map(str::to_string);
    field("target_test")
        .and_then(|test| Some(test.split_once("::")?.0.to_string()))
        .zip(field("verify_command"))
        .ok_or_else(|| format!("no target or command:\n{packet:#}"))
}

fn closes(label: &str, case: &Case<'_>) -> Result<(), String> {
    closes_with(label, case, SHAPE)
}

fn closes_with(label: &str, case: &Case<'_>, shape: &str) -> Result<(), String> {
    let guard = repository(case)?;
    let root = guard.0.as_path();
    let (gap, human) = printed_start(root)?;
    let gap = gap.ok_or_else(|| format!("{label}: no repair is offered:\n{human}"))?;
    if !human.contains(shape) {
        return Err(format!("{label}: the check is not named:\n{human}"));
    }
    let start = ripr(
        root,
        &[
            "agent", "repair", "--root", ".", "--base", "HEAD~1", "--gap-id", &gap, "--phase",
            "before",
        ],
    )?;
    if !start.status.success() || !text(&start).contains(shape) {
        return Err(format!("{label}: the start fails:\n{}", text(&start)));
    }
    let target = format!("{}test/area.test.ts", case.package);
    let (file, command) = packet(root)?;
    if file != target || !command.ends_with(" vitest run test/area.test.ts") {
        return Err(format!("{label}: edits {file}, runs {command}"));
    }
    let message = "toThrow(\"width is below zero\");\n";
    let tests = case
        .tests
        .replace(message, &format!("{message}  {shape};\n"));
    write(root, &target, &tests)?;
    fixture_git_ok(root, &["commit", "-q", "-am", "test"])?;
    let done = text(&ripr(root, &["continue", "--root", "."])?);
    if !done.contains("closed: weakly_exposed -> exposed") {
        return Err(format!("{label}: the gap stays open:\n{done}"));
    }
    Ok(())
}

fn refuses(label: &str, case: &Case<'_>) -> Result<(), String> {
    let guard = repository(case)?;
    let root = guard.0.as_path();
    // Another finding of the diff may take the printed start.
    let json = text(&ripr(
        root,
        &[
            "check", "--root", ".", "--base", "HEAD~1", "--format", "json",
        ],
    )?);
    if json.contains("typescript_error_class_pin") {
        return Err(format!("{label}: the class is pinned:\n{json}"));
    }
    match printed_start(root)? {
        (None, _) => Ok(()),
        (Some(gap), human) => Err(format!("{label}: {gap} is offered:\n{human}")),
    }
}

#[test]
fn a_swapped_class_closes_in_the_test_that_checks_the_message() -> Result<(), String> {
    closes("through the index file", &Case::default())?;
    closes(
        "imported directly",
        &Case {
            tests: TESTS.replace("\"../src\"", "\"../src/area\""),
            ..Case::default()
        },
    )?;
    closes(
        "a message over two lines with a value in it",
        &Case {
            base: guarded("throw new RangeError(\n      `width is below zero: ${w}`,\n    );"),
            head: guarded("throw new TypeError(\n      `width is below zero: ${w}`,\n    );"),
            ..Case::default()
        },
    )?;
    // The call and the test it goes into belong together: `tall` is local.
    closes_with(
        "a call with a local of its test",
        &Case {
            tests: TESTS.replace(
                "  expect(() => area(-1, 2))",
                "  const tall = 2;\n  expect(() => area(-1, tall))",
            ),
            ..Case::default()
        },
        "expect(() => area(-1, tall)).toThrow(TypeError)",
    )?;
    // The call decides, not the text: `area(-1, 2)` stops at the first guard.
    closes(
        "a later throw has the same text",
        &Case {
            base: with_second_throw(OLD),
            head: with_second_throw(NEW),
            ..Case::default()
        },
    )?;
    closes(
        "the message is a constant of the module",
        &Case {
            base: format!(
                "const LOW = \"width is below zero\";\n\n{}",
                guarded("throw new RangeError(LOW);")
            ),
            head: format!(
                "const LOW = \"width is below zero\";\n\n{}",
                guarded("throw new TypeError(LOW);")
            ),
            ..Case::default()
        },
    )?;
    let plan = |factor: u8| {
        format!(
            "import {{ area }} from \"./area\";\n\nexport function plan(w: number) {{\n  return area(w, 1) * {factor};\n}}\n"
        )
    };
    closes(
        "a caller with its own export changes as well",
        &Case {
            extra: &[("src/plan.ts", plan(1).as_str())],
            head_extra: &[("src/plan.ts", plan(2).as_str())],
            ..Case::default()
        },
    )?;
    let released = |version: &str| {
        PACKAGE.replacen(
            "\"name\":\"p\",",
            &format!("\"name\":\"p\",\n  \"version\": \"{version}\",\n  "),
            1,
        )
    };
    closes(
        "the package gets a new version",
        &Case {
            extra: &[("package.json", released("1.0.0").as_str())],
            head_extra: &[("package.json", released("1.0.1").as_str())],
            ..Case::default()
        },
    )?;
    // The removed line holds the function's name, but only as text.
    closes(
        "the message names the function",
        &Case {
            base: guarded("throw new RangeError(\"area: width is below zero\"); // area"),
            head: guarded("throw new TypeError(\"area: width is below zero\"); // area"),
            ..Case::default()
        },
    )?;
    closes_with(
        "a table of calls",
        &Case {
            tests: TESTS
                .replace(
                    "test(\"below zero\", () =>",
                    "test.each([[-1]])(\"below zero %s\", (w) =>",
                )
                .replace("area(-1, 2)", "area(w, 2)"),
            ..Case::default()
        },
        "expect(() => area(-1, 2)).toThrow(TypeError)",
    )?;
    // This file loads `area`, not the other way round.
    closes(
        "a caller throws the same text",
        &Case {
            extra: &[(
                "src/plan.ts",
                "import { area } from \"./area\";\n\nexport function plan(w: number) {\n  if (w < 0) {\n    throw new RangeError(\"width is below zero\");\n  }\n  return area(w, 1);\n}\n",
            )],
            ..Case::default()
        },
    )?;
    let inline = |statement: &str| {
        format!(
            "export function area(w: number, h: number): number {{\n  if (w < 0) {statement}\n  return w * h;\n}}\n"
        )
    };
    closes(
        "the guard and throw share one line",
        &Case {
            base: inline(OLD),
            head: inline(NEW),
            ..Case::default()
        },
    )?;
    let with_throws = |statement: &str| {
        format!(
            "/**\n * @throws {{RangeError}}\n */\n{}",
            guarded(statement).trim_start()
        )
    };
    closes(
        "the jsdoc throw tag changes with the throw",
        &Case {
            base: with_throws(OLD),
            head: with_throws(NEW).replace("RangeError", "TypeError"),
            ..Case::default()
        },
    )?;
    let with_adjacent_throws = |statement: &str, throws_class: &str| {
        format!(
            "export function area(w: number, h: number): number {{\n  if (w < 0) {{\n    /** @throws {{{throws_class}}} */\n    {statement}\n  }}\n  return w * h;\n}}\n"
        )
    };
    closes(
        "a jsdoc tag adjacent to the throw in one hunk",
        &Case {
            base: with_adjacent_throws(OLD, "RangeError"),
            head: with_adjacent_throws(NEW, "TypeError"),
            ..Case::default()
        },
    )?;
    closes_with(
        "the test wraps the call in a block",
        &Case {
            tests: TESTS.replace(
                "expect(() => area(-1, 2))",
                "expect(() => { area(-1, 2); })",
            ),
            ..Case::default()
        },
        "expect(() => { area(-1, 2); }).toThrow(TypeError)",
    )?;
    closes_with(
        "the test imports the owner under an alias",
        &Case {
            tests: TESTS
                .replace("import { area }", "import { area as compute }")
                .replace("area(-1, 2)", "compute(-1, 2)"),
            ..Case::default()
        },
        "expect(() => compute(-1, 2)).toThrow(TypeError)",
    )?;
    Ok(())
}

/// Four shapes that used to miss the throw-class repair start (#22153).
#[test]
fn edge_shapes_still_refuse_when_the_guard_or_body_also_changes() -> Result<(), String> {
    let inline = |condition: &str, statement: &str| {
        format!(
            "export function area(w: number, h: number): number {{\n  if ({condition}) {statement}\n  return w * h;\n}}\n"
        )
    };
    refuses(
        "the one-line guard condition changes too",
        &Case {
            base: inline("w < 0", OLD),
            head: inline("w <= 0", NEW),
            ..Case::default()
        },
    )?;
    let with_throws = |statement: &str| {
        format!(
            "/**\n * @throws {{RangeError}}\n */\n{}",
            guarded(statement).trim_start()
        )
    };
    refuses(
        "a comment and a statement both change",
        &Case {
            base: with_throws(OLD),
            head: with_throws(NEW)
                .replace("RangeError", "TypeError")
                .replace("return w * h", "return w * h + 0"),
            ..Case::default()
        },
    )?;
    refuses(
        "a shadowed import alias",
        &Case {
            tests: TESTS
                .replace("import { area }", "import { area as compute }")
                .replace("area(-1, 2)", "compute(-1, 2)")
                .replace(
                    "test(\"below zero\", () => {",
                    "test(\"below zero\", () => {\n  const compute = () => 0;",
                ),
            ..Case::default()
        },
    )
}

/// `area` with a second guard, on the height, that throws the same text.
fn with_second_throw(statement: &str) -> String {
    guarded(statement).replace(
        "  return",
        "  if (h < 0) {\n    throw new Error(\"width is below zero\");\n  }\n  return",
    )
}

/// `area` with an earlier guard, `condition`, that throws the new class.
fn with_low_guard(condition: &str, statement: &str) -> String {
    guarded(statement).replacen(
        "  if (w",
        &format!(
            "  if ({condition}) {{\n    throw new TypeError(\"width is below zero\");\n  }}\n  if (w"
        ),
        1,
    )
}

/// The call may fail with the message before or without the changed `throw`,
/// so a class named beside it need not hold on the new code.
#[test]
fn no_start_when_the_call_may_not_run_the_changed_throw() -> Result<(), String> {
    const CALL: &str = "area(-1, 2)).toThrow(\"width is below zero\")";
    let helped = |statement: &str| {
        format!(
            "import {{ check }} from \"./check\";\n\n{}",
            guarded(statement).replace("  if (w", "  check(w);\n  if (w")
        )
    };
    let caught = |statement: &str| {
        guarded(statement)
            .replace("  if (w", "  try {\n  if (w")
            .replace(
                "  return",
                "  } catch (error) {\n    throw error;\n  }\n  return",
            )
    };
    let wrapped = |statement: &str| {
        format!(
            "import {{ named }} from \"./check\";\n\n{}",
            guarded(statement)
                .replace("  if (w", "  return named(() => {\n  if (w")
                .replace("h;\n}", "h;\n  });\n}")
        )
    };
    // `NaN` passes the guard; the helper then says the same in other words.
    let finite = |statement: &str| {
        format!(
            "function finite(name: string, v: number) {{\n  if (!Number.isFinite(v)) throw new RangeError(`${{name}} is below zero`);\n}}\n\n{}",
            guarded(statement).replace("  return", "  finite(\"width\", w);\n  return")
        )
    };
    // The options object throws the old class while the error is built.
    let optioned = |statement: &str| {
        format!(
            "const options = {{\n  get cause() {{\n    throw new RangeError(\"width is below zero\");\n  }},\n}};\n\n{}",
            guarded(&statement.replace("zero\")", "zero\", options)"))
        )
    };
    let read = |statement: &str| {
        guarded(statement)
            .replace("w: number", "read: () => number")
            .replace("  if (w", "  const w = read();\n  if (w")
    };
    let check = "export function check(w: number) {\n  if (w < 0) {\n    throw new RangeError(\"width is below zero\");\n  }\n  return w;\n}\n\nexport function named<T>(run: () => T): T {\n  try {\n    return run();\n  } catch (error) {\n    throw new Error(`area: ${(error as Error).message}`);\n  }\n}\n";
    let once = TESTS
        .replace("expect, test", "expect, test, vi")
        .replace("area(2, 3)", "area(() => 2, 3)")
        .replace(
            "  expect(() => area(-1,",
            "  const read = vi.fn().mockReturnValueOnce(-1);\n  expect(() => area(read,",
        );
    for (label, base, head, tests) in [
        (
            "the call runs the other throw",
            with_second_throw(OLD),
            with_second_throw(NEW),
            TESTS.replace(CALL, &CALL.replace("-1, 2", "2, -1")),
        ),
        (
            "a helper checks first",
            helped(OLD),
            helped(NEW),
            TESTS.to_string(),
        ),
        (
            "a catch around the throw",
            caught(OLD),
            caught(NEW),
            TESTS.to_string(),
        ),
        (
            "a wrapper rewrites the error",
            wrapped(OLD),
            wrapped(NEW),
            TESTS.to_string(),
        ),
        (
            "a later helper says the same",
            finite(OLD),
            finite(NEW),
            TESTS.replace(CALL, &CALL.replace("-1", "NaN")),
        ),
        ("a stub answers once", read(OLD), read(NEW), once),
        (
            "building the error throws",
            optioned(OLD),
            optioned(NEW),
            TESTS.to_string(),
        ),
        (
            "an argument throws",
            guarded(OLD),
            guarded(NEW),
            TESTS
                .replace("\n\n", "\nimport { check } from \"../src/check\";\n\n")
                .replace(CALL, &CALL.replace("-1", "check(-1)")),
        ),
        (
            "the test has a class of that name",
            guarded(OLD),
            guarded(NEW),
            format!("{TESTS}\nclass TypeError extends Error {{}}\n"),
        ),
    ] {
        refuses(
            label,
            &Case {
                base,
                head,
                tests,
                extra: &[("src/check.ts", check)],
                ..Case::default()
            },
        )?;
    }
    Ok(())
}

/// A one-line guard that no test enters reads as in braces: the test cannot
/// run the changed throw, so asking it for an error payload would not help.
#[test]
fn a_one_line_guard_no_test_enters_reads_as_in_braces() -> Result<(), String> {
    let one_line = |statement: &str| {
        format!(
            "export function area(w: number, h: number): number {{\n  if (w < 0) {statement}\n  return w * h;\n}}\n"
        )
    };
    let import =
        "import { expect, test } from \"vitest\";\nimport { area } from \"../src/area\";\n\n";
    for check in [
        "expect(area(1, 2)).toBe(2);",
        "expect(() => area(1, 2)).not.toThrow(\"negative\");",
    ] {
        let tests = format!("{import}test(\"area\", () => {{\n  {check}\n}});\n");
        for (spelling, base, head) in [
            ("one line", one_line(OLD), one_line(NEW)),
            ("braces", guarded(OLD), guarded(NEW)),
        ] {
            let label = format!("{spelling}, {check}");
            let guard = repository(&Case {
                base,
                head,
                tests: tests.clone(),
                ..Case::default()
            })?;
            let json = text(&ripr(
                guard.0.as_path(),
                &[
                    "check", "--root", ".", "--base", "HEAD~1", "--format", "json",
                ],
            )?);
            if !json.contains("\"reachable_unrevealed\"")
                || !json.contains("No related test call enters `w < 0`")
                || json.contains("typescript_error_class_pin")
            {
                return Err(format!("{label}:\n{json}"));
            }
        }
    }
    Ok(())
}

/// A one-line guard after a helper that throws first: the class check passes on
/// both versions, so it is no credit for the swapped class (#20478).
#[test]
fn a_class_check_that_an_earlier_throw_satisfies_is_not_credited() -> Result<(), String> {
    let owner = |statement: &str| {
        format!(
            "function deny(): void {{\n  throw new TypeError(\"width is below zero\");\n}}\n\nexport function area(w: number, h: number): number {{\n  deny();\n  if (w < 0) {statement}\n  return w * h;\n}}\n"
        )
    };
    let guard = repository(&Case {
        base: owner(OLD),
        head: owner(NEW),
        tests: TESTS.replace("toThrow(\"width is below zero\")", "toThrow(TypeError)"),
        ..Case::default()
    })?;
    let json = text(&ripr(
        guard.0.as_path(),
        &[
            "check", "--root", ".", "--base", "HEAD~1", "--format", "json",
        ],
    )?);
    if !json.contains("\"classification\": \"weakly_exposed\"")
        || json.contains("\"classification\": \"exposed\"")
    {
        return Err(json);
    }
    Ok(())
}

/// The named class would pass on both versions, or the tests check it already.
#[test]
fn no_start_when_the_class_does_not_tell_the_versions_apart() -> Result<(), String> {
    let bad = |statement: &str| {
        format!(
            "export class Bad extends RangeError {{}}\n\n{}",
            guarded(statement)
        )
    };
    for (label, base, head) in [
        (
            "the new class is the parent of the old one",
            guarded(OLD),
            guarded("throw new Error(\"width is below zero\");"),
        ),
        (
            "a project class",
            bad(OLD),
            bad("throw new Bad(\"width is below zero\");"),
        ),
        (
            "an earlier guard gave the new class to this call",
            with_low_guard("w <= -1", OLD),
            with_low_guard("w < -1", NEW),
        ),
        (
            "the condition changed too",
            guarded(OLD),
            guarded(NEW).replace("w < 0", "w <= 0"),
        ),
    ] {
        refuses(
            label,
            &Case {
                base,
                head,
                ..Case::default()
            },
        )?;
    }
    refuses(
        "a test checks the class",
        &Case {
            tests: format!("{TESTS}\ntest(\"class\", () => {{\n  {SHAPE};\n}});\n"),
            ..Case::default()
        },
    )
}

/// The index file hands on another function of the same name.
#[test]
fn no_start_when_the_index_file_gives_another_function() -> Result<(), String> {
    let other = guarded(OLD);
    let wrapped = "import { area as inner } from \"./area\";\n\nexport const area = (w: number, h: number) => {\n  if (w < 0) {\n    throw new RangeError(\"width is below zero\");\n  }\n  return inner(w, h);\n};\n";
    for (label, extra) in [
        (
            "another file",
            &[
                ("src/index.ts", "export { area } from \"./other\";\n"),
                ("src/other.ts", other.as_str()),
            ][..],
        ),
        ("a wrapper", &[("src/index.ts", wrapped)][..]),
    ] {
        refuses(
            label,
            &Case {
                extra,
                ..Case::default()
            },
        )?;
    }
    refuses(
        "a mocked module",
        &Case {
            tests: TESTS
                .replace("expect, test", "expect, test, vi")
                .replace(
                    "\n\ntest(\"area\"",
                    "\n\nvi.mock(\"../src/area\", () => ({\n  area: () => {\n    throw new RangeError(\"width is below zero\");\n  },\n}));\n\ntest(\"area\"",
                ),
            ..Case::default()
        },
    )
}

/// Two files check the message: the repair edits one of them, and its command
/// has to run that one.
#[test]
fn the_command_runs_the_file_that_the_repair_edits() -> Result<(), String> {
    let tests = TESTS.replace("area(-1, 2)", "area(-3, 9)");
    let guard = repository(&Case {
        extra: &[("test/z.test.ts", tests.as_str())],
        ..Case::default()
    })?;
    let (file, command) = packet(&guard.0)?;
    if !command.ends_with(&format!(" vitest run {file}")) {
        return Err(format!("edits {file}, runs {command}"));
    }
    closes(
        "a package of a monorepo",
        &Case {
            package: "packages/a/",
            ..Case::default()
        },
    )
}

/// An `async` owner, and the test that waits for its rejection.
fn waiting(check: &str) -> Case<'static> {
    let owner = |statement: &str| {
        guarded(statement)
            .replace("export function", "export async function")
            .replace("): number", "): Promise<number>")
    };
    Case {
        base: owner(OLD),
        head: owner(NEW),
        tests: TESTS
            .replace(
                "() => {\n  expect(area(2, 3))",
                "async () => {\n  expect(await area(2, 3))",
            )
            .replace(
                "() => {\n  expect(() => area(-1, 2)).toThrow(\"width is below zero\");",
                check,
            ),
        ..Case::default()
    }
}

#[test]
fn a_second_check_has_to_fit_into_the_test() -> Result<(), String> {
    closes_with(
        "an awaited rejection",
        &waiting(
            "async () => {\n  await expect(area(-1, 2)).rejects.toThrow(\"width is below zero\");",
        ),
        "await expect(area(-1, 2)).rejects.toThrow(TypeError)",
    )?;
    refuses(
        "a returned rejection",
        &waiting("() => {\n  return expect(area(-1, 2)).rejects.toThrow(\"width is below zero\");"),
    )?;
    refuses(
        "a returned and awaited rejection",
        &waiting(
            "async () => {\n  return await expect(area(-1, 2)).rejects.toThrow(\"width is below zero\");",
        ),
    )?;
    refuses(
        "a returned throw",
        &Case {
            tests: TESTS.replace("  expect(() =>", "  return expect(() =>"),
            ..Case::default()
        },
    )?;
    refuses(
        "a returned throw in parentheses",
        &Case {
            tests: TESTS.replace(
                "  expect(() => area(-1, 2)).toThrow(\"width is below zero\");",
                "  return (expect(() => area(-1, 2)).toThrow(\"width is below zero\"));",
            ),
            ..Case::default()
        },
    )?;
    refuses(
        "a returned throw behind a comment",
        &Case {
            tests: TESTS.replace("  expect(() =>", "  return /* one */ expect(() =>"),
            ..Case::default()
        },
    )?;
    refuses(
        "a counted rejection",
        &waiting(
            "async () => {\n  expect.assertions(1);\n  await expect(area(-1, 2)).rejects.toThrow(\"width is below zero\");",
        ),
    )?;
    refuses(
        "a counted throw",
        &Case {
            tests: TESTS.replace("  expect(() =>", "  expect.assertions(1);\n  expect(() =>"),
            ..Case::default()
        },
    )
}

/// What the tests called, or what the old class was, changed as well.
#[test]
fn no_start_when_a_name_meant_something_else_before() -> Result<(), String> {
    let errors = "export class RangeError extends TypeError {}\nexport class Other {}\n";
    let importing = |name: &str, statement: &str| {
        format!(
            "import {{ {name} }} from \"./errors\";\n\n{}",
            guarded(statement)
        )
    };
    let exporting = |statement: &str, name: &str| {
        format!(
            "{}\nfunction strict(w: number, h: number): number {{\n  if (w < 0) {{\n    throw new TypeError(\"width is below zero\");\n  }}\n  return w * h;\n}}\n\nexport {{ {name} }};\n",
            guarded(statement).replace("export ", "")
        )
    };
    let shadowed = |statement: &str| {
        format!(
            "class RangeError extends TypeError {{}}\n\n{}",
            guarded(statement)
        )
    };
    let legacy = guarded(NEW);
    let generated = |file: &str| {
        format!("// Code generated by barrels. DO NOT EDIT.\nexport * from \"./{file}\";\n")
    };
    let package = |file: &str| {
        format!(
            "{{\n  \"name\": \"p\",\n  \"type\": \"module\",\n  \"imports\": {{\n    \"#area\": \"./src/{file}.ts\"\n  }},\n  \"scripts\": {{ \"test\": \"vitest run\" }},\n  \"devDependencies\": {{ \"vitest\": \"^3.0.0\" }}\n}}\n"
        )
    };
    let named = |name: &str| {
        format!(
            "import {{ area as legacy }} from \"./legacy\";\nimport {{ area as strict }} from \"./area\";\n\nexport const area = {name};\n"
        )
    };
    for (label, case) in [
        (
            "the old class is a project class",
            Case {
                base: shadowed(OLD),
                head: shadowed(NEW),
                ..Case::default()
            },
        ),
        (
            "the old class was imported",
            Case {
                base: importing("RangeError", OLD),
                head: importing("Other", NEW),
                extra: &[("src/errors.ts", errors)],
                ..Case::default()
            },
        ),
        (
            "the file exported another function under the name",
            Case {
                base: exporting(OLD, "strict as area"),
                head: exporting(NEW, "area"),
                ..Case::default()
            },
        ),
        (
            "the index file handed on another function",
            Case {
                extra: &[
                    ("src/index.ts", "export * from \"./legacy\";\n"),
                    ("src/legacy.ts", legacy.as_str()),
                ],
                head_extra: &[("src/index.ts", "export * from \"./area\";\n")],
                ..Case::default()
            },
        ),
        (
            "the index file named another function",
            Case {
                extra: &[
                    ("src/index.ts", named("legacy").as_str()),
                    ("src/legacy.ts", legacy.as_str()),
                ],
                head_extra: &[("src/index.ts", named("strict").as_str())],
                ..Case::default()
            },
        ),
        (
            "a deleted index file stood before the other",
            Case {
                extra: &[
                    ("src/index.js", "export * from \"./legacy\";\n"),
                    ("src/legacy.ts", legacy.as_str()),
                ],
                deleted: &["src/index.js"],
                ..Case::default()
            },
        ),
        (
            "a deleted file stood before the changed one",
            Case {
                tests: TESTS.replace("\"../src\"", "\"../src/area\""),
                extra: &[("src/area.js", legacy.as_str())],
                deleted: &["src/area.js"],
                ..Case::default()
            },
        ),
        (
            "the package named another entry file",
            Case {
                tests: TESTS.replace("\"../src\"", "\"#area\""),
                extra: &[
                    ("package.json", package("legacy").as_str()),
                    ("src/legacy.ts", legacy.as_str()),
                ],
                head_extra: &[("package.json", package("area").as_str())],
                ..Case::default()
            },
        ),
        (
            "the index file is marked as generated",
            Case {
                extra: &[
                    (".gitattributes", "src/index.ts linguist-generated\n"),
                    ("src/index.ts", "export * from \"./legacy\";\n"),
                    ("src/legacy.ts", legacy.as_str()),
                ],
                head_extra: &[("src/index.ts", "export * from \"./area\";\n")],
                ..Case::default()
            },
        ),
        (
            "Git shows the index file as binary",
            Case {
                extra: &[
                    ("src/index.ts", "export * from \"./legacy\"; // \0\n"),
                    ("src/legacy.ts", legacy.as_str()),
                ],
                head_extra: &[("src/index.ts", "export * from \"./area\"; // \0\n")],
                ..Case::default()
            },
        ),
        (
            "the index file has a generator header",
            Case {
                extra: &[
                    ("src/index.ts", generated("legacy").as_str()),
                    ("src/legacy.ts", legacy.as_str()),
                ],
                head_extra: &[("src/index.ts", generated("area").as_str())],
                ..Case::default()
            },
        ),
        (
            "a comment inside the export",
            Case {
                extra: &[
                    ("src/index.ts", "export /* all */ * from \"./legacy\";\n"),
                    ("src/legacy.ts", legacy.as_str()),
                ],
                head_extra: &[("src/index.ts", "export /* all */ * from \"./area\";\n")],
                ..Case::default()
            },
        ),
    ] {
        refuses(label, &case)?;
    }
    Ok(())
}

/// `--path` leaves the index file out, which handed on another function.
#[test]
fn no_start_when_the_index_file_is_outside_the_asked_path() -> Result<(), String> {
    let legacy = guarded(NEW);
    let guard = repository(&Case {
        extra: &[
            ("src/index.ts", "export * from \"./legacy\";\n"),
            ("src/legacy.ts", legacy.as_str()),
        ],
        head_extra: &[("src/index.ts", "export * from \"./area\";\n")],
        ..Case::default()
    })?;
    let output = text(&ripr(
        &guard.0,
        &[
            "check",
            "--root",
            ".",
            "--base",
            "HEAD~1",
            "--path",
            "src/area.ts",
        ],
    )?);
    if !output.contains("src/area.ts") || output.contains("toThrow(TypeError)") {
        return Err(format!("expected a finding without a class:\n{output}"));
    }
    Ok(())
}

/// Through the index file, a value check starts a repair only where the call
/// is not a promise, which the printed assertion would compare, and where the
/// test goes on after it.
#[test]
fn no_start_through_the_index_file_where_the_repair_cannot_hold() -> Result<(), String> {
    let guard = |condition: &str, promise: bool| {
        let source = format!(
            "export function area(w: unknown, h: number): number {{\n  if ({condition}) {{\n    return 1;\n  }}\n  return h;\n}}\n"
        );
        if promise {
            source
                .replace("export function", "export async function")
                .replace("): number", "): Promise<number>")
        } else {
            source
        }
    };
    let tests = |body: &str| {
        format!(
            "import {{ strictEqual }} from \"node:assert\";\nimport {{ expect, test }} from \"vitest\";\nimport {{ area }} from \"../src\";\n\ntest(\"small\", {body}\n}});\n"
        )
    };
    let small = ["w < 10", "w <= 10"];
    let text = ["typeof w === \"string\"", "typeof w === \"number\""];
    for (starts, [old, new], body) in [
        (true, small, "() => {\n  expect(area(2, 3)).toBe(1);"),
        (
            false,
            small,
            "() => {\n  return expect(area(2, 3)).toBe(1);",
        ),
        (
            false,
            small,
            "async () => {\n  await expect(area(2, 3)).resolves.toBe(1);",
        ),
        (
            false,
            small,
            "async () => {\n  await expect(area(2, 3), \"why\").resolves.toEqual(1);",
        ),
        (
            false,
            text,
            "async () => {\n  const r = await area(true, 3);\n  expect(r).toBe(3);",
        ),
        (
            false,
            small,
            "() => {\n  return /* one */ strictEqual(area(2, 3), 1);",
        ),
    ] {
        let promise = body.starts_with("async");
        let root = repository(&Case {
            base: guard(old, promise),
            head: guard(new, promise),
            tests: tests(body),
            ..Case::default()
        })?;
        let (gap, human) = printed_start(&root.0)?;
        if gap.is_some() != starts {
            return Err(format!("{body}: start {gap:?}:\n{human}"));
        }
    }
    Ok(())
}
