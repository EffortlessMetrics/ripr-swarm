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
            "import {{ test, expect }} from 'vitest';\nimport * as assert from 'node:assert/strict';\nimport {{ {imported} }} from './m';\ntest('t', () => {{ {assertion} }});\n"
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
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--root", ".", "--diff", "diff.patch", "--json"])
        .output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout)?;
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
    // `throw` as what never runs.
    let row = single(
        FUNCTION,
        &inline(CONDITION, OLD),
        &inline(CONDITION, NEW),
        r#"assert.throws(() => guard("x"), { message: "no" });"#,
    )?;
    assert_eq!(row["classification"], "reachable_unrevealed");
    let missing = row["missing"].to_string();
    assert!(missing.contains("changed throw never runs"), "{missing}");
    assert!(!missing.contains("line never runs"), "{missing}");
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
    // A condition that cannot be evaluated, and a method reached through a
    // receiver.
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
            assert_ne!(row["classification"], "exposed", "{input}");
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
