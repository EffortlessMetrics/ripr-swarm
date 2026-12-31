#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]

use super::*;

/// `reads` are the judged expressions, each written once below the import.
fn unread_beside(code: &str, reads: &[&str]) -> bool {
    let source = format!("import {{ f }} from './m';\n{code}\n");
    let reads: Vec<Read<'_>> = reads
        .iter()
        .map(|text| Read {
            text,
            start: source.find(text),
            line: 1,
            held: false,
        })
        .collect();
    owner_call_left_unread(&source, "f", &["f"], &reads)
}

fn unread(code: &str) -> bool {
    unread_beside(code, &["f(1)"])
}

#[test]
fn an_owner_call_that_no_read_assertion_holds_is_left_unread() {
    for code in [
        "const verify = expect;\nverify(f(2)).toBe(3);",
        "check('neg', () => {\n  expect(f(2)).toBe(3);\n});",
        "f(2).should.equal(3);",
        "[2].map(f).forEach(check);",
        "it('b', () => { const g = f; expect(g(5)).toBe(true); });",
        "const pick = () => f;",
        "function pick() { return f; }",
        "const g = on ? f : other;",
        "const api = { f };",
        "const g = f.bind(null);",
    ] {
        assert!(unread(&format!("expect(f(1)).toBe(2);\n{code}")), "{code}");
    }
}

/// #21353: a bare module-entry call beside an owner assertion is not unread.
#[test]
fn bare_sibling_entry_call_beside_owner_assertion_is_not_unread() {
    let source =
        "import { f, g } from './m';\nit('t', () => {\n  expect(f(0)).toBe(0);\n  g(5);\n});\n";
    let read = Read {
        text: "f(0)",
        start: source.find("f(0)"),
        line: 1,
        held: false,
    };
    assert!(!owner_call_left_unread(source, "f", &["f", "g"], &[read]));
}

#[test]
fn held_values_imports_and_titles_are_not_checks() {
    for code in [
        "const run = () => f(2);",
        "it('b', () => f(2));\nit('c', () => { return f(2); });",
        "const r = f<number>(2);",
        "const kind = typeof f;",
        "function run() { return f(2); }",
        "describe(f, () => {});\n// f(2)\nit('f(2)', () => {});",
        "const { f: g } = other;",
        "const { f } = require('./m');",
    ] {
        assert!(!unread(&format!("expect(f(1)).toBe(2);\n{code}")), "{code}");
    }
    let row = "import {\n  e,\n  f,\n} from './m';\nit.each([[1, 2]])('%s', (a, b) => {\n  expect(f(a)).toBe(b);\n});\n";
    for (line, unread) in [(6, false), (5, true)] {
        let read = Read {
            text: "f(1)",
            start: None,
            line,
            held: false,
        };
        assert_eq!(
            owner_call_left_unread(row, "f", &["f"], &[read]),
            unread,
            "{line}"
        );
    }
}

/// #21797, #22003: a value the test holds is harmless only while each use of
/// the name that holds it is judged.
#[test]
fn a_held_value_is_read_by_what_uses_its_name() {
    for code in [
        "const r = f(2);\nexpect(r).toBe(3);",
        "let r;\nbeforeEach(() => { r = f(2); });\nit('b', () => { expect(r).toBe(3); });",
        "const run = (n: number) => f(n);\nit('b', () => { expect(run(2)).toBe(3); });",
        "function run(n) {\n  if (n) {\n    return f(n);\n  }\n}\nexpect(run(2)).toBe(3);",
        "const r = f(2);\nif (r !== 3) throw new Error('bad');",
        "const { r } = f(2);\ncheck(r);",
        "const r = on ? f(2) : 0;\ncheck(r);",
        "[2].map((n) => f(n)).forEach(check);",
        "const api = {\n  run(n) { return f(n); },\n};",
    ] {
        let code = format!("expect(f(1)).toBe(2);\n{code}");
        assert!(unread(&code), "{code}");
    }
    for (code, read) in [
        ("const r = f(2);\nexpect(r).toBe(3);", "r).to"),
        (
            "let r;\nit('b', () => {\n  r = f(2);\n  expect(r).toBe(3);\n});",
            "r).to",
        ),
        (
            "const run = (n) => f(n);\nexpect(run(2)).toBe(3);",
            "run(2)",
        ),
        // Another test has its own `r`.
        (
            "it('b', () => {\n  const r = f(2);\n  expect(r).toBe(3);\n});\nit('c', () => {\n  const r = g(2);\n  check(r);\n});",
            "r).to",
        ),
    ] {
        let code = format!("expect(f(1)).toBe(2);\n{code}");
        assert!(!unread_beside(&code, &["f(1)", read]), "{code}");
    }
}

