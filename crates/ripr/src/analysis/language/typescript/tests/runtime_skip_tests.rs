//! #21749: a test that ends as skipped, and a table without a row, supply no
//! oracle.
use super::*;

const CHECK: &str = "expect(f('abc')).toBe('short');";

/// `(tests, how many of them hold an assertion)`.
fn credited(source: &str) -> (usize, usize) {
    let source = format!("import {{ f }} from '../src/m';\n{source}");
    let tests = extract_tests(Path::new("tests/m.test.ts"), &source);
    let credited = tests
        .iter()
        .filter(|test| !test.assertions.is_empty())
        .count();
    (tests.len(), credited)
}

#[test]
fn a_skip_reached_through_the_test_context_keeps_reach_without_credit() {
    for (parameters, body) in [
        ("{ skip: bail }", "bail();"),
        ("{ skip }", "skip();"),
        ("{ skip }", "skip('flaky');"),
        ("{ skip = none }", "skip();"),
        ("ctx", "const { skip } = ctx; skip();"),
        ("ctx", "const { skip: bail } = ctx; if (slow) { bail(); }"),
        ("ctx", "const bail = ctx.skip; bail();"),
        ("ctx", "ctx.skip();"),
        ("{ skip }", "if (slow) skip();"),
        ("ctx", "if (slow) { ctx.skip(); }"),
    ] {
        let source = format!("it('t', ({parameters}) => {{ {body} {CHECK} }});");
        assert_eq!(credited(&source), (1, 0), "{source}");
    }
}

#[test]
fn a_name_that_is_not_the_running_tests_skip_keeps_the_assertion() {
    for source in [
        format!("it('t', ({{ skip }}) => {{ {CHECK} }});"),
        format!("it('t', ({{ task }}) => {{ task(); {CHECK} }});"),
        format!("const skip = () => 1;\nit('t', () => {{ skip(); {CHECK} }});"),
        format!("it('t', ({{ skip }}) => {{ each((skip) => {{ skip(); }}); {CHECK} }});"),
        format!("it('t', function () {{ this.timeout(5); {CHECK} }});"),
        format!("it('t', function () {{ const o = {{ go() {{ this.skip(); }} }}; {CHECK} }});"),
        format!("it('t', () => {{ this.skip(); {CHECK} }});"),
    ] {
        assert_eq!(credited(&source), (1, 1), "{source}");
    }
}

#[test]
fn a_runner_skip_in_the_body_keeps_reach_without_credit() {
    for source in [
        format!("it('t', function () {{ this.skip(); {CHECK} }});"),
        format!("it('t', function () {{ if (slow) {{ this.skip(); }} {CHECK} }});"),
        format!("it('t', function () {{ run(() => {{ this.skip(); }}); {CHECK} }});"),
        format!("function body() {{ this.skip(); {CHECK} }}\nit('t', body);"),
        format!("function body(t) {{ t.skip(); {CHECK} }}\nit('t', body);"),
        format!("it('t', ({{ skip }}) => {{ {CHECK} skip(); }});"),
        format!("test('t', () => {{ test.skip(); {CHECK} }});"),
        format!("test('t', () => {{ test.fixme(slow, 'later'); {CHECK} }});"),
    ] {
        assert_eq!(credited(&source), (1, 0), "{source}");
    }
}

#[test]
fn a_skipping_setup_hook_takes_the_credit_of_its_suite_only() {
    let inside = format!("it('t', () => {{ {CHECK} }});");
    for hook in [
        "beforeEach((ctx) => { ctx.skip(); });",
        "beforeEach(({ skip }) => skip());",
        "beforeAll(function () { this.skip(); });",
        "before(function () { if (slow) { this.skip(); } });",
        "test.beforeEach((ctx) => { ctx.skip(); });",
        "beforeEach(skipAll);\nfunction skipAll(ctx) { ctx.skip(); }",
        "const skipAll = (ctx) => ctx.skip();\nbeforeEach(skipAll);",
        "function skipAll() { this.skip(); }\nbefore(skipAll);",
        "afterEach((ctx) => { ctx.skip(); });",
    ] {
        for source in [
            format!("{hook}\n{inside}"),
            format!("{inside}\n{hook}"),
            format!("describe('s', () => {{ {hook} describe('n', () => {{ {inside} }}); }});"),
        ] {
            assert_eq!(credited(&source), (1, 0), "{source}");
        }
        let sibling = format!("describe('s', () => {{ {hook} }});\n{inside}");
        assert_eq!(credited(&sibling), (1, 1), "{sibling}");
    }
    for hook in [
        "beforeEach((ctx) => { ctx.x = 1; });",
        "afterEach(function () { this.skip(); });",
        "afterAll((ctx) => { ctx.skip(); });",
        "const router = make();\nrouter.before((req) => req.skip());",
        "function setup(run) { run({ skip() {} }); }\nsetup((job) => job.skip());",
        "import { before } from './router';\nbefore((req) => req.skip());",
        "beforeEach(prepare);\nfunction prepare(ctx) { ctx.x = 1; }",
    ] {
        let source = format!("{hook}\n{inside}");
        assert_eq!(credited(&source), (1, 1), "{source}");
    }
}

