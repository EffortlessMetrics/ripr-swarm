//! RIPR-SPEC-0243 / #17978: the unentered-guard reader (#8569) also reads a
//! guard on the length of a text or array literal argument, and a guard that
//! compares an object, array or function literal argument with `null`,
//! `undefined` or another primitive, or tests it for truthiness. A call whose
//! literal argument provably leaves the guard unmet is not credit for the
//! line inside it; a call that enters it, or anything the reader cannot
//! evaluate, keeps the verdict.
//!
//! The second round of #17978 adds two readings. The body of a first-level
//! `for (const x of xs)` runs only when the array literal argument has an
//! element. And an owner that shares its name with a property it reads
//! (`price(item)` returning `item.price`) is still read: a property key and
//! a member read off the owner's own parameter are not uses of the owner.
//!
//! The call reader also takes the literals the extractor already resolved:
//! each row of an inline literal `it.each` table, and the arguments of a
//! same-file assertion helper the extractor inlined (#9636).

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

struct Workspace(PathBuf);

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write_file(root: &Path, relative: &str, contents: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    }
    fs::write(&path, contents).map_err(|error| format!("write {}: {error}", path.display()))
}

/// A whole-file unified diff between two texts that differ in one line.
fn one_line_diff(before: &str, after: &str) -> Result<(String, usize), String> {
    let old: Vec<&str> = before.lines().collect();
    let new: Vec<&str> = after.lines().collect();
    if old.len() != new.len() {
        return Err("the two versions must have the same line count".to_string());
    }
    let changed: Vec<usize> = (0..old.len()).filter(|at| old[*at] != new[*at]).collect();
    let [at] = changed.as_slice() else {
        return Err(format!("expected one changed line, found {changed:?}"));
    };
    let mut diff = format!(
        "diff --git a/src/m.ts b/src/m.ts\n--- a/src/m.ts\n+++ b/src/m.ts\n@@ -1,{} +1,{} @@\n",
        old.len(),
        new.len()
    );
    for (index, line) in old.iter().enumerate() {
        if index == *at {
            diff.push_str(&format!("-{line}\n+{}\n", new[index]));
        } else {
            diff.push_str(&format!(" {line}\n"));
        }
    }
    Ok((diff, at + 1))
}

/// The class `ripr check` reports for the one changed line of `f`, with
/// `body` as the statements of the only test.
fn class(before: &str, after: &str, body: &str) -> Result<String, String> {
    class_of("f", before, after, body)
}

/// [`class`] for an owner exported as `owner`.
fn class_of(owner: &str, before: &str, after: &str, body: &str) -> Result<String, String> {
    let test = format!(
        "import {{ it, expect }} from \"vitest\";\nimport {{ {owner} }} from \"../src/m\";\n\nit(\"t\", () => {{\n{body}\n}});\n"
    );
    class_with_test(before, after, &test)
}

