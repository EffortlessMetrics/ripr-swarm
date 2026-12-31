#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]

use super::*;

fn found(body: &str) -> Found {
    let source = format!("import * as lib from '../src';\n{body}\n");
    calls_of_members(
        Path::new("t.test.ts"),
        &source,
        &["lib".to_string()],
        Some("inc"),
    )
}

fn calls(body: &str) -> Vec<(Option<String>, String)> {
    let calls = found(body).calls.into_iter();
    calls
        .map(|call| (call.name, call.arguments.join(", ")))
        .collect()
}

#[test]
fn a_loop_that_calls_every_function_is_read() {
    for body in [
        "for (const k of Object.keys(lib)) out.push(lib[k](5));",
        "for (const k in lib) out[k] = (lib as any)[k]?.(5);",
        "const out = Object.keys(lib).sort().map((k) => {\n  return (lib as any)[k](5);\n});",
        "for (const k of Object.keys(lib)) { const fn = lib[k as keyof typeof lib]; out.push(fn(5)); }",
        "const all: any = { ...lib };\nconst keys = Object.keys(all);\nkeys.forEach((k) => { out[k] = all[k](5); });",
        "const out = Reflect.ownKeys(lib).filter((k) => typeof k === 'string').map((k) => Reflect.get(lib, k)(5));",
        "const out = Object.entries(<any>lib).map(([k, f]) => [k, f(5)]);",
        "const out = Object.keys(lib).map((k) => lib[k]).map((f) => f(5));",
        "for (const f of Object.values(lib)) if (typeof f === 'function') out.push(f(5));",
        "test.each(Object.keys(lib))('%s', (k) => {\n  expect(lib[k](5)).toBe(want[k]);\n});",
        "const runAll = (m: any) => Object.keys(m).map((k) => m[k](5));\nexpect(runAll(lib)).toEqual([1]);",
        "function check(f: any) { expect(f(5)).toBe(1); }\nfor (const f of Object.values(lib)) check(f);",
    ] {
        assert_eq!(calls(body), [(None, "5".to_string())], "{body}");
    }
}

#[test]
fn a_key_put_together_of_written_parts_is_read() {
    let call = |name: &str| (Some(name.to_string()), "5".to_string());
    for (body, names) in [
        ("expect(lib['cla' + 'mp'](5)).toBe(5);", vec!["clamp"]),
        (
            "const end = 'mp';\nexpect((lib as any)[`cla${end}`](5)).toBe(5);",
            vec!["clamp"],
        ),
        (
            "it.each(['a', 'b'])('%s', (end) => { expect(lib['get' + end](5)).toBe(5); });",
            vec!["geta", "getb"],
        ),
    ] {
        let expected: Vec<_> = names.into_iter().map(call).collect();
        assert_eq!(calls(body), expected, "{body}");
    }
    assert!(calls("expect(lib['get' + pick()](5)).toBe(5);").is_empty());
}

#[test]
fn a_test_that_leaves_functions_out_or_looks_at_no_result_is_no_run_of_all() {
    for body in [
        "expect(Object.keys(lib).length).toBe(2);",
        "const count = (m: any) => Object.keys(m).length;\nexpect(count(lib)).toBe(2);",
        "const same = (m: any) => m;\nexpect(same(lib)).toBe(lib);",
        "const run = (m: any) => m.dec(5);\nexpect(run(lib)).toBe(1);",
        "expect({ ...lib }).toEqual({ ...lib });",
        "for (const k of Object.keys(lib)) if (k !== 'inc') out[k] = lib[k](5);",
        "for (const k of Object.keys(lib)) { if (k === 'inc') continue; out[k] = lib[k](5); }",
        "for (const k of Object.keys(lib)) { out[k] = lib[k](5); break; }",
        "Object.keys(lib).filter((k) => k.startsWith('d')).map((k) => lib[k](5));",
        "Object.keys(lib).slice(0, 1).map((k) => lib[k](5));",
        "const k = Object.keys(lib).sort()[0];\nexpect(lib[k](5)).toBe(1);",
        "const all = { ...lib, inc: () => 6 };\nObject.keys(all).map((k) => all[k](5));",
        "for (const k of Object.keys(lib)) expect(typeof lib[k](5)).toBe('number');",
        "for (const f of Object.values(lib)) expect(f(5)).toBeDefined();",
        "for (const f of Object.values(lib)) f(5);",
        "function run(f: any) { f(5); }\nfor (const f of Object.values(lib)) run(f);",
        "Object.values(lib).forEach((f) => f(5));",
        "for (const k of Object.keys(other)) out.push(other[k](5));",
        "Object.keys(lib).map((k) => lib[k](5));",
        "lib['in' + 'c'](5);",
        "for (const k of Object.keys(lib)) { expect(lib[k](5)).toBe(1); return; }",
        "for (const f of Object.values(lib)) expect(f(5)).not.toBeUndefined();",
        "const keys = Object.keys(lib);\nkeys.shift();\nfor (const k of keys) out[k] = lib[k](5);",
        "const keys = Object.keys(lib);\nkeys.length = 0;\nfor (const k of keys) out[k] = lib[k](5);",
        "const out = Object.keys(lib).filter((k, i) => i > 0).map((k) => lib[k](5));",
        "const out = Object.keys(lib).filter(() => false).map((k) => lib[k](5));",
    ] {
        assert!(calls(body).is_empty(), "{body}");
    }
}