/// #21799: the same text in another test is another expression.
#[test]
fn the_text_of_a_judged_expression_is_judged_only_where_it_stands() {
    let source = "it('a', () => {\n  const x = 0;\n  expect(f(x)).toBe(0);\n});\nit('b', () => {\n  const x = 100;\n  const verify = expect;\n  verify(f(x)).toBe(300);\n});\n";
    let at = |start| Read {
        text: "f(x)",
        start,
        line: 3,
        held: false,
    };
    let (first, last) = (source.find("f(x)"), source.rfind("f(x)"));
    assert!(owner_call_left_unread(source, "f", &["f"], &[at(first)]));
    assert!(!owner_call_left_unread(
        source,
        "f",
        &["f"],
        &[at(first), at(last)]
    ));
    // A place that no longer holds the text covers its own line alone.
    assert!(owner_call_left_unread(source, "f", &["f"], &[at(Some(0))]));
}

#[test]
fn an_expected_side_bound_from_the_owner_moves_with_it() {
    let moves =
        |source: &str, expected: &str| expected_moves_with_owner(source, &["f"], &[expected]);
    assert!(moves(
        "const want = f(7);\nexpect(f(5)).toBe(want);",
        "want"
    ));
    assert!(moves("const [a, b]: number[] = f(7);", "[b]"));
    assert!(!moves(
        "const want = 5;\nexpect(f(want)).toBe(want);",
        "want"
    ));
    assert!(!moves(
        "const got = f(7);\nexpect(got).toBe('got');",
        "'got'"
    ));
}

/// A file with many assertions on one owner repeats its name for each of
/// them. Reading every text again for every mention takes minutes here.
#[test]
fn a_file_with_hundreds_of_owner_assertions_is_read_once_per_text() {
    const TESTS: usize = 800;
    let observed: Vec<String> = (0..TESTS).map(|n| format!("f({n})")).collect();
    let body: String = observed
        .iter()
        .map(|call| format!("it('{call}', () => {{\n  expect({call}).toBe('big');\n}});\n"))
        .collect();
    let source = format!("import {{ f }} from './m';\n{body}");
    let names = vec!["f"; TESTS];
    let reads: Vec<Read<'_>> = observed
        .iter()
        .map(|text| Read {
            text,
            start: source.find(&format!("({text})")).map(|at| at + 1),
            line: 1,
            held: false,
        })
        .collect();
    let expected = vec!["'big'"; TESTS];
    assert!(!owner_call_left_unread(&source, "f", &names, &reads));
    assert!(!expected_moves_with_owner(&source, &names, &expected));
    let with_unread = format!("{source}check(f(-1));\n");
    assert!(owner_call_left_unread(&with_unread, "f", &names, &reads));
}

#[test]
fn a_test_file_that_loads_the_module_its_own_way_may_run_the_owner() {
    let owner = TypeScriptOwner {
        name: "f".to_string(),
        ..super::super::super::tests::test_owner("f", "src/m.ts")
    };
    let judged = PathBuf::from("tests/m.test.ts");
    for (path, text, expected) in [
        (
            "tests/o.test.ts",
            "const m = await import('../src/m');\nexpect(m['f'](2)).toBe(3);",
            true,
        ),
        (
            "tests/o.test.ts",
            "import { g } from '../src/build/m';",
            true,
        ),
        (
            "tests/o.test.ts",
            "import { f } from '../src/other';",
            false,
        ),
        ("src/wrap.ts", "import { f } from './m';", false),
        ("tests/m.test.ts", "import { f } from '../src/m';", false),
    ] {
        let sources = HashMap::from([(PathBuf::from(path), text.to_string())]);
        assert_eq!(
            another_test_may_run_owner(&owner, &[(judged.as_path(), Vec::new())], &sources, None),
            expected,
            "{path}: {text}"
        );
    }
}

/// A barrel whose default export holds a copy of the whole module.
const TOOLKIT: &[(&str, &str)] = &[
    (
        "src/tail.ts",
        "export const tail = (v: number[]) => v.slice(1);",
    ),
    (
        "src/compat.ts",
        "export { f } from './m';\nexport { tail } from './tail';",
    ),
    (
        "src/toolkit.ts",
        "import * as compat from './compat';\nexport const toolkit = ((v: any) => v) as any;\nObject.assign(toolkit, compat);\ntoolkit.tail.placeholder = toolkit;\n",
    ),
    (
        "src/index.ts",
        "export * from './compat';\nexport { toolkit as default } from './toolkit';",
    ),
];