#[test]
fn a_table_that_may_hold_no_row_supplies_no_oracle() {
    let row = format!("('t %s', (x) => {{ {CHECK} }});");
    for source in [
        format!("const rows: string[] = [];\nit.each(rows){row}"),
        format!("const rows = [] as string[];\nit.each(rows){row}"),
        format!("const rows = ['a'].filter((x) => x === 'b');\nit.each(rows){row}"),
        format!("it.each(['a'].filter((x) => x === 'b')){row}"),
        format!("const none: string[] = [];\nit.each([...none]){row}"),
        format!("const none: string[] = [];\nit.each(none.map((x) => x)){row}"),
        format!("it.each(Object.entries({{}})){row}"),
        format!("const rows = [];\nit.each(\n  rows,\n){row}"),
        format!("const rows = [] as T;\nit.each(rows as T){row}"),
        format!("const rows = [];\nit.each(rows!){row}"),
        format!("const rows = [];\nit.each(rows.sort()){row}"),
        format!("const table = {{}};\nit.each(Object.entries(table)){row}"),
        format!("describe('s', () => {{ const rows = []; it.each(rows){row} }});"),
        format!(
            "const rows = [];\ndescribe.each(rows)('s', () => {{ it('t', () => {{ {CHECK} }}); }});"
        ),
    ] {
        assert_eq!(credited(&source), (1, 0), "{source}");
    }
    for source in [
        format!("const rows = ['a', 'b'];\nit.each(rows){row}"),
        format!("const rows = ['a'].map((x) => x);\nit.each(rows){row}"),
        format!("const rows: string[] = [];\nrows.push('a');\nit.each(rows){row}"),
        format!("let rows: string[] = [];\nrows = load();\nit.each(rows){row}"),
        format!("const none = [];\nconst rows = [...none];\nrows.push('a');\nit.each(rows){row}"),
        format!(
            "const none = [];\nconst rows = none.map(up);\nrows.push('a');\nit.each(rows){row}"
        ),
        format!("let rows = all.filter(small);\nrows = load();\nit.each(rows){row}"),
        format!("const none = [];\nit.each(['a', ...none]){row}"),
        format!("const rows = load();\nit.each(rows){row}"),
        format!(
            "const rows = [];\ndescribe('s', () => {{ const rows = ['a']; it.each(rows){row} }});"
        ),
    ] {
        assert_eq!(credited(&source), (1, 1), "{source}");
    }
}

#[test]
fn describe_with_conditional_skip_option_guards_inner_tests() {
    let source = r#"import { medal } from "../src/rank";
describe("suite", { skip: process.platform === "win32" }, () => {
  it("awards", () => {
    expect(medal(50)).toBe("bronze");
  });
});
"#;
    let tests = extract_tests(Path::new("test/rank.test.ts"), source);
    assert_eq!(tests.len(), 1, "{tests:?}");
    assert!(
        tests[0].assertions.is_empty(),
        "suite skip option guards inner tests: {tests:?}"
    );
    assert!(
        tests[0].conditional_registration.is_some(),
        "{tests:?}"
    );
}

#[test]
fn identifier_and_shorthand_skip_options_stay_indexed_without_credit() {
    for source in [
        "const isWin = false;\ntest('q', { skip: isWin }, () => { expect(1).toBe(1); });\n",
        "const skip = true;\ntest('q', { skip }, () => { expect(1).toBe(1); });\n",
    ] {
        let tests = extract_tests(Path::new("test/q.test.ts"), source);
        assert_eq!(tests.len(), 1, "{source}: {tests:?}");
        assert!(
            tests[0].assertions.is_empty(),
            "{source}: {tests:?}"
        );
        assert!(
            tests[0].conditional_registration.is_some(),
            "{source}: {tests:?}"
        );
    }
}

#[test]
fn node_test_conditional_option_skip_stays_indexed_without_credit() {
    let source = r#"const { test } = require('node:test');
const { f } = require('../lib/v');
test('default status', { skip: process.platform === 'win32' }, t => {
  t.assert.strictEqual(f(), 400);
});
"#;
    let tests = extract_tests(Path::new("test/v.test.js"), source);
    assert_eq!(tests.len(), 1, "{tests:?}");
    assert!(tests[0].assertions.is_empty(), "{tests:?}");
    assert!(
        tests[0].conditional_registration.is_some(),
        "{tests:?}"
    );
    assert!(
        detect_partial_test_extraction(Path::new("test/v.test.js"), source, &tests).is_none(),
        "conditional option skip is indexed, not a partial gap"
    );
}

#[test]
fn commonjs_node_test_conditional_skip_withholds_credit() {
    let source = r#"const { test } = require('node:test');
const { f } = require('../lib/v');
test('default status', t => {
  if (process.platform === 'win32') {
    t.skip('windows');
    return;
  }
  t.assert.strictEqual(f(), 400);
});
"#;
    let cached = super::super::extraction_cache::test_extraction_cached_disclosing(
        Path::new("test/v.test.js"),
        source,
    );
    let tests = &cached.0.0;
    assert_eq!(tests.len(), 1, "{tests:?}");
    assert!(
        tests[0].assertions.is_empty(),
        "conditional body skip clears assertions: {tests:?}"
    );
    assert!(
        tests[0].conditional_registration.is_some(),
        "{tests:?}"
    );
}

#[test]
fn node_test_conditional_body_skip_withholds_credit_but_stays_indexed() {
    for source in [
        concat!(
            "const { test } = require('node:test');\n",
            "test('default status', t => {\n",
            "  if (process.platform === 'win32') {\n",
            "    t.skip('windows');\n",
            "    return;\n",
            "  }\n",
            "  t.assert.strictEqual(f(), 400);\n",
            "});\n",
        ),
        concat!(
            "import { test, expect } from 'vitest';\n",
            "test('default status', t => {\n",
            "  if (process.platform === 'win32') t.skip();\n",
            "  expect(f()).toBe(400);\n",
            "});\n",
        ),
    ] {
        assert_eq!(credited(source), (1, 0), "{source}");
    }
}
