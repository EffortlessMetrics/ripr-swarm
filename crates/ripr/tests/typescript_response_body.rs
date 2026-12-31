//! A changed response body and a test that compares only its status (#21917).
//!
//! `expect((await load(2)).status).toBe(200)` passes whatever the body says,
//! so it does not cover a changed body. Every case runs `ripr check`, the
//! production path.

#![cfg(feature = "lang-typescript")]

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

/// The class and the missing-evidence text of the one finding for an edit of
/// line 2 of an owner that opens with `open`.
fn reading(open: &str, old: &str, new: &str, assertion: &str) -> Result<(String, String), String> {
    reading_beside(open, old, new, assertion, &[])
}

/// The same in a workspace that also holds `files`.
fn reading_beside(
    open: &str,
    old: &str,
    new: &str,
    assertion: &str,
    files: &[(&str, &str)],
) -> Result<(String, String), String> {
    // An arrow that ends in `=>` has its body, and nothing else, on line 2.
    let close = if open.ends_with("=>") { "" } else { "}" };
    let module = |line: &str| format!("{open}\n  {line}\n{close}\n");
    let found = findings(&module(old), &module(new), "load", assertion, files)?;
    found
        .into_iter()
        .next()
        .ok_or_else(|| format!("no finding for {new}"))
}

