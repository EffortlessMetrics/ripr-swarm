//! RIPR-SPEC-0027 (#20478). A changed `throw` behind an unchanged one-line
//! guard reads as the braced spelling of the same code, never stronger.

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::{error::Error, fs, process::Command};

const PIN: &str = r#"assert.throws(() => guard("constructor"), { name: "Error", message: "no" });"#;
const OLD: &str = r#"throw new Error("no");"#;
const NEW: &str = r#"throw new Error("nope");"#;
const CONDITION: &str = r#"id === "constructor""#;

fn inline(condition: &str, statement: &str) -> String {
    format!("if ({condition}) {statement}")
}

fn braced(condition: &str, statement: &str) -> String {
    format!("if ({condition}) {{\n    {statement}\n  }}")
}

/// The report of `ripr check` on `root` against its `diff.patch`.
fn check(root: &std::path::Path) -> Result<Value, Box<dyn Error>> {
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--root", ".", "--diff", "diff.patch", "--json"])
        .output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(serde_json::from_slice(&output.stdout)?)
}

/// The findings for replacing `old` with `new` in `template` at `@G`.
fn findings(
    template: &str,
    old: &str,
    new: &str,
    assertion: &str,
) -> Result<Vec<Value>, Box<dyn Error>> {
    findings_importing("guard", template, old, new, assertion)
}

fn findings_importing(
    imported: &str,
    template: &str,
    old: &str,
    new: &str,
    assertion: &str,
) -> Result<Vec<Value>, Box<dyn Error>> {
    let header = "import { test, expect } from 'vitest';";
    findings_headed(header, imported, template, old, new, assertion)
}

/// As [`findings_importing`], with the runner import written in `header`.
fn findings_headed(
    header: &str,
    imported: &str,
    template: &str,
    old: &str,
    new: &str,
    assertion: &str,
) -> Result<Vec<Value>, Box<dyn Error>> {
    let workspace = tempfile::tempdir()?;
    let root = workspace.path();
    fs::create_dir(root.join("src"))?;
    fs::write(
        root.join("package.json"),
        r#"{"type":"module","devDependencies":{"vitest":"^3.2.4"}}"#,
    )?;
    let before = template.replace("@G", old);
    let after = template.replace("@G", new);
    assert_eq!(before.lines().count(), after.lines().count());
    fs::write(root.join("src/m.ts"), &after)?;
    fs::write(
        root.join("src/deny.ts"),
        "export function deny(): never { throw new Error(\"no\"); }\n",
    )?;
    fs::write(
        root.join("src/m.test.ts"),
        format!(
            "{header}\nimport * as assert from 'node:assert/strict';\nimport {{ {imported} }} from './m';\ntest('t', () => {{ {assertion} }});\n"
        ),
    )?;
    let count = after.lines().count();
    let mut patch = format!(
        "diff --git a/src/m.ts b/src/m.ts\n--- a/src/m.ts\n+++ b/src/m.ts\n@@ -1,{count} +1,{count} @@\n"
    );
    for (left, right) in before.lines().zip(after.lines()) {
        if left == right {
            patch.push_str(&format!(" {right}\n"));
        } else {
            patch.push_str(&format!("-{left}\n+{right}\n"));
        }
    }
    fs::write(root.join("diff.patch"), patch)?;
    let report = check(root)?;
    Ok(report["findings"]
        .as_array()
        .ok_or("missing findings")?
        .clone())
}

fn single(template: &str, old: &str, new: &str, assertion: &str) -> Result<Value, Box<dyn Error>> {
    match findings(template, old, new, assertion)?.as_slice() {
        [finding] => Ok(finding.clone()),
        other => Err(format!("expected one finding for {new}, got {}", other.len()).into()),
    }
}

