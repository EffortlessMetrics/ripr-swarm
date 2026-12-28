//! RIPR-SPEC-0087 / #22152, #22166: the repair for a boundary change must not
//! repeat the assertion the test already makes on a result held in a local,
//! and must not go where a second assertion never runs or breaks the test.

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

/// The assertion the finished repair asks for, or `None` when no finding of the
/// change is ready. The changed line is the first one of the body.
fn ready_shape(head: &str, old: &str, new: &str, test: &str) -> Result<Option<String>, String> {
    let tail = "    return 1;\n  }\n  return 2;\n}\n";
    ready_shape_before(tail, head, old, new, test)
}

/// [`ready_shape`] with the lines after the changed one, `    return 1;` first.
fn ready_shape_before(
    tail: &str,
    head: &str,
    old: &str,
    new: &str,
    test: &str,
) -> Result<Option<String>, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-result-local-repair-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&root).map_err(|error| format!("mkdir {}: {error}", root.display()))?;
    let workspace = Workspace(root);
    let root = &workspace.0;
    write_file(root, "ripr.toml", "[languages]\nenabled = ['typescript']\n")?;
    write_file(
        root,
        "package.json",
        r#"{"type":"module","scripts":{"test":"vitest run"},"devDependencies":{"vitest":"*"}}"#,
    )?;
    write_file(root, "src/m.ts", &format!("{head}\n  {new}\n{tail}"))?;
    write_file(root, "test/m.test.ts", test)?;
    write_file(
        root,
        "change.diff",
        &format!(
            "diff --git a/src/m.ts b/src/m.ts\n--- a/src/m.ts\n+++ b/src/m.ts\n@@ -1,3 +1,3 @@\n {head}\n-  {old}\n+  {new}\n     return 1;\n"
        ),
    )?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", "json", "--root"])
        .arg(root)
        .arg("--diff")
        .arg(root.join("change.diff"))
        .output()
        .map_err(|error| format!("spawn ripr check: {error}"))?;
    let report: Value = serde_json::from_slice(&output.stdout).map_err(|error| {
        format!(
            "ripr check exited {}: {error}\n{}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        )
    })?;
    let [finding] = report["findings"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
    else {
        return Err(format!("expected one finding: {report}"));
    };
    // A wrong class would make every "no repair" row pass for nothing.
    if finding["classification"] != "weakly_exposed" {
        return Err(format!("the change must read weakly_exposed: {finding}"));
    }
    if finding["preview_actionability"]["repair_packet_ready"] != true {
        return Ok(None);
    }
    finding["typescript_repair_packet"]["assertion_shape"]
        .as_str()
        .map(|shape| Some(shape.to_string()))
        .ok_or_else(|| format!("a ready repair without a shape: {finding}"))
}

const AREA: &str = "export function area(w: number, h: number): number {";
const IMPORT: &str = "import { expect, it } from 'vitest';\nimport { area } from '../src/m';\n";

fn area(test: &str) -> Result<Option<String>, String> {
    ready_shape(
        AREA,
        "if (w < 10) {",
        "if (w <= 10) {",
        &format!("{IMPORT}{test}\n"),
    )
}

#[test]
fn a_result_local_gets_the_boundary_call_or_no_repair() -> Result<(), String> {
    let boundary = Some("expect(area(10, 3)).toBe(expected)".to_string());
    let rows = [
        // The same call inside the assertion is the control.
        (
            "it('a', () => { expect(area(2, 3)).toBe(1); });",
            boundary.clone(),
        ),
        (
            "it('a', () => { const r = area(2, 3); expect(r).toBe(1); });",
            boundary.clone(),
        ),
        (
            "it('a', () => {\n  const r = area(\n    2,\n    3,\n  );\n  expect(r).toBe(1);\n});",
            boundary,
        ),
        (
            "it('a', () => { const r = area(2, 3) + 1; expect(r).toBe(2); });",
            None,
        ),
        (
            "it('a', () => {\n  const r = area(2, [1].reduce((s) => {\n    const x = 1\n    return x\n  }, 0));\n  expect(r).toBe(2);\n});",
            None,
        ),
        (
            "it('a', async () => { const p = area(2, 3); await expect(p).resolves.toBe(1); });",
            None,
        ),
        (
            "it('a', () => { const { r } = { r: area(2, 3) }; expect(r).toBe(1); });",
            None,
        ),
    ];
    for (test, wanted) in rows {
        assert_eq!(area(test)?, wanted, "{test}");
    }
    Ok(())
}

#[test]
fn a_keyword_boundary_reads_the_call_behind_the_local() -> Result<(), String> {
    let keyword = |call: &str| {
        ready_shape(
            "export function ser(value: unknown): number {",
            "if (value === 'z') {",
            "if (value === null) {",
            &format!(
                "import {{ expect, it }} from 'vitest';\nimport {{ ser }} from '../src/m';\nit('a', () => {{ const r = {call}; expect(r).toBe(2); }});\n"
            ),
        )
    };
    assert_eq!(keyword("ser('c')")?, None);
    // A name may miss both values.
    assert_eq!(keyword("ser(process.env.NAME)")?, None);
    Ok(())
}

/// ripr cannot tell what these inputs do at the boundary, so `expect(r)` may be
/// the check the test already makes.
#[test]
fn an_input_that_is_not_read_does_not_repeat_the_check() -> Result<(), String> {
    for (parameter, old, new, setup, call) in [
        ("w: string", "w === 'a'", "w === 'z'", "", "area('b', 3)"),
        ("w: number", "w < 0.5", "w <= 0.5", "", "area(0.1, 3)"),
        (
            "w: string",
            "w.length < 10",
            "w.length <= 10",
            "",
            "area('ab', 3)",
        ),
        (
            "o: { w: number }",
            "o.w < 10",
            "o.w <= 10",
            "",
            "area({ w: 2 }, 3)",
        ),
        (
            "w: number",
            "w < 10",
            "w <= 10",
            "const a = [2, 3] as const; ",
            "area(...a)",
        ),
        ("p: number", "h > 10", "h >= 10", "", "area(10)"),
        ("w: number", "w < 5 * 2", "w <= 5 * 2", "", "area(3, 10)"),
    ] {
        let shape = ready_shape(
            &format!("export function area({parameter}, h: number = 1): number {{"),
            &format!("if ({old}) {{"),
            &format!("if ({new}) {{"),
            &format!("{IMPORT}it('a', () => {{ {setup}const r = {call}; expect(r).toBe(1); }});\n"),
        )?;
        assert_eq!(shape, None, "{new} {call}");
    }
    Ok(())
}

/// The missing check is `return value == (...)`, which names no input, but the
/// test pins the result already.
#[test]
fn a_comparison_inside_a_returned_value_does_not_repeat_an_exact_check() -> Result<(), String> {
    let shape = |new: &str, old: &str, check: &str| {
        ready_shape_before(
            "    return 1;\n}\n",
            "export function area(w: number, h: number): unknown {",
            old,
            new,
            &format!("{IMPORT}it('a', () => {{ const r = area(2, 3); expect(r).{check}; }});\n"),
        )
    };
    let (old, new) = ("return w < 10 || h > 100;", "return w <= 10 || h > 100;");
    assert_eq!(shape(new, old, "toBe(true)")?, None);
    // A weak check of a call that both versions answer alike.
    assert_eq!(shape(new, old, "toBeLessThan(100)")?, None);
    assert_eq!(
        shape("return w * h;", "return w + h;", "toBeGreaterThan(0)")?,
        Some("expect(r).toBe(expected)".to_string())
    );
    assert_eq!(
        shape(
            "return { ok: w <= 10 };",
            "return { ok: w < 10 };",
            "toEqual({ ok: true })"
        )?,
        None
    );
    assert_eq!(
        shape(
            "return `a${w <= 10 ? 1 : 2}`;",
            "return `a${w < 10 ? 1 : 2}`;",
            "toContain('a')"
        )?,
        None
    );
    // The missing check names only the first part of these values.
    for (new, old) in [
        ("return { a: [h, w <= 10] };", "return { a: [h, w < 10] };"),
        (
            "return { a: 'x,' + (w <= 10) };",
            "return { a: 'x,' + (w < 10) };",
        ),
    ] {
        assert_eq!(shape(new, old, "toBeLessThan(100)")?, None, "{new}");
    }
    // The repair would go to the first test and repeat the second one's check.
    let twice = "const r = area(2, 3); expect(r).toBe(true);";
    assert_eq!(
        ready_shape_before(
            "    return 1;\n}\n",
            "export function area(w: number, h: number): unknown {",
            old,
            new,
            &format!("{IMPORT}it('a', () => {{ {twice} }});\nit('b', () => {{ {twice} }});\n"),
        )?,
        None
    );
    Ok(())
}

/// The packet targets the first of two equally strong tests, while the call is
/// read from the last one.
#[test]
fn the_repair_fits_the_test_it_targets() -> Result<(), String> {
    let free = "it('b', () => { expect(area(2, 3)).toBe(1); });";
    let boundary = Some("expect(area(10, 3)).toBe(expected)".to_string());
    for (first, second, wanted) in [
        (
            free,
            "it('c', () => { const r = area(2, 3); expect(r).toBe(1); });",
            boundary.clone(),
        ),
        (
            "it('a', () => { expect.assertions(1); expect(area(2, 3)).toBe(1); });",
            free,
            None,
        ),
        (
            "it('a', () => { return expect(area(2, 3)).toBe(1); });",
            free,
            None,
        ),
        (
            free,
            "it('c', () => { return expect(area(2, 3)).toBe(1); });",
            boundary,
        ),
        // `await` does not compile in the first test.
        (
            free,
            "it('c', async () => { const r = await area(2, 3); expect(r).toBe(1); });",
            None,
        ),
        // `h` belongs to the second test.
        (
            free,
            "it('c', () => { const h = 3; const r = area(2, h); expect(r).toBe(1); });",
            None,
        ),
    ] {
        assert_eq!(
            area(&format!("{first}\n{second}"))?,
            wanted,
            "{first} {second}"
        );
    }
    // The copied argument means something else where the assertion is.
    for test in [
        "it('a', () => { const x = 3; const r = area(2, x); { const x = 'q'; expect(r).toBe(1); } });",
        "it('a', () => { let x: any = 3; const r = area(2, x); x = 'q'; expect(r).toBe(1); });",
        "it('a', () => { let x = 3; const r = area(2, x); x++; expect(r).toBe(1); });",
        "it('a', () => { let x: any = 3; const r = area(2, x); x! = 'q'; expect(r).toBe(1); });",
        "it('a', () => { let x: any = 3; const r = area(2, x); ({ x } = { x: 'q' }); expect(r).toBe(1); });",
        "it('a', () => { let x: any = 3; const r = area(2, x); for (x of ['q']) {} expect(r).toBe(1); });",
    ] {
        assert_eq!(area(test)?, None, "{test}");
    }
    for test in [
        "it('a', () => { const o = { h: 3 }; const r = area(2, o.h); o.h = 4; expect(r).toBe(1); });",
        "it('a', () => { const o: any = { h: 3 }; const r = area(2, o.h); delete o.h; expect(r).toBe(1); });",
        "it('a', () => { const o: any = { h: 3 }; const r = area(2, o.h); delete o?.h; expect(r).toBe(1); });",
        "it('a', () => { const o: any = { a: { h: 3 } }; const r = area(2, o.a.h); (o?.a).h = 4; expect(r).toBe(1); });",
        "it('a', () => { let x = 3; const f = () => { x = 4; }; const r = area(2, x); f(); expect(r).toBe(1); });",
        // One binding in the test hides a name of the module.
        "const x = 3;\nit('a', () => { const r = area(2, x); { const x = 4; expect(r).toBe(1); } });",
        "const x = 3;\nit('a', () => { const r = area(2, x); [4].forEach((x) => { expect(r).toBe(1); }); });",
        "it('a', () => { const r = area(2, 3); { const area = (w: number, h: number) => 7; expect(r).toBe(1); } });",
    ] {
        assert_eq!(area(test)?, None, "{test}");
    }
    for test in [
        "it('a', () => { let x = 3; const r = area(2, x); const o: any = { y: x }; o.x = 9; expect(r).toBe(1); });",
        "it('a', () => { let x: number; x = 3; const r = area(2, x); expect(r).toBe(1); });",
        "it('a', () => { let x = 3; const r = area(2, x); expect(r).toBe(1); x = 4; });",
        "const x = 3;\nit('a', () => { const r = area(2, x); expect(r).toBe(1); { const x = 4; } });",
    ] {
        assert_eq!(
            area(test)?,
            Some("expect(area(10, x)).toBe(expected)".to_string()),
            "{test}"
        );
    }
    // The call's own callback binds a name that it reads.
    assert_eq!(
        area("it('a', () => { const r = area(2, ((x: number) => x)(3)); expect(r).toBe(1); });")?,
        Some("expect(area(10, ((x: number) => x)(3))).toBe(expected)".to_string())
    );
    Ok(())
}

/// A split at such a comma would put the boundary value in the wrong place, as
/// in `area(/a, 10, 2)`.
#[test]
fn a_comma_inside_an_argument_separates_nothing() -> Result<(), String> {
    let shape = |arguments: &str, local: bool| {
        let check = if local {
            format!("const r = area({arguments}); expect(r).toBe(1);")
        } else {
            format!("expect(area({arguments})).toBe(1);")
        };
        ready_shape(
            "export function area(k: unknown, w: number, z?: unknown): number {",
            "if (w < 10) {",
            "if (w <= 10) {",
            &format!("{IMPORT}it('a', () => {{ {check} }});\n"),
        )
    };
    for local in [true, false] {
        for first in [
            "/a,b/",
            "/[(,]/",
            "typeof /a,b/",
            "m as Map<A, B>",
            "new Map<A, B>()",
            "`${`p,q`}`",
            "`${f({}) + `p,q`}`",
            "'a/b,<c'",
            "{ url: '/a,b' }",
            "`/users/${id}`",
            "30 / 3",
            "1 < 2",
        ] {
            assert_eq!(
                shape(&format!("{first}, 2, 3 > 1"), local)?,
                Some(format!("expect(area({first}, 10, 3 > 1)).toBe(expected)")),
                "{first} {local}"
            );
        }
        for (arguments, wanted) in [
            ("1, 2, /a,b/", "1, 10, /a,b/"),
            ("1, x as Extract<number, 3>", "1, 10"),
            ("1, new Map<A, B>().size", "1, 10"),
        ] {
            assert_eq!(
                shape(arguments, local)?,
                Some(format!("expect(area({wanted})).toBe(expected)")),
                "{arguments} {local}"
            );
        }
    }
    Ok(())
}

#[test]
fn a_test_without_room_for_a_second_check_gets_no_repair() -> Result<(), String> {
    for test in [
        "it('a', () => { return expect(area(2, 3)).toBe(1); });",
        "it('a', () => { const r = area(2, 3); return expect(r).toBe(1); });",
        "it('a', () => { expect.assertions(1); expect(area(2, 3)).toBe(1); });",
        "import { expect as check } from 'vitest';\nit('a', () => { check.assertions(1); expect(area(2, 3)).toBe(1); });",
        "it('a', async (tt: any, done: any): Promise<void> => {\n  const h = 3\n  tt.plan(1)\n  tt.assert.strictEqual(area(2, h), 1)\n});",
        // The reader rewrites the helper's calls, so the check has no offset.
        "function check(v, want) { expect(v).toBe(want); }\nit('h', () => { check(1, 1); });\nit('a', () => { const r = area(2, 3); return expect(r).toBe(1); });",
        "it.each([[2, 1]])('a %s', (w, e) => { return expect(area(w, 3)).toBe(e); });",
        "it.each([[2, 1]])('a %s', (w, e) => {\n  return expect(\n    area(w, 3),\n  ).toBe(e);\n});",
        "function suite(n) {\n  it(n, () => {\n    const r = area(2, 3);\n    return expect(r).toBe(1);\n  });\n}\nsuite('a');",
        "function suite(n) {\n  beforeEach(() => { expect.assertions(1); });\n  it(n, () => {\n    const r = area(2, 3);\n    expect(r).toBe(1);\n  });\n}\nsuite('a');",
        "const setup = () => expect.assertions(1);\nit('a', () => { setup(); expect(area(2, 3)).toBe(1); });",
        "const setup = () => expect.assertions(1);\nit('a', () => { setup(); const r = area(2, 3); expect(r).toBe(1); });",
        "function count() { expect.assertions(1); }\nconst setup = () => { count(); };\nbeforeEach(() => setup());\nit('a', () => { expect(area(2, 3)).toBe(1); });",
        "const setup = () => expect.assertions(1);\nit.each([[2, 1]])('a %s', (w, e) => { setup(); expect(area(w, 3)).toBe(e); });",
        "it('a', () => { [0].forEach(() => { expect.assertions(1); }); expect(area(2, 3)).toBe(1); });",
        "const setup = () => { (() => { expect.assertions(1); })(); };\nit('a', () => { [0].forEach(() => setup()); expect(area(2, 3)).toBe(1); });",
        "let setup: any;\nsetup = () => expect.assertions(1);\nit('a', () => { setup(); expect(area(2, 3)).toBe(1); });",
        "function count() { expect.assertions(1); }\nit('a', () => { [1].forEach(count); expect(area(2, 3)).toBe(1); });",
        "const useCount = () => { beforeEach(() => { expect.assertions(1); }); };\nuseCount();\nit('a', () => { expect(area(2, 3)).toBe(1); });",
        "describe('d', () => { [1].forEach(() => { beforeEach(() => { expect.assertions(1); }); }); it('a', () => { expect(area(2, 3)).toBe(1); }); });",
        "it('a', (t: any) => { [1].forEach(() => t.plan(1)); const r = area(2, 3); t.assert.strictEqual(r, 1); });",
        "const p = (t: any) => t.plan(1);\nit('a', (t: any) => { p(t); const r = area(2, 3); t.assert.strictEqual(r, 1); });",
        "beforeEach((t: any) => { t.plan(1); });\nit('a', (t: any) => { const r = area(2, 3); t.assert.strictEqual(r, 1); });",
        "function count() { expect.assertions(1); }\nbeforeEach(count);\nit('a', () => { expect(area(2, 3)).toBe(1); });",
        "beforeEach(() => { expect.assertions(1); });\nit('a', () => { expect(area(2, 3)).toBe(1); });",
    ] {
        assert_eq!(area(test)?, None, "{test}");
    }
    assert_eq!(
        area("it.each([[2, 1]])('a %s', (w, e) => { expect(area(w, 3)).toBe(e); });")?,
        Some("expect(area(10, 3)).toBe(expected)".to_string())
    );
    // A `return` elsewhere, a count that is only a minimum, and a block inside
    // the returned value all leave room.
    for test in [
        "it('a', () => { const f = () => { return 2; }; f(); expect(area(2, 3)).toBe(1); });",
        "it('a', () => { const t = { plan: (n: number) => n }; t.plan(1); expect(area(2, 3)).toBe(1); });",
        "describe('x', () => { beforeEach(() => { expect.assertions(1); }); });\nit('a', () => { expect(area(2, 3)).toBe(1); });",
        "it('a', () => { const e\u{301} = { plan: (n: number) => n }; e\u{301}.plan(1); expect(area(2, 3)).toBe(1); });",
        "const setup = () => expect.assertions(1);\nit('b', () => { setup(); expect(1).toBe(1); });\nit('a', () => { expect(area(2, 3)).toBe(1); });",
        "describe('x', () => { xit('b', () => { expect.assertions(1); }); it('a', () => { expect(area(2, 3)).toBe(1); }); });",
        "it('a', () => expect(area(2, 3)).toBe(1));",
        "beforeEach((t: any) => { t.plan(1); });\nit('a', () => { expect(area(2, 3)).toBe(1); });",
        "describe('x', () => { const setup = () => expect.assertions(1); it('b', () => { setup(); }); it('a', () => { expect(area(2, 3)).toBe(1); }); });",
        "describe('x', () => { it('b', () => { expect.assertions(1); }); it('a', () => { const r = area(2, 3); expect(r).toBe(1); /* no .resolves */ }); });",
        "const setup = () => expect.assertions(1);\nit('b', () => { setup(); });\nit.each([[2, 1]])('a %s', (w, e) => { expect(area(w, 3)).toBe(e); });",
        "it('a', () => { expect.hasAssertions(); expect(area(2, 3)).toBe(1); });",
        "it('a', () => { return Promise.resolve().then(() => { expect(area(2, 3)).toBe(1); }); });",
    ] {
        assert_eq!(
            area(test)?,
            Some("expect(area(10, 3)).toBe(expected)".to_string()),
            "{test}"
        );
    }
    Ok(())
}

/// #21887: the repair of an `async` owner awaits the call behind the local.
#[test]
fn a_promise_held_in_a_local_gets_the_awaited_boundary_call() -> Result<(), String> {
    let boundary = Some("expect(await area(10, 3)).toBe(expected)");
    for (test, wanted) in [
        (
            "it('a', () => { const p = area(2, 3); expect(p).toBe(1); });",
            boundary,
        ),
        (
            "it('a', async () => { const r = await area(2, 3); expect(r).toBe(1); });",
            boundary,
        ),
        // No plain local is asserted, so the call behind it is not read.
        (
            "it('a', async () => { const p = area(2, 3); expect(await p).toBe(1); });",
            None,
        ),
    ] {
        let shape = ready_shape(
            "export async function area(w: number, h: number): Promise<number> {",
            "if (w < 10) {",
            "if (w <= 10) {",
            &format!("{IMPORT}{test}\n"),
        )?;
        assert_eq!(shape.as_deref(), wanted, "{test}");
    }
    Ok(())
}
