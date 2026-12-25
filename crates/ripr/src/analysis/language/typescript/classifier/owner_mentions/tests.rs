#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]

use super::*;

fn unread(code: &str) -> bool {
    let source = format!("import {{ f }} from './m';\n{code}\n");
    owner_call_left_unread(&source, &["f"], &["f(1)"], &[])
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

#[test]
fn held_values_imports_and_titles_are_not_checks() {
    for code in [
        "const r = f(2);\nexpect(r).toBe(3);",
        "const run = () => f(2);",
        "const r = f<number>(2);",
        "const kind = typeof f;",
        "function run() { return f(2); }",
        "describe(f, () => {});\n// f(2)\nit('f(2)', () => {});",
        "const { f: g } = other;",
        "const { f } = require('./m');",
    ] {
        assert!(!unread(&format!("expect(f(1)).toBe(2);\n{code}")), "{code}");
    }
    assert!(!owner_call_left_unread(
        "import {\n  e,\n  f,\n} from './m';\nit.each([[1, 2]])('%s', (a, b) => {\n  expect(f(a)).toBe(b);\n});\n",
        &["f"],
        &["f(1)"],
        &[6],
    ));
}

#[test]
fn an_expected_side_bound_from_the_owner_moves_with_it() {
    let moves = |source: &str, expected: &str| expected_moves_with_owner(source, &["f"], expected);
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
            "import { g } from '../src/build/m';\ntest('g', () => check(g(1)));",
            true,
        ),
        (
            "tests/run.mjs",
            "import * as all from '../dist/index.mjs';\nrun(all.f(1));",
            true,
        ),
        // A launcher checks nothing, and `/^f/.test(line)` is no test.
        (
            "tests/launch.cjs",
            "const p = require('/tmp/node_modules/playwright');\nif (/^a/.test(p.name)) p.go();",
            false,
        ),
        // A type test runs nothing.
        (
            "tests/m.spec-d.ts",
            "import { f } from '../src/m';\nexpectTypeOf(f).toBeFunction();",
            false,
        ),
        // The title of a group is no import.
        (
            "src/other/m.test.ts",
            "import { f } from './m';\ndescribe('m', () => {\n  it.skip('m', () => expect(f(1)).toBe(1));\n});",
            false,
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
            another_test_may_run_owner(&owner, &[judged.as_path()], &sources),
            expected,
            "{path}: {text}"
        );
    }
}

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
            "another name of the module",
            vec![
                ("src/m.ts", "export const h = other;"),
                ("tests/g.test.ts", "import { h } from '../src/m';"),
            ],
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
            another_test_may_run_owner(&owner, &[judged.as_path()], &sources),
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
fn a_module_of_the_same_name_elsewhere_is_not_the_owners() {
    let handed = HandedOn {
        stems: vec!["x".to_string()],
        modules: vec![vec![
            "src".to_string(),
            "a".to_string(),
            "index".to_string(),
        ]],
        names: vec!["f".to_string()],
        under_any_name: false,
    };
    let leads = |importer: &str, specifier: &str| {
        let text = format!("import {{ f }} from '{specifier}';");
        handed.may_lead_here(Path::new(importer), &text, 19)
    };
    assert!(leads("src/a/m.test.ts", "./index"));
    assert!(leads("src/a/m.test.ts", "./index.js"));
    assert!(leads("src/a/m.test.ts", "."));
    assert!(leads("test/m.test.ts", "../src/a"));
    assert!(leads("test/m.test.ts", "@lib/a"));
    assert!(!leads("src/b/m.test.ts", "./index"));
    assert!(!leads("test/m.test.ts", "../src/b"));
}