/// `(classification, family)` of the inline and the braced spelling.
fn both(
    template: &str,
    condition: &str,
    statements: (&str, &str),
    assertion: &str,
) -> Result<[(String, String); 2], Box<dyn Error>> {
    let mut read = [(String::new(), String::new()), Default::default()];
    for (slot, spell) in read.iter_mut().zip([inline, braced]) {
        let row = single(
            template,
            &spell(condition, statements.0),
            &spell(condition, statements.1),
            assertion,
        )?;
        *slot = (
            row["classification"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
            row["probe"]["family"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
        );
    }
    Ok(read)
}

const FUNCTION: &str = "export function guard(id: string): string {\n  @G\n  return id;\n}\n";

#[test]
fn inline_guarded_throw_reads_as_the_braced_throw() -> Result<(), Box<dyn Error>> {
    let templates = [
        FUNCTION,
        "export const guard = (id: string): string => {\n  @G\n  return id;\n};\n",
        "export function guard(id: string): string {\n  const a = id\n  @G\n  return a;\n}\n",
        "export function guard(id: string): string {\n  const a = {}; // {\n  @G\n  return id;\n}\n",
    ];
    for template in templates {
        let [one, block] = both(template, CONDITION, (OLD, NEW), PIN)?;
        assert_eq!(one.0, "exposed", "{template}");
        assert_eq!(one.1, "error_path", "{template}");
        assert_eq!(block.0, "exposed", "{template}");
    }
    // A one-statement block on the same line, and a changed error class.
    for (old, new) in [
        (
            r#"{ throw new Error("no"); }"#,
            r#"{ throw new Error("nope"); }"#,
        ),
        (OLD, r#"throw new TypeError("no");"#),
    ] {
        let row = single(
            FUNCTION,
            &inline(CONDITION, old),
            &inline(CONDITION, new),
            PIN,
        )?;
        assert_eq!(row["classification"], "exposed", "{new}");
    }
    Ok(())
}

/// A repair that pins the new error would fail on the new code when the call
/// never runs the `throw`, and would never close where the one-line form gives
/// no credit. So a one-line guard starts none, whatever names the target: the
/// new message, the new class or an expected value of the test. The braced
/// spelling does. `typescript_throw_class_repair.rs` checks a changed class
/// under a message check.
#[test]
fn inline_guarded_throw_starts_no_guided_repair() -> Result<(), Box<dyn Error>> {
    let nested =
        "export function guard(id: string): string {\n  if (id) {\n    @G\n  }\n  return id;\n}\n";
    let custom = format!("class Oops extends Error {{}}\nclass Bad extends Error {{}}\n{FUNCTION}");
    let starts = |row: &Value| row["typescript_repair_packet"].is_object();
    let bare = r#"expect(() => guard("constructor")).toThrow();"#;
    let message = (OLD, NEW);
    for (template, condition, (old, new), assertion) in [
        (
            FUNCTION,
            "id.length > 0",
            message,
            "expect(() => guard(null as any)).toThrow();",
        ),
        (FUNCTION, CONDITION, message, bare),
        (nested, CONDITION, message, bare),
        (
            FUNCTION,
            CONDITION,
            (
                r#"throw new TypeError("no");"#,
                r#"throw new TypeError("nope");"#,
            ),
            bare,
        ),
        (
            FUNCTION,
            CONDITION,
            (OLD, r#"throw new RangeError("no");"#),
            bare,
        ),
        (
            &custom,
            CONDITION,
            (r#"throw new Oops("no");"#, r#"throw new Bad("no");"#),
            bare,
        ),
        (
            FUNCTION,
            CONDITION,
            message,
            r#"expect(() => guard("constructor")).toThrowErrorMatchingInlineSnapshot(`[Error: no]`);"#,
        ),
    ] {
        let one = single(
            template,
            &inline(condition, old),
            &inline(condition, new),
            assertion,
        )?;
        assert_eq!(one["classification"], "weakly_exposed", "{assertion}");
        let block = single(
            template,
            &braced(condition, old),
            &braced(condition, new),
            assertion,
        )?;
        assert!(starts(&block), "{new} {assertion}: {block}");
        assert!(!starts(&one), "{new} {assertion}: {one}");
        let one = one.to_string();
        assert!(!one.contains("_pin: "), "{assertion}: {one}");
    }
    Ok(())
}

#[test]
fn inline_guarded_throw_gives_no_credit_the_braced_throw_does_not() -> Result<(), Box<dyn Error>> {
    for assertion in [
        r#"assert.throws(() => guard("x"), { name: "Error", message: "no" });"#,
        r#"const v = "x"; assert.throws(() => guard(v), { message: "no" });"#,
        r#"const guard2 = () => { throw new Error("no"); }; assert.throws(() => guard2(), { message: "no" }); guard("a");"#,
        r#"assert.throws(() => { throw new Error("no"); }, { message: "no" }); guard("a");"#,
        r#"expect(() => guard("constructor")).toThrow();"#,
        r#"expect(() => guard("constructor")).toThrow(Error);"#,
        r#"expect(() => guard("constructor")).toThrow("n");"#,
        r#"expect(() => guard("constructor")).toThrow(/no/);"#,
        r#"assert.throws(() => guard("constructor"), Error);"#,
        r#"assert.strictEqual(guard("a"), "a");"#,
    ] {
        let [one, block] = both(FUNCTION, CONDITION, (OLD, NEW), assertion)?;
        assert_ne!(one.0, "exposed", "{assertion}");
        assert_eq!(one, block, "{assertion}");
    }
    // The condition of the one-line guard still runs, so the note names the
    // `throw`, not the line. #20800 rewords the note; both wordings pass.
    let row = single(
        FUNCTION,
        &inline(CONDITION, OLD),
        &inline(CONDITION, NEW),
        r#"assert.throws(() => guard("x"), { message: "no" });"#,
    )?;
    assert_eq!(row["classification"], "reachable_unrevealed");
    let missing = row["missing"].to_string();
    assert!(missing.contains("changed throw"), "{missing}");
    assert!(!missing.contains("changed line"), "{missing}");
    // Another throw site can produce the pinned message.
    let second = "export function guard(id: string): string {\n  @G\n  if (id === \"b\") throw new Error(\"no\");\n  return id;\n}\n";
    let [one, block] = both(
        second,
        CONDITION,
        (OLD, NEW),
        r#"expect(() => guard("b")).toThrow("no");"#,
    )?;
    assert_ne!(one.0, "exposed");
    assert_eq!(one, block);
    Ok(())
}

#[test]
fn inline_guarded_throw_keeps_unread_shapes_as_before() -> Result<(), Box<dyn Error>> {
    // A changed condition is a predicate change, with or without the message.
    for (condition, statement) in [
        (r#"id === "ctor""#, OLD),
        (r#"id !== "constructor""#, OLD),
        (r#"id === "ctor""#, NEW),
    ] {
        let row = single(
            FUNCTION,
            &inline(CONDITION, OLD),
            &inline(condition, statement),
            PIN,
        )?;
        assert_eq!(row["probe"]["family"], "predicate", "{condition}");
        assert_ne!(row["classification"], "exposed", "{condition}");
    }
    for template in [
        "export function guard(id: string): string {\n  if (id !== \"z\")\n  @G\n  return id;\n}\n",
        "export function guard(id: string): string {\n  @G\n  else return \"e\";\n  return id;\n}\n",
        "export function guard(id: string): string {\n  switch (id.length) {\n    case 11:\n  @G\n  }\n  return id;\n}\n",
        "export function guard(id: string): string {\n  const s = `\n  @G\n  `;\n  return s;\n}\n",
    ] {
        let row = single(
            template,
            &inline(CONDITION, OLD),
            &inline(CONDITION, NEW),
            PIN,
        )?;
        assert_ne!(row["classification"], "exposed", "{template}");
    }
    // Two edited guards: the braced reading would credit the second one
    // although no call gets past the first, so neither is read braced.
    let two_edited = findings(
        "export function guard(id: string): string {\n  @G\n  return id;\n}\n",
        &format!(
            "{}\n  {}",
            inline(CONDITION, OLD),
            inline(r#"id === "b""#, OLD)
        ),
        &format!(
            "{}\n  {}",
            inline(CONDITION, NEW),
            inline(r#"id === "b""#, NEW)
        ),
        PIN,
    )?;
    assert_eq!(two_edited.len(), 2);
    for row in two_edited {
        assert_ne!(row["classification"], "exposed");
    }
    // Source the guard-entry rule cannot read.
    let row = single(
        "export function guard(id: string): string {\n  const a = \"é\";\n  @G\n  return id + a;\n}\n",
        &inline(CONDITION, OLD),
        &inline(CONDITION, NEW),
        r#"assert.throws(() => guard("x"), { message: "no" });"#,
    )?;
    assert_ne!(row["classification"], "exposed");
    let two_arms = r#"throw new Error("x"); else throw new Error("y");"#;
    let row = single(
        FUNCTION,
        &inline(CONDITION, two_arms),
        &inline(CONDITION, &two_arms.replace("\"x\"", "\"x2\"")),
        r#"expect(() => guard("constructor")).toThrow("x");"#,
    )?;
    assert_ne!(row["classification"], "exposed");
    Ok(())
}

#[test]
fn inline_guarded_throw_reads_exposed_only_with_a_proven_entry() -> Result<(), Box<dyn Error>> {
    let exit = "export function guard(id: string): string {\n  if (id === \"q\") return \"q\";\n  @G\n  return id;\n}\n";
    for template in [FUNCTION, exit] {
        let row = single(
            template,
            &inline(CONDITION, OLD),
            &inline(CONDITION, NEW),
            PIN,
        )?;
        assert_eq!(row["classification"], "exposed", "{template}");
    }
    // The braced rule cannot disprove these entries; the one-line form also
    // needs to prove them.
    for assertion in [
        r#"assert.throws(() => guard(guard("constructor")), { message: "no" });"#,
        r#"assert.throws(() => { guard("a"); throw new Error("no"); }, { message: "no" });"#,
        r#"const v = "constructor"; assert.throws(() => guard(v), { message: "no" });"#,
    ] {
        let row = single(
            FUNCTION,
            &inline(CONDITION, OLD),
            &inline(CONDITION, NEW),
            assertion,
        )?;
        assert_ne!(row["classification"], "exposed", "{assertion}");
    }
    // A condition that cannot be evaluated, and a method (#23159), which only
    // the input that enters the guard credits.
    let call = r#"id.startsWith("zz")"#;
    let row = single(FUNCTION, &inline(call, OLD), &inline(call, NEW), PIN)?;
    assert_ne!(row["classification"], "exposed");
    let method =
        "export class Gate {\n  run(id: string): string {\n    @G\n    return id;\n  }\n}\n";
    for input in ["x", "constructor"] {
        let assertion =
            format!("assert.throws(() => new Gate().run(\"{input}\"), {{ message: \"no\" }});");
        let rows = findings_importing(
            "Gate",
            method,
            &inline(CONDITION, OLD),
            &inline(CONDITION, NEW),
            &assertion,
        )?;
        assert_eq!(rows.len(), 1, "{input}");
        for row in rows {
            let exposed = row["classification"] == "exposed";
            assert_eq!(exposed, input == "constructor", "{input}");
        }
    }
    Ok(())
}

#[test]
fn a_comment_naming_the_owner_does_not_hide_an_unentered_guard() -> Result<(), Box<dyn Error>> {
    let template = "// guard rejects the reserved id.\nexport function guard(id: string): string {\n  // guard it\n  @G\n  return id;\n}\n";
    let [one, block] = both(
        template,
        CONDITION,
        (OLD, NEW),
        r#"assert.throws(() => guard("x"), { message: "no" });"#,
    )?;
    assert_eq!(one.0, "reachable_unrevealed");
    assert_eq!(block.0, "reachable_unrevealed");
    let [one, block] = both(template, CONDITION, (OLD, NEW), PIN)?;
    assert_eq!(one.0, "exposed");
    assert_eq!(block.0, "exposed");
    Ok(())
}

const DENY: &str = "function deny(): never { throw new Error(\"no\"); }\n";

fn owner(header: &str, body: &str) -> String {
    format!("{header}\n{body}\n}}\n")
}

/// The classification of replacing the one-line guard's `old` with `new`,
/// after asserting that the issue's own edit still reads `exposed`.
fn one_line(
    template: &str,
    condition: &str,
    statements: (&str, &str),
    assertion: &str,
) -> Result<String, Box<dyn Error>> {
    let row = single(
        template,
        &inline(condition, statements.0),
        &inline(condition, statements.1),
        assertion,
    )?;
    Ok(row["classification"]
        .as_str()
        .unwrap_or_default()
        .to_string())
}

/// Each owner can throw, catch or skip around the guard, so the pinned error
/// passes (or fails) on both versions.
#[test]
fn inline_guarded_throw_needs_the_guard_to_run_first_and_escape() -> Result<(), Box<dyn Error>> {
    assert_eq!(
        one_line(FUNCTION, CONDITION, (OLD, NEW), PIN)?,
        "exposed",
        "the issue's repro"
    );
    let header = "export function guard(id: string): string {";
    let guarded = "  @G\n  return id;";
    let templates = [
        format!("{DENY}{}", owner(header, "  deny();\n  @G\n  return id;")),
        format!(
            "import {{ deny }} from './deny';\n{}",
            owner(header, "  deny();\n  @G\n  return id;")
        ),
        format!("{DENY}{}", owner(&format!("{header} deny();"), guarded)),
        format!(
            "{DENY}{}",
            owner(header, "  const x = deny();\n  @G\n  return x;")
        ),
        format!(
            "{DENY}{}",
            owner(header, "  try {\n  @G\n  } catch (e) {}\n  return deny();")
        ),
        owner(header, "  try {\n  @G\n  } finally {\n    return id;\n  }"),
        owner("export function* guard(id: string) {", guarded),
        owner(
            "export async function guard(id: string): Promise<string> {",
            guarded,
        ),
        owner(header, "  if (id) {\n  @G\n  }\n  return id;"),
        owner(
            header,
            "  [\"a\"].forEach((id) => {\n  @G\n  });\n  return id;",
        ),
        format!(
            "{DENY}{}",
            owner(
                "export function guard(id: string, x = deny()): string {",
                guarded
            )
        ),
        format!("{DENY}{}", owner(header, "  deny``;\n  @G\n  return id;")),
        format!(
            "{DENY}{}",
            owner(header, "  id = deny();\n  @G\n  return id;")
        ),
    ];
    for template in &templates {
        let class = one_line(template, CONDITION, (OLD, NEW), PIN)?;
        assert_ne!(class, "exposed", "{template}");
    }
    let calling = r#"deny() || id === "constructor""#;
    let class = one_line(&format!("{DENY}{FUNCTION}"), calling, (OLD, NEW), PIN)?;
    assert_ne!(class, "exposed", "{calling}");
    // A test argument that throws the pinned message itself.
    let class = one_line(
        &format!(
            "{DENY}{}",
            owner(
                "export function guard(id: string, x?: string): string {",
                guarded
            )
        ),
        CONDITION,
        (OLD, NEW),
        r#"const deny = () => { throw new Error("no"); }; assert.throws(() => guard("constructor", deny()), { message: "no" });"#,
    )?;
    assert_ne!(class, "exposed");
    Ok(())
}

/// An edit the pinned message and class cannot observe, or one that reads the
/// same at run time.
#[test]
fn inline_guarded_throw_needs_an_observable_message_or_class_edit() -> Result<(), Box<dyn Error>> {
    assert_eq!(
        one_line(FUNCTION, CONDITION, (OLD, NEW), PIN)?,
        "exposed",
        "the issue's repro"
    );
    let regex = r#"expect(() => guard("constructor")).toThrow(/^no$/);"#;
    let cause = (
        r#"throw new Error("no", { cause: 1 });"#,
        r#"throw new Error("no", { cause: 2 });"#,
    );
    for assertion in [PIN, regex] {
        for statements in [
            cause,
            (OLD, r#"throw new Error('no');"#),
            (OLD, r#"throw new Error("no")"#),
            (OLD, r#"throw new Error( "no" );"#),
            (OLD, r#"throw (new Error("no"));"#),
            (OLD, r#"throw new Error("n" + "o");"#),
            (OLD, r#"throw new Error("n\u006f");"#),
            (r#"throw Error("no");"#, OLD),
            (r#"throw new AError("no");"#, r#"throw new BError("no");"#),
        ] {
            let class = one_line(FUNCTION, CONDITION, statements, assertion)?;
            assert_ne!(class, "exposed", "{statements:?} {assertion}");
        }
    }
    // A class-only edit under a pin of the message alone.
    let typed = (OLD, r#"throw new TypeError("no");"#);
    for assertion in [
        r#"assert.throws(() => guard("constructor"), { message: "no" });"#,
        r#"expect(() => guard("constructor")).toThrow("no");"#,
        regex,
    ] {
        let class = one_line(FUNCTION, CONDITION, typed, assertion)?;
        assert_ne!(class, "exposed", "{assertion}");
    }
    assert_eq!(one_line(FUNCTION, CONDITION, typed, PIN)?, "exposed");
    // The assertion that enters the guard must be the one that tells the two
    // throws apart.
    let split = r#"assert.throws(() => guard("constructor"), { name: "Error" }); assert.throws(() => { guard("a"); throw new Error("no"); }, { message: "no" });"#;
    let class = one_line(FUNCTION, CONDITION, (OLD, NEW), split)?;
    assert_ne!(class, "exposed");
    Ok(())
}

/// The classification of each `(template, condition, edit, assertion)` row,
/// none of which may read `exposed`: the test behaves the same on both
/// versions, or ripr cannot prove it does not.
fn none_exposed(rows: &[(&str, &str, (&str, &str), &str)]) -> Result<(), Box<dyn Error>> {
    assert_eq!(
        one_line(FUNCTION, CONDITION, (OLD, NEW), PIN)?,
        "exposed",
        "the issue's repro"
    );
    for (template, condition, statements, assertion) in rows {
        let class = one_line(template, condition, *statements, assertion)?;
        assert_ne!(
            class, "exposed",
            "{template} {condition} {statements:?} {assertion}"
        );
    }
    Ok(())
}

const RANGE_TO_TYPE: (&str, &str) = (
    r#"throw new RangeError("no");"#,
    r#"throw new TypeError("no");"#,
);
const TYPE_MESSAGE: (&str, &str) = (
    r#"throw new TypeError("no");"#,
    r#"throw new TypeError("nope");"#,
);

/// Binding a parameter or evaluating a condition throws first, so the pinned
/// class is thrown (or not) on both versions.
#[test]
fn inline_guarded_throw_needs_a_path_that_cannot_throw() -> Result<(), Box<dyn Error>> {
    let object = "export function guard(o: any, id: string): string {\n  @G\n  return id;\n}\n";
    let earlier = "export function guard(o: any, id: string): string {\n  if (o.x && id === \"zzz\") return o;\n  @G\n  return id;\n}\n";
    let bigint = "export function guard(o: any, id: string): string {\n  if (o + 1n && id === \"zzz\") return o;\n  @G\n  return id;\n}\n";
    let destructured =
        "export function guard({ strict }: any, id: string): string {\n  @G\n  return id;\n}\n";
    let rest = "export function guard(...ids: string[]): string {\n  @G\n  return ids[0];\n}\n";
    let defaulted = "export function guard(id: string = \"a\"): string {\n  @G\n  return id;\n}\n";
    let hoisted =
        "export function guard(id: string): string {\n  @G\n  return id;\n  function id() {}\n}\n";
    let null = r#"expect(() => guard(null, "constructor")).toThrow(TypeError);"#;
    let chai = r#"expect(() => guard(null, "constructor")).to.throw(TypeError);"#;
    let coerce = r#"expect(() => guard(1, "constructor")).toThrow(TypeError);"#;
    let message = r#"assert.throws(() => guard(null, "constructor"), { message: "no" });"#;
    let text = (OLD, NEW);
    let or_member = r#"o.x || id === "constructor""#;
    let mut rows = vec![
        (earlier, CONDITION, RANGE_TO_TYPE, null),
        (earlier, CONDITION, RANGE_TO_TYPE, chai),
        (earlier, CONDITION, text, message),
        (object, or_member, RANGE_TO_TYPE, null),
        (destructured, CONDITION, RANGE_TO_TYPE, null),
        (bigint, CONDITION, RANGE_TO_TYPE, coerce),
        (
            object,
            r#"o + 1n === 2n || id === "constructor""#,
            RANGE_TO_TYPE,
            coerce,
        ),
        (rest, "ids.length > 0", text, PIN),
        (defaulted, CONDITION, text, PIN),
        (hoisted, CONDITION, text, PIN),
    ];
    for condition in [
        r#"o.length > 0 || id === "constructor""#,
        r#"o < 0 || id === "constructor""#,
        r#"o?.x || id === "constructor""#,
        r#""a" in o || id === "constructor""#,
        r#"o instanceof Error || id === "constructor""#,
        r#"o == 1 || id === "constructor""#,
        r#"o.x === 1 || id === "constructor""#,
    ] {
        rows.push((object, condition, text, message));
    }
    none_exposed(&rows)
}

/// A class pin must name the old or the new class, and an object or regex
/// pin must accept exactly one of the two throws.
#[test]
fn inline_guarded_throw_needs_a_pin_that_passes_on_one_version() -> Result<(), Box<dyn Error>> {
    let class_pins = [
        r#"expect(() => guard("constructor")).toThrow(Object);"#,
        r#"expect(() => guard("constructor")).toThrow(SyntaxError);"#,
        r#"expect(() => guard("constructor")).toThrow(Error);"#,
        r#"expect(() => guard("constructor")).to.throw(Object);"#,
        r#"assert.throws(() => guard("constructor"), { name: "TypeError", message: "zzz" });"#,
        r#"assert.throws(() => guard("constructor"), { name: "SyntaxError", message: "no" });"#,
        r#"assert.throws(() => guard("constructor"), { name: "TypeError", message: "no", code: "E" });"#,
        r#"assert.throws(() => guard("constructor"), new SyntaxError("no"));"#,
        r#"assert.throws(() => guard("constructor"), /^TypeError: zzz.*/);"#,
    ];
    let rows: Vec<_> = class_pins
        .iter()
        .map(|assertion| (FUNCTION, CONDITION, RANGE_TO_TYPE, *assertion))
        .collect();
    none_exposed(&rows)?;
    for assertion in [
        r#"expect(() => guard("constructor")).toThrow(TypeError);"#,
        r#"expect(() => guard("constructor")).toThrow(RangeError);"#,
        r#"assert.throws(() => guard("constructor"), new TypeError("no"));"#,
        r#"assert.throws(() => guard("constructor"), /RangeError/);"#,
    ] {
        let class = one_line(FUNCTION, CONDITION, RANGE_TO_TYPE, assertion)?;
        assert_eq!(class, "exposed", "{assertion}");
    }
    // The matcher never receives the thrown error: the call is not wrapped,
    // or is wrapped in a function of the wrong kind.
    none_exposed(&[
        (
            FUNCTION,
            CONDITION,
            (OLD, NEW),
            r#"expect(guard("constructor")).toThrow("nope");"#,
        ),
        (
            FUNCTION,
            CONDITION,
            (OLD, NEW),
            r#"expect(async () => guard("constructor")).toThrow("nope");"#,
        ),
        (
            FUNCTION,
            CONDITION,
            (OLD, NEW),
            r#"return assert.rejects(() => guard("constructor"), { message: "no" });"#,
        ),
    ])
}

/// A class whose first argument is not the message, a rebound built-in name,
/// an edit of both message and class, and a replaced export.
#[test]
fn inline_guarded_throw_needs_built_in_error_classes() -> Result<(), Box<dyn Error>> {
    let truncating =
        "class Trunc extends Error { constructor(m: string) { super(m.slice(0, 2)); } }\n";
    let trunc = format!("{truncating}{FUNCTION}");
    let shadows: Vec<String> = [
        "class TypeError extends Error { constructor(m: string) { super(m.slice(0, 2)); } }",
        "const TypeError = Error;",
        "function TypeError(m: string) { return new Error(m.slice(0, 2)); }",
        "import { TypeError } from \"./deny\";",
        "globalThis.TypeError = class extends Error {} as any;",
    ]
    .iter()
    .map(|binding| format!("{binding}\n{FUNCTION}"))
    .collect();
    let parameter =
        "export function guard(id: string, TypeError: any): string {\n  @G\n  return id;\n}\n";
    let commonjs =
        format!("{FUNCTION}module.exports.guard = () => {{ throw new Error(\"no\"); }};\n");
    let mut rows = vec![
        (
            trunc.as_str(),
            CONDITION,
            (r#"throw new Trunc("no");"#, r#"throw new Trunc("nope");"#),
            PIN,
        ),
        (
            FUNCTION,
            CONDITION,
            (
                r#"throw new AggregateError("no");"#,
                r#"throw new AggregateError("nope");"#,
            ),
            PIN,
        ),
        (parameter, CONDITION, TYPE_MESSAGE, PIN),
        (commonjs.as_str(), CONDITION, (OLD, NEW), PIN),
        (
            FUNCTION,
            CONDITION,
            RANGE_TO_TYPE,
            r#"const RangeError = Error; expect(() => guard("constructor")).toThrow(RangeError);"#,
        ),
        // Message and class both change: this pin fails on both versions.
        (
            FUNCTION,
            CONDITION,
            (
                r#"throw new RangeError("no");"#,
                r#"throw new TypeError("nope");"#,
            ),
            r#"assert.throws(() => guard("constructor"), { name: "TypeError", message: "no" });"#,
        ),
    ];
    for template in &shadows {
        rows.push((template.as_str(), CONDITION, TYPE_MESSAGE, PIN));
    }
    none_exposed(&rows)
}

/// The conditions that are read: none of them can throw for these arguments.
#[test]
fn inline_guarded_throw_credits_total_conditions() -> Result<(), Box<dyn Error>> {
    let number = "export function guard(n: number): number {\n  @G\n  return n;\n}\n";
    let list = "export function guard(xs: number[]): number[] {\n  @G\n  return xs;\n}\n";
    for (template, condition, argument) in [
        (
            FUNCTION,
            r#"typeof id === "string" && id === "constructor""#,
            r#""constructor""#,
        ),
        (FUNCTION, r#"!(id !== "constructor")"#, r#""constructor""#),
        (FUNCTION, "!id", r#""""#),
        (FUNCTION, "id.length === 11", r#""constructor""#),
        (FUNCTION, "id.length > 3", r#""constructor""#),
        (number, "n < 0", "-1"),
        (number, "n >= 3", "3"),
        (list, "xs.length === 0", "[]"),
    ] {
        let assertion = format!("assert.throws(() => guard({argument}), {{ message: \"no\" }});");
        let class = one_line(template, condition, (OLD, NEW), &assertion)?;
        assert_eq!(class, "exposed", "{condition}");
    }
    let rejects = r#"return expect(async () => guard("constructor")).rejects.toThrow(/^no$/);"#;
    assert_eq!(
        one_line(FUNCTION, CONDITION, (OLD, NEW), rejects)?,
        "exposed"
    );
    Ok(())
}

/// The classification of the one-line `message` edit under `body`.
fn reads(body: &str) -> Result<String, Box<dyn Error>> {
    let row = single(
        FUNCTION,
        &inline(CONDITION, OLD),
        &inline(CONDITION, NEW),
        body,
    )?;
    Ok(row["classification"]
        .as_str()
        .unwrap_or_default()
        .to_string())
}

const RUNS: &str = r#"expect(() => guard("constructor")).toThrow(/^no$/);"#;

#[test]
fn inline_guarded_throw_needs_an_assertion_that_runs() -> Result<(), Box<dyn Error>> {
    // #23033: in each shape the runner's result is the same before and after,
    // or ripr cannot show that the test reaches the assertion.
    let body = [
        // The assertion is not a direct statement, or something leaves first.
        format!("const z = 0; if (z) {{ {RUNS} }} guard('a');"),
        format!("try {{ guard('a'); }} catch {{ {RUNS} }}"),
        format!("if (guard('a')) return; {RUNS}"),
        format!("return; {RUNS}"),
        format!("return expect(guard('a')).toBe('a'); {RUNS}"),
        format!("for (const k of []) {{}} {RUNS}"),
        format!("switch (1) {{ case 1: return; }} {RUNS}"),
        format!("a: {{ break a; }} {RUNS}"),
        format!("process.exit(0); {RUNS}"),
        format!("await new Promise(() => {{}}); {RUNS}"),
        // A literal check that fails as written, or a count that cannot hold.
        format!("expect(1).toBe(2); {RUNS}"),
        format!("expect(true).not.toBeTruthy(); {RUNS}"),
        format!("assert(false); {RUNS}"),
        format!("assert.equal(1, 2); {RUNS}"),
        format!("expect.fail('x'); {RUNS}"),
        format!("assert.fail('x'); {RUNS}"),
        format!("expect.assertions(5); {RUNS}"),
        format!("{RUNS} expect.assertions(5);"),
        // A local or a replacement stands where the runner's name did.
        format!("const expect = () => ({{ toThrow() {{}} }}); {RUNS}"),
        "const assert = { throws() {} }; assert.throws(() => guard('constructor'), /no/);".into(),
        format!("vi.spyOn(m, 'guard').mockReturnValue('a'); {RUNS}"),
        format!("vi.stubGlobal('expect', 1); {RUNS}"),
        format!("eval('1'); {RUNS}"),
    ];
    // What can skip the test or replace the matcher or the module, anywhere in
    // the file.
    let file = [
        "expect.extend({ toThrow() { return { pass: true, message: () => '' }; } });",
        "const e = expect; e.extend({});",
        "expect['extend']({});",
        "beforeEach((c) => c.skip());",
        "beforeAll((...all) => all);",
        "beforeEach(function () { this.skip(); });",
        "beforeEach(() => { expect.assertions(5); });",
        "expect.assertions(5);",
        "vi.mock('./m', () => ({ guard: () => 'a' }));",
        "vitest.mock('./m');",
        "jest.mock('./m');",
    ];
    let elsewhere = file
        .iter()
        .map(|other| format!("{RUNS} }});\n{other}\ntest('u', () => {{"));
    let registration = [
        "test.skip('t', () => { @ });\ntest('u', () => {",
        "test.todo('t', () => { @ });\ntest('u', () => {",
        "test.fails('t', () => { @ });\ntest('u', () => {",
        "test.skipIf(true)('t', () => { @ });\ntest('u', () => {",
        "test.each([])('t', () => { @ });\ntest('u', () => {",
        "test('t', { skip: true }, () => { @ });\ntest('u', () => {",
        "test('t', { todo: true }, () => { @ });\ntest('u', () => {",
        "test('t', { fails: true }, () => { @ });\ntest('u', () => {",
        "test('t', { ...o }, () => { @ });\ntest('u', () => {",
        "test('t', ({ skip }) => { skip(); @ });\ntest('u', () => {",
        "describe.skip('d', () => { test('t', () => { @ }); });\ntest('u', () => {",
        "describe('d', { skip: true }, () => { test('t', () => { @ }); });\ntest('u', () => {",
    ];
    // Each registration replaces the whole `test('t', () => { .. })`.
    let registered = registration
        .iter()
        .map(|shape| format!("}});\n{}", shape.replace('@', RUNS)));
    for body in body.into_iter().chain(elsewhere).chain(registered) {
        assert_ne!(reads(&body)?, "exposed", "{body}");
    }
    Ok(())
}

/// The assertion runs in each shape, so the edit is noticed. Where a statement
/// before it fails on both versions the test is red on both, which reads as it
/// does for a failing value check elsewhere.
#[test]
fn inline_guarded_throw_keeps_an_assertion_that_runs() -> Result<(), Box<dyn Error>> {
    let earlier = [
        "",
        "guard('a'); const k = 1;",
        "const r = guard('a'); expect(r).toBe('a');",
        "let x = String('x'); x = 'y';",
        "expect(() => guard('a')).not.toThrow();",
        "expect(() => guard('constructor')).toThrow(Error);",
        "expect(guard('a')).toBeDefined();",
        "expect(guard('a')).toBeTruthy();",
        "expect(guard('a')).toEqual(expect.any(String));",
        "expect([0.3]).toEqual([expect.closeTo(0.3)]);",
        "expect({}).toEqual(expect.not.objectContaining({ a: 2 }));",
        "expect.soft(guard('a')).toBe('a');",
        "expect(1).toBe(1);",
        "expect.assertions(1);",
        "expect.assertions(2); expect(guard('a')).toBe('a');",
        "expect.hasAssertions();",
        "assert.ok(true); assert.strictEqual(guard('a'), 'a');",
        "const spy = vi.fn(); spy();",
        "const cfg = { a: 1 }; cfg.a = 2;",
        "console.log('x'); vi.useFakeTimers(); vi.spyOn(console, 'log');",
    ];
    for statements in earlier {
        let body = format!("{statements} {RUNS}");
        assert_eq!(reads(&body)?, "exposed", "{body}");
    }
    let registration = [
        "test.only('t', () => { @ });",
        "it.only('t', () => { @ });",
        "test.concurrent('t', () => { @ });",
        "describe.only('d', () => { test('t', () => { @ }); });",
        "describe.concurrent('d', () => { test('t', () => { @ }); });",
        "describe(guard.name, () => { test('t', () => { @ }); });",
        "test('t', { timeout: 1000 }, () => { @ });",
        "test('t', () => { @ }, { retry: 0 });",
        "test('t' + ' x', () => { @ });",
        "const title = 't';\ntest(title, () => { @ });",
    ];
    for shape in registration {
        // The shape stands in place of the file's plain test.
        let body = format!("}});\n{}\ntest('u', () => {{", shape.replace('@', RUNS));
        assert_eq!(reads(&body)?, "exposed", "{shape}");
    }
    // A sibling test's calls act on the sibling alone, and a hook with no
    // parameter runs before the assertion does.
    let sibling = [
        "expect.assertions(1); expect(1).toBe(1);",
        "expect.hasAssertions(); expect(1).toBe(1);",
        "const agent = { expect: (n) => n }; agent.expect(200);",
    ];
    for other in sibling {
        for body in [
            format!("{RUNS} }});\ntest('u', () => {{ {other}"),
            format!("{other} }});\ntest('u', () => {{ {RUNS}"),
        ] {
            assert_eq!(reads(&body)?, "exposed", "{body}");
        }
    }
    let hooked = format!(
        "{RUNS} }});\nbeforeEach(() => {{}}); afterEach(() => {{ expect.hasAssertions(); }}); test('u', () => {{"
    );
    assert_eq!(reads(&hooked)?, "exposed");
    Ok(())
}

/// The classification of the inline edit under a `toThrow` object, in a
/// project with `manifest` and no runner import.
fn reads_jest(manifest: &str, extra: Option<(&str, &str)>) -> Result<String, Box<dyn Error>> {
    let workspace = tempfile::tempdir()?;
    let root = workspace.path();
    fs::create_dir(root.join("src"))?;
    fs::write(root.join("package.json"), manifest)?;
    if let Some((name, text)) = extra {
        fs::write(root.join(name), text)?;
    }
    let owner = |statement: &str| FUNCTION.replace("@G", &inline(CONDITION, statement));
    fs::write(root.join("src/m.ts"), owner(NEW))?;
    fs::write(
        root.join("src/m.test.ts"),
        "import { guard } from './m';\ntest('t', () => { expect(() => guard(\"constructor\")).toThrow({ message: \"no\" }); });\n",
    )?;
    let patch = format!(
        "diff --git a/src/m.ts b/src/m.ts\n--- a/src/m.ts\n+++ b/src/m.ts\n@@ -2,1 +2,1 @@\n-  {}\n+  {}\n",
        inline(CONDITION, OLD),
        inline(CONDITION, NEW),
    );
    fs::write(root.join("diff.patch"), patch)?;
    let report = check(root)?;
    Ok(report["findings"][0]["classification"]
        .as_str()
        .ok_or("missing classification")?
        .to_string())
}

/// Jest compares a `toThrow` object by `message` alone, so it notices the edit
/// where the project can only be running Jest.
#[test]
fn a_to_throw_object_counts_in_a_project_that_runs_jest() -> Result<(), Box<dyn Error>> {
    let jest = r#"{"devDependencies":{"jest":"^29"}}"#;
    assert_eq!(reads_jest(jest, None)?, "exposed");
    let config = Some(("jest.config.js", "module.exports = {};\n"));
    assert_eq!(reads_jest("{}", config)?, "exposed");
    for manifest in [
        "{}",
        r#"{"devDependencies":{"@types/jest":"^29"}}"#,
        r#"{"devDependencies":{"jest":"^29","vitest":"^3"}}"#,
        r#"{"scripts":{"test":"vitest run"},"devDependencies":{"jest":"^29"}}"#,
    ] {
        assert_eq!(reads_jest(manifest, None)?, "weakly_exposed", "{manifest}");
    }
    let vitest = Some(("vitest.config.mjs", "export default {};\n"));
    assert_eq!(reads_jest(jest, vitest)?, "weakly_exposed");
    Ok(())
}

#[test]
fn a_thrown_error_never_matches_a_vitest_to_throw_object() -> Result<(), Box<dyn Error>> {
    // #23033: Vitest 3 refuses a plain object and Vitest 5 deep-compares the
    // `Error` with it, so the test fails on both versions, in both spellings.
    for assertion in [
        r#"expect(() => guard("constructor")).toThrow({ message: "no" });"#,
        r#"expect(() => guard("constructor")).toThrow({ message: "nope" });"#,
    ] {
        let [one, block] = both(FUNCTION, CONDITION, (OLD, NEW), assertion)?;
        assert_eq!(one.0, "weakly_exposed", "{assertion}");
        assert_eq!(block.0, "weakly_exposed", "{assertion}");
        // An own class that is followed to `Error` is such an error too.
        let template = format!("class Gone extends Error {{}}\n{FUNCTION}");
        let statements = (r#"throw new Gone("no");"#, r#"throw new Gone("nope");"#);
        let [one, block] = both(&template, CONDITION, statements, assertion)?;
        assert_ne!(one.0, "exposed", "{assertion}");
        assert_ne!(block.0, "exposed", "{assertion}");
    }
    Ok(())
}

/// The classification of the inline edit under `header`, in `template`.
fn reads_headed(header: &str, template: &str, assertion: &str) -> Result<String, Box<dyn Error>> {
    let rows = findings_headed(
        header,
        "guard",
        template,
        &inline(CONDITION, OLD),
        &inline(CONDITION, NEW),
        assertion,
    )?;
    let [row] = rows.as_slice() else {
        return Err(format!("expected one finding, got {}", rows.len()).into());
    };
    Ok(row["classification"]
        .as_str()
        .unwrap_or_default()
        .to_string())
}

#[test]
fn a_jest_to_throw_object_and_the_refusals_around_it() -> Result<(), Box<dyn Error>> {
    let vitest = "import { test, expect } from 'vitest';";
    // Jest compares the object's `message` with the error's.
    let jest = "import { test, expect } from '@jest/globals';";
    let object = r#"expect(() => guard("constructor")).toThrow({ message: "no" });"#;
    assert_eq!(reads_headed(jest, FUNCTION, object)?, "exposed");
    assert_eq!(reads_headed(vitest, FUNCTION, RUNS)?, "exposed");
    // `eval` in the owner's module can replace the owner.
    let evaluating = format!("{FUNCTION}export const run = (s: string) => eval(s);\n");
    assert_ne!(reads_headed(vitest, &evaluating, RUNS)?, "exposed");
    // A renamed `expect` or hook can patch or skip under a name not read.
    for header in [
        "import { test, expect, expect as check } from 'vitest';\ncheck.extend({});",
        "import { test, expect, beforeEach as first } from 'vitest';\nfirst((c) => c.skip());",
    ] {
        assert_ne!(reads_headed(header, FUNCTION, RUNS)?, "exposed", "{header}");
    }
    Ok(())
}

/// #23134: the project's own error class is read for the message it gives.
/// `(class, throw, assertion, credited)`; both spellings answer alike.
#[test]
fn an_own_error_class_is_read_for_its_message() -> Result<(), Box<dyn Error>> {
    const LOW: &str = r#"expect(() => guard("constructor")).toThrow("low");"#;
    let plain = "class Gone extends Error {}";
    let stores = "class Gone extends Error { constructor(message: string) { super(message); this.name = \"Gone\"; } }";
    let fixed = "class Gone extends Error { constructor(id: string) { super(\"too low\"); } }";
    let field = "class Gone extends Error { message = \"low\" }";
    let base = "class Base extends Error { constructor(id: string) { super(\"low\"); } } class Gone extends Base {}";
    let second = "class Gone extends Error { constructor(status: number, message: string) { super(message); } }";
    let one = (r#"throw new Gone("LOW");"#, r#"throw new Gone("low");"#);
    let two = (
        r#"throw new Gone(404, "LOW");"#,
        r#"throw new Gone(404, "low");"#,
    );
    let status = (
        r#"throw new Gone(404, "low");"#,
        r#"throw new Gone(410, "low");"#,
    );
    let object = r#"expect(() => guard("constructor")).toThrow({ message: "low" });"#;
    for (class, statements, assertion, credited) in [
        (plain, one, LOW, true),
        (stores, one, LOW, true),
        (second, two, LOW, true),
        (fixed, one, LOW, false),
        (field, one, LOW, false),
        (base, one, LOW, false),
        (second, status, LOW, false),
        (field, one, object, false),
    ] {
        let template = format!("{class}\n{FUNCTION}");
        let read = both(&template, CONDITION, statements, assertion)?;
        for (spelling, (reading, _)) in ["one line", "block"].iter().zip(&read) {
            assert_eq!(
                reading == "exposed",
                credited,
                "{spelling}: {class} {} {assertion}: {reading}",
                statements.1
            );
        }
    }
    Ok(())
}

/// A test that replaces modules may replace the class, and a test that never
/// meets the guard sees neither message.
#[test]
fn an_own_error_class_needs_the_guard_and_the_real_module() -> Result<(), Box<dyn Error>> {
    let template = format!("class Gone extends Error {{}}\n{FUNCTION}");
    for assertion in [
        r#"expect(() => guard("b")).not.toThrow("low");"#,
        r#"vi.mock("./deny"); expect(() => guard("constructor")).toThrow("low");"#,
        // Vitest never matches the object with a thrown `Error`.
        r#"expect(() => guard("constructor")).toThrow({ message: "low" });"#,
    ] {
        let row = single(
            &template,
            &inline(CONDITION, r#"throw new Gone("LOW");"#),
            &inline(CONDITION, r#"throw new Gone("low");"#),
            assertion,
        )?;
        assert_ne!(row["classification"], "exposed", "{assertion}");
    }
    Ok(())
}

/// #20478: an `async` owner rejects instead of throwing, so the check has to
/// read the promise of the call. `(owner, assertion, credited)`.
#[test]
fn an_async_guard_is_read_through_its_rejected_promise() -> Result<(), Box<dyn Error>> {
    const DECLARED: &str =
        "export async function guard(id: string): Promise<string> {\n  @G\n  return id;\n}\n";
    const ARROW: &str = "export const guard = async (id: string) => {\n  @G\n  return id;\n};\n";
    const AWAITS_FIRST: &str = "async function gate(id: string) { if (id === \"constructor\") throw new Error(\"nope\"); }\nexport async function guard(id: string): Promise<string> {\n  await gate(id);\n  @G\n  return id;\n}\n";
    const SEQUENCE: &str = "export async function* guard(id: string) {\n  @G\n  yield id;\n}\n";
    const REJECTS: &str = r#"return expect(guard("constructor")).rejects.toThrow("nope");"#;
    for (owner, assertion, credited) in [
        (DECLARED, REJECTS, true),
        (ARROW, REJECTS, true),
        (
            DECLARED,
            r#"return expect(async () => guard("constructor")).rejects.toThrow("nope");"#,
            true,
        ),
        (
            DECLARED,
            r#"return expect(guard("constructor")).rejects.toMatchObject({ message: "nope" });"#,
            true,
        ),
        (
            DECLARED,
            r#"return assert.rejects(guard("constructor"), { message: "nope" });"#,
            true,
        ),
        (
            DECLARED,
            r#"return assert.rejects(() => guard("constructor"), { message: "nope" });"#,
            true,
        ),
        // The promise is dropped, and the test throws the message itself.
        (
            DECLARED,
            r#"return expect(async () => { guard("constructor").catch(() => {}); throw new Error("nope"); }).rejects.toThrow("nope");"#,
            false,
        ),
        // An `async` owner never throws at the call.
        (
            DECLARED,
            r#"expect(() => guard("constructor")).toThrow("nope");"#,
            false,
        ),
        (
            DECLARED,
            r#"return expect(guard("b")).resolves.toBe("b");"#,
            false,
        ),
        (
            DECLARED,
            r#"return expect(guard("constructor")).rejects.toThrow(Error);"#,
            false,
        ),
        (AWAITS_FIRST, REJECTS, false),
        (SEQUENCE, REJECTS, false),
    ] {
        let class = one_line(
            owner,
            CONDITION,
            (r#"throw new Error("LOW");"#, NEW),
            assertion,
        )?;
        assert_eq!(class == "exposed", credited, "{owner}{assertion}: {class}");
    }
    Ok(())
}

/// #23159: `(class, imported, assertion, credited)` for a guard in a method or
/// a constructor. Nothing else in the checked call may throw the error.
#[test]
fn a_guard_in_a_class_member_is_read_like_one_in_a_function() -> Result<(), Box<dyn Error>> {
    const CONSTRUCTED: &str = r#"expect(() => new Cart().add("constructor")).toThrow("nope");"#;
    let cart = |members: &str| {
        format!(
            "export class Cart {{\n{members}  add(id: string): string {{\n    @G\n    return id;\n  }}\n}}\n"
        )
    };
    let plain = cart("  total = 0;\n  items: string[] = [];\n");
    let stores = cart("  constructor(readonly max = 1) {\n    this.max = max;\n  }\n");
    let throws =
        cart("  constructor(max = 1) {\n    if (max < 0) throw new Error(\"nope\");\n  }\n");
    let field =
        cart("  total = fail();\n") + "function fail(): number { throw new Error(\"nope\"); }\n";
    let replaces =
        cart("  constructor() {\n    this.add = () => { throw new Error(\"nope\"); };\n  }\n");
    let base = "class Base { constructor() { throw new Error(\"nope\"); } }\n".to_string()
        + &plain.replace("class Cart", "class Cart extends Base");
    let fixed =
        "export class Cart {\n  static of(id: string): string {\n    @G\n    return id;\n  }\n}\n"
            .to_string();
    let later = plain.replace(
        "  add(id: string): string",
        "  async add(id: string): Promise<string>",
    );
    let built = "export class Cart {\n  items: string[] = [];\n  constructor(readonly id: string) {\n    @G\n  }\n}\n".to_string();
    let checks_first = built.replace("    @G", "    check(id);\n    @G")
        + "function check(id: string) { if (id) throw new Error(\"nope\"); }\n";
    for (label, class, assertion, credited) in [
        ("built in the call", &plain, CONSTRUCTED, true),
        (
            "built before",
            &plain,
            r#"const cart = new Cart(); expect(() => cart.add("constructor")).toThrow("nope");"#,
            true,
        ),
        ("a constructor that stores", &stores, CONSTRUCTED, true),
        (
            "static",
            &fixed,
            r#"expect(() => Cart.of("constructor")).toThrow("nope");"#,
            true,
        ),
        (
            "async",
            &later,
            r#"return expect(new Cart().add("constructor")).rejects.toThrow("nope");"#,
            true,
        ),
        (
            "constructor",
            &built,
            r#"expect(() => new Cart("constructor")).toThrow("nope");"#,
            true,
        ),
        (
            "constructor with a plain parameter",
            &built.replace("readonly id", "id"),
            r#"expect(() => new Cart("constructor")).toThrow("nope");"#,
            true,
        ),
        (
            "the constructor throws it",
            &throws,
            r#"expect(() => new Cart(-1).add("constructor")).toThrow("nope");"#,
            false,
        ),
        ("a field throws it", &field, CONSTRUCTED, false),
        ("the base class throws it", &base, CONSTRUCTED, false),
        ("the member is replaced", &replaces, CONSTRUCTED, false),
        (
            "an argument throws it",
            &stores,
            r#"const bad = (): number => { throw new Error("nope"); }; expect(() => new Cart(bad()).add("constructor")).toThrow("nope");"#,
            false,
        ),
        (
            "handed to a function",
            &plain,
            r#"const cart = new Cart(); patch(cart); expect(() => cart.add("constructor")).toThrow("nope");"#,
            false,
        ),
        (
            "a check before the guard throws it",
            &checks_first,
            r#"expect(() => new Cart("constructor")).toThrow("nope");"#,
            false,
        ),
        (
            "another member of the new object",
            &built,
            r#"expect(() => new Cart("b").run()).toThrow("nope");"#,
            false,
        ),
    ] {
        let rows = findings_importing(
            "Cart",
            class,
            &inline(CONDITION, r#"throw new Error("LOW");"#),
            &inline(CONDITION, NEW),
            assertion,
        )?;
        let exposed = rows.iter().any(|row| row["classification"] == "exposed");
        assert_eq!(rows.len(), 1, "{label}");
        assert_eq!(exposed, credited, "{label}: {}", rows[0]["classification"]);
    }
    Ok(())
}

/// The run gate (#23033) is the same for every witness: an own error class, an
/// `async` owner's rejected promise, and a method or constructor call.
#[test]
fn every_kind_of_witness_needs_an_assertion_that_runs() -> Result<(), Box<dyn Error>> {
    let own = format!("class Gone extends Error {{}}\n{FUNCTION}");
    let later =
        "export async function guard(id: string): Promise<string> {\n  @G\n  return id;\n}\n";
    let cart = "export class Cart {\n  add(id: string): string {\n    @G\n    return id;\n  }\n}\n";
    let built = "export class Cart {\n  constructor(id: string) {\n    @G\n  }\n}\n";
    let gone = (r#"throw new Gone("LOW");"#, r#"throw new Gone("nope");"#);
    let plain = (r#"throw new Error("LOW");"#, NEW);
    for (imported, template, statements, assertion) in [
        (
            "guard",
            own.as_str(),
            gone,
            r#"expect(() => guard("constructor")).toThrow("nope");"#,
        ),
        (
            "guard",
            later,
            plain,
            r#"return expect(guard("constructor")).rejects.toThrow("nope");"#,
        ),
        (
            "Cart",
            cart,
            plain,
            r#"expect(() => new Cart().add("constructor")).toThrow("nope");"#,
        ),
        (
            "Cart",
            built,
            plain,
            r#"expect(() => new Cart("constructor")).toThrow("nope");"#,
        ),
    ] {
        let read = |template: &str, body: &str| -> Result<bool, Box<dyn Error>> {
            let rows = findings_importing(
                imported,
                template,
                &inline(CONDITION, statements.0),
                &inline(CONDITION, statements.1),
                body,
            )?;
            Ok(rows.iter().any(|row| row["classification"] == "exposed"))
        };
        assert!(read(template, assertion)?, "{assertion}");
        let object = assertion.replace(r#"("nope");"#, r#"({ message: "nope" });"#);
        for body in [
            format!("const z = 0; if (z) {{ {assertion} }}"),
            format!("try {{ String(1); }} catch {{ {assertion} }}"),
            format!("return; {assertion}"),
            format!("expect(1).toBe(2); {assertion}"),
            format!("expect.assertions(5); {assertion}"),
            format!("{assertion} }});\nexpect.extend({{}});\ntest('u', () => {{"),
            format!("{assertion} }});\nbeforeEach((c) => c.skip());\ntest('u', () => {{"),
            format!("}});\ntest('u', ({{ skip }}) => {{ skip(); {assertion}"),
            object,
        ] {
            assert!(!read(template, &body)?, "{body}");
        }
        let evaluating = format!("{template}export const run = (s: string) => eval(s);\n");
        assert!(!read(&evaluating, assertion)?, "eval: {assertion}");
    }
    Ok(())
}