#[test]
fn a_test_file_may_run_the_owner_under_the_name_its_module_gives_it() {
    let owner = super::super::super::tests::test_owner("f", "src/m.ts");
    let judged = PathBuf::from("tests/m.test.ts");
    let module = "export function f(v: number) { return v <= 5; }\n";
    for (name, files, expected) in [
        (
            "a constant",
            vec![
                ("src/m.ts", "export const h = f;"),
                ("tests/g.test.ts", "import { h } from '../src/m';"),
            ],
            true,
        ),
        (
            "a renamed export",
            vec![
                ("src/m.ts", "export { f as h };"),
                ("tests/g.test.ts", "import { h } from '../src/m';"),
            ],
            true,
        ),
        (
            "a member of an object",
            vec![
                ("src/m.ts", "export const api = {\n  f,\n};"),
                ("tests/g.test.ts", "import { api } from '../src/m';"),
            ],
            true,
        ),
        (
            "the default export",
            vec![
                ("src/m.ts", "export default f;"),
                ("tests/g.test.ts", "import below from '../src/m';"),
            ],
            true,
        ),
        (
            "a barrel that renames",
            vec![
                ("src/index.ts", "export { f as h } from './m';"),
                ("tests/g.test.ts", "import { h } from '../src';"),
            ],
            true,
        ),
        (
            "a barrel that hands on everything",
            vec![
                ("src/index.ts", "export * from './m';"),
                ("tests/g.test.ts", "import { f } from '..';"),
            ],
            true,
        ),
        (
            "a caller in the same module",
            vec![
                ("src/m.ts", "export const g = (n: number) =>\n  f(n);"),
                ("tests/g.test.ts", "import { g } from '../src/m';"),
            ],
            true,
        ),
        (
            "a caller of a caller, in other modules",
            vec![
                (
                    "src/g.ts",
                    "import { f } from './m';\nexport function g(n) {\n  return f(n);\n}",
                ),
                (
                    "src/api.ts",
                    "import { g } from './g';\nexport class Api {\n  run() { return g(1); }\n}",
                ),
                ("tests/g.test.ts", "import { Api } from '../src/api';"),
            ],
            true,
        ),
        (
            "a statement of a module",
            vec![
                (
                    "src/app.ts",
                    "import { f } from './m';\nexport const app = make();\napp.get('/', () => f(1));",
                ),
                ("tests/g.test.ts", "import { app } from '../src/app';"),
            ],
            true,
        ),
        (
            "a caller, in the judged file",
            vec![
                (
                    "src/g.ts",
                    "import { f } from './m';\nexport function g(n) {\n  return f(n);\n}",
                ),
                (
                    "tests/m.test.ts",
                    "import { g } from '../src/g';\nit('b', () => { expect(g(3)).toBe(true); });",
                ),
            ],
            true,
        ),
        (
            "a neighbour of the caller",
            vec![
                (
                    "src/g.ts",
                    "import { f } from './m';\nexport function g(n) {\n  return f(n);\n}\nexport const other = 1;",
                ),
                ("tests/g.test.ts", "import { other } from '../src/g';"),
            ],
            false,
        ),
        (
            "a type of the owner",
            vec![
                ("src/m.ts", "export type R = ReturnType<typeof f>;"),
                ("tests/g.test.ts", "import type { R } from '../src/m';"),
            ],
            false,
        ),
        (
            "another name of the module",
            vec![
                ("src/m.ts", "export const h = other;"),
                ("tests/g.test.ts", "import { h } from '../src/m';"),
            ],
            false,
        ),
        (
            "another name of a barrel that copies the module",
            [
                TOOLKIT,
                &[(
                    "tests/g.test.ts",
                    "import { tail } from '../src';\ntail([1]);",
                )],
            ]
            .concat(),
            false,
        ),
        (
            "the owner as a member of that copy",
            [
                TOOLKIT,
                &[("tests/g.test.ts", "import _ from '../src';\n_.f(5);")],
            ]
            .concat(),
            true,
        ),
        (
            "every member of that copy",
            [
                TOOLKIT,
                &[(
                    "tests/g.test.ts",
                    "import _ from '../src';\nfor (const g of Object.values(_)) g(5);",
                )],
            ]
            .concat(),
            true,
        ),
        (
            "a copy that a function gets",
            [
                TOOLKIT,
                &[
                    ("src/toolkit.ts", "export const run = wrap(toolkit);"),
                    ("tests/g.test.ts", "import { run } from '../src/toolkit';"),
                ],
            ]
            .concat(),
            true,
        ),
        (
            "a quoted dot and three dots",
            vec![
                (
                    "docs/index.js",
                    "import G from './G.vue';\nexport const other = 1;",
                ),
                (
                    "src/n.ts",
                    "export const cut = (s: string) => s.split('.').join('...') === '../index.js';",
                ),
                ("tests/g.test.ts", "import { cut } from '../src/n';"),
            ],
            false,
        ),
        (
            "a component that an index file loads",
            vec![
                (
                    "docs/index.js",
                    "import G from './G.vue';\nexport const other = 1;",
                ),
                ("tests/g.test.ts", "import { other } from '../docs';"),
            ],
            true,
        ),
        (
            "a build, for another function",
            vec![
                ("src/n.ts", "export const other = 1;"),
                ("tests/g.test.ts", "import { other } from '../dist/m';"),
            ],
            false,
        ),
        (
            "a build, for the owner",
            vec![("tests/g.test.ts", "import { f } from '../dist/m';")],
            true,
        ),
        (
            "a build, member by member",
            vec![(
                "tests/g.test.ts",
                "import * as m from '../dist/m';\nfor (const k of Object.keys(m)) m[k](5);",
            )],
            true,
        ),
        (
            "a test of types alone",
            vec![("tests/g.test-d.ts", "import { f } from '../src/m';")],
            false,
        ),
        (
            "the same name in another module",
            vec![
                ("src/m.ts", "export const h = f;"),
                ("tests/g.test.ts", "import { h } from '../src/n';"),
            ],
            false,
        ),
    ] {
        let mut sources = HashMap::from([(PathBuf::from("src/m.ts"), module.to_string())]);
        for (path, text) in files {
            sources
                .entry(PathBuf::from(path))
                .or_default()
                .push_str(text);
        }
        assert_eq!(
            another_test_may_run_owner(&owner, &[(judged.as_path(), Vec::new())], &sources, None),
            expected,
            "{name}"
        );
    }
    assert_eq!(
        other_names_of_owner(&owner, "export function f() {}\nexport const h = f;"),
        ["h"]
    );
}

