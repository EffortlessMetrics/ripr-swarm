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
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let workspace = Workspace(std::env::temp_dir().join(format!(
        "ripr-response-body-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    let root = &workspace.0;
    // An arrow that ends in `=>` has its body, and nothing else, on line 2.
    let close = if open.ends_with("=>") { "" } else { "}" };
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(
        root,
        "package.json",
        "{\"name\":\"demo\",\"scripts\":{\"test\":\"vitest run\"},\"devDependencies\":{\"vitest\":\"*\"}}\n",
    )?;
    write_file(root, "src/m.ts", &format!("{open}\n  {new}\n{close}\n"))?;
    write_file(
        root,
        "test/m.test.ts",
        &format!(
            "import {{ expect, it }} from 'vitest';\nimport {{ load }} from '../src/m';\n\nit('answers', async () => {{\n  {assertion}\n}});\n"
        ),
    )?;
    for (path, text) in files {
        write_file(root, path, text)?;
    }
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/src/m.ts b/src/m.ts\n--- a/src/m.ts\n+++ b/src/m.ts\n@@ -1,3 +1,3 @@\n {open}\n-  {old}\n+  {new}\n {close}\n"
        ),
    )?;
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
    let finding = &report["findings"][0];
    let class = finding["classification"]
        .as_str()
        .ok_or_else(|| format!("no finding in {report}"))?;
    Ok((class.to_string(), finding["missing"].to_string()))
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