/// The class and the missing-evidence text of every finding, in line order,
/// for a module with lines replaced in place and lines added at its end.
fn findings(
    old: &str,
    new: &str,
    imported: &str,
    assertion: &str,
    files: &[(&str, &str)],
) -> Result<Vec<(String, String)>, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let workspace = Workspace(std::env::temp_dir().join(format!(
        "ripr-response-body-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(
        root,
        "package.json",
        "{\"name\":\"demo\",\"scripts\":{\"test\":\"vitest run\"},\"devDependencies\":{\"vitest\":\"*\"}}\n",
    )?;
    write_file(root, "src/m.ts", new)?;
    write_file(
        root,
        "test/m.test.ts",
        &format!(
            "import {{ expect, it }} from 'vitest';\nimport {{ {imported} }} from '../src/m';\n\nit('answers', async () => {{\n  {assertion}\n}});\n"
        ),
    )?;
    for (path, text) in files {
        write_file(root, path, text)?;
    }
    let (old_count, new_count) = (old.lines().count(), new.lines().count());
    let mut diff = format!(
        "diff --git a/src/m.ts b/src/m.ts\n--- a/src/m.ts\n+++ b/src/m.ts\n@@ -1,{old_count} +1,{new_count} @@\n"
    );
    for (old, new) in old.lines().zip(new.lines()) {
        diff.push_str(&if old == new {
            format!(" {new}\n")
        } else {
            format!("-{old}\n+{new}\n")
        });
    }
    for added in new.lines().skip(old_count) {
        diff.push_str(&format!("+{added}\n"));
    }
    write_file(root, "change.diff", &diff)?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("run ripr: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "ripr check exited with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let report: serde_json::Value =
        serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
    let mut found = Vec::new();
    for finding in report["findings"].as_array().into_iter().flatten() {
        let class = finding["classification"]
            .as_str()
            .ok_or_else(|| format!("no class in {finding}"))?;
        let line = finding["probe"]["line"]
            .as_u64()
            .ok_or_else(|| format!("no line in {finding}"))?;
        found.push((line, class.to_string(), finding["missing"].to_string()));
    }
    found.sort();
    Ok(found
        .into_iter()
        .map(|(_, class, missing)| (class, missing))
        .collect())
}

const LOAD: &str = "export async function load(n: number): Promise<Response> {";
const LOAD_SYNC: &str = "export function load(n: number): Response {";
const OLD: &str = "return new Response(\"total \" + n * 2, { status: 200 });";
const NEW: &str = "return new Response(\"total \" + n * 3, { status: 200 });";

#[test]
fn a_status_check_does_not_cover_a_changed_body() -> Result<(), String> {
    for (open, assertion, member) in [
        (LOAD, "expect((await load(2)).status).toBe(200);", "status"),
        (
            LOAD,
            "await expect(load(2).then((r) => r.status)).resolves.toBe(200);",
            "status",
        ),
        (
            LOAD,
            "expect(await load(2).then((r) => r.status)).toBe(200);",
            "status",
        ),
        (LOAD, "expect((await load(2)).ok).toBe(true);", "ok"),
        (
            LOAD,
            "expect((await load(2)).headers.get('x-kind')).toBe(null);",
            "headers.get",
        ),
        (LOAD_SYNC, "expect(load(2).status).toBe(200);", "status"),
    ] {
        let (class, missing) = reading(open, OLD, NEW, assertion)?;
        assert_eq!(class, "weakly_exposed", "{assertion}: {missing}");
        assert!(
            missing.contains("only changes the body of the `Response`")
                && missing.contains(&format!("`{member}")),
            "{assertion}: {missing}"
        );
    }
    for (old, new) in [
        (
            "return Response.json({ total: n * 2 });",
            "return Response.json({ total: n * 3 });",
        ),
        (
            "return Response.json ({ total: n * 2 });",
            "return Response.json ({ total: n * 3 });",
        ),
        (
            "return new Response(JSON.stringify({ total: n * 2 }));",
            "return new Response(JSON.stringify({ total: n * 3 }));",
        ),
    ] {
        let assertion = "expect((await load(2)).status).toBe(200);";
        let (class, missing) = reading(LOAD, old, new, assertion)?;
        assert_eq!(class, "weakly_exposed", "{new}: {missing}");
    }
    Ok(())
}

#[test]
fn a_check_the_body_reaches_keeps_its_credit() -> Result<(), String> {
    let status = "expect((await load(2)).status).toBe(200);";
    for (old, new, assertion) in [
        (
            OLD,
            NEW,
            "expect(await (await load(2)).text()).toBe('total 6');",
        ),
        // A second assertion reads the body.
        (
            OLD,
            NEW,
            "expect((await load(2)).status).toBe(200); expect(await (await load(2)).text()).toBe('total 6');",
        ),
        // The runtime derives this header from the body.
        (
            "return new Response(\"total\", { status: 200 });",
            "return new Response(null, { status: 200 });",
            "expect((await load(2)).headers.get('Content-Type')).toBe(null);",
        ),
        // The status itself changes.
        (
            "return new Response(\"total\", { status: 200 });",
            "return new Response(\"total\", { status: 201 });",
            "expect((await load(2)).status).toBe(201);",
        ),
        // A body is not allowed here, so the new version throws.
        (
            "return new Response(null, { status: 204 });",
            "return new Response(\"none\", { status: 204 });",
            "expect((await load(2)).status).toBe(204);",
        ),
        // The new body can throw where the old one does not.
        (
            "return new Response(\"total\" + n, { status: 200 });",
            "return new Response(\"total\" + n.size.width, { status: 200 });",
            status,
        ),
    ] {
        let (class, missing) = reading(LOAD, old, new, assertion)?;
        assert_eq!(class, "exposed", "{new} {assertion}: {missing}");
    }
    // Another `Response` can copy its body anywhere.
    let own = "import { Response } from './own';";
    let open = format!("{own} {LOAD}");
    let (class, missing) = reading(&open, OLD, NEW, status)?;
    assert_eq!(class, "exposed", "{missing}");
    Ok(())
}

/// Any other use of the owner's result may read the body, so the status
/// check beside it decides nothing.
#[test]
fn a_body_read_in_any_form_keeps_the_reading() -> Result<(), String> {
    let status = "expect((await load(2)).status).toBe(200);";
    for more in [
        "expect(await (await load(2)).text()).toContain('6');",
        "const res = await load(2); expect(await res.text()).toBe('total 6');",
        "if ((await (await load(2)).text()) !== 'total 6') throw new Error('x');",
        "await load(2).then(async (res) => { expect(res.status).toBe(200); if ((await res.text()) !== 'total 6') throw new Error('x'); });",
        "}); afterEach(async () => { await read(load(2)); ",
        "}); it('reads', async () => { await (await load(2)).text(); ",
    ] {
        let (class, missing) = reading(LOAD, OLD, NEW, &format!("{status}\n  {more}"))?;
        assert_eq!(class, "exposed", "{more}: {missing}");
    }
    let expected_side = "expect((await load(2)).status).toBe((await (await load(2)).text()).endsWith('6') ? 200 : 1);";
    let (class, missing) = reading(LOAD, OLD, NEW, expected_side)?;
    assert_ne!(class, "weakly_exposed", "{missing}");
    for (path, text) in [
        (
            "test/body.test.ts",
            "import { expect, it } from 'vitest';\nimport { load } from '../src/m';\nit('body', async () => { expect(await (await load(2)).text()).toContain('6'); });\n",
        ),
        (
            "src/view.ts",
            "import { load } from './m';\nexport const view = async () => (await load(2)).text();\n",
        ),
        (
            "test/all.test.ts",
            "import { expect, it } from 'vitest';\nimport * as api from '../src/m';\nit('all', async () => { for (const f of Object.values(api)) expect(await (await f(2)).text()).toContain('6'); });\n",
        ),
        (
            "test/setup.ts",
            "import { vi } from 'vitest';\nvi.spyOn(globalThis, 'Response');\n",
        ),
        (
            "test/setup.ts",
            "const make = Response.json;\nResponse.json = (b, i) => make([b], i);\n",
        ),
        (
            "test/setup.ts",
            "const R = globalThis.Response;\nglobalThis.Response = class extends R {};\n",
        ),
    ] {
        let (class, missing) = reading_beside(LOAD, OLD, NEW, status, &[(path, text)])?;
        assert_eq!(class, "exposed", "{path}: {missing}");
    }
    Ok(())
}

/// A module that re-exports the owner by name hands it to whoever takes that
/// module whole, who can then read the body without naming the owner.
#[test]
fn a_body_read_through_an_index_file_keeps_the_reading() -> Result<(), String> {
    let status = "expect((await load(2)).status).toBe(200);";
    let index = ("src/index.ts", "export { load } from './m';\n");
    let (class, missing) = reading_beside(LOAD, OLD, NEW, status, &[index])?;
    assert_eq!(class, "weakly_exposed", "the index file alone: {missing}");
    let all = |taking: &str| {
        format!(
            "import {{ expect, it }} from 'vitest';\n{taking}\nit('all', async () => {{ for (const f of Object.values(api)) expect(await (await f(2)).text()).toContain('6'); }});\n"
        )
    };
    for taking in [
        "import * as api from '../src/index';",
        "import * as api from '../src';",
        "const api = await import('../src/index.js');",
        "import { vi } from 'vitest'; const api = await vi.importActual<any>('../src/index');",
        "import * as api from 'demo';",
        "import * as api from '@app';",
        "import * as api from '@/';",
        "import * as\n  api from '../src/index';",
    ] {
        let (class, missing) = reading_beside(
            LOAD,
            OLD,
            NEW,
            status,
            &[index, ("test/all.test.ts", &all(taking))],
        )?;
        assert_eq!(class, "exposed", "{taking}: {missing}");
    }
    let outer = ("src/api/public.ts", "export { load } from '../index';\n");
    let taking = all("import * as api from '../src/api/public';");
    let files = [index, outer, ("test/all.test.ts", taking.as_str())];
    let (class, missing) = reading_beside(LOAD, OLD, NEW, status, &files)?;
    assert_eq!(class, "exposed", "two steps: {missing}");
    // Another package's namespace says nothing about this one.
    let other = all("import * as api from 'other';");
    let files = [index, ("test/all.test.ts", other.as_str())];
    let (class, missing) = reading_beside(LOAD, OLD, NEW, status, &files)?;
    assert_eq!(class, "weakly_exposed", "another package: {missing}");
    Ok(())
}

/// The body is written with `JSON.stringify`, so whatever stands in for `JSON`
/// can throw or record the value.
#[test]
fn a_replaced_json_keeps_the_reading() -> Result<(), String> {
    let status = "expect((await load(2)).status).toBe(200);";
    let line = |by: &str| {
        format!("return new Response(JSON.stringify({{ total: n * {by} }}), {{ status: 200 }});")
    };
    let (old, new) = (line("2"), line("3"));
    let assigned = format!(
        "const real = JSON.stringify; let seen: any; (JSON as any).stringify = (v: any) => {{ seen = v; return real(v); }};\n  {status}\n  expect(seen.total).toBe(6);"
    );
    let plain =
        format!("{status}\n  expect(JSON.parse('[1]').map(JSON.stringify)).toEqual(['1']);");
    let own = format!("import {{ JSON }} from './j'; {LOAD}");
    let format_name = ("src/format.ts", "export const format = 'JSON';\n");
    let cast = (
        "test/setup.ts",
        "(JSON.stringify as any) = () => { throw 1; };\n",
    );
    let patched = ("test/setup.ts", "JSON.stringify = () => { throw 1; };\n");
    let stubbed = (
        "test/setup.ts",
        "import { vi } from 'vitest';\nvi.stubGlobal('JSON', {});\n",
    );
    for (open, assertion, file, expected) in [
        (LOAD, plain.as_str(), format_name, "weakly_exposed"),
        (LOAD, assigned.as_str(), format_name, "exposed"),
        (own.as_str(), status, format_name, "exposed"),
        (LOAD, status, patched, "exposed"),
        (LOAD, status, cast, "exposed"),
        (LOAD, status, stubbed, "exposed"),
    ] {
        let (class, missing) = reading_beside(open, &old, &new, assertion, &[file])?;
        assert_eq!(class, expected, "{open} {assertion} {file:?}: {missing}");
    }
    // `Response.json` calls `JSON.stringify` itself.
    let line = |by: &str| format!("return Response.json({{ total: n * {by} }});");
    for (file, expected) in [(format_name, "weakly_exposed"), (patched, "exposed")] {
        let (class, missing) = reading_beside(LOAD, &line("2"), &line("3"), status, &[file])?;
        assert_eq!(class, expected, "Response.json {file:?}: {missing}");
    }
    Ok(())
}

/// A choice between two values of one type, or one that a name alone makes, is
/// no risk for the operator around it.
#[test]
fn a_changed_choice_of_one_type_earns_no_credit() -> Result<(), String> {
    let status = "expect((await load(2)).status).toBe(200);";
    for (old, new) in [
        ("(n > 1 ? 'a' : 'b') + n", "(n > 2 ? 'a' : 'b') + n"),
        ("(n || 'none') + '!'", "(n || 'none') + '?'"),
        ("n * 2 / size", "n * 3 / size"),
        ("n / 2", "n / 4"),
    ] {
        let line = |body: &str| format!("return new Response({body});");
        let (class, missing) = reading(LOAD, &line(old), &line(new), status)?;
        assert_eq!(class, "weakly_exposed", "{old} -> {new}: {missing}");
    }
    Ok(())
}

/// Each owner is judged by its own edit, so a second changed handler or a
/// changed constant in the file does not restore the credit.
#[test]
fn another_replaced_line_in_the_file_does_not_restore_the_credit() -> Result<(), String> {
    let status = "expect((await load(2)).status).toBe(200);";
    let other = "export async function other(n: number): Promise<Response> {";
    let handlers = |by: &str| {
        format!(
            "{LOAD}\n  return new Response(\"total \" + n * {by});\n}}\n{other}\n  return new Response(\"sum \" + n * {by});\n}}\n"
        )
    };
    for (second, expected) in [
        (
            "expect((await other(2)).status).toBe(200);",
            "weakly_exposed",
        ),
        (
            "expect(await (await other(2)).text()).toBe('sum 6');",
            "exposed",
        ),
    ] {
        let assertions = format!("{status}\n  {second}");
        let found = findings(
            &handlers("2"),
            &handlers("3"),
            "load, other",
            &assertions,
            &[],
        )?;
        let classes: Vec<&str> = found.iter().map(|(class, _)| class.as_str()).collect();
        assert_eq!(classes, ["weakly_exposed", expected], "{second}: {found:?}");
    }
    let beside_constant = |version: &str, line: &str| {
        format!("export const VERSION = {version};\n{LOAD}\n  {line}\n}}\n")
    };
    let found = findings(
        &beside_constant("1", OLD),
        &beside_constant("2", NEW),
        "load",
        status,
        &[],
    )?;
    assert!(
        found
            .iter()
            .any(|(class, missing)| class == "weakly_exposed"
                && missing.contains("only changes the body of the `Response`")),
        "{found:?}"
    );
    // An added line can move or change what the owner reads.
    let old = format!("{LOAD}\n  {OLD}\n}}\n");
    let new = format!("{LOAD}\n  {NEW}\n}}\nexport const VERSION = 1;\n");
    let found = findings(&old, &new, "load", status, &[])?;
    assert!(
        found.iter().any(|(class, _)| class == "exposed"),
        "{found:?}"
    );
    // Two edits of one owner are not judged one at a time.
    let twice = |by: &str| {
        format!(
            "{LOAD}\n  const k = n * {by};\n  return new Response(\"total \" + k * {by});\n}}\n"
        )
    };
    let found = findings(&twice("2"), &twice("3"), "load", status, &[])?;
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(
        found
            .iter()
            .all(|(_, missing)| !missing.contains("only changes the body of the `Response`")),
        "{found:?}"
    );
    Ok(())
}

/// A body that is built another way may throw, or have an effect,
/// where the old one does not, and then the status check fails.
#[test]
fn a_body_built_another_way_keeps_the_reading() -> Result<(), String> {
    let status = "expect((await load(2)).status).toBe(200);";
    for (old, new) in [
        ("n * 2", "m * 2"),
        ("'' + { a: 1 }", "'' + { toString: 1 }"),
        ("data.value", "data.valu"),
        ("{ a: data.value }", "data.value"),
        ("{ a: n + '' }", "{ a: n }"),
        ("'v' + n + 1", "'v' + (n + 1)"),
        ("n", "undefined"),
        ("n > 1 ? data.value : 1", "n > 2 ? data.value : 1"),
        ("JSON.stringify({ a: n })", "{ a: n }"),
        // A `BigInt` divisor that becomes zero throws.
        ("n / (n * n)", "n / (n - n)"),
        ("n % (n - 2)", "n % (n - 3)"),
        // A `BigInt` adds to a string and not to a number.
        ("(n > 1 ? '' : 0) + n", "(n > 2 ? '' : 0) + n"),
        ("(n > 1 && 'many ') + n", "(n > 2 && 'many ') + n"),
    ] {
        let line = |body: &str| format!("return Response.json({body});");
        let (class, missing) = reading(LOAD, &line(old), &line(new), status)?;
        assert_eq!(class, "exposed", "{old} -> {new}: {missing}");
    }
    Ok(())
}

/// The arrow form, whose body stands on the changed line, and mentions of
/// `Response` as a type or in a check.
#[test]
fn other_spellings_of_the_owner_and_the_test_read_the_same() -> Result<(), String> {
    let status = "expect((await load(2)).status).toBe(200);";
    for (open, old, new, assertion) in [
        (
            "export const load = async (n: number) => {",
            OLD.to_string(),
            NEW.to_string(),
            status.to_string(),
        ),
        (
            LOAD,
            OLD.to_string(),
            NEW.to_string(),
            format!("{status}\n  expect(new Response()).toBeInstanceOf(Response);"),
        ),
        (
            "const tag = (r: Response, x: number) => x; export async function load(n: number) {",
            OLD.to_string(),
            NEW.to_string(),
            status.to_string(),
        ),
        (
            "export const load = async (n: number) =>",
            OLD.replacen("return ", "", 1),
            NEW.replacen("return ", "", 1),
            status.to_string(),
        ),
    ] {
        let (class, missing) = reading(open, &old, &new, &assertion)?;
        assert_eq!(class, "weakly_exposed", "{open} {assertion}: {missing}");
    }
    Ok(())
}

/// The rows of a table are read from a copy of the test with the values
/// filled in, and a status check there decides no more than one outside.
#[test]
fn a_status_check_in_a_table_row_reads_the_same() -> Result<(), String> {
    let status = "expect((await load(2)).status).toBe(200);";
    for (rows, body, class) in [
        (
            "[1, 2]",
            "async (n) => {\n  expect((await load(n)).status).toBe(200);\n",
            "weakly_exposed",
        ),
        (
            "[1, 2]",
            "async (n) => { expect((await load(n)).status).toBe(200); ",
            "weakly_exposed",
        ),
        (
            "[1, 2]",
            "async (n) => {\n  expect((await load(n)).status).toBe(200);\n  expect(await (await load(n)).text()).toContain('total');\n",
            "exposed",
        ),
        (
            "[1, 2]",
            "async (n) => {\n  await load(n).then(async (r) => { expect(r.status).toBe(200); if ((await r.text()) !== 'total 6') throw new Error('x'); });\n",
            "exposed",
        ),
        (
            "[1, 2]",
            "async (n) => {\n  const res = await load(n);\n  expect(res.status).toBe(200);\n  if ((await res.text()) !== 'total 6') throw new Error('x');\n",
            "exposed",
        ),
    ] {
        let table = format!("{status} }});\nit.each({rows})('row %i', {body}");
        let (found, missing) = reading(LOAD, OLD, NEW, &table)?;
        assert_eq!(found, class, "{body}: {missing}");
    }
    Ok(())
}