#[test]
fn a_member_of_a_built_in_field_is_not_the_owners() {
    let read = |field: &str, call: &str| {
        let code = format!("class Box {{\n  {field}\n  add(n) {{ {call} }}\n}}\n");
        let at = code.rfind("add(").unwrap_or_default();
        built_in_members(Path::new("m.ts"), &code, "add").contains(&at)
    };
    for field in [
        "private seen = new Set<number>();",
        "private seen: Set<number> = make();",
        "readonly seen = [];",
        "seen: number[] = [];",
        "constructor(private seen: Map<string, number>) {}",
    ] {
        assert!(read(field, "this.seen.add(n);"), "{field}");
    }
    assert!(read("#seen = new Set();", "this.#seen.add(n);"));
    for (field, call) in [
        ("private seen: Box = make();", "this.seen.add(n);"),
        ("private seen: Box | number[] = [];", "this.seen.add(n);"),
        ("private seen;", "this.seen.add(n);"),
        ("private seen = make();", "this.seen.add(n);"),
        ("seen = new Set();", "seen.add(n);"),
        ("seen = new Set();", "other.seen.add(n);"),
        ("seen = new Set();", "this.add(n);"),
        ("seen = new Set(); f(seen: Box) {}", "this.seen.add(n);"),
    ] {
        assert!(!read(field, call), "{field} {call}");
    }
}

