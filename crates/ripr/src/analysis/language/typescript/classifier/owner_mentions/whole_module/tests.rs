#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]

use super::super::code_with_ascii_spaces;
use super::*;

fn runs(body: &str) -> bool {
    let code = code_with_ascii_spaces(&format!("import * as lib from '../src';\n{body}\n"));
    runs_members_unnamed(&code, &namespace_names(&code))
}

#[test]
fn a_function_run_without_its_name_is_seen() {
    for body in [
        "for (const k of Object.keys(lib)) lib[k](5);",
        "for (const k of Object.keys(lib)) (lib as any)[k](5);",
        "Object.keys(lib).map((k) => {\n  return (lib as any)[k](5);\n});",
        "for (const k in lib) (lib as Record<string, (n: number) => boolean>)[k](5);",
        "for (const k of Object.keys(lib)) { const fn = lib[k as keyof typeof lib]; fn(5); }",
        "Object.getOwnPropertyNames(lib).map((k) => (lib as unknown as any)[k]?.(5));",
        "Object.getOwnPropertyNames(lib).map((k) => (lib as any)[k](5));",
        "Reflect.ownKeys(lib).map((k) => Reflect.get(lib, k)(5));",
        "Object.values(lib as any).map((f: any) => f(5));",
        "for (const [, f] of Object.entries(<any>lib)) f(5);",
        "const all: any = { ...lib };\nObject.keys(all).map((k) => all[k](5));",
        // Each line ends its statement.
        "const all = lib\nfor (const k in all) all[k](5)",
        "const all = lib  \r\nfor (const k in all) all[k](5)",
        "const all = lib as any;\nfor (const k in all) all[k](5);",
        "Object.values({ ...lib }).map((f) => f(5));",
        "runAll(lib as any);",
        "(lib as any)['cla' + 'mp'](5);",
        "(lib as any)[`cla${end}`](5);",
    ] {
        assert!(runs(body), "{body}");
    }
}

#[test]
fn a_function_run_by_its_name_is_no_use_of_the_others() {
    for body in [
        "lib.inc(5);",
        "(lib as any).inc(5);",
        "for (const k of Object.keys(lib)) expect(names(lib.inc)[k]).toBe(1);",
        "expect(Object.keys(lib)).toHaveLength(2);\nlib.inc(5);",
        "(lib as any)['inc'](5);",
        "expect(Object.keys(lib)).toHaveLength(2);\n(lib as any)['inc'](5);",
        "const k = 'inc';\n(lib as any)[k](5);",
        "const all = { ...lib };\nall.inc(5);",
        "for (const k of Object.keys(lib)) expect(typeof (lib as any)[k]).toBe('function');",
        "expect(lib).toHaveProperty('inc');",
        "vi.spyOn(lib, 'inc');",
        "type All = typeof lib;",
        "for (const k of Object.keys(other)) other[k](5);",
    ] {
        assert!(!runs(body), "{body}");
    }
}
