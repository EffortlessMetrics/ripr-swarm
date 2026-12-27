//! RIPR-SPEC-0243 rule 9c (#21887): a literal compared with the promise an
//! `async` owner returns is no exact-value check. Each withdrawn shape has a
//! twin that differs only in the `await` or in the owner's `async`.

use super::nested_callback_tests::settings_finding_in;
use super::*;

const REMOVED: &str = "  if (n > 50) {";
const LINE: (usize, &str) = (2, "  if (n >= 50) {");
const ARM: &str = "\n  if (n >= 50) {\n    return \"big\";\n  }\n  return \"ok\";\n}";
const HEAD: &str =
    "import { expect, test } from \"vitest\";\nimport { f } from \"../src/settings\";\n";

fn class_of(label: &str, head: &str, test: &str) -> Result<ExposureClass, String> {
    let source = format!("{head}{ARM}\n");
    settings_finding_in(label, &source, LINE, test, REMOVED).map(|finding| finding.class)
}

fn async_test(body: &str) -> String {
    format!("{HEAD}test('t', async () => {{ {body} }});\n")
}

const ASYNC: &str = "export async function f(n: number): Promise<string> {";
const SYNC: &str = "export function f(n: number): string {";

#[test]
fn an_unawaited_async_owner_earns_no_exact_value_credit() -> Result<(), String> {
    for (label, body) in [
        ("pending-tobe", "expect(f(50)).toBe('ok');"),
        ("pending-toequal", "expect(f(50)).toEqual('ok');"),
        ("pending-strict", "expect(f(50)).toStrictEqual('ok');"),
        ("pending-soft", "expect.soft(f(50)).toBe('ok');"),
        ("pending-outer-await", "await expect(f(50)).toBe('ok');"),
        ("pending-local", "const p = f(50); expect(p).toBe('ok');"),
        ("pending-cast", "expect(f(50) as any).toBe('ok');"),
        ("pending-comment", "expect(f(/* edge */ 50)).toBe('ok');"),
        (
            "pending-in-then",
            "await f(1).then((v) => { expect(f(50)).toBe('ok'); });",
        ),
    ] {
        let test = async_test(body);
        assert_eq!(
            class_of(label, ASYNC, &test)?,
            ExposureClass::WeaklyExposed,
            "{label}"
        );
    }
    // The same assertion on the synchronous twin is a real exact check.
    assert_eq!(
        class_of("sync-twin", SYNC, &async_test("expect(f(50)).toBe('ok');"))?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn an_awaited_async_owner_keeps_its_credit() -> Result<(), String> {
    for (label, body) in [
        ("await-in-expect", "expect(await f(50)).toBe('ok');"),
        ("resolves", "await expect(f(50)).resolves.toBe('ok');"),
        ("returned", "return expect(f(50)).resolves.toBe('ok');"),
        (
            "await-local",
            "const r = await f(50); expect(r).toBe('ok');",
        ),
        (
            "then",
            "await f(50).then((v) => { expect(v).toBe('ok'); });",
        ),
        (
            "then-arrow",
            "return f(50).then((v) => expect(v).toBe('ok'));",
        ),
        (
            "wrong-and-right",
            "expect(f(50)).toBe('ok'); expect(await f(50)).toBe('ok');",
        ),
    ] {
        let test = async_test(body);
        assert_eq!(
            class_of(label, ASYNC, &test)?,
            ExposureClass::Exposed,
            "{label}"
        );
    }
    Ok(())
}

#[test]
fn only_the_owners_own_async_keyword_withdraws_the_credit() -> Result<(), String> {
    let test = async_test("expect(f(50)).toBe('ok');");
    for (label, head) in [
        ("decl", ASYNC),
        ("arrow", "export const f = async (n: number) => {"),
        (
            "expression",
            "export const f = async function (n: number) {",
        ),
        ("generic", "export async function f<T>(n: number) {"),
        ("iterator", "export async function* f(n: number) {"),
    ] {
        assert_eq!(
            class_of(&format!("owner-{label}"), head, &test)?,
            ExposureClass::WeaklyExposed,
            "{label}"
        );
    }
    for (label, head) in [
        (
            "annotated",
            "export function f(n: number): Promise<string> {",
        ),
        (
            "comment",
            "export /* async */ function f(n: number) { // async",
        ),
        (
            "callback",
            "export function f(n: number) { void (async () => 1)();",
        ),
        ("sync-arrow", "export const f = (n: number) => {"),
    ] {
        assert_eq!(
            class_of(&format!("owner-{label}"), head, &test)?,
            ExposureClass::Exposed,
            "{label}"
        );
    }
    Ok(())
}