#[test]
fn a_test_that_only_makes_an_object_runs_no_other_member() {
    let runs = |member: &str, body: &str, helper: &str| {
        let owner = TypeScriptOwner {
            name: member.to_string(),
            class_name: Some("Box".to_string()),
            ..super::super::super::tests::test_owner(member, "src/m.ts")
        };
        let judged = PathBuf::from("tests/m.test.ts");
        let module = format!("export class Box {{\n  {member}(n) {{ return n; }}\n}}\n");
        let test = format!("import {{ Box }} from '../src/m';\n{body}\n");
        let sources = HashMap::from([
            (PathBuf::from("src/m.ts"), module),
            (PathBuf::from("tests/fill.ts"), helper.to_string()),
            (PathBuf::from("tests/o.test.ts"), test.clone()),
            (judged.clone(), test),
        ]);
        another_test_may_run_owner(&owner, &[(judged.as_path(), Vec::new())], &sources, None)
    };
    let made = "let box: Box;\nbeforeEach(() => { box = new Box(); });";
    assert!(!runs("add", made, "export const n = 1; // add"));
    assert!(runs("add", &format!("{made}\nbox.add(1);"), ""));
    // The language calls these by itself.
    assert!(runs("toString", made, ""));
    assert!(runs("add", made, "export const fill = (b) => b.add(3);"));
    // A name that is worked out may be any member.
    for call in [
        "box[member](3);",
        "box[`${a}d`]?.(3);",
        "make()[names[0]](3);",
    ] {
        assert!(runs("add", &format!("{made}\n{call}"), ""), "{call}");
    }
    for call in ["box['take'](3);", "calls[0](3);", "it.each([1])('a', f);"] {
        assert!(!runs("add", &format!("{made}\n{call}"), ""), "{call}");
    }
}

/// `const r = f(1).trim()` with the initializer read to the end: the uses of
/// the name decide.
#[test]
fn a_value_worked_out_from_the_owner_is_read_where_its_name_is() {
    let unread = |code: &str, initializers: &[&str]| {
        let source = format!("import {{ f }} from './m';\nit('a', () => {{\n{code}\n}});\n");
        let read = |text, held| Read {
            text,
            start: source.rfind(text),
            line: 1,
            held,
        };
        let mut reads: Vec<Read<'_>> = initializers.iter().map(|text| read(text, true)).collect();
        reads.push(read("seen", false));
        owner_call_left_unread(&source, "f", &["f"], &reads)
    };
    for (code, initializers) in [
        (
            "const seen = f(1).trim();\nexpect(seen).toBe(2);",
            vec!["f(1).trim()"],
        ),
        (
            "const seen = JSON.stringify(f(1));\nexpect(seen).toBe(2);",
            vec!["JSON.stringify(f(1))"],
        ),
        (
            "let seen;\nseen = [f(1)];\nexpect(seen).toBe(2);",
            vec!["[f(1)]"],
        ),
        (
            "const r = f(1);\nconst seen = r.trim();\nexpect(seen).toBe(2);",
            vec!["f(1)", "r.trim()"],
        ),
        (
            "const r = [f(1)];\nconst seen = r.join();\nexpect(seen).toBe(2);",
            vec!["[f(1)]", "r.join()"],
        ),
    ] {
        assert!(!unread(code, &initializers), "{code}");
        assert!(unread(code, &[]), "{code}");
    }
    for (code, initializers) in [
        // Something else reads the name too.
        (
            "const r = f(1).trim();\ncheck(r);\nexpect(seen).toBe(2);",
            vec!["f(1).trim()"],
        ),
        (
            "const r = f(1);\nconst q = r.trim();\ncheck(q);\nexpect(seen).toBe(2);",
            vec!["f(1)", "r.trim()"],
        ),
        // The function has not run.
        (
            "const r = () => f(1).trim();\nexpect(seen).toBe(2);",
            vec!["() => f(1).trim()"],
        ),
        (
            "const r = { a() { return f(1); } };\ncheck(r.a());\nexpect(seen).toBe(2);",
            vec!["{ a() { return f(1); } }"],
        ),
        // Nothing holds it.
        (
            "check(f(1).trim());\nexpect(seen).toBe(2);",
            vec!["f(1).trim()"],
        ),
    ] {
        assert!(unread(code, &initializers), "{code}");
    }
}

#[test]
fn a_printed_value_is_left_to_no_check() {
    // `t` holds what the owner gives, and only `expect(t)` is judged.
    let unread_after = |between: &str| {
        let source =
            format!("import {{ f }} from './m';\nconst t = f(1);\n{between}\nexpect(t).toBe(2);\n");
        let read = |text: &'static str, held| Read {
            text,
            start: source.find(text),
            line: 1,
            held,
        };
        owner_call_left_unread(
            &source,
            "f",
            &["f"],
            &[read("f(1)", true), read("t).toBe", false)],
        )
    };
    assert!(!unread_after(""));
    assert!(!unread_after("console.log(t);"));
    assert!(!unread_after("console.log(JSON.stringify(t));"));
    for check in [
        "verify(t);",
        "console.log(f(2));",
        "vi.spyOn(console, 'log'); console.log(t);",
    ] {
        assert!(unread_after(check), "{check}");
    }
}