/// The class of the one changed line with `test` as the whole test file.
fn class_with_test(before: &str, after: &str, test: &str) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let parent = std::env::temp_dir();
    fs::create_dir_all(&parent).map_err(|error| format!("mkdir {}: {error}", parent.display()))?;
    let root = parent.join(format!(
        "ripr-ts-argument-shape-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    let (diff, line) = one_line_diff(before, after)?;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(
        root,
        "package.json",
        r#"{"name":"probe","type":"module","devDependencies":{"vitest":"^3.2.4"}}"#,
    )?;
    write_file(root, "src/m.ts", after)?;
    write_file(root, "test/m.test.ts", test)?;
    write_file(root, "change.diff", &diff)?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("spawn ripr check: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "ripr check exited {}:\nstdout:\n{}\nstderr:\n{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let report: Value =
        serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
    let findings = report["findings"]
        .as_array()
        .ok_or_else(|| format!("missing findings: {report}"))?;
    assert_eq!(findings.len(), 1, "one changed owner: {report}");
    let finding = findings.first().ok_or("missing finding")?;
    // Fixture construction: the probe is the changed line of `src/m.ts`, and
    // extraction relates the test with an exact assertion.
    assert_eq!(finding["probe"]["file"], "src/m.ts", "{finding}");
    assert_eq!(finding["probe"]["line"], line, "{finding}");
    assert_eq!(
        finding["related_tests"][0]["oracle_strength"], "strong",
        "extraction still sees an exact assertion: {finding}"
    );
    finding["classification"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("missing class: {finding}"))
}

const TEXT_EMPTY: &str = "export function f(s: string): number {\n  if (s.length === 0) {\n    return 0;\n  }\n  return s.length;\n}\n";
const TEXT_LONG: &str = "export function f(s: string): number {\n  if (s.length > 2) {\n    return 9;\n  }\n  return s.length;\n}\n";
const LIST_EMPTY: &str = "export function f(xs: number[]): number {\n  if (xs.length === 0) {\n    return -1;\n  }\n  return xs[0];\n}\n";
const LIST_SHORT: &str = "export function f(xs: unknown[]): number {\n  if (xs.length < 3) {\n    return -1;\n  }\n  return xs.length;\n}\n";
const NULL_GUARD: &str = "export function f(u: { name: string } | null): string {\n  if (u === null) {\n    return \"anon\";\n  }\n  return u.name;\n}\n";
const FALSY_GUARD: &str = "export function f(u?: { name: string }): string {\n  if (!u) {\n    return \"anon\";\n  }\n  return u.name;\n}\n";
const LOOSE_GUARD: &str = "export function f(u: { name: string } | null): string {\n  if (u == undefined) {\n    return \"anon\";\n  }\n  return u.name;\n}\n";

/// Each owner before its edit, and after it.
fn cases() -> [(&'static str, String); 6] {
    [
        (TEXT_EMPTY, TEXT_EMPTY.replace("return 0;", "return 1;")),
        (TEXT_LONG, TEXT_LONG.replace("return 9;", "return 8;")),
        (LIST_EMPTY, LIST_EMPTY.replace("return -1;", "return -2;")),
        (NULL_GUARD, NULL_GUARD.replace("anon", "nobody")),
        (FALSY_GUARD, FALSY_GUARD.replace("anon", "nobody")),
        (LOOSE_GUARD, LOOSE_GUARD.replace("anon", "nobody")),
    ]
}

#[test]
fn a_literal_argument_that_leaves_the_guard_unmet_is_not_credited() -> Result<(), String> {
    let [
        text_empty,
        text_long,
        list_empty,
        null_guard,
        falsy_guard,
        loose_guard,
    ] = cases();
    let list_short = (LIST_SHORT, LIST_SHORT.replace("return -1;", "return -2;"));
    for (name, (before, after), body) in [
        (
            "text length, non-empty text",
            &text_empty,
            "  expect(f(\"abc\")).toBe(3);",
        ),
        (
            "text length, short text",
            &text_long,
            "  expect(f(\"ab\")).toBe(2);",
        ),
        (
            "array length, non-empty array",
            &list_empty,
            "  expect(f([4, 5])).toBe(4);",
        ),
        // #18637: three elements, one of them holding a comma of its own.
        (
            "array length, a generic element among three",
            &list_short,
            "  expect(f([new Map<string, number>(), 1, 2])).toBe(3);",
        ),
        (
            "strict null comparison, object argument",
            &null_guard,
            "  expect(f({ name: \"bo\" })).toBe(\"bo\");",
        ),
        (
            "negated truthiness, object argument",
            &falsy_guard,
            "  expect(f({ name: \"bo\" })).toBe(\"bo\");",
        ),
        (
            "loose undefined comparison, object argument",
            &loose_guard,
            "  expect(f({ name: \"bo\" })).toBe(\"bo\");",
        ),
    ] {
        let class = class(before, after, body)?;
        assert_ne!(class, "exposed", "{name}: no call enters the guard");
        assert_eq!(class, "reachable_unrevealed", "{name}");
    }
    Ok(())
}

#[test]
fn a_call_that_enters_the_guard_keeps_credit() -> Result<(), String> {
    let [
        text_empty,
        text_long,
        list_empty,
        null_guard,
        falsy_guard,
        loose_guard,
    ] = cases();
    let trimmed = "export function f(s: string): number {\n  s = s.trim();\n  if (s.length === 0) {\n    return 0;\n  }\n  return s.length;\n}\n";
    let trimmed = (trimmed, trimmed.replace("return 0;", "return 1;"));
    let popped = "export function f(xs: number[]): number {\n  xs.pop();\n  if (xs.length === 0) {\n    return -1;\n  }\n  return xs[0];\n}\n";
    let popped = (popped, popped.replace("return -1;", "return -2;"));
    let rebound = "export function f(u: { name: string } | null): string {\n  u = null;\n  if (u === null) {\n    return \"anon\";\n  }\n  return \"x\";\n}\n";
    let rebound = (rebound, rebound.replace("anon", "nobody"));
    let list_short = (LIST_SHORT, LIST_SHORT.replace("return -1;", "return -2;"));
    let callback = "export function f(cb: (() => number) | null): number {\n  if (cb) {\n    return cb() + 1;\n  }\n  return 0;\n}\n";
    let callback = (callback, callback.replace("+ 1", "+ 2"));
    for (name, (before, after), body) in [
        (
            "empty text enters the guard",
            &text_empty,
            "  expect(f(\"\")).toBe(0);",
        ),
        (
            "one call of two enters the guard",
            &text_empty,
            "  expect(f(\"abc\")).toBe(3);\n  expect(f(\"\")).toBe(0);",
        ),
        (
            "a text argument the reader cannot evaluate",
            &text_empty,
            "  const v = \"\";\n  expect(f(v)).toBe(0);",
        ),
        (
            "long text enters the guard",
            &text_long,
            "  expect(f(\"abc\")).toBe(9);",
        ),
        (
            "a rewritten text parameter is not the argument",
            &trimmed,
            "  expect(f(\"  \")).toBe(0);",
        ),
        (
            "empty array enters the guard",
            &list_empty,
            "  expect(f([])).toBe(-1);",
        ),
        (
            "an array with a spread is not counted",
            &list_empty,
            "  const e: number[] = [];\n  expect(f([...e])).toBe(-1);",
        ),
        (
            "an array the body shrinks before the guard",
            &popped,
            "  expect(f([4])).toBe(-1);",
        ),
        // #18637: two elements, though a comma count gives three.
        (
            "an array with a generic element enters the guard",
            &list_short,
            "  expect(f([new Map<string, number>(), 1])).toBe(-1);",
        ),
        (
            "an array with a regex element enters the guard",
            &list_short,
            "  expect(f([/,/, 1])).toBe(-1);",
        ),
        (
            "null enters the guard",
            &null_guard,
            "  expect(f(null)).toBe(\"anon\");",
        ),
        (
            "one call of two passes null",
            &null_guard,
            "  expect(f({ name: \"bo\" })).toBe(\"bo\");\n  expect(f(null)).toBe(\"anon\");",
        ),
        (
            "an object argument the reader cannot evaluate",
            &null_guard,
            "  const u = null;\n  expect(f(u)).toBe(\"anon\");",
        ),
        (
            "an omitted argument enters the falsy guard",
            &falsy_guard,
            "  expect(f()).toBe(\"anon\");",
        ),
        (
            "null enters the loose guard",
            &loose_guard,
            "  expect(f(null)).toBe(\"anon\");",
        ),
        (
            "a rebound object parameter is not the argument",
            &rebound,
            "  expect(f({ name: \"bo\" })).toBe(\"anon\");",
        ),
        (
            "a function argument enters a truthiness guard",
            &callback,
            "  expect(f(() => 4)).toBe(5);",
        ),
    ] {
        assert_eq!(class(before, after, body)?, "exposed", "{name}");
    }
    Ok(())
}

const LOOP: &str = "export function f(xs: number[]): number {\n  let t = 0;\n  for (const x of xs) {\n    t += x * 2;\n  }\n  return t;\n}\n";

fn loop_edit(before: &str) -> (&str, String) {
    (before, before.replace("x * 2", "x * 3"))
}

#[test]
fn an_empty_array_argument_never_runs_a_for_of_body() -> Result<(), String> {
    let (before, after) = loop_edit(LOOP);
    let class = class(before, &after, "  expect(f([])).toBe(0);")?;
    assert_ne!(class, "exposed", "the loop body never runs");
    assert_eq!(class, "reachable_unrevealed");
    Ok(())
}

#[test]
fn a_for_of_body_some_call_may_run_keeps_credit() -> Result<(), String> {
    let grown = LOOP.replace("let t = 0;", "let t = 0;\n  xs.push(1);");
    let defaulted = LOOP.replace("xs: number[]", "xs: number[] = [1]");
    let untyped = LOOP.replace("xs: number[]", "xs: any");
    let other = LOOP.replace("of xs", "of [1, ...xs]");
    let rest = LOOP.replace("xs: number[]", "...xs: number[][]");
    let braceless = LOOP.replace("of xs) {\n    t += x * 2;\n  }", "of xs)\n    t += x * 2;");
    for (name, source, body) in [
        (
            "an array with elements runs the body",
            LOOP,
            "  expect(f([1, 2])).toBe(6);",
        ),
        (
            "one call of two runs the body",
            LOOP,
            "  expect(f([])).toBe(0);\n  expect(f([1])).toBe(2);",
        ),
        (
            "an array with a spread is not counted",
            LOOP,
            "  const e = [1];\n  expect(f([...e])).toBe(2);",
        ),
        (
            "an array the reader cannot evaluate",
            LOOP,
            "  const e = [1];\n  expect(f(e)).toBe(2);",
        ),
        (
            "an array the body grows before the loop",
            grown.as_str(),
            "  expect(f([])).toBe(2);",
        ),
        (
            "an explicit undefined applies the default array",
            defaulted.as_str(),
            "  expect(f(undefined)).toBe(2);",
        ),
        (
            "a text with letters runs the body",
            untyped.as_str(),
            "  expect(f(\"12\")).toBe(6);",
        ),
        (
            "a rest parameter holds the argument list, not the argument",
            rest.as_str(),
            "  expect(f([])).toBe(0);",
        ),
        (
            "a computed iterable is not the argument",
            other.as_str(),
            "  expect(f([])).toBe(2);",
        ),
    ] {
        let (before, after) = loop_edit(source);
        assert_eq!(class(before, &after, body)?, "exposed", "{name}");
    }
    // This rule does not read a braceless loop. Running both versions does:
    // an empty array gives 0 before and after the edit (#20427).
    let (before, after) = loop_edit(braceless.as_str());
    let verdict = class(before, &after, "  expect(f([])).toBe(0);")?;
    assert_eq!(verdict, "weakly_exposed");
    // An empty text has no letters to loop over.
    let (before, after) = loop_edit(&untyped);
    let class = class(before, &after, "  expect(f(\"\")).toBe(0);")?;
    assert_eq!(class, "reachable_unrevealed");
    Ok(())
}

#[test]
fn an_empty_array_held_in_a_const_never_runs_a_for_of_body() -> Result<(), String> {
    // #20152 case 2.
    let (before, after) = loop_edit(LOOP);
    let verdict = class(
        before,
        &after,
        "  const empty: number[] = [];\n  expect(f(empty)).toBe(0);",
    )?;
    assert_eq!(verdict, "reachable_unrevealed");
    for (name, body) in [
        (
            "a filled array held in a const runs the body",
            "  const xs: number[] = [1];\n  expect(f(xs)).toBe(3);",
        ),
        (
            "a const mentioned again could have been mutated",
            "  const e: number[] = [];\n  e.push(1);\n  expect(f(e)).toBe(0);",
        ),
        (
            "a non-literal initializer is not read",
            "  const e: number[] = load();\n  expect(f(e)).toBe(0);",
        ),
    ] {
        assert_eq!(class(before, &after, body)?, "exposed", "{name}");
    }
    // Nor a `let` binding, which the two-version reading follows (#20427).
    let held = "  let e: number[] = [];\n  expect(f(e)).toBe(0);";
    assert_eq!(class(before, &after, held)?, "weakly_exposed");
    Ok(())
}

const BRACELESS_IF_LOOP: &str = "export function f(xs: number[]): number {\n  let t = 0;\n  if (xs) for (const x of xs) {\n    t += x * 2;\n  }\n  return t;\n}\n";

#[test]
fn a_loop_under_a_braceless_if_needs_both_conditions() -> Result<(), String> {
    // #20152 case 3.
    let (before, after) = loop_edit(BRACELESS_IF_LOOP);
    let verdict = class(before, &after, "  expect(f([])).toBe(0);")?;
    assert_eq!(verdict, "reachable_unrevealed");
    assert_eq!(
        class(before, &after, "  expect(f([1])).toBe(3);")?,
        "exposed",
        "a filled array enters the if and runs the body"
    );
    Ok(())
}

const PRICE: &str = "export function price(item: { price: number } | null): number {\n  if (item === null) {\n    return 0;\n  }\n  return item.price;\n}\n";

fn price_edit(before: &str) -> (&str, String) {
    (before, before.replace("return 0;", "return -1;"))
}

#[test]
fn an_owner_named_like_a_property_it_reads_is_still_read() -> Result<(), String> {
    let (before, after) = price_edit(PRICE);
    let class = class_of(
        "price",
        before,
        &after,
        "  expect(price({ price: 4 })).toBe(4);",
    )?;
    assert_ne!(class, "exposed", "no call passes null");
    assert_eq!(class, "reachable_unrevealed");
    Ok(())
}

#[test]
fn another_use_of_a_property_named_owner_keeps_credit() -> Result<(), String> {
    let recursive = PRICE.replace("return item.price;", "return item.price || price(null);");
    let aliased = format!("{PRICE}export const free = (): number => price(null);\n");
    let called = PRICE
        .replace("item: { price: number } | null", "item: any")
        .replace("return item.price;", "return item.price(null);");
    for (name, source, body) in [
        (
            "null enters the guard",
            PRICE,
            "  expect(price(null)).toBe(0);",
        ),
        (
            "a shorthand property passes the owner along",
            PRICE,
            "  expect(price({ price: 4 })).toBe(4);\n  expect([{ price }][0].price(null)).toBe(0);",
        ),
        (
            "a property value passes the owner along",
            PRICE,
            "  expect(price({ price: 4 })).toBe(4);\n  const o = { f: price };\n  expect(o.f(null)).toBe(0);",
        ),
        (
            "the owner calls itself with null",
            recursive.as_str(),
            "  expect(price({ price: 0 })).toBe(0);",
        ),
        (
            "a sibling export calls the owner with null",
            aliased.as_str(),
            "  expect(price({ price: 4 })).toBe(4);",
        ),
    ] {
        let (before, after) = price_edit(source);
        assert_eq!(
            class_of("price", before, &after, body)?,
            "exposed",
            "{name}"
        );
    }
    // This rule does not read a call through the member. Running both versions
    // does: no call passes null, so each gives 4 (#20887).
    let (before, after) = price_edit(called.as_str());
    let body = "  expect(price({ price: () => 4 })).toBe(4);";
    assert_eq!(class_of("price", before, &after, body)?, "weakly_exposed");
    Ok(())
}

const TIER: &str = "export function f(p: number, vip: boolean): string {\n  if (vip) {\n    return \"vip\";\n  }\n  return \"base\" + p;\n}\n";

fn tier_class(test_body: &str) -> Result<String, String> {
    let after = TIER.replace("\"vip\"", "\"VIP\"");
    let test = format!(
        "import {{ it, expect, beforeEach }} from \"vitest\";\nimport {{ f }} from \"../src/m\";\n\n{test_body}\n"
    );
    class_with_test(TIER, &after, &test)
}

fn each(rows: &str, body: &str) -> String {
    format!("it.each([\n{rows}\n])(\"%i\", (p, vip, want) => {{\n{body}\n}});")
}

const ROW_BODY: &str = "  expect(f(p, vip)).toBe(want);";

#[test]
fn table_rows_that_all_leave_the_guard_unmet_are_not_credited() -> Result<(), String> {
    let class = tier_class(&each(
        "  [5, false, \"base5\"],\n  [6, false, \"base6\"],",
        ROW_BODY,
    ))?;
    assert_ne!(class, "exposed", "no row passes vip");
    assert_eq!(class, "reachable_unrevealed");
    Ok(())
}

#[test]
fn a_table_some_row_or_call_may_enter_keeps_credit() -> Result<(), String> {
    let quiet = "  [5, false, \"base5\"],\n  [6, false, \"base6\"],";
    for (name, test) in [
        (
            "one row passes vip",
            each("  [5, false, \"base5\"],\n  [6, true, \"vip\"],", ROW_BODY),
        ),
        (
            "the callback also calls the owner directly",
            each(
                quiet,
                "  expect(f(p, vip)).toBe(want);\n  expect(f(1, true)).toBe(\"vip\");",
            ),
        ),
        (
            "the callback rewrites a row parameter",
            each(
                "  [5, false, \"vip\"],\n  [6, false, \"vip\"],",
                "  vip = true;\n  expect(f(p, vip)).toBe(want);",
            ),
        ),
        (
            "the argument is computed from the row",
            each(
                "  [5, false, \"vip\"],\n  [6, false, \"vip\"],",
                "  expect(f(p, !vip)).toBe(want);",
            ),
        ),
        (
            "the table is a variable",
            format!(
                "const rows: [number, boolean, string][] = [[5, true, \"vip\"]];\nit.each(rows)(\"%i\", (p, vip, want) => {{\n{ROW_BODY}\n}});"
            ),
        ),
        (
            "a hook calls the owner",
            format!(
                "beforeEach(() => {{\n  f(1, true);\n}});\n{}",
                each(quiet, ROW_BODY)
            ),
        ),
        (
            "a registration with a third argument is not read",
            each("  [5, false, \"base5\"],\n  [6, true, \"vip\"],", ROW_BODY)
                .replace("\n});", "\n}, 500);"),
        ),
    ] {
        assert_eq!(tier_class(&test)?, "exposed", "{name}");
    }
    // This rule still leaves such a table alone. With quiet rows both versions
    // give every expected value, which the two-version reading sees (#20427).
    let timed = each(quiet, ROW_BODY).replace("\n});", "\n}, 500);");
    assert_eq!(tier_class(&timed)?, "infection_unknown");
    Ok(())
}

#[test]
fn only_a_known_string_position_can_exclude_the_guarded_line() -> Result<(), String> {
    let before = "export function f(qty: number, s: string): number {\n  let total = qty * 10;\n  if (s[0] === 'H') {\n    total = total / 2;\n  }\n  return total;\n}\n";
    let after = before.replace("total / 2", "total / 3");
    for (test, expected) in [
        ("  expect(f(6, 'NO')).toBe(60);", "reachable_unrevealed"),
        ("  expect(f(6, 'HALF')).toBe(30);", "exposed"),
        (
            "  expect(f(6, 'NO')).toBe(60);\n  expect(f(6, 'HALF')).toBe(30);",
            "exposed",
        ),
        // This rule cannot place the missing character. Running both versions
        // shows that the guard stays closed (#20427).
        ("  expect(f(6, '')).toBe(60);", "weakly_exposed"),
    ] {
        assert_eq!(class(before, &after, test)?, expected, "{test}");
    }
    Ok(())
}

const HELPER: &str =
    "function check(p: number, vip: boolean, want: string) {\n  expect(f(p, vip)).toBe(want);\n}\n";

#[test]
fn an_inlined_helper_call_that_leaves_the_guard_unmet_is_not_credited() -> Result<(), String> {
    let class = tier_class(&format!(
        "{HELPER}it(\"t\", () => {{\n  check(5, false, \"base5\");\n}});"
    ))?;
    assert_ne!(class, "exposed", "the helper call does not pass vip");
    assert_eq!(class, "reachable_unrevealed");
    Ok(())
}

#[test]
fn a_helper_some_call_may_enter_through_keeps_credit() -> Result<(), String> {
    for (name, test) in [
        (
            "the helper call passes vip",
            format!("{HELPER}it(\"t\", () => {{\n  check(5, true, \"vip\");\n}});"),
        ),
        (
            "a second helper call passes vip",
            format!(
                "{HELPER}it(\"t\", () => {{\n  check(5, false, \"base5\");\n  check(6, true, \"vip\");\n}});"
            ),
        ),
        (
            "another test calls the helper with vip",
            format!(
                "{HELPER}it(\"t\", () => {{\n  check(5, false, \"base5\");\n}});\nit(\"u\", () => {{\n  check(7, true, \"vip\");\n}});"
            ),
        ),
        (
            "another test calls the helper with an argument the reader cannot evaluate",
            format!(
                "{HELPER}it(\"t\", () => {{\n  check(5, false, \"base5\");\n}});\nit(\"u\", () => {{\n  const v = true;\n  check(7, v, \"vip\");\n}});"
            ),
        ),
        (
            "a hook calls the helper",
            format!(
                "{HELPER}beforeEach(() => {{\n  check(1, true, \"vip\");\n}});\nit(\"t\", () => {{\n  check(5, false, \"base5\");\n}});"
            ),
        ),
        (
            "a value helper enters the guard",
            format!(
                "function vipTier() {{\n  return f(1, true);\n}}\n{HELPER}it(\"t\", () => {{\n  check(5, false, \"base5\");\n  expect(vipTier()).toBe(\"vip\");\n}});"
            ),
        ),
    ] {
        assert_eq!(tier_class(&test)?, "exposed", "{name}");
    }
    Ok(())
}

#[test]
fn a_string_index_requires_the_original_binding_and_argument_position() -> Result<(), String> {
    for (parameters, prefix, args) in [
        ("s: string, extra = (s = 'HALF')", "", "6, 'NO'"),
        ("s: string", "eval(\"s = 'HALF'\");", "6, 'NO'"),
        (
            "unused: string, s: string",
            "",
            "6 as Extract<number, number>, 'NO', 'HALF'",
        ),
    ] {
        let before = format!(
            "export function f(qty: number, {parameters}): number {{\n  {prefix}\n  let total = qty * 10;\n  if (s[0] === 'H') {{\n    total = total / 2;\n  }}\n  return total;\n}}\n"
        );
        let after = before.replace("total / 2", "total / 3");
        let test = format!("  expect(f({args})).toBe(30);");
        assert_eq!(class(&before, &after, &test)?, "exposed", "{before}");
    }
    Ok(())
}