#[test]
fn a_helper_of_another_file_is_read_there() {
    let found = found("import { runAll as run } from './h';\nexpect(run(1, lib)).toEqual([1]);");
    assert!(found.calls.is_empty());
    let [helper] = found.helpers.as_slice() else {
        assert_eq!(found.helpers.len(), 1);
        return;
    };
    assert_eq!(helper.module, "./h");
    let read = |source: &str| calls_of_helper(Path::new("h.ts"), source, helper, Some("inc"));
    let runs = "export function runAll(n: number, m: any) { return Object.values(m).map((f: any) => f(n)); }";
    assert_eq!(
        read(runs),
        [MemberCall {
            name: None,
            arguments: vec!["1".to_string()],
        }]
    );
    assert!(read("export const runAll = (n: number, m: any) => Object.keys(m).length;").is_empty());
    assert!(read("export { runAll } from './other';").is_empty());
}

#[test]
fn a_list_whose_functions_nobody_checks_is_read() {
    for body in [
        "expect(Object.values(lib).length).toBe(2);",
        "expect(Object.values(lib)).toHaveLength(2);",
        "const all = Object.values(lib);\nexpect(all.length).toBe(2);",
        "expect(Object.entries(lib).map(([name]) => name)).toEqual(['a']);",
        "for (const f of Object.values(lib)) expect(typeof f).toBe('function');",
        "for (const f of Object.values(lib)) expect(f.length).toBe(1);",
        "for (const f of Object.values(lib)) expect(f(5)).toBeDefined();",
        "Object.values(lib).forEach((f) => f(5));",
        "for (const k of Object.keys(lib)) expect(typeof lib[k](5)).toBe('number');",
        "test.each(Object.values(lib))('%s', (f) => { expect(typeof f).toBe('function'); });",
        "expect(Object.values(lib).map((f) => f(5))).toEqual([1]);",
    ] {
        assert!(!found(body).unread, "{body}");
    }
}

#[test]
fn a_use_that_is_not_followed_is_unread() {
    for body in [
        "expect(Object.values(lib).reduce((n, f) => n + f(5), 0)).toBe(2);",
        "const all = Object.values(lib);\nfor (let i = 0; i < 2; i++) expect(all[i](5)).toBe(1);",
        "const [first] = Object.values(lib);\nexpect(first(5)).toBe(1);",
        "expect(Array.from(Object.values(lib), (f) => f(5))).toEqual([1]);",
        "expect(Object.values(lib).filter((f) => f(5))).toHaveLength(2);",
        "expect(Object.values(lib).find((f) => f(5))).toBeDefined();",
        "expect(Object.values(lib).map((f) => f.call(null, 5))).toEqual([1]);",
        "expect(Object.values(lib).map(run)).toEqual([1]);",
        "expect(Object.values(lib).map((f, i, all) => all[i](5))).toEqual([1]);",
        "for (const entry of Object.entries(lib)) expect(entry[1](5)).toBe(1);",
        "for (const [k, f] of Object.entries(lib)) if (k !== 'a') expect(f(5)).toBe(1);",
        "for (const f of Object.values(lib)) held.push(f);",
        "for (const f of Object.values(lib)) check(f);",
        "const names = Object.keys(lib);\nexpect(lib[names[0]](5)).toBe(1);",
        "expect(() => { for (const f of Object.values(lib)) if (!f(5)) throw new Error(); }).not.toThrow();",
        "expect(Object.values(lib)).toEqual([a, b]);",
        "this is not a test",
    ] {
        assert!(found(body).unread, "{body}");
    }
}

#[test]
fn a_name_in_an_argument_stands_for_its_written_value() {
    for (body, arguments) in [
        (
            "const input = 0;\nout = Object.keys(lib).map((k) => lib[k](input));",
            vec!["0"],
        ),
        (
            "const n = 2;\nconst input = n + 1;\nout = Object.keys(lib).map((k) => lib[k](input));",
            vec!["(2) + 1"],
        ),
        (
            "const n = 2;\nout = Object.keys(lib).map((k) => lib[k]({ n }));",
            vec!["{ n: (2) }"],
        ),
        (
            "for (const n of [0, 5]) for (const k in lib) out.push(lib[k](n));",
            vec!["0", "5"],
        ),
        (
            "it.each([[0, 'a'], [5, 'b']])('%s', (n, s) => { for (const k in lib) out.push(lib[k](n)); });",
            vec!["0", "5"],
        ),
        (
            "const table = { inc: 5 };\nfor (const k in lib) out.push(lib[k](table[k]));",
            vec!["({ inc: 5 })[(\"inc\")]"],
        ),
        (
            "const run = (m: any, n: number) => Object.keys(m).map((k) => m[k](n));\nexpect(run(lib, 5)).toBe(1);",
            vec!["5"],
        ),
        (
            "for (const k in lib) out.push(lib[k](Math.PI));",
            vec!["Math.PI"],
        ),
        // More than one value, or none that is written down.
        (
            "let n = 0;\nfor (const k in lib) out.push(lib[k](n));",
            vec![],
        ),
        (
            "const n = 0;\n{ const n = 5; use(n); }\nfor (const k in lib) out.push(lib[k](n));",
            vec![],
        ),
        (
            "import { n } from './n';\nfor (const k in lib) out.push(lib[k](n));",
            vec![],
        ),
    ] {
        let read: Vec<String> = calls(body).into_iter().map(|(_, given)| given).collect();
        assert_eq!(read, arguments, "{body}");
    }
}
