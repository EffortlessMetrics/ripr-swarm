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
            another_test_may_run_owner(
                &owner,
                &[JudgedFile {
                    path: &judged,
                    source: None,
                    reads: Vec::new()
                }],
                &sources,
                None,
                &|_| None
            ),
            expected,
            "{path}: {text}"
        );
    }
}

#[test]
fn a_loop_over_the_module_hides_no_use_of_the_name_beside_it() {
    let owner = TypeScriptOwner {
        name: "f".to_string(),
        ..super::super::super::tests::test_owner("f", "src/m.ts")
    };
    let judged = PathBuf::from("tests/m.test.ts");
    // The versions differ for 5 alone.
    let tells_apart = |arguments: &[String]| Some(arguments == ["5".to_string()]);
    for (check, expected) in [
        (
            "for (const k in lib) expect((lib as any)[k](0)).toBe(1);",
            false,
        ),
        (
            "for (const k in lib) expect((lib as any)[k](5)).toBe(1);",
            true,
        ),
        (
            "for (const k in lib) expect((lib as any)[k](0)).toBe(1);\nexpect(lib.f(5)).toBe(1);",
            true,
        ),
        (
            "for (const k in lib) expect((lib as any)[k](0)).toBe(1);\nconst { f } = lib;\nexpect(f(5)).toBe(1);",
            true,
        ),
        (
            "const n = 0;\nfor (const k in lib) expect((lib as any)[k](n)).toBe(1);",
            false,
        ),
        (
            "const n = 5;\nfor (const k in lib) expect((lib as any)[k](n)).toBe(1);",
            true,
        ),
    ] {
        let text = format!("import * as lib from '../src/m';\n{check}\n");
        let sources = HashMap::from([
            (
                PathBuf::from("src/m.ts"),
                "export const f = (n: number) => n > 5;".to_string(),
            ),
            (PathBuf::from("tests/o.test.ts"), text),
        ]);
        let judged = [JudgedFile {
            path: judged.as_path(),
            source: None,
            reads: Vec::new(),
        }];
        assert_eq!(
            another_test_may_run_owner(&owner, &judged, &sources, None, &tells_apart),
            expected,
            "{check}"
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
                "import * as m from '../dist/m';\nfor (const k of Object.keys(m)) expect(m[k](5)).toBe(1);",
            )],
            true,
        ),
        (
            "a build, member by member without a check",
            vec![(
                "tests/g.test.ts",
                "import * as m from '../dist/m';\nfor (const k of Object.keys(m)) m[k](5);",
            )],
            false,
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
            another_test_may_run_owner(
                &owner,
                &[JudgedFile {
                    path: &judged,
                    source: None,
                    reads: Vec::new()
                }],
                &sources,
                None,
                &|_| None
            ),
            expected,
            "{name}"
        );
    }
    assert_eq!(
        other_names_of_owner(&owner, "export function f() {}\nexport const h = f;"),
        ["h"]
    );
}
