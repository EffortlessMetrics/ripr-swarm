#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
//! Focused extraction tests for active Jest/Vitest declaration forms.

use super::*;

#[test]
fn awaited_roots_retain_call_identity_and_complete_extraction() {
    let source = "import assert from 'node:assert/strict';\nimport { test, describe } from 'node:test';\nawait describe('suite', async () => {\n  await test('id', () => { assert.strictEqual(nanoid().length, 21); });\n});\n";
    let file = Path::new("test/nanoid.test.js");
    let tests = extract_tests(file, source);
    assert_eq!(tests.len(), 1);
    assert_eq!(tests[0].name, "suite id");
    assert_eq!(tests[0].line, 4);
    assert!(tests[0].body_text.starts_with("test('id'"));
    assert_eq!(tests[0].assertions.len(), 1);
    assert!(detect_partial_test_extraction(file, source, &tests).is_none());
}

#[test]
fn awaited_unwalked_root_keeps_the_partial_extraction_disclosure() {
    let source = "import { test } from 'node:test';\nasync function register() {\n  await test('id', () => { expect(nanoid().length).toBe(21); });\n}\n";
    let file = Path::new("test/nanoid.test.js");
    let tests = extract_tests(file, source);
    assert!(tests.is_empty());
    let gap = detect_partial_test_extraction(file, source, &tests);
    assert!(
        gap.is_some(),
        "unsupported helper registration must be disclosed"
    );
    assert_eq!(gap.map(|gap| gap.sample_line), Some(3));
}

#[test]
fn a_parameter_named_like_the_runner_is_not_a_dropped_registration() {
    let file = Path::new("test/helpers/with-performance.test.ts");
    for (params, call) in [
        ("{ test }", "await test();"),
        ("test", "test('id', () => { expect(1).toBe(1); });"),
        ("[test]", "await test('id', () => { expect(1).toBe(1); });"),
        ("...test", "await test('id', () => { expect(1).toBe(1); });"),
        ("...[test]", "test('id', () => { expect(1).toBe(1); });"),
    ] {
        let shadowed = format!(
            "import {{ test }} from 'node:test';\nasync function run({params}) {{\n  {call}\n}}\n"
        );
        let tests = extract_tests(file, &shadowed);
        assert!(
            detect_partial_test_extraction(file, &shadowed, &tests).is_none(),
            "a call through a parameter registers nothing: {shadowed}"
        );
        // Same body without the parameter is the dropped registration the
        // disclosure exists for, so the exemption is the binding, not the shape.
        let unshadowed =
            format!("import {{ test }} from 'node:test';\nasync function run() {{\n  {call}\n}}\n");
        let tests = extract_tests(file, &unshadowed);
        assert!(
            detect_partial_test_extraction(file, &unshadowed, &tests).is_some(),
            "an unshadowed registration in a helper must stay disclosed: {unshadowed}"
        );
    }
}

#[test]
fn callback_parameters_shadow_the_runner_and_inner_rebinds_do_not() {
    let file = Path::new("test/helpers/register.test.ts");
    let head = "import { test, test as runner } from 'node:test';\n";
    // A callback parameter is not the runner.
    let callback = format!("{head}register((test) => {{ test('case', () => {{}}); }});\n");
    let tests = extract_tests(file, &callback);
    assert!(detect_partial_test_extraction(file, &callback, &tests).is_none());
    // An inner declaration that rebinds the name can be the runner again, so
    // the unindexed registration stays disclosed.
    for rebound in [
        "const test = runner;",
        "function test() {}",
        "class test {}",
    ] {
        let source = format!(
            "{head}function build(test) {{ {{ {rebound} test('actual', () => {{}}); }} }}\n"
        );
        let tests = extract_tests(file, &source);
        assert!(
            detect_partial_test_extraction(file, &source, &tests).is_some(),
            "{source}"
        );
    }
}

/// #10987: a renamed require()-namespace pick the imports layer admits
/// (`const { test: t } = runner`) indexes exactly like the member and
/// unrenamed forms it is admitted beside, and so does a renamed runner
/// import (`import { test as t }`). Entity identity, not token coincidence:
/// the alias is the same registration target as the direct spelling.
#[test]
fn a_renamed_registration_alias_indexes_like_the_direct_forms() {
    let file = Path::new("test/pick.test.ts");
    let head = "import { inc } from '../src/calc.js';\nconst assert = require('node:assert');\nconst runner = require('node:test');\n";
    let callback = "() => { assert.strictEqual(inc(1), 2); }";
    let member =
        format!("{head}const test = runner.test;\ntest('member pick pins inc', {callback});\n");
    let unrenamed =
        format!("{head}const {{ test }} = runner;\ntest('unrenamed pick pins inc', {callback});\n");
    let renamed =
        format!("{head}const {{ test: t }} = runner;\nt('renamed pick pins inc', {callback});\n");
    let renamed_only = format!(
        "{head}const {{ test: t }} = runner;\nt.only('renamed only pins inc', {callback});\n"
    );
    let renamed_import = format!(
        "import {{ test as t }} from 'node:test';\nimport {{ inc }} from '../src/calc.js';\nconst assert = require('node:assert');\nt('renamed import pins inc', {callback});\n"
    );
    for (label, source) in [
        ("member pick", &member),
        ("unrenamed pick", &unrenamed),
        ("renamed pick", &renamed),
        ("renamed only", &renamed_only),
        ("renamed import", &renamed_import),
    ] {
        let tests = extract_tests(file, source);
        assert_eq!(
            tests.len(),
            1,
            "{label} must register exactly one test: {source}"
        );
        assert_eq!(
            tests[0].assertions.len(),
            1,
            "{label} must keep its assertion: {source}"
        );
        assert!(
            detect_partial_test_extraction(file, source, &tests).is_none(),
            "{label} must not be disclosed as unextracted: {source}"
        );
    }
}

/// #10987: a renamed `describe` pick walks its suite, so a renamed test pick
/// inside it keeps its qualified name instead of vanishing with the suite.
#[test]
fn a_renamed_describe_pick_walks_its_suite() {
    let file = Path::new("test/pick.test.ts");
    let head = "import { inc } from '../src/calc.js';\nconst assert = require('node:assert');\nconst runner = require('node:test');\n";
    let source = format!(
        "{head}const {{ describe: d, test: t }} = runner;\nd('renamed suite', () => {{\n  t('pins inc', () => {{ assert.strictEqual(inc(1), 2); }});\n}});\n"
    );
    let tests = extract_tests(file, &source);
    assert_eq!(tests.len(), 1, "{source}");
    assert_eq!(tests[0].name, "renamed suite pins inc", "{source}");
    assert_eq!(tests[0].assertions.len(), 1, "{source}");
    assert!(detect_partial_test_extraction(file, &source, &tests).is_none());
}

/// #10987 controls: an alias credits only the registration target it names.
/// `test` picked off node:assert and an alias of a non-runner member are no
/// runner registrations, however they are spelled, and a local rebinding of
/// the renamed spelling shadows the import entirely.
#[test]
fn a_renamed_alias_credits_only_the_registration_target_it_names() {
    let file = Path::new("test/pick.test.ts");
    let head = "import { inc } from '../src/calc.js';\nconst assert = require('node:assert');\nconst other = require('node:assert');\n";
    let callback = "() => { assert.strictEqual(inc(1), 2); }";
    for (label, pick, local) in [
        (
            "node:assert's `test` member under a renamed pick",
            "const { test: t } = other;",
            "t",
        ),
        (
            "a non-runner member alias",
            "const { deepEqual: eq } = other;",
            "eq",
        ),
    ] {
        let source = format!("{head}{pick}\n{local}('ties nothing', {callback});\n");
        let tests = extract_tests(file, &source);
        assert!(tests.is_empty(), "{label} must register nothing: {source}");
    }
    let shadowed = format!(
        "import {{ test as t }} from 'node:test';\nimport {{ inc }} from '../src/calc.js';\nconst assert = require('node:assert');\ndescribe('suite', () => {{\n  const t = (name, run) => run();\n  t('ties nothing', {callback});\n}});\n"
    );
    let tests = extract_tests(file, &shadowed);
    assert!(
        tests.is_empty(),
        "a describe-body rebinding of the renamed spelling is not the runner: {shadowed}"
    );
}

/// #10987 review: the literal spellings refuse inactive modifiers
/// (`t.skip(...)`, `t.todo(...)`) and empty `.each` tables before a callback
/// can donate assertions, and an aliased `.each` would lose the table-row
/// fences. An alias must not read as a registration those spellings refuse:
/// it registers only bare or through an active modifier (`t(...)`,
/// `t.only(...)`).
#[test]
fn a_renamed_alias_owes_the_inactive_and_each_fences() {
    let file = Path::new("test/pick.test.ts");
    let head = "import { inc } from '../src/calc.js';\nconst assert = require('node:assert');\nconst runner = require('node:test');\n";
    let callback = "() => { assert.strictEqual(inc(1), 2); }";
    for (label, registration) in [
        ("inactive modifier", format!("const {{ test: t }} = runner;\nt.skip('ties nothing', {callback});\n")),
        ("todo modifier", format!("const {{ test: t }} = runner;\nt.todo('ties nothing', {callback});\n")),
        ("empty aliased table", format!("const {{ test: t }} = runner;\nt.each([])('ties nothing', {callback});\n")),
        (
            "aliased each table",
            "const { test: t } = runner;\nt.each([[1, 'gold']])('ties nothing', (n, tier) => { assert.strictEqual(inc(n), 2 + tier.length); });\n"
                .to_string(),
        ),
    ] {
        let source = format!("{head}{registration}");
        let tests = extract_tests(file, &source);
        assert!(
            tests.is_empty(),
            "{label} must register nothing through an alias: {source}"
        );
    }
}

#[test]
fn awaited_mismatched_runner_kinds_keep_partial_extraction_disclosure() {
    let file = Path::new("test/nanoid.test.js");
    for source in [
        "import assert from 'node:assert/strict';\nimport { describe as test, it } from 'node:test';\nawait test('ids', () => { it('id', () => { assert.strictEqual(nanoid().length, 21); }); });\n",
        "import assert from 'node:assert/strict';\nimport { test as describe } from 'node:test';\nawait describe('id', () => { assert.strictEqual(nanoid().length, 21); });\n",
    ] {
        let tests = extract_tests(file, source);
        assert!(tests.is_empty(), "{source}: {tests:?}");
        let gap = detect_partial_test_extraction(file, source, &tests);
        assert!(
            gap.is_some_and(
                |gap| gap.sample_line == 3 && gap.shape == "runner registration kind mismatch"
            ),
            "{source}"
        );
    }
}

#[test]
fn awaited_default_runner_named_like_a_suite_is_indexed_without_a_gap() {
    // #16436 review: a node:test default bound as `suite` is its `test`
    // function, so the awaited call is indexed and is not a kind mismatch.
    let file = Path::new("test/nanoid.test.js");
    let source = "import assert from 'node:assert/strict';\nimport suite from 'node:test';\nawait suite('id', () => { assert.strictEqual(nanoid().length, 21); });\n";
    let tests = extract_tests(file, source);
    assert_eq!(tests.len(), 1, "{tests:?}");
    assert_eq!(tests[0].local_name, "id");
    assert!(detect_partial_test_extraction(file, source, &tests).is_none());
}

#[test]
fn node_expected_failure_options_cannot_supply_ordinary_test_evidence() {
    let imports =
        "import assert from 'node:assert/strict'; import { test, suite } from 'node:test';\n";
    for value in [
        "true",
        "\"known defect\"",
        "/ERR_ASSERTION/",
        "{ code: 'ERR_ASSERTION' }",
        "(error) => true",
        "{ label: 'defect', match: /failed/ }",
        "configuredMatcher",
    ] {
        let callback = "() => { assert.strictEqual(isAdult(18), true); }";
        for source in [
            format!("test('qualified', {{ expectFailure: {value} }}, {callback});"),
            format!("test({{ expectFailure: {value} }}, {callback});"),
            format!("test('qualified', {callback}, {{ expectFailure: {value} }});"),
            format!(
                "suite('qualified', {{ expectFailure: {value} }}, () => {{ test('child', {callback}); }});"
            ),
        ] {
            let source = format!("{imports}{source}");
            let file = Path::new("tests/qualified.test.ts");
            let tests = extract_tests(file, &source);
            assert!(tests.is_empty(), "{source}: {tests:?}");
        }
    }
    for value in ["false", "undefined"] {
        let source = format!(
            "{imports}test('ordinary', {{ expectFailure: {value} }}, () => {{ assert.strictEqual(isAdult(18), true); }});"
        );
        let tests = extract_tests(Path::new("tests/ordinary.test.ts"), &source);
        assert_eq!(tests.len(), 1, "{source}: {tests:?}");
        assert_eq!(tests[0].assertions.len(), 1);
    }
}

#[test]
fn shadowed_undefined_cannot_disable_test_qualification_options() {
    let imports =
        "import assert from 'node:assert/strict'; import { test, suite } from 'node:test';\n";
    let callback = "() => { assert.strictEqual(isAdult(18), true); }";
    for key in ["skip", "todo", "fails", "expectFailure"] {
        let registration = format!("test('qualified', {{ {key}: undefined }}, {callback});");
        for source in [
            format!("const undefined = true; {registration}"),
            format!("const {{ flag: undefined }} = config; {registration}"),
            format!("import {{ flag as undefined }} from './config'; {registration}"),
            format!("export const undefined = true; {registration}"),
            format!("export default function undefined() {{ return true; }} {registration}"),
            format!("export default class undefined {{ }} {registration}"),
            format!("suite('outer', () => {{ const undefined = true; {registration} }});"),
            format!("suite.each([true])('outer', (undefined) => {{ {registration} }});"),
            format!("for (const undefined of [true]) {{ {registration} }}"),
            format!("[true].forEach((undefined) => {{ {registration} }});"),
            format!("[true].forEach((...[undefined]) => {{ {registration} }});"),
            format!(
                "[true].forEach(function undefined(flag) {{ if (flag !== true) return true; {registration} }});"
            ),
            format!(
                "const undefined = true; suite('qualified', {{ {key}: undefined }}, () => {{ test('child', {callback}); }});"
            ),
            // `var` hoists out of its block, so it still shadows.
            format!("{{ var undefined = true; }} {registration}"),
            format!("if (flag) {{ var undefined = true; }} {registration}"),
            format!("for (;;) {{ var undefined = true; }} {registration}"),
            format!("for (const x of [true]) {{ var undefined = true; }} {registration}"),
            format!("for (const x in {{ a: true }}) {{ var undefined = true; }} {registration}"),
            format!("while (flag) {{ var undefined = true; }} {registration}"),
            format!("do {{ var undefined = true; }} while (flag); {registration}"),
            format!("label: {{ var undefined = true; }} {registration}"),
            format!("try {{ var undefined = true; }} catch (e) {{}} {registration}"),
            format!("try {{}} catch (e) {{ var undefined = true; }} {registration}"),
            format!("try {{}} finally {{ var undefined = true; }} {registration}"),
            format!("switch (flag) {{ case 1: var undefined = true; }} {registration}"),
            format!("for (var undefined = true; ;) {{}} {registration}"),
        ] {
            let source = format!("{imports}{source}");
            let tests = extract_tests(Path::new("tests/shadowed.test.ts"), &source);
            assert!(tests.is_empty(), "{source}: {tests:?}");
        }
    }
    let script_head =
        "const assert = require('node:assert/strict'); const { test } = require('node:test');\n";
    for key in ["skip", "todo", "fails", "expectFailure"] {
        let registration = format!("test('qualified', {{ {key}: undefined }}, {callback});");
        let source = format!("{script_head}{{ function undefined() {{}} }} {registration}");
        let tests = extract_tests(Path::new("tests/shadowed.test.cjs"), &source);
        assert!(tests.is_empty(), "{source}: {tests:?}");
    }
    for source in [
        format!("function unrelated(undefined) {{ return undefined; }} test('ordinary', {{ expectFailure: undefined }}, {callback});"),
        format!("export {{ flag as undefined }} from './config'; test('ordinary', {{ expectFailure: undefined }}, {callback});"),
        format!("import type {{ Flag as undefined }} from './config'; test('ordinary', {{ expectFailure: undefined }}, {callback});"),
        format!("import {{ type Flag as undefined }} from './config'; test('ordinary', {{ expectFailure: undefined }}, {callback});"),
        "test('ordinary', { expectFailure: undefined }, (undefined) => { assert.strictEqual(isAdult(18), true); });".to_string(),
        "test('ordinary', { expectFailure: undefined }, (...[undefined]) => { assert.strictEqual(isAdult(18), true); });".to_string(),
        "test('ordinary', { expectFailure: undefined }, function undefined() { assert.strictEqual(isAdult(18), true); });".to_string(),
        format!("const undefined = true; test('ordinary', {{ expectFailure: false }}, {callback});"),
        // Ambient `declare` forms are erased before the test runs.
        format!("declare const undefined: undefined; test('ordinary', {{ expectFailure: undefined }}, {callback});"),
        format!("declare function undefined(): void; test('ordinary', {{ expectFailure: undefined }}, {callback});"),
        format!("declare class undefined {{}} test('ordinary', {{ expectFailure: undefined }}, {callback});"),
        format!("export declare const undefined: undefined; test('ordinary', {{ expectFailure: undefined }}, {callback});"),
        format!("{{ function undefined() {{}} }} test('ordinary', {{ expectFailure: undefined }}, {callback});"),
        // Block-scoped bindings end with their block.
        format!("{{ let undefined = true; }} test('ordinary', {{ expectFailure: undefined }}, {callback});"),
        format!("if (flag) {{ const undefined = true; }} test('ordinary', {{ expectFailure: undefined }}, {callback});"),
        format!("try {{ run(); }} catch (undefined) {{ }} test('ordinary', {{ expectFailure: undefined }}, {callback});"),
        format!("for (let undefined of []) {{ }} test('ordinary', {{ expectFailure: undefined }}, {callback});"),
    ] {
        let source = format!("{imports}{source}");
        let tests = extract_tests(Path::new("tests/ordinary.test.ts"), &source);
        assert_eq!(tests.len(), 1, "{source}: {tests:?}");
        assert_eq!(tests[0].assertions.len(), 1);
    }
}

#[test]
fn extracts_active_test_modifiers_with_assertions() {
    let tests = extract_tests(
        Path::new("tests/pricing.test.ts"),
        r#"
test.only("focused", () => {
    expect(applyDiscount(100, 100)).toBe(90);
});
it.concurrent("parallel", () => {
    expect(add(1, 2)).toBe(3);
});
test.sequential("serial", () => {
    expect(normalize("x")).toBe("x");
});
"#,
    );

    assert_eq!(tests.len(), 3);
    assert_eq!(tests[0].local_name, "focused");
    assert_eq!(tests[1].local_name, "parallel");
    assert_eq!(tests[2].local_name, "serial");
    // #17986: the file holds a focused registration, so only the focused
    // tests keep their assertions.
    let kept: Vec<usize> = tests.iter().map(|test| test.assertions.len()).collect();
    assert_eq!(kept, vec![1, 0, 0]);
    assert!(
        tests
            .iter()
            .all(|test| test.assertions.is_empty() == test.conditional_registration.is_some())
    );
}

#[test]
fn recurses_active_describe_modifiers() {
    let tests = extract_tests(
        Path::new("tests/pricing.test.ts"),
        r#"
describe.only("focused suite", () => {
    test("focused case", () => {
        expect(applyDiscount(100, 100)).toBe(90);
    });
});
describe.concurrent("parallel suite", () => {
    it("parallel case", () => {
        expect(add(1, 2)).toBe(3);
    });
});
describe.sequential("serial suite", () => {
    test("serial case", () => {
        expect(normalize("x")).toBe("x");
    });
});
"#,
    );

    assert_eq!(tests.len(), 3);
    assert_eq!(tests[0].name, "focused suite focused case");
    assert_eq!(tests[1].name, "parallel suite parallel case");
    assert_eq!(tests[2].name, "serial suite serial case");
    assert!(tests.iter().all(|test| test.describe_names.len() == 1));
}

#[test]
fn recurses_playwright_describe_members_of_the_test_root() {
    let tests = extract_tests(
        Path::new("tests/pricing.spec.ts"),
        r#"
test.describe("plain suite", () => {
    test("plain case", () => {
        expect(applyDiscount(100, 100)).toBe(90);
    });
});
test.describe.serial("serial suite", () => {
    test("serial case", () => {
        expect(add(1, 2)).toBe(3);
    });
});
test.describe.parallel.only("focused suite", () => {
    test("focused case", () => {
        expect(normalize("x")).toBe("x");
    });
});
test.describe.skip("skipped suite", () => {
    test("skipped case", () => {
        expect(applyDiscount(100, 100)).toBe(90);
    });
});
test.describe.fixme("fixme suite", () => {
    test("fixme case", () => {
        expect(applyDiscount(100, 100)).toBe(90);
    });
});
test.describe.only.skip("active then disabled suite", () => {
    test("disabled case", () => {
        expect(applyDiscount(100, 100)).toBe(90);
    });
});
test.describe.configure({ mode: "serial" });
runner.describe("unknown root", () => {
    test("unknown case", () => {
        expect(applyDiscount(100, 100)).toBe(90);
    });
});
"#,
    );

    assert_eq!(tests.len(), 3);
    assert_eq!(tests[0].name, "plain suite plain case");
    assert_eq!(tests[1].name, "serial suite serial case");
    assert_eq!(tests[2].name, "focused suite focused case");
    assert!(tests.iter().all(|test| test.describe_names.len() == 1));
}

#[test]
fn recurses_bare_and_modified_parameterized_suites() {
    let tests = extract_tests(
        Path::new("tests/pricing.test.ts"),
        r#"
describe.each([[100], [150]])("amount %i", () => {
    test("discount", () => {
        expect(applyDiscount(100, 100)).toBe(90);
    });
});
describe.concurrent.each([[1], [2]])("parallel %i", () => {
    it.only("adds", () => {
        expect(add(1, 2)).toBe(3);
    });
});
"#,
    );

    assert_eq!(tests.len(), 2);
    assert_eq!(tests[0].name, "amount %i discount");
    assert_eq!(tests[0].describe_names, vec!["amount %i".to_string()]);
    assert_eq!(tests[1].name, "parallel %i adds");
    assert_eq!(tests[1].describe_names, vec!["parallel %i".to_string()]);
    // #17986: the file holds a focused registration, so only the focused
    // tests keep their assertions.
    let kept: Vec<usize> = tests.iter().map(|test| test.assertions.len()).collect();
    assert_eq!(kept, vec![0, 1]);
    assert!(
        tests
            .iter()
            .all(|test| test.assertions.is_empty() == test.conditional_registration.is_some())
    );
}

#[test]
fn recognizes_active_modifier_chains_before_each_in_either_order() {
    let tests = extract_tests(
        Path::new("tests/pricing.test.ts"),
        r#"
test.only.each([
    [100, 90],
    [150, 140],
])("discounts %#", (amount, expected) => {
    expect(applyDiscount(amount, 100)).toBe(expected);
});
it.concurrent.only.each([
    [1, 2, 3],
])("adds concurrently %#", (left, right, expected) => {
    expect(add(left, right)).toBe(expected);
});
test.only.sequential.each([
    ["x", "x"],
])("normalizes sequentially %#", (value, expected) => {
    expect(normalize(value)).toBe(expected);
});
"#,
    );

    assert_eq!(tests.len(), 3);
    assert_eq!(tests[0].local_name, "discounts %#");
    assert_eq!(tests[1].local_name, "adds concurrently %#");
    assert_eq!(tests[2].local_name, "normalizes sequentially %#");
    // An inline literal table reads one concrete assertion per row.
    assert_eq!(
        tests
            .iter()
            .map(|test| test.assertions.len())
            .collect::<Vec<_>>(),
        vec![2, 1, 1]
    );
}

#[test]
fn keeps_repeated_and_mixed_active_modifier_chains_discoverable() {
    let tests = extract_tests(
        Path::new("tests/pricing.test.ts"),
        r#"
test.only.only("repeated focus", () => {
    expect(applyDiscount(100, 100)).toBe(90);
});
test.concurrent.concurrent("repeated concurrent", () => {
    expect(add(1, 2)).toBe(3);
});
test.concurrent.sequential("mixed execution flags", () => {
    expect(add(2, 3)).toBe(5);
});
describe.sequential.concurrent("mixed suite flags", () => {
    test("nested active", () => {
        expect(normalize("x")).toBe("x");
    });
});
"#,
    );

    assert_eq!(tests.len(), 4);
    assert_eq!(tests[0].local_name, "repeated focus");
    assert_eq!(tests[1].local_name, "repeated concurrent");
    assert_eq!(tests[2].local_name, "mixed execution flags");
    assert_eq!(tests[3].name, "mixed suite flags nested active");
    // #17986: the file holds a focused registration, so only the focused
    // tests keep their assertions.
    let kept: Vec<usize> = tests.iter().map(|test| test.assertions.len()).collect();
    assert_eq!(kept, vec![1, 0, 0, 0]);
    assert!(
        tests
            .iter()
            .all(|test| test.assertions.is_empty() == test.conditional_registration.is_some())
    );
}

#[test]
fn keeps_disabled_conditional_expected_failure_and_unknown_declarations_uncredited() {
    let tests = extract_tests(
        Path::new("tests/pricing.test.ts"),
        r#"
test.skip("skipped", () => {
    expect(applyDiscount(100, 100)).toBe(90);
});
it.todo("todo");
describe.skip("disabled suite", () => {
    test("nested", () => {
        expect(applyDiscount(100, 100)).toBe(90);
    });
});
test.runIf(true)("conditional", () => {
    expect(applyDiscount(100, 100)).toBe(90);
});
test.skipIf(false)("conditional skip", () => {
    expect(applyDiscount(100, 100)).toBe(90);
});
test.fails("expected failure", () => {
    expect(applyDiscount(100, 100)).toBe(90);
});
runner.only("unknown root", () => {
    expect(applyDiscount(100, 100)).toBe(90);
});
test.retry("unknown modifier", () => {
    expect(applyDiscount(100, 100)).toBe(90);
});
test.only.skip("active then disabled", () => {
    expect(applyDiscount(100, 100)).toBe(90);
});
test.skip.only("disabled then active", () => {
    expect(applyDiscount(100, 100)).toBe(90);
});
describe.only.skip("active then disabled suite", () => {
    test("nested", () => {
        expect(applyDiscount(100, 100)).toBe(90);
    });
});
"#,
    );

    assert!(tests.is_empty());
}

#[test]
fn extracted_active_test_reaches_direct_owner_relation() {
    let tests = extract_tests(
        Path::new("tests/pricing.test.ts"),
        r#"
import { applyDiscount } from "../src/pricing";

test.only("discount boundary", () => {
    const result = applyDiscount(100, 100);
    expect(result).toBe(90);
});
"#,
    );
    assert_eq!(tests.len(), 1);

    let owner = TypeScriptOwner {
        name: "applyDiscount".to_string(),
        file: PathBuf::from("src/pricing.ts"),
        start_line: 1,
        end_line: 20,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        params: Vec::new(),
        exported_as_default: false,
        class_default_export: false,
        default_object_keys: Vec::new(),
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        rebound_export_slots: Vec::new(),
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        source_text: None,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    };
    let candidates = related_test_candidates(
        &owner,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );

    assert_eq!(candidates.len(), 1);
    assert_eq!(
        candidates[0].relation,
        TypeScriptRelationKind::DirectOwnerCall
    );
    assert_eq!(candidates[0].test.name, "discount boundary");
}

/// A mock call chained after another call (`jest.mock("a").mock("b")`) must
/// still record the owner-module registration: the chained callee's object
/// is descended into, so the owner-module mock guard keeps applying. A plain
/// member mock on an unrelated receiver is still not a runner mock call.
#[test]
fn collects_mock_chained_after_a_mock_call() {
    let tests = extract_tests(
        Path::new("tests/pricing.test.ts"),
        r#"
jest.mock("../src/pricing").mock("../src/other");
unrelated.mock("../src/pricing");

test("chained mock registration", () => {
    expect(applyDiscount(100, 100)).toBe(90);
});
"#,
    );
    assert_eq!(tests.len(), 1);
    assert!(
        tests[0]
            .mocks_in_file
            .iter()
            .any(|mock| mock.specifier() == "../src/pricing"),
        "a registration chained after jest.mock(...) must be collected, got {:?}",
        tests[0].mocks_in_file
    );
    assert_eq!(
        tests[0].mocks_in_file.len(),
        1,
        "the chained ../src/other argument and the unrelated receiver mock are not runner mock registrations, got {:?}",
        tests[0].mocks_in_file
    );
}

/// mocha BDD `context` / `specify` and the TDD / Vitest / `node:test` `suite`
/// register tests exactly like `describe` / `it` (#4548).
#[test]
fn recognizes_mocha_context_specify_and_suite_roots() {
    let tests = extract_tests(
        Path::new("test/pricing.spec.js"),
        r#"
describe("pricing", function () {
    context("with a coupon", function () {
        specify("applies the discount", function () {
            expect(applyDiscount(100, 100)).toBe(90);
        });
    });
});
suite("totals", function () {
    test("adds", function () {
        expect(add(1, 2)).toBe(3);
    });
    suite.only("focused", function () {
        specify.only("normalizes", function () {
            expect(normalize("x")).toBe("x");
        });
    });
});
"#,
    );

    let names: Vec<&str> = tests.iter().map(|test| test.name.as_str()).collect();
    assert_eq!(
        names,
        vec![
            "pricing with a coupon applies the discount",
            "totals adds",
            "totals focused normalizes",
        ]
    );
    // #17986: the file holds a focused registration, so only the focused
    // tests keep their assertions.
    let kept: Vec<usize> = tests.iter().map(|test| test.assertions.len()).collect();
    assert_eq!(kept, vec![0, 0, 1]);
    assert!(
        tests
            .iter()
            .all(|test| test.assertions.is_empty() == test.conditional_registration.is_some())
    );
}

/// `node:test` / Vitest options objects sit between the title and the
/// callback; the callback (and its receiver) is argument 2. A trailing
/// timeout after the callback keeps argument 1 as the body (#4548).
#[test]
fn reads_callback_after_options_object_and_before_timeout() {
    let source = r#"
describe("pricing", { concurrency: 1 }, () => {
    it("discounts", { timeout: 50 }, (t) => {
        t.is(applyDiscount(100, 100), 90);
    });
});
test("adds", () => {
    expect(add(1, 2)).toBe(3);
}, 5000);
"#;
    let tests = extract_tests(Path::new("test/pricing.test.mjs"), source);

    assert_eq!(tests.len(), 2, "{tests:?}");
    assert_eq!(tests[0].name, "pricing discounts");
    // The `t` receiver comes from the callback after the options object.
    assert_eq!(tests[0].assertions.len(), 1, "{:?}", tests[0].assertions);
    assert_eq!(tests[0].assertions[0].matcher, "is");
    assert_eq!(tests[1].name, "adds");
    assert_eq!(tests[1].assertions.len(), 1);
    assert!(
        detect_partial_test_extraction(Path::new("test/pricing.test.mjs"), source, &tests)
            .is_none(),
        "tests inside an options-object describe are extracted, not dropped"
    );
}

/// AVA's macro form puts a named macro between the title and the callback
/// (`test('x', withServer, async (t, server) => {})`, #10964); the callback
/// is argument 2 and its assertions are read. A macro-looking second argument
/// without a function third argument is not a callback shape and stays
/// argument 1 (here an identifier body, nothing to read).
#[test]
fn reads_callback_after_a_named_macro() {
    let source = r#"
import test from "ava";
test("adds", withServer, async (t, server) => {
    t.is(add(1, 2), 3);
});
test("subtracts", macros.withServer, async (t) => {
    t.is(subtract(3, 1), 2);
});
test("multiplies", runMultiply, 5000);
"#;
    let tests = extract_tests(Path::new("test/math.test.ts"), source);

    let names: Vec<&str> = tests.iter().map(|test| test.name.as_str()).collect();
    assert_eq!(names, vec!["adds", "subtracts", "multiplies"], "{tests:?}");
    assert_eq!(tests[0].assertions.len(), 1, "{:?}", tests[0].assertions);
    assert_eq!(tests[0].assertions[0].matcher, "is");
    assert_eq!(tests[1].assertions.len(), 1, "{:?}", tests[1].assertions);
    assert_eq!(tests[2].assertions.len(), 0, "{:?}", tests[2].assertions);
    assert!(
        detect_partial_test_extraction(Path::new("test/math.test.ts"), source, &tests).is_none(),
        "macro-form registrations are extracted, not dropped"
    );
}

/// Without AVA provenance a named second argument is not a macro: a
/// `node:test` options object held in a variable may carry `skip`, so its
/// callback is not credited as running (Devin review on #10966).
#[test]
fn a_named_options_object_is_not_read_as_an_ava_macro() {
    let source = r#"
import { test } from "node:test";
const options = { skip: true };
test("adds", options, (t) => {
    t.assert.strictEqual(add(1, 2), 3);
});
"#;
    let tests = extract_tests(Path::new("test/math.test.ts"), source);

    assert!(
        tests.iter().all(|test| test.assertions.is_empty()),
        "{tests:?}"
    );
}

/// A `describe` whose title is not a string literal still has its body
/// walked (#4548); it is named by the computed-title placeholder (#4593).
#[test]
fn walks_describe_with_non_literal_title() {
    let source = r#"
describe(Div.name, () => {
    it("renders", () => {
        expect(render(Div)).toBe("<div></div>");
    });
});
describe(`${label} suite`, () => {
    test("formats", () => {
        expect(format(1)).toBe("1");
    });
});
"#;
    let tests = extract_tests(Path::new("test/div.test.ts"), source);

    let names: Vec<&str> = tests.iter().map(|test| test.name.as_str()).collect();
    assert_eq!(
        names,
        vec![
            "<computed title, line 2> renders",
            "<computed title, line 7> formats"
        ]
    );
    assert_eq!(
        tests[0].describe_names,
        vec!["<computed title, line 2>".to_string()]
    );
    assert!(
        detect_partial_test_extraction(Path::new("test/div.test.ts"), source, &tests).is_none(),
        "tests inside a non-literal describe are extracted, not dropped"
    );
}

/// Negative: skipped mocha spellings stay uncredited and are not reported as
/// dropped registrations.
#[test]
fn keeps_skipped_mocha_and_suite_forms_uncredited() {
    let source = r#"
context.skip("skipped context", function () {
    specify("nested", function () {
        expect(applyDiscount(100, 100)).toBe(90);
    });
});
xcontext("x context", function () {
    it("nested", function () {
        expect(applyDiscount(100, 100)).toBe(90);
    });
});
specify.skip("skipped specify", function () {
    expect(applyDiscount(100, 100)).toBe(90);
});
xit("x it", function () {
    expect(applyDiscount(100, 100)).toBe(90);
});
suite.skip("skipped suite", function () {
    test("nested", function () {
        expect(applyDiscount(100, 100)).toBe(90);
    });
});
describe.skip("skipped with options", { timeout: 5 }, () => {
    it("nested", () => {
        expect(applyDiscount(100, 100)).toBe(90);
    });
});
"#;
    let tests = extract_tests(Path::new("test/pricing.spec.js"), source);

    assert!(tests.is_empty(), "{tests:?}");
}

/// Negative (#4638 review): a `node:test` / Vitest options object that skips,
/// marks todo, or inverts (`fails`) the registration registers no running
/// discriminator — exactly like `.skip` / `.todo` / `.fails`. Neither the
/// test nor a skipped describe's body is extracted, and a skipped
/// registration is not reported as a dropped test.
#[test]
fn options_object_skip_todo_fails_registrations_stay_uncredited() {
    let source = r#"
test("skipped", { skip: true }, () => {
    assert.strictEqual(isAdult(18), true);
});
it("todo", { todo: true }, () => {
    assert.strictEqual(isAdult(18), true);
});
it("skip reason", { skip: "flaky" }, (t) => {
    t.is(isAdult(18), true);
});
test("fails", { fails: true }, () => {
    expect(isAdult(18)).toBe(true);
});
test("spread options", { ...options }, () => {
    expect(isAdult(18)).toBe(true);
});
test("computed key", { [key]: true }, () => {
    expect(isAdult(18)).toBe(true);
});
test("shorthand", { skip }, () => {
    expect(isAdult(18)).toBe(true);
});
test("legacy trailing options", () => {
    expect(isAdult(18)).toBe(true);
}, { skip: true });
test({ skip: true }, () => {
    assert.strictEqual(isAdult(18), true);
});
test.each([[18]])("each skipped %i", { skip: true }, (age) => {
    expect(isAdult(age)).toBe(true);
});
describe("skipped suite", { skip: "flaky" }, () => {
    it("nested", () => {
        expect(isAdult(18)).toBe(true);
    });
});
"#;
    let file = Path::new("test/calc.test.js");
    let tests = extract_tests(file, source);

    assert!(tests.is_empty(), "{tests:?}");
    // The top-level skipped registrations are not "dropped" (a `.skip` call
    // is not reported either).
    let top_level_only = source
        .split("describe(\"skipped suite\"")
        .next()
        .unwrap_or_default();
    assert!(
        detect_partial_test_extraction(file, top_level_only, &[]).is_none(),
        "options-skipped registrations are not dropped registrations"
    );
    let dynamic = r#"
test("dynamic skip", { skip: process.env.CI }, () => {
    expect(isAdult(18)).toBe(true);
});
"#;
    let dynamic_tests = extract_tests(file, dynamic);
    assert_eq!(dynamic_tests.len(), 1, "{dynamic_tests:?}");
    assert!(
        dynamic_tests[0].assertions.is_empty(),
        "{dynamic_tests:?}"
    );
    assert!(
        dynamic_tests[0].conditional_registration.is_some(),
        "{dynamic_tests:?}"
    );
    assert!(
        detect_partial_test_extraction(file, dynamic, &dynamic_tests).is_none(),
        "a conditional options skip stays indexed"
    );
    // A describe skipped through its options object discloses exactly what
    // `describe.skip` discloses for the same body.
    let skipped_by_options = r#"
describe("skipped suite", { skip: true }, () => {
    it("nested", () => {
        expect(isAdult(18)).toBe(true);
    });
});
"#;
    let skipped_by_modifier = r#"
describe.skip("skipped suite", () => {
    it("nested", () => {
        expect(isAdult(18)).toBe(true);
    });
});
"#;
    assert_eq!(
        detect_partial_test_extraction(file, skipped_by_options, &[]).map(|gap| gap.shape),
        detect_partial_test_extraction(file, skipped_by_modifier, &[]).map(|gap| gap.shape),
    );
}

/// Positive control (#4638 review): options that leave the registration
/// running (`skip: false`, `todo: undefined`, `only`, `timeout`) keep it
/// extracted.
#[test]
fn options_object_with_inactive_skip_values_stays_extracted() {
    let source = r#"
describe("suite", { skip: false, concurrency: 1 }, () => {
    it("runs", { todo: undefined, timeout: 50 }, () => {
        expect(isAdult(18)).toBe(true);
    });
    test("focused", { only: true, fails: false }, () => {
        expect(isAdult(18)).toBe(true);
    });
});
"#;
    let file = Path::new("test/calc.test.js");
    let tests = extract_tests(file, source);

    let names: Vec<&str> = tests.iter().map(|test| test.name.as_str()).collect();
    assert_eq!(names, vec!["suite runs", "suite focused"]);
    assert!(detect_partial_test_extraction(file, source, &tests).is_none());
}

#[test]
fn report_snippet_collapses_complete_multiline_spans_before_bounding() {
    for newline in ["\n", "\r\n"] {
        let source = format!(
            "test({newline}{}'id',{newline}{}() => {{ work(); }}{newline});",
            " ".repeat(64),
            " ".repeat(64)
        );
        assert!(source.chars().count() > 80);
        assert_eq!(
            snippet_for_span(&source, 0, source.len()),
            "test( 'id', () => { work(); } );"
        );
    }
}

#[test]
fn report_snippet_keeps_selected_file_boundaries_and_refuses_invalid_spans() {
    for newline in ["\n", "\r\n"] {
        let source = format!("first();{newline}decoy();{newline}last();");
        assert_eq!(snippet_for_span(&source, 0, 8), "first();");
        assert_eq!(
            snippet_for_span(&source, source.len() - 7, source.len()),
            "last();"
        );
        assert_eq!(snippet_for_span(&source, source.len(), source.len()), "");
        assert_eq!(
            snippet_for_span(&source, source.len() + 1, source.len() + 1),
            ""
        );
        assert_eq!(snippet_for_span(&source, 8, 0), "");
    }
    assert_eq!(snippet_for_span("界", 1, 3), "");
}

#[test]
fn report_snippet_marks_only_display_overflow_and_counts_unicode_scalars() {
    for length in [77, 78, 79, 80] {
        let source = "界".repeat(length);
        assert_eq!(snippet_for_span(&source, 0, source.len()), source);
    }
    let source = "界".repeat(81);
    assert_eq!(
        snippet_for_span(&source, 0, source.len()),
        format!("{}...", "界".repeat(77))
    );
    let source = format!("first{}{}", " ".repeat(100), "界".repeat(90));
    assert_eq!(
        snippet_for_span(&source, 0, source.len()),
        format!("first {}...", "界".repeat(71))
    );
    // A long raw span that normalizes to exactly the bound is still complete.
    let source = format!(" {}{} ", "界".repeat(80), "\r\n".repeat(100));
    assert_eq!(snippet_for_span(&source, 0, source.len()), "界".repeat(80));
}

#[test]
fn report_snippet_partial_test_disclosure_preserves_file_line_and_closing_tokens()
-> Result<(), String> {
    let file = Path::new("test/selected.test.js");
    for newline in ["\n", "\r\n"] {
        let source = format!(
            "import {{ test }} from 'node:test';{newline}async function register() {{{newline}  await test({newline}{}'id',{newline}{}() => {{ expect(nanoid().length).toBe(21); }}{newline}  );{newline}}}{newline}",
            " ".repeat(64),
            " ".repeat(64)
        );
        let tests = extract_tests(file, &source);
        assert!(tests.is_empty(), "helper registrations must stay unindexed");
        let gap = detect_partial_test_extraction(file, &source, &tests)
            .ok_or_else(|| "expected a real partial-extraction gap".to_string())?;
        assert_eq!(gap.file, file);
        assert_eq!(gap.sample_line, 3);
        assert_eq!(
            gap.snippet,
            "test( 'id', () => { expect(nanoid().length).toBe(21); } )"
        );
        let limitation = test_extraction_partial_limitation(&gap);
        assert_eq!(limitation.sample_source, "test/selected.test.js:3");
        assert!(
            limitation
                .why_not_actionable
                .contains(&format!("`{}`", gap.snippet))
        );
        assert!(
            limitation
                .evidence_lines()
                .iter()
                .any(|line| line.contains(&gap.snippet))
        );
    }
    Ok(())
}

#[test]
fn report_snippet_partial_owner_disclosure_preserves_selected_source_identity() -> Result<(), String>
{
    let file = Path::new("src/selected.ts");
    for newline in ["\n", "\r\n"] {
        let source = format!(
            "class Decoy {{ ordinary() {{ return 0; }} }}{newline}class Selected {{{newline}  chosen = ({newline}{}value: number{newline}  ) => value + 1;{newline}}}{newline}",
            " ".repeat(100)
        );
        let gap = detect_owner_extraction_gap(file, &source, &[4], Path::new("."), None)
            .ok_or_else(|| "expected a real unsupported class-field owner".to_string())?;
        assert_eq!(gap.file, file);
        assert_eq!(gap.sample_line, 4);
        assert_eq!(gap.snippet, "chosen = ( value: number ) => value + 1;");
        let limitation = owner_extraction_partial_limitation(&gap);
        assert_eq!(limitation.sample_source, "src/selected.ts:4");
        assert!(
            limitation
                .why_not_actionable
                .contains(&format!("`{}`", gap.snippet))
        );
    }
    Ok(())
}

/// RIPR-SPEC-0249 / RIPR-SPEC-0250 (amended 2026-10-15): a test file's
/// identity helpers are the top-level, unexported one-parameter functions
/// whose body is exactly `return p;` (or an arrow `p => p`) and whose name
/// is used nowhere else but as a direct call. Each negative breaks one guard
/// of an otherwise accepted helper.
#[test]
fn identity_helpers_read_only_unrebound_top_level_identity_functions() {
    let pin = "test(\"t\", () => {\n  expect(wrap(make(1))).toBe(1);\n});\n";
    let helpers = |prelude: &str| {
        let source = format!("import {{ make }} from \"../src/make\";\n{prelude}\n{pin}");
        let tests = extract_tests(Path::new("tests/make.test.ts"), &source);
        assert_eq!(tests.len(), 1, "{prelude}");
        assert_eq!(tests[0].assertions.len(), 1, "{prelude}");
        tests[0].identity_helpers_in_file.clone()
    };
    for prelude in [
        "function wrap(err: Error): Error {\n  return err;\n}",
        "function wrap<T>(value: T): T {\n  return value;\n}",
        "function wrap(value?: number) {\n  return value;\n}",
        "const wrap = (value: number) => value;",
        "const wrap = value => value;",
        "const wrap = (value: number) => {\n  return value;\n};",
        // A second call and a comment naming the helper are still calls.
        "// wrap returns its argument\nfunction wrap(e) {\n  return e;\n}\nconst twice = wrap(wrap(2));",
    ] {
        assert_eq!(helpers(prelude), vec!["wrap".to_string()], "{prelude}");
    }
    for (guard, prelude) in [
        ("exported", "export function wrap(e) {\n  return e;\n}"),
        (
            "export clause",
            "function wrap(e) {\n  return e;\n}\nexport { wrap };",
        ),
        ("two parameters", "function wrap(e, f) {\n  return e;\n}"),
        ("no parameter", "function wrap() {\n  return undefined;\n}"),
        ("default", "function wrap(e = 1) {\n  return e;\n}"),
        ("rest", "function wrap(...e) {\n  return e;\n}"),
        ("trailing rest", "function wrap(e, ...r) {\n  return e;\n}"),
        ("destructured", "function wrap({ e }) {\n  return e;\n}"),
        (
            "this parameter",
            "function wrap(this: unknown, e: number) {\n  return e;\n}",
        ),
        ("member result", "function wrap(e) {\n  return e.cause;\n}"),
        (
            "other identifier",
            "function wrap(e) {\n  return cached;\n}",
        ),
        ("arrow other identifier", "const wrap = (e) => cached;"),
        ("other result", "function wrap(e) {\n  return make(2);\n}"),
        (
            "extra statement",
            "function wrap(e) {\n  e.seen = true;\n  return e;\n}",
        ),
        (
            "asserted result",
            "function wrap(e) {\n  return e as number;\n}",
        ),
        ("async", "async function wrap(e) {\n  return e;\n}"),
        ("generator", "function* wrap(e) {\n  return e;\n}"),
        (
            "directive",
            "function wrap(e) {\n  \"use strict\";\n  return e;\n}",
        ),
        ("arrow transform", "const wrap = (e) => e.cause;"),
        ("let arrow", "let wrap = (e) => e;"),
        ("async arrow", "const wrap = async (e) => e;"),
        (
            "two declarators",
            "const wrap = (e) => e, other = (e) => e;",
        ),
        (
            "reassigned",
            "function wrap(e) {\n  return e;\n}\nwrap = (e) => 0;",
        ),
        (
            "overloaded",
            "function wrap(e: number): number;\nfunction wrap(e) {\n  return e;\n}",
        ),
        (
            "shadowed",
            "function wrap(e) {\n  return e;\n}\ndescribe(\"d\", () => {\n  const wrap = (e) => 0;\n});",
        ),
        (
            "shadowing parameter",
            "function wrap(e) {\n  return e;\n}\nconst use = (wrap) => wrap(1);",
        ),
        (
            "nested declaration",
            "function wrap(e) {\n  return e;\n}\nfunction outer() {\n  function wrap(e) {\n    return 0;\n  }\n}",
        ),
        (
            "nested generator",
            "function wrap(e) {\n  return e;\n}\nfunction outer() {\n  function* wrap(e) {\n    return 0;\n  }\n}",
        ),
        (
            "member write",
            "function wrap(e) {\n  return e;\n}\nglobalThis.wrap = (e) => 0;",
        ),
        (
            "member call",
            "function wrap(e) {\n  return e;\n}\nglobalThis.wrap(1);",
        ),
        (
            "string key",
            "function wrap(e) {\n  return e;\n}\nglobalThis[\"wrap\"] = (e) => 0;",
        ),
        ("eval", "function wrap(e) {\n  return e;\n}\neval(\"x\");"),
        (
            "unicode escape",
            "function wrap(e) {\n  return e;\n}\nconst s = \"\\u0041\";",
        ),
        (
            "not top level",
            "{\n  function wrap(e) {\n    return e;\n  }\n}",
        ),
    ] {
        assert_eq!(helpers(prelude), Vec::<String>::new(), "{guard}");
    }
    // A sloppy-mode script can resolve `wrap` through a `with` object.
    let script = |inner: &str| {
        let source = format!("function wrap(e) {{\n  return e;\n}}\n{inner}\n{pin}");
        let tests = extract_tests(Path::new("tests/make.test.cjs"), &source);
        assert_eq!(tests.len(), 1, "{inner}");
        tests[0].identity_helpers_in_file.clone()
    };
    assert_eq!(script("const o = {};"), vec!["wrap".to_string()]);
    assert_eq!(script("const o = {};\nwith (o) {\n}"), Vec::<String>::new());
}

/// A skipped suite registers nothing and its callback never runs, so a
/// registration inside it is not a dropped one. The active-but-unwalked
/// registration beside it is still disclosed.
#[test]
fn skipped_describe_registrations_are_not_a_partial_extraction() {
    let file = Path::new("test/rank.test.ts");
    for header in [
        "describe.skip(\"medal\", () => {",
        "describe.only.skip(\"medal\", () => {",
        "describe(\"medal\", { skip: true }, () => {",
    ] {
        let source = format!(
            "import {{ medal }} from \"../src/rank\";\n{header}\n  it(\"awards bronze\", () => {{ expect(medal(50)).toBe(\"bronze\"); }});\n}});\n"
        );
        let tests = extract_tests(file, &source);
        assert!(tests.is_empty(), "{header}: {tests:?}");
        assert!(
            detect_partial_test_extraction(file, &source, &tests).is_none(),
            "{header}"
        );
    }
    // A skipped suite bound to a variable is not walked either.
    let source = "import { medal } from \"../src/rank\";\nconst suite = describe.skip(\"medal\", () => {\n  it(\"awards bronze\", () => { expect(medal(50)).toBe(\"bronze\"); });\n});\n";
    let tests = extract_tests(file, source);
    assert!(
        detect_partial_test_extraction(file, source, &tests).is_none(),
        "variable-initializer skipped suite"
    );
    // Controls: a dynamic skip, a spread, `fails` and `expectFailure` leave
    // the suite active, so its unindexed registration stays disclosed.
    for options in [
        "{ skip: process.platform === \"win32\" }",
        "{ skip: cond }",
        "{ ...opts }",
        "{ fails: true }",
        "{ expectFailure: true }",
        "{ skip: false }",
        "{ skip: true, ...opts }",
        "{ skip: true, [key]: false }",
        "{ todo: true }",
    ] {
        let source = format!(
            "import {{ medal }} from \"../src/rank\";\ndescribe(\"medal\", {options}, () => {{\n  for (let i = 0; i < n; i++) {{\n    it(\"awards\", () => {{ expect(medal(i)).toBe(\"bronze\"); }});\n  }}\n}});\n"
        );
        let tests = extract_tests(file, &source);
        assert!(
            detect_partial_test_extraction(file, &source, &tests).is_some(),
            "{options}"
        );
    }
    // Control: the same registration under an active describe-shaped
    // helper callback stays disclosed, and so does one under an active
    // `describe` that is unwalked because it sits in a helper function.
    for source in [
        "import { medal } from \"../src/rank\";\nfunction register() {\n  it(\"awards bronze\", () => { expect(medal(50)).toBe(\"bronze\"); });\n}\n",
        "import { medal } from \"../src/rank\";\ndescribe.skip(\"medal\", () => {});\nfunction register() {\n  it(\"awards bronze\", () => { expect(medal(50)).toBe(\"bronze\"); });\n}\n",
    ] {
        let tests = extract_tests(file, source);
        assert!(
            detect_partial_test_extraction(file, source, &tests).is_some(),
            "{source}"
        );
    }
}

/// The tests that keep an assertion, by name.
fn credited_names(tests: &[TypeScriptTest]) -> Vec<&str> {
    tests
        .iter()
        .filter(|test| !test.assertions.is_empty())
        .map(|test| test.local_name.as_str())
        .collect()
}

/// RIPR-SPEC-0243 rule 17 (#9497): a `node:test` callback that calls
/// `t.skip()` / `t.todo()` ends skipped or todo however its assertions would
/// have gone, so it registers no discriminator. Negative: the same body
/// without the call, a `skip` on another receiver, and a callback with no
/// context parameter keep their assertion.
#[test]
fn context_skip_and_todo_take_the_credit_but_other_receivers_do_not() {
    let source = r#"
import test from "node:test";
import assert from "node:assert/strict";
test("skips", (t) => {
    t.skip("not ready");
    assert.equal(price(150), 130);
});
test("todo", (ctx) => {
    ctx.todo();
    assert.equal(price(150), 130);
});
test("plain", (t) => {
    assert.equal(price(150), 130);
});
test("other receiver", (t) => {
    other.skip("not ready");
    assert.equal(price(150), 130);
});
test("longer name", (t) => {
    wt.skip();
    t.skipped();
    assert.equal(price(150), 130);
});
test("no context", () => {
    assert.equal(price(150), 130);
});
"#;
    let tests = extract_tests(Path::new("test/price.test.js"), source);
    let names = credited_names(&tests);
    assert_eq!(
        names,
        ["plain", "other receiver", "longer name", "no context"],
        "{tests:?}"
    );
}

#[test]
fn context_skip_in_a_comment_string_or_nested_subtest_keeps_the_credit() {
    let source = r#"
import test from "node:test";
import assert from "node:assert/strict";
test("comment", (t) => {
    // t.skip() when CI
    assert.equal(price(150), 130);
});
test("string", (t) => {
    const note = "t.todo()";
    assert.equal(price(150), 130);
});
test("parent", async (t) => {
    await t.test("sub", (t) => {
        t.skip();
    });
    assert.equal(price(150), 130);
});
test("real skip", (t) => {
    if (process.env.CI) {
        t.skip();
    }
    assert.equal(price(150), 130);
});
"#;
    let tests = extract_tests(Path::new("test/price.test.js"), source);
    let names = credited_names(&tests);
    assert_eq!(names, ["comment", "string", "parent"], "{tests:?}");
}

/// Rule 17 reads the call from the syntax tree (#21749): a literal member name
/// (`t["skip"]`) and an optional chain (`t?.skip()`) end the test like
/// `t.skip()`. A name known only at run time is not read.
#[test]
fn context_skip_through_literal_or_optional_access_takes_the_credit() {
    let source = r#"
import test from "node:test";
import assert from "node:assert/strict";
test("computed", (t) => {
    t["skip"]("x");
    assert.equal(price(150), 130);
});
test("optional", (t) => {
    t?.skip();
    assert.equal(price(150), 130);
});
test("dynamic", (t) => {
    t[method]("x");
    assert.equal(price(150), 130);
});
"#;
    let tests = extract_tests(Path::new("test/price.test.js"), source);
    let names = credited_names(&tests);
    assert_eq!(names, ["dynamic"], "{tests:?}");
}

#[test]
fn bare_parameter_callbacks_attribute_a_nested_subtest_skip_to_the_subtest() {
    let source = r#"
import test from "node:test";
import assert from "node:assert/strict";
test("async parent", async t => {
    await t.test("sub", t => {
        t.skip();
    });
    assert.equal(price(150), 130);
});
test("plain parent", t => {
    t.test("sub", async t => {
        t.todo();
    });
    assert.equal(price(150), 130);
});
test("own skip", async t => {
    t.skip();
    assert.equal(price(150), 130);
});
"#;
    let tests = extract_tests(Path::new("test/price.test.js"), source);
    let names = credited_names(&tests);
    assert_eq!(names, ["async parent", "plain parent"], "{tests:?}");
}

/// #10169: skipped suites are dormant because of the referenced runner
/// binding, including aliases; an identical spelling is insufficient.
#[test]
fn skipped_suite_bindings_follow_imports_and_immutable_aliases() {
    let file = Path::new("test/binding.test.ts");
    for (prelude, suite) in [
        ("", "describe.skip"),
        (
            "import { test } from '@playwright/test';",
            "test.describe.serial.skip",
        ),
        (
            "import { test } from '@playwright/test';",
            "test.describe.parallel.skip",
        ),
        ("import { describe as group } from 'mocha';", "group.skip"),
        (
            "import { describe as group } from 'vitest'; const d = group;",
            "d.skip",
        ),
        ("const d = describe; const alias = d;", "alias.only.skip"),
        ("const skip = describe.skip;", "skip"),
        ("import * as runner from 'mocha';", "runner.describe.skip"),
        (
            "import * as runner from 'vitest'; const { describe: d } = runner;",
            "d.skip",
        ),
        ("const { describe: d } = require('node:test');", "d.skip"),
        ("const d = describe; { const d = custom; }", "d.skip"),
        (
            "const d = describe; function shadow(d) { d = custom; }",
            "d.skip",
        ),
        (
            "const d = describe; { const describe = custom; describe.skip = run; }",
            "d.skip",
        ),
    ] {
        let source = format!("{prelude}\n{suite}('off', () => {{ it('nested', () => {{}}); }});");
        let parsed_allocator = Allocator::default();
        let parsed = Parser::new(&parsed_allocator, &source, source_type_for(file)).parse();
        assert!(parsed.errors.is_empty(), "{source}: {:?}", parsed.errors);
        let tests = extract_tests(file, &source);
        assert!(tests.is_empty(), "{source}: {tests:?}");
        assert!(
            detect_partial_test_extraction(file, &source, &tests).is_none(),
            "{source}"
        );
    }
}

#[test]
fn skipped_suite_bindings_keep_unrelated_and_shadowed_notices() {
    let file = Path::new("test/binding.test.ts");
    let nested = "it('nested', () => {});";
    for source in [
        format!(
            "const describe = {{ skip: (_n, fn) => fn() }}; describe.skip('runs', () => {{ {nested} }});"
        ),
        format!(
            "import {{ describe }} from './helper'; describe.skip('runs', () => {{ {nested} }});"
        ),
        format!(
            "import {{ describe }} from 'mocha'; function register(describe) {{ describe.skip('runs', () => {{ {nested} }}); }}"
        ),
        format!(
            "import {{ describe }} from 'mocha'; {{ const describe = custom; describe.skip('runs', () => {{ {nested} }}); }}"
        ),
        format!(
            "const d = describe; function register(d) {{ d.skip('runs', () => {{ {nested} }}); }}"
        ),
        format!(
            "try {{ run(); }} catch (describe) {{ describe.skip('runs', () => {{ {nested} }}); }}"
        ),
        format!(
            "for (const describe of helpers) {{ describe.skip('runs', () => {{ {nested} }}); }}"
        ),
        format!(
            "function register() {{ describe.skip('runs', () => {{ {nested} }}); var describe = custom; }}"
        ),
        format!(
            "const describe = custom; describe('runs', {{ skip: true }}, () => {{ {nested} }});"
        ),
        format!(
            "const describe = custom; const d = describe; d.skip('runs', () => {{ {nested} }});"
        ),
        format!("let d = describe; d = custom; d.skip('runs', () => {{ {nested} }});"),
        format!("const d = describe; d.skip = custom; d.skip('runs', () => {{ {nested} }});"),
        format!(
            "const d = describe; (d.skip as any) = custom; d.skip('runs', () => {{ {nested} }});"
        ),
        format!("const d = describe; [d.skip] = [custom]; d.skip('runs', () => {{ {nested} }});"),
        format!("function register(describe) {{ describe.skip('runs', () => {{ {nested} }}); }}"),
        format!("{{ const describe = custom; describe.skip('runs', () => {{ {nested} }}); }}"),
        format!("for (const describe of helpers) describe.skip('runs', () => {{ {nested} }});"),
        format!(
            "const group = {{ skip: (_n, fn) => fn() }}; namespace N {{ const group = describe; }} group.skip('runs', () => {{ {nested} }});"
        ),
        format!(
            "function shadow(describe) {{ globalThis.describe = custom; }} describe.skip('runs', () => {{ {nested} }});"
        ),
        format!(
            "import * as runner from 'mocha'; const globalThis = runner; globalThis.describe = custom; runner.describe.skip('runs', () => {{ {nested} }});"
        ),
        format!(
            "({{ describe }} = {{ describe: custom }}); describe.skip('runs', () => {{ {nested} }});"
        ),
        format!("({{ describe = custom }} = {{}}); describe.skip('runs', () => {{ {nested} }});"),
        format!("let d = describe; d.skip = custom; describe.skip('runs', () => {{ {nested} }});"),
        format!(
            "let d; d = describe; d.skip = custom; describe.skip('runs', () => {{ {nested} }});"
        ),
        format!(
            "Object.assign(describe, {{ skip: custom }}); describe.skip('runs', () => {{ {nested} }});"
        ),
        format!(
            "Object.defineProperty(describe, 'skip', {{ value: custom }}); describe.skip('runs', () => {{ {nested} }});"
        ),
        format!("customize(describe); describe.skip('runs', () => {{ {nested} }});"),
        format!("describe = custom; describe.skip('runs', () => {{ {nested} }});"),
    ] {
        let allocator = Allocator::default();
        let parsed = Parser::new(&allocator, &source, source_type_for(file)).parse();
        assert!(parsed.errors.is_empty(), "{source}: {:?}", parsed.errors);
        let tests = extract_tests(file, &source);
        assert!(tests.is_empty(), "{source}: {tests:?}");
        let gap = detect_partial_test_extraction(file, &source, &tests);
        assert!(
            gap.as_ref()
                .is_some_and(|gap| gap.snippet.starts_with("it('nested'")),
            "{source}: {gap:?}"
        );
    }
}

#[test]
fn skipped_suite_bindings_preserve_evaluated_argument_and_sibling_notices() {
    let file = Path::new("test/binding.test.ts");
    for source in [
        "const d = describe; d.skip('off', () => { it('dormant', () => {}); }); register(() => { it('live', () => {}); });",
        "describe.skip((() => { it('live', () => {}); return 'off'; })(), () => { it('dormant', () => {}); });",
    ] {
        let tests = extract_tests(file, source);
        assert!(tests.is_empty(), "{tests:?}");
        let gap = detect_partial_test_extraction(file, source, &tests);
        assert!(
            gap.as_ref()
                .is_some_and(|gap| gap.snippet.starts_with("it('live'")),
            "{source}: {gap:?}"
        );
    }
}

#[test]
fn skipped_suite_bindings_cover_alias_options_and_block_locals() {
    let file = Path::new("test/binding.test.ts");
    for source in [
        "const d = describe; d('off', { skip: true }, () => { it('dormant', () => {}); });",
        "{ const d = describe; d.skip('off', () => { it('dormant', () => {}); }); }",
    ] {
        let tests = extract_tests(file, source);
        assert!(tests.is_empty(), "{tests:?}");
        assert!(
            detect_partial_test_extraction(file, source, &tests).is_none(),
            "{source}"
        );
    }
}

#[test]
fn skipped_suite_bindings_isolate_mutation_provenance_and_dormant_values() {
    let file = Path::new("test/binding.test.ts");
    let mut diamond = String::from("let a0 = custom; ");
    for index in 1..=28 {
        diamond.push_str(&format!(
            "let a{index} = a{}; a{index} = a{}; ",
            index - 1,
            index - 1
        ));
    }
    diamond
        .push_str("a28.skip = custom; describe.skip('off', () => { it('dormant', () => {}); });");
    for source in [
        diamond.as_str(),
        "const d = {}; { const d = describe; } d.skip = custom; describe.skip('off', () => { it('dormant', () => {}); });",
        "const d = {}; function f() { var d = describe; } d.skip = custom; describe.skip('off', () => { it('dormant', () => {}); });",
        "describe.skip('off', flag ? () => { it('dormantA', () => {}); } : () => { it('dormantB', () => {}); });",
    ] {
        let tests = extract_tests(file, source);
        assert!(tests.is_empty(), "{tests:?}");
        assert!(
            detect_partial_test_extraction(file, source, &tests).is_none(),
            "{source}"
        );
    }
}

#[test]
fn skipped_suite_bindings_keep_deep_mutation_and_nested_evaluation_notices() {
    let file = Path::new("test/binding.test.ts");
    let mut deep = String::from("let a0 = describe; ");
    for index in 1..=34 {
        deep.push_str(&format!("let a{index} = a{}; ", index - 1));
    }
    deep.push_str("a34.skip = custom; describe.skip('off', () => { it('live', () => {}); });");
    for source in [
        deep.as_str(),
        "let d; [d = describe] = []; d.skip = custom; describe.skip('off', () => { it('live', () => {}); });",
        "let d; ({ value: d = describe } = {}); d.skip = custom; describe.skip('off', () => { it('live', () => {}); });",
        "describe.skip(new String((() => { it('live', () => {}); return 'off'; })()), () => { it('dormant', () => {}); });",
        "let title; describe.skip(title = (() => { it('live', () => {}); return 'off'; })(), () => { it('dormant', () => {}); });",
        "var d = describe; var d; d.skip = custom; describe.skip('off', () => { it('live', () => {}); });",
        "var d = describe; { var d; d.skip = custom; } describe.skip('off', () => { it('live', () => {}); });",
        "var d = describe; d.skip = custom; var d; describe.skip('off', () => { it('live', () => {}); });",
        "let d; (d as any) = describe; d.skip = custom; describe.skip('off', () => { it('live', () => {}); });",
        "let d; [d] = [describe]; d.skip = custom; describe.skip('off', () => { it('live', () => {}); });",
        "const box = {}; box.d = describe; box.d.skip = custom; describe.skip('off', () => { it('live', () => {}); });",
        "describe.skip((() => { it('live', () => {}); return () => 'off'; })()(), () => { it('dormant', () => {}); });",
        "Object.assign(...[describe, { skip: custom }]); describe.skip('off', () => { it('live', () => {}); });",
        "new Customizer(describe); describe.skip('off', () => { it('live', () => {}); });",
        "const g = globalThis; g.describe = custom; describe.skip('off', () => { it('live', () => {}); });",
        "describe.skip(String((() => { it('live', () => {}); return 'off'; })()), () => { it('dormant', () => {}); });",
        "describe.skip(`${(() => { it('live', () => {}); return 'off'; })()}`, () => { it('dormant', () => {}); });",
    ] {
        let tests = extract_tests(file, source);
        assert!(tests.is_empty(), "{tests:?}");
        let gap = detect_partial_test_extraction(file, source, &tests);
        assert!(
            gap.as_ref()
                .is_some_and(|gap| gap.snippet.starts_with("it('live'")),
            "{source}: {gap:?}"
        );
    }
}

#[test]
fn partial_extraction_disclosure_matches_every_extracted_start_in_a_large_file() {
    let file = Path::new("test/many.test.ts");
    let mut source = String::from("import { it, expect } from 'vitest';\n");
    for index in 0..5_000 {
        source.push_str(&format!(
            "it('t{index}', () => {{ expect(f{index}()).toBe({index}); }});\n"
        ));
    }
    let tests = extract_tests(file, &source);
    assert_eq!(tests.len(), 5_000);
    assert!(
        detect_partial_test_extraction(file, &source, &tests).is_none(),
        "every registration was extracted, so none may be reported as dropped"
    );

    source.push_str("function register() {\n  it('late', () => { expect(late()).toBe(1); });\n}\n");
    let tests = extract_tests(file, &source);
    assert_eq!(tests.len(), 5_000);
    let gap = detect_partial_test_extraction(file, &source, &tests);
    assert_eq!(
        gap.map(|gap| gap.sample_line),
        Some(5_000 + 3),
        "the one registration inside a helper must still be disclosed"
    );
}

#[test]
fn reassigned_hook_targets_withhold_setup_facts() {
    let source = |setup: &str| {
        format!(
            "import {{ expect }} from 'chai';\nimport {{ Cart }} from '../src/cart';\ndescribe('cart', () => {{\nlet cart = {{ total: () => 1 }};\n{setup}\nbeforeEach(() => {{ cart = new Cart(); }});\nit('total', () => {{ expect(cart.total()).to.equal(1); }});\n}});\n"
        )
    };
    for setup in [
        "beforeEach = () => {};",
        "globalThis.beforeEach = () => {};",
        "globalThis['beforeEach'] = () => {};",
        "globalThis[key] = () => {};",
        "([beforeEach] = [() => {}]);",
        "({ beforeEach } = { beforeEach: () => {} });",
        "(beforeEach as any) = () => {};",
        "beforeEach! = () => {};",
        "for (beforeEach of [() => {}]) {}",
        "beforeEach++;",
        r"before\u0045ach = () => {};",
    ] {
        let tests = extract_tests(Path::new("tests/cart.test.ts"), &source(setup));
        assert_eq!(tests.len(), 1, "{setup}: preserve the enabled test");
        assert!(tests[0].setup_hook_bodies.is_empty(), "{setup}");
        assert!(
            tests[0]
                .scope_bindings
                .iter()
                .all(|binding| binding.constructed_by.is_none()),
            "{setup}: {:?}",
            tests[0].scope_bindings
        );
    }
    for setup in [
        "",
        "// beforeEach = () => {};",
        r#"const note = "beforeEach = () => {};";"#,
        r"const pattern = /beforeEach =/;",
        "const other = {}; other.beforeEach = () => {};",
    ] {
        let tests = extract_tests(Path::new("tests/cart.test.ts"), &source(setup));
        assert_eq!(tests.len(), 1, "{setup}");
        assert_eq!(tests[0].setup_hook_bodies.len(), 1, "{setup}");
        assert!(
            tests[0].scope_bindings.iter().any(|binding| {
                binding.name == "cart" && binding.constructed_by.as_deref() == Some("Cart")
            }),
            "{setup}: {:?}",
            tests[0].scope_bindings
        );
    }
}

/// Call-mediated ambient-hook rebindings are outside the parsed-target model:
/// RIPR-SPEC-0243 scopes the hook-write fact to "parsed assignment, update,
/// destructuring and loop targets", so `Reflect.set`, `Object.defineProperty`
/// and `Object.assign` on a known global root record no write and a later
/// registration keeps its documented trust. This control pins that boundary so
/// modeling any of these spellings later flips a test consciously instead of
/// drifting (review thread on #10599; boundary is not a desired end state).
#[test]
fn call_mediated_hook_rebinding_keeps_documented_trust() {
    let source = |setup: &str| {
        format!(
            "import {{ expect }} from 'chai';\nimport {{ Cart }} from '../src/cart';\ndescribe('cart', () => {{\nlet cart = {{ total: () => 1 }};\n{setup}\nbeforeEach(() => {{ cart = new Cart(); }});\nit('total', () => {{ expect(cart.total()).to.equal(1); }});\n}});\n"
        )
    };
    for setup in [
        "Reflect.set(globalThis, 'beforeEach', () => {});",
        "Object.defineProperty(globalThis, 'beforeEach', { value: () => {} });",
        "Object.assign(globalThis, { beforeEach: () => {} });",
    ] {
        let tests = extract_tests(Path::new("tests/cart.test.ts"), &source(setup));
        assert_eq!(tests.len(), 1, "{setup}: preserve the enabled test");
        assert_eq!(
            tests[0].setup_hook_bodies.len(),
            1,
            "{setup}: the registration keeps its documented trust"
        );
        assert!(
            tests[0].scope_bindings.iter().any(|binding| {
                binding.name == "cart" && binding.constructed_by.as_deref() == Some("Cart")
            }),
            "{setup}: {:?}",
            tests[0].scope_bindings
        );
    }
}

#[test]
fn skipped_suite_bindings_retain_thrown_runner_mutation() {
    let file = Path::new("test/binding.test.ts");
    let source = "try { throw describe; } catch (d) { d.skip = custom; } describe.skip('runs', () => { it('live', () => {}); });";
    let tests = extract_tests(file, source);
    assert!(tests.is_empty(), "{tests:?}");
    let gap = detect_partial_test_extraction(file, source, &tests);
    assert!(
        gap.as_ref()
            .is_some_and(|gap| gap.snippet.starts_with("it('live'")),
        "{source}: {gap:?}"
    );
}

#[test]
fn skipped_suite_bindings_retain_evaluated_constructor_body() {
    let file = Path::new("test/binding.test.ts");
    let source = "describe.skip(new (function () { it('live', () => {}); })(), () => { it('dormant', () => {}); });";
    let tests = extract_tests(file, source);
    assert!(tests.is_empty(), "{tests:?}");
    let gap = detect_partial_test_extraction(file, source, &tests);
    assert!(
        gap.as_ref()
            .is_some_and(|gap| gap.snippet.starts_with("it('live'")),
        "{source}: {gap:?}"
    );
}

#[test]
fn skipped_suite_bindings_retain_opaque_runner_escapes() {
    let file = Path::new("test/binding.test.ts");
    for prelude in [
        "import * as runner from 'mocha'; const d = runner['describe']; d.skip = custom;",
        "customize`${describe}`;",
        "for (const d of [describe]) { d.skip = custom; }",
        "async function customizeRunner() { const d = await describe; d.skip = custom; }",
        "function* transfer() { yield describe; }",
    ] {
        let source =
            format!("{prelude} describe.skip('runs', () => {{ it('live', () => {{}}); }});");
        let parsed_allocator = Allocator::default();
        let parsed = Parser::new(&parsed_allocator, &source, source_type_for(file)).parse();
        assert!(parsed.errors.is_empty(), "{source}: {:?}", parsed.errors);
        let tests = extract_tests(file, &source);
        assert!(tests.is_empty(), "{source}: {tests:?}");
        let gap = detect_partial_test_extraction(file, &source, &tests);
        assert!(
            gap.as_ref()
                .is_some_and(|gap| gap.snippet.starts_with("it('live'")),
            "{source}: {gap:?}"
        );
    }
}

/// #10169: an ordinary ambient global-object write targets one unrelated
/// property. It must not strip dormancy from every skipped suite in the
/// file, while a write to a runner name must still retain the notice.
#[test]
fn skipped_suite_bindings_treat_ambient_global_writes_precisely() {
    let file = Path::new("test/binding.test.ts");
    for prelude in [
        "globalThis.fetch = mock;",
        "window.matchMedia = () => false;",
        "global.foo = 1;",
        "globalThis['probe'] = 1;",
        "const toTitle = (name) => name; toTitle('x');",
    ] {
        let source =
            format!("{prelude} describe.skip('off', () => {{ it('dormant', () => {{}}); }});");
        let parsed_allocator = Allocator::default();
        let parsed = Parser::new(&parsed_allocator, &source, source_type_for(file)).parse();
        assert!(parsed.errors.is_empty(), "{source}: {:?}", parsed.errors);
        let tests = extract_tests(file, &source);
        assert!(tests.is_empty(), "{source}: {tests:?}");
        assert!(
            detect_partial_test_extraction(file, &source, &tests).is_none(),
            "{source}"
        );
    }
    for prelude in [
        "globalThis.describe = custom;",
        "global['describe'] = custom;",
        "const get = () => describe; get().skip = custom;",
    ] {
        let source =
            format!("{prelude} describe.skip('runs', () => {{ it('live', () => {{}}); }});");
        let parsed_allocator = Allocator::default();
        let parsed = Parser::new(&parsed_allocator, &source, source_type_for(file)).parse();
        assert!(parsed.errors.is_empty(), "{source}: {:?}", parsed.errors);
        let tests = extract_tests(file, &source);
        assert!(tests.is_empty(), "{source}: {tests:?}");
        let gap = detect_partial_test_extraction(file, &source, &tests);
        assert!(
            gap.as_ref()
                .is_some_and(|gap| gap.snippet.starts_with("it('live'")),
            "{source}: {gap:?}"
        );
    }
    // Qualified reads: an unrelated global write keeps a qualified skipped
    // suite dormant, while a write to the runner name itself retains the
    // notice through the same qualified spelling.
    for source in [
        "globalThis.fetch = mock; globalThis.describe.skip('off', () => { it('dormant', () => {}); });",
        "globalThis.fetch = mock; window.describe.skip('off', () => { it('dormant', () => {}); });",
    ] {
        let parsed_allocator = Allocator::default();
        let parsed = Parser::new(&parsed_allocator, source, source_type_for(file)).parse();
        assert!(parsed.errors.is_empty(), "{source}: {:?}", parsed.errors);
        let tests = extract_tests(file, source);
        assert!(tests.is_empty(), "{source}: {tests:?}");
        assert!(
            detect_partial_test_extraction(file, source, &tests).is_none(),
            "{source}"
        );
    }
    for source in [
        "globalThis.describe = custom; globalThis.describe.skip('runs', () => { it('live', () => {}); });",
        "globalThis.describe = custom; window.describe.skip('runs', () => { it('live', () => {}); });",
        "window.describe = custom; globalThis.describe.skip('runs', () => { it('live', () => {}); });",
        "globalThis['describe'] = custom; globalThis.describe.skip('runs', () => { it('live', () => {}); });",
    ] {
        let parsed_allocator = Allocator::default();
        let parsed = Parser::new(&parsed_allocator, source, source_type_for(file)).parse();
        assert!(parsed.errors.is_empty(), "{source}: {:?}", parsed.errors);
        let tests = extract_tests(file, source);
        assert!(tests.is_empty(), "{source}: {tests:?}");
        let gap = detect_partial_test_extraction(file, source, &tests);
        assert!(
            gap.as_ref()
                .is_some_and(|gap| gap.snippet.starts_with("it('live'")),
            "{source}: {gap:?}"
        );
    }
}

/// #10169: `x`-prefixed suite spellings are dormant runner roots, so a
/// registration nested in one produces no partial-extraction notice.
#[test]
fn skipped_suite_bindings_treat_x_spelled_suites_as_dormant() {
    let file = Path::new("test/binding.test.ts");
    for callee in ["xdescribe", "xcontext", "xsuite"] {
        let source = format!("{callee}('off', () => {{ it('nested', () => {{}}); }});");
        let parsed_allocator = Allocator::default();
        let parsed = Parser::new(&parsed_allocator, &source, source_type_for(file)).parse();
        assert!(parsed.errors.is_empty(), "{source}: {:?}", parsed.errors);
        let tests = extract_tests(file, &source);
        assert!(tests.is_empty(), "{source}: {tests:?}");
        assert!(
            detect_partial_test_extraction(file, &source, &tests).is_none(),
            "{source}"
        );
    }
}

#[test]
fn skipped_suite_bindings_keep_invocation_shadows_and_dormant_values_separate() {
    let file = Path::new("test/binding.test.ts");
    for expression in [
        "new (function (it) { it('helper', () => {}); })(custom)",
        "((it) => { it('helper', () => {}); })(custom)",
        "(function (it) { it('helper', () => {}); })`title`",
        "new (function () { function dormant() { it('dormant', () => {}); } })()",
        "new (async function () { it('unconstructible', () => {}); })()",
        "(function* () { it('dormant', () => {}); })`title`",
        "new (function (it) { { const it = globalThis.it; } it('helper', () => {}); })(custom)",
        "((it) => { { const it = globalThis.it; } it('helper', () => {}); })(custom)",
        "(function (it) { { const it = globalThis.it; } it('helper', () => {}); })`title`",
    ] {
        let source =
            format!("describe.skip({expression}, () => {{ it('dormant', () => {{}}); }});");
        let tests = extract_tests(file, &source);
        assert!(tests.is_empty(), "{source}: {tests:?}");
        assert!(
            detect_partial_test_extraction(file, &source, &tests).is_none(),
            "{source}"
        );
    }
    for expression in [
        "new (function () { it('live', () => {}); })()",
        "(function () { it('live', () => {}); })`title`",
        "(() => { it('live', () => {}); })`title`",
        "new (function (it) { { const it = globalThis.it; it('live', () => {}); } })(custom)",
        "((it) => { { const it = globalThis.it; it('live', () => {}); } })(custom)",
        "(function (it) { { const it = globalThis.it; it('live', () => {}); } })`title`",
    ] {
        let source =
            format!("describe.skip({expression}, () => {{ it('dormant', () => {{}}); }});");
        let tests = extract_tests(file, &source);
        assert!(tests.is_empty(), "{source}: {tests:?}");
        let gap = detect_partial_test_extraction(file, &source, &tests);
        assert!(
            gap.as_ref()
                .is_some_and(|gap| gap.snippet.starts_with("it('live'")),
            "{source}: {gap:?}"
        );
    }
    let source = "try { throw custom; } catch (d) { d.skip = custom; } for (const d of [custom]) { d.skip = custom; } describe.skip('off', () => { it('dormant', () => {}); }); register(() => { it('live', () => {}); });";
    let tests = extract_tests(file, source);
    assert!(tests.is_empty(), "{tests:?}");
    let gap = detect_partial_test_extraction(file, source, &tests);
    assert!(
        gap.as_ref()
            .is_some_and(|gap| gap.snippet.starts_with("it('live'")),
        "{source}: {gap:?}"
    );
}

#[test]
fn skipped_suite_bindings_keep_loop_catch_and_switch_rebindings_local() {
    let file = Path::new("test/binding.test.ts");
    for body in [
        "for (const it of [globalThis.it]) { it('live', () => {}); }",
        "for (let it = globalThis.it; flag;) { it('live', () => {}); break; }",
        "for (let it in values) { it = globalThis.it; it('live', () => {}); }",
        "try { throw globalThis.it; } catch (it) { it('live', () => {}); }",
        "switch (1) { case 1: const it = globalThis.it; case 2: it('live', () => {}); }",
    ] {
        let source = format!("register(function (it) {{ {body} }});");
        let tests = extract_tests(file, &source);
        assert!(tests.is_empty(), "{source}: {tests:?}");
        let gap = detect_partial_test_extraction(file, &source, &tests);
        assert!(
            gap.as_ref()
                .is_some_and(|gap| gap.snippet.starts_with("it('live'")),
            "{source}: {gap:?}"
        );
    }
    for body in [
        "for (const it of [globalThis.it]) {}",
        "for (let it = globalThis.it; flag;) { break; }",
        "for (const it in values) {}",
        "try { throw globalThis.it; } catch (it) {}",
        "switch (1) { case 1: const it = globalThis.it; }",
    ] {
        let source = format!(
            "register(function (it) {{ {body} it('helper', () => {{}}); }}); register(() => {{ it('live', () => {{}}); }});"
        );
        let tests = extract_tests(file, &source);
        assert!(tests.is_empty(), "{source}: {tests:?}");
        let gap = detect_partial_test_extraction(file, &source, &tests);
        assert!(
            gap.as_ref()
                .is_some_and(|gap| gap.snippet.starts_with("it('live'")),
            "{source}: {gap:?}"
        );
    }
}

#[test]
fn skipped_suite_bindings_keep_control_flow_function_values_dormant() {
    let file = Path::new("test/binding.test.ts");
    for body in [
        "for (const x of [1]) { const dormant = () => { it('dormant', () => {}); }; }",
        "if (true) { const dormant = () => { it('dormant', () => {}); }; }",
        "try { const dormant = () => { it('dormant', () => {}); }; } finally {}",
        "switch (1) { case 1: const dormant = () => { it('dormant', () => {}); }; }",
        "if (true) { function dormant() { it('dormant', () => {}); } }",
    ] {
        for live in [false, true] {
            let sibling = if live { "it('live', () => {});" } else { "" };
            let source =
                format!("describe.skip(new (function () {{ {body} {sibling} }})(), () => {{}});");
            let tests = extract_tests(file, &source);
            assert!(tests.is_empty(), "{source}: {tests:?}");
            let gap = detect_partial_test_extraction(file, &source, &tests);
            if live {
                assert!(
                    gap.as_ref()
                        .is_some_and(|gap| gap.snippet.starts_with("it('live'")),
                    "{source}: {gap:?}"
                );
            } else {
                assert!(gap.is_none(), "{source}: {gap:?}");
            }
        }
    }
}
/// #9187: only tap's named test binding establishes this bounded profile.
#[test]
fn tap_named_test_binding_registers_callback_equal_assertions() {
    for prelude in [
        "const { test } = require('tap');",
        "const test = require('tap').test;",
        "import { test } from 'tap';",
    ] {
        let source = format!(
            "{prelude} test('x', function (ctx) {{ ctx.equal(stringify({{a: 1}}), '{{\"a\":1}}'); ctx.end(); }});"
        );
        let tests = extract_tests(Path::new("test.js"), &source);
        assert_eq!(tests.len(), 1, "{source}: {tests:?}");
        assert_eq!(tests[0].assertions.len(), 1, "{source}: {tests:?}");
        assert_eq!(tests[0].assertions[0].oracle_kind, OracleKind::ExactValue);
        assert_eq!(
            tests[0].assertions[0].oracle_strength,
            OracleStrength::Strong
        );
        assert_eq!(
            tests[0].assertions[0].observed_expression.as_deref(),
            Some("stringify({a: 1})")
        );
    }
}

#[test]
fn tap_esm_test_members_require_an_intact_runner_and_callback() {
    let body = "ctx.equal(value(), 1); ctx.end();";
    for header in [
        "import runner from 'tap';",
        "import * as runner from 'tap';",
    ] {
        let check = |source: String| extract_tests(Path::new("test.mjs"), &source);
        let register = format!("runner.test('works', ctx => {{ {body} }});");
        let actual = check(format!("{header} {register}"));
        assert_eq!(actual.len(), 1, "{header}");
        assert_eq!(actual[0].assertions.len(), 1, "{header}");
        assert_eq!(actual[0].assertions[0].oracle_kind, OracleKind::ExactValue);
        for change in [
            format!("const other = runner; {register}"),
            format!("runner.test = () => {{}}; {register}"),
            format!("describe('suite', () => {{ const runner = {{test() {{}}}}; {register} }});"),
            register.replace("runner.test(", "runner.test.only("),
            register.replace("runner.test(", "runner("),
            register.replace("'works',", "'works', {skip: true},"),
        ] {
            assert!(
                check(format!("{header} {change}")).is_empty(),
                "{header} {change}"
            );
        }
        let unfinished = check(format!("{header} {}", register.replace("ctx.end();", "")));
        assert_eq!(unfinished.len(), 1);
        assert!(unfinished[0].assertions.is_empty());
    }
    for header in [
        "import runner from 'other';",
        "import { same as runner } from 'tap';",
    ] {
        let source = format!("{header} runner.test('x', ctx => {{ {body} }});");
        assert!(
            extract_tests(Path::new("test.mjs"), &source).is_empty(),
            "{source}"
        );
    }
}

#[test]
fn tap_member_registrations_withhold_a_runner_reachable_through_another_test() {
    let last = "runner.test('later', ctx => { ctx.equal(value(), 1); ctx.end(); });";
    for header in [
        "import runner from 'tap';",
        "import * as runner from 'tap';",
    ] {
        for earlier in [
            "runner.test('first', t => { t.parent.test = () => {}; t.end(); });",
            "runner.test('first', t => { changeRunner(t); t.end(); });",
            "runner.test('first', function(t) { this.parent.test = () => {}; t.end(); });",
            "runner.test('first', function(t) { arguments[0].parent.test = () => {}; t.end(); });",
            "import other from 'tap/lib/tap.js'; other.test = () => {};",
            "import {test as other} from 'tap'; other('first', t => { t.parent.test = () => {}; t.end(); });",
        ] {
            let source = format!("{header} {earlier} {last}");
            assert!(
                extract_tests(Path::new("test.mjs"), &source)
                    .iter()
                    .all(|test| test.name != "later"),
                "{source}"
            );
        }
        let source = format!(
            "{header} runner.test('first', t => {{ t.same(value(), 1); t.end(); }}); {last}"
        );
        let tests = extract_tests(Path::new("test.mjs"), &source);
        assert_eq!(tests.len(), 2, "{source}");
        assert_eq!(tests[0].assertions.len(), 1);
        assert_eq!(tests[0].assertions[0].oracle_strength, OracleStrength::Weak);
        assert_eq!(tests[1].assertions.len(), 1);
        assert_eq!(
            tests[1].assertions[0].oracle_strength,
            OracleStrength::Strong
        );
    }
}

#[test]
fn tap_same_and_bare_throws_keep_weak_runner_scoped_evidence() {
    for (header, register) in [
        ("const { test } = require('tap');", "test"),
        ("const test = require('tap').test;", "test"),
        ("import { test } from 'tap';", "test"),
        ("import runner from 'tap';", "runner.test"),
        ("import * as runner from 'tap';", "runner.test"),
    ] {
        let source = format!(
            "{header} {register}('x', ctx => {{ ctx.same(value(), {{ count: 1 }}); ctx.throws(() => fail()); ctx.throws(function () {{ fail(); }}); ctx.end(); }});"
        );
        let tests = extract_tests(Path::new("test.js"), &source);
        assert_eq!(tests.len(), 1, "{source}: {tests:?}");
        let assertions = &tests[0].assertions;
        assert_eq!(assertions.len(), 3, "{source}: {assertions:?}");
        assert_eq!(assertions[0].oracle_kind, OracleKind::RelationalCheck);
        assert_eq!(
            assertions[0].observed_expression.as_deref(),
            Some("value()")
        );
        assert_eq!(assertions[1].oracle_kind, OracleKind::BroadError);
        assert_eq!(assertions[2].oracle_kind, OracleKind::BroadError);
        assert!(
            assertions
                .iter()
                .all(|a| a.oracle_strength == OracleStrength::Weak)
        );
    }

    let source = "import test from 'ava'; test('other', t => { t.same(value(), 1); });";
    let tests = extract_tests(Path::new("test.mjs"), source);
    assert_eq!(tests.len(), 1);
    assert!(tests[0].assertions.is_empty());
}

#[test]
fn tap_registration_keeps_namespace_and_binding_refusals() {
    for prelude in [
        "const test = require('tap');",
        "import test from 'tap';",
        "import * as test from 'tap';",
        "const { same: test } = require('tap');",
        "const { test } = require('unrelated');",
        "const test = () => {};",
        "let { test } = require('tap'); test = () => {};",
        "function require() { return { test() {} }; } const { test } = require('tap');",
    ] {
        let source = format!(
            "{prelude} test('x', t => {{ t.equal(stringify({{a: 1}}), '{{\"a\":1}}'); t.end(); }});"
        );
        assert!(
            extract_tests(Path::new("test.js"), &source).is_empty(),
            "{source}"
        );
    }
}

#[test]
fn tap_callback_assertion_profile_keeps_completion_and_receiver_fences() {
    for body in [
        "t = { equal() {}, end() {} }; t.equal(value(), 1); t.end();",
        "t.equal = () => {}; t.equal(value(), 1); t.end();",
        "{ const t = { equal() {} }; t.equal(value(), 1); } t.end();",
        "const other = { equal() {} }; other.equal(value(), 1); t.end();",
        "setTimeout(() => t.equal(value(), 1), 0); t.end();",
        "t.end(); t.equal(value(), 1);",
        "t.equal(value(), 1);",
        "t.same(value(), 1, {skip: true}); t.end();",
        "t.same(...values); t.end();",
        "t.end(); t.same(value(), 1);",
        "t.same = () => {}; t.same(value(), 1); t.end();",
        "t.throws(Error); t.end();",
        "t.throws(async () => value()); t.end();",
        "t.throws(function* () { value(); }); t.end();",
        "t.throws(() => value(), {message: 'x'}); t.end();",
        "t.equal(value(), 1, {skip: true}); t.end();",
        "t.plan(0); t.equal(value(), 1); t.end();",
        "eval('t.equal = () => {}'); t.equal(value(), 1); t.end();",
        "const replace = (_strings, context) => { context.equal = () => true; }; replace`${t}`; t.equal(value(), 1); t.end();",
        "`${eval('t.equal = () => true')}`; t.equal(value(), 1); t.end();",
        "with ({ t: { equal() {} } }) { t.equal(value(), 1); } t.end();",
        "expect(value()).toBe(1); t.end();",
        "t.skip(); t.equal(value(), 1); t.end();",
    ] {
        let source = format!("const {{ test }} = require('tap'); test('x', t => {{ {body} }});");
        let tests = extract_tests(Path::new("test.cjs"), &source);
        assert_eq!(tests.len(), 1, "{source}: {tests:?}");
        assert!(tests[0].assertions.is_empty(), "{source}: {tests:?}");
    }
    for registration in [
        "test.only('x', t => { t.equal(value(), 1); t.end(); });",
        "test.each([1])('x', t => { t.equal(value(), 1); t.end(); });",
        "test('x', { skip: true }, t => { t.equal(value(), 1); t.end(); });",
        "test('x', { todo: true }, t => { t.equal(value(), 1); t.end(); });",
    ] {
        let source = format!("const {{ test }} = require('tap'); {registration}");
        assert!(
            extract_tests(Path::new("test.js"), &source).is_empty(),
            "{source}"
        );
    }
    let source = "const { test } = require('tap'); test('x', async t => { await Promise.resolve(); t.equal(value(), 1); });";
    let tests = extract_tests(Path::new("test.js"), source);
    assert_eq!(tests.len(), 1, "{tests:?}");
    assert_eq!(tests[0].assertions.len(), 1, "{tests:?}");
}

#[test]
fn tap_callback_parameter_initializers_and_patterns_refuse_authority() {
    for params in [
        "t, ignored = (t.equal = () => true)",
        "t, ignored = eval('t.equal = () => true')",
        "t = { equal() {}, end() {} }",
        "t, { a = (t.equal = () => true) }",
        "t, ...rest",
        "{ equal, end }",
    ] {
        let source = format!(
            "const {{ test }} = require('tap'); test('x', ({params}) => {{ t.equal(value(), 1); t.end(); }});"
        );
        let tests = extract_tests(Path::new("test.cjs"), &source);
        assert_eq!(tests.len(), 1, "{source}: {tests:?}");
        assert!(tests[0].assertions.is_empty(), "{source}: {tests:?}");
    }
    // Positive control: plain identifier parameters keep strong credit.
    let source = "const { test } = require('tap'); test('x', (t, extra) => { t.equal(value(), 1); t.end(); });";
    let tests = extract_tests(Path::new("test.cjs"), source);
    assert_eq!(tests.len(), 1, "{tests:?}");
    assert_eq!(tests[0].assertions.len(), 1, "{tests:?}");
}

#[test]
fn tap_renamed_binding_and_local_shadow_have_distinct_authority() {
    let source = "const { test: check } = require('tap'); check('x', t => { t.equal(value(), 1); t.end(); }); { const check = () => {}; check('shadow', t => { t.equal(value(), 1); t.end(); }); }";
    let tests = extract_tests(Path::new("test.js"), source);
    assert_eq!(tests.len(), 1, "{tests:?}");
    assert_eq!(tests[0].local_name, "x");
    assert_eq!(tests[0].assertions.len(), 1, "{tests:?}");
}

#[test]
fn tap_retains_explicit_assertion_imports_without_borrowing_globals() {
    let source = "const { test } = require('tap'); const assert = require('node:assert/strict'); test('x', t => { assert.strictEqual(value(), 1); t.end(); });";
    let tests = extract_tests(Path::new("test.js"), source);
    assert_eq!(tests.len(), 1, "{tests:?}");
    assert_eq!(tests[0].assertions.len(), 1, "{tests:?}");
    assert_eq!(tests[0].assertions[0].oracle_kind, OracleKind::ExactValue);
    assert_eq!(
        tests[0].assertions[0].oracle_strength,
        OracleStrength::Strong
    );
}

#[test]
fn tap_options_aliases_do_not_credit_skipped_callbacks() {
    let prefix = "const { test } = require('tap'); ";
    for registration in [
        "test('x', async t => { t.equal(value(), 1); }, async t => {});",
        "let name = 'x'; test(name, async t => { t.equal(value(), 1); });",
        "test(name, async t => { t.equal(value(), 1); }); const name = 'x';",
        "const name = {name: 'x', skip: true}; test(name, async t => { t.equal(value(), 1); });",
        "const name = {name: 'x', todo: true}; test(name, async t => { t.equal(value(), 1); });",
        "const options = {skip: true}; test('x', async t => { t.equal(value(), 1); }, options);",
    ] {
        let source = format!("{prefix}{registration}");
        let tests = extract_tests(Path::new("test.js"), &source);
        assert_eq!(tests.len(), 1, "{source}: {tests:?}");
        assert!(
            tests.iter().all(|test| test.assertions.is_empty()),
            "{source}: {tests:?}"
        );
    }
    // An inherited `skip: true` switches the registration off like its own.
    let inherited = format!(
        "{prefix}test('x', {{__proto__: {{skip: true}}}}, async t => {{ t.equal(value(), 1); }});"
    );
    assert!(extract_tests(Path::new("test.js"), &inherited).is_empty());
    // Lexical blocks are outside the extraction walk: this is an empty
    // registration preservation control, not proof that the tap guard ran.
    let shadow = format!(
        "{prefix} const name = 'x'; {{ const name = {{skip:true}}; test(name, async t => {{ t.equal(value(), 1); }}); }}"
    );
    assert!(extract_tests(Path::new("test.js"), &shadow).is_empty());
    let source =
        format!("{prefix} const name = 'x'; test(name, async t => {{ t.equal(value(), 1); }});");
    let tests = extract_tests(Path::new("test.js"), &source);
    assert_eq!(tests.len(), 1, "{tests:?}");
    assert_eq!(tests[0].assertions.len(), 1, "{tests:?}");
}

/// #14083 T6: each dynamic-load callee is read on its own. The class-level
/// test for `requireActual` / `importActual` stays withheld with either callee
/// dropped from the scan, so the recorded specifiers are asserted directly.
#[test]
fn every_dynamic_load_callee_records_its_literal_specifier() {
    let file = Path::new("tests/utils.test.ts");
    let specifiers_of = |load: &str| -> Vec<String> {
        let source = format!(
            "import {{ it, expect }} from 'vitest';\nit('loads', async () => {{\n  const m = {load};\n  expect(m).toBeDefined();\n}});\n"
        );
        let tests = extract_tests(file, &source);
        assert_eq!(tests.len(), 1, "{load}: {tests:?}");
        tests
            .iter()
            .flat_map(|test| test.dynamic_load_specifiers_in_file.iter().cloned())
            .collect()
    };
    for load in [
        "await import('../src/a')",
        "require('../src/a')",
        "jest.requireActual('../src/a')",
        "await vi.importActual('../src/a')",
    ] {
        assert_eq!(specifiers_of(load), ["../src/a".to_string()], "{load}");
    }
    // A load whose whole argument is not one plain literal may name any
    // module, so it records the fail-closed `*` entry (#13750); a literal
    // with import attributes keeps its specifier.
    for load in [
        "module.require(name)",
        "globalThis.require(name)",
        "import.meta.require(name)",
        "process.mainModule.require(name)",
        "[...require(name)]",
        "jest.requireActual(name)",
        "vi.importActual(name)",
        "require(name)",
        "await import(`../src/${name}`)",
        "require('../src/' + name)",
        "require()",
    ] {
        assert_eq!(
            specifiers_of(load),
            [super::tests_extract::NON_LITERAL_LOAD.to_string()],
            "{load}"
        );
    }
    assert_eq!(
        specifiers_of("await import('../src/a', { with: { type: 'json' } })"),
        ["../src/a".to_string()]
    );
    for call in [
        "logger.require(message)",
        "logger . require (message)",
        "logger?.require(message)",
    ] {
        let source = format!("it('logs', () => {{ {call}; }});");
        let tests = extract_tests(file, &source);
        assert_eq!(tests.len(), 1, "{call}");
        assert!(
            tests[0].dynamic_load_specifiers_in_file.is_empty(),
            "{call}"
        );
    }
    for call in [
        "const loader = import.meta; loader.require(path);",
        "const loader = module; loader.require(path);",
        "const loader = { require }; loader.require(path);",
        "const m = loader.require(path);",
        "loader.require(path).default.extend();",
    ] {
        let source = format!("it('loads', () => {{ {call} }});");
        let tests = extract_tests(file, &source);
        assert_eq!(tests.len(), 1, "{call}");
        assert!(
            tests[0]
                .dynamic_load_specifiers_in_file
                .iter()
                .any(|s| s == super::tests_extract::NON_LITERAL_LOAD),
            "{call}"
        );
    }
    let imported = "import loader from './loader'; it('loads', () => { loader.require(path); });";
    let tests = extract_tests(file, imported);
    assert_eq!(tests.len(), 1);
    assert!(
        tests[0]
            .dynamic_load_specifiers_in_file
            .iter()
            .any(|s| s == super::tests_extract::NON_LITERAL_LOAD)
    );
    // Control: a callee outside the list records nothing.
    assert!(specifiers_of("jest.requireMock('../src/a')").is_empty());
}

/// #13750 / #18624 review: an inline Node `createRequire` load is recorded
/// only when the callee is the imported factory and the base is the current
/// module. A parameter, block, loop-header or `case` binding of the same name
/// shadows the import.
#[test]
fn inline_node_loader_records_only_the_imported_factory_binding() {
    let file = Path::new("tests/utils.test.ts");
    let specifiers_of = |invoke: &str| -> Vec<String> {
        let source = format!(
            "import {{ createRequire as load }} from 'node:module';\nimport {{ it, expect }} from 'vitest';\n{invoke}\nit('loads', () => {{\n  expect(1).toBe(1);\n}});\n"
        );
        let tests = extract_tests(file, &source);
        assert_eq!(tests.len(), 1, "{invoke}: {tests:?}");
        tests
            .iter()
            .flat_map(|test| test.dynamic_load_specifiers_in_file.iter().cloned())
            .collect()
    };
    for invoke in [
        "load(import.meta.url)('../src/a');",
        "describe('setup', () => { load(import.meta.url)('../src/a'); });",
        "beforeEach(() => load(import.meta.url)('../src/a'));",
        "for (const other of [1]) { load(import.meta.url)('../src/a'); }",
    ] {
        assert_eq!(specifiers_of(invoke), ["../src/a".to_string()], "{invoke}");
    }
    for invoke in [
        "((load) => load(import.meta.url)('../src/a'))(localFactory);",
        "{ const load = localFactory; load(import.meta.url)('../src/a'); }",
        "for (const load of [localFactory]) { load(import.meta.url)('../src/a'); }",
        "for (const load in { localFactory }) { load(import.meta.url)('../src/a'); }",
        "for (let load = localFactory; load; load = null) { load(import.meta.url)('../src/a'); }",
        "switch (mode) { case 1: const load = localFactory; case 2: load(import.meta.url)('../src/a'); }",
        "const path = '../src/a'; load(import.meta.url)(path);",
        "load('/some/other/file.js')('../src/a');",
    ] {
        assert!(specifiers_of(invoke).is_empty(), "{invoke}");
    }
}

fn deno_tests(source: &str) -> Vec<TypeScriptTest> {
    extract_tests(Path::new("pricing.test.ts"), source)
}

#[test]
fn deno_test_registration_forms_each_register_one_test() {
    let header = "import { assertEquals } from \"jsr:@std/assert\";\n";
    for (label, body, name) in [
        (
            "name and fn",
            "Deno.test(\"rate\", () => { assertEquals(rate(1), 2); });",
            "rate",
        ),
        (
            "object",
            "Deno.test({ name: \"rate\", fn() { assertEquals(rate(1), 2); } });",
            "rate",
        ),
        (
            "object with fn arrow",
            "Deno.test({ name: \"rate\", fn: async () => { assertEquals(rate(1), 2); } });",
            "rate",
        ),
        (
            "options then fn",
            "Deno.test(\"rate\", { permissions: { read: true } }, () => { assertEquals(rate(1), 2); });",
            "rate",
        ),
        (
            "named function",
            "Deno.test(function rate() { assertEquals(rate(1), 2); });",
            "rate",
        ),
        (
            "t.step",
            "Deno.test(\"rate\", async (t) => { await t.step(\"inner\", () => { assertEquals(rate(1), 2); }); });",
            "rate",
        ),
        (
            "only",
            "Deno.test.only(\"rate\", () => { assertEquals(rate(1), 2); });",
            "rate",
        ),
    ] {
        let tests = deno_tests(&format!("{header}{body}\n"));
        assert_eq!(tests.len(), 1, "{label}");
        assert_eq!(tests[0].name, name, "{label}");
        assert!(tests[0].body_text.contains("rate(1)"), "{label}");
        if label != "t.step" {
            assert_eq!(tests[0].assertions.len(), 1, "{label}");
            assert_eq!(tests[0].assertions[0].matcher, "deepStrictEqual", "{label}");
        }
    }
}

#[test]
fn ignored_or_unreadable_deno_tests_register_nothing() {
    for body in [
        "Deno.test({ name: \"rate\", ignore: true, fn() { assertEquals(rate(1), 2); } });",
        "Deno.test({ name: \"rate\", ...opts, fn() { assertEquals(rate(1), 2); } });",
        "Deno.test(\"rate\", { ignore: Deno.build.os === \"windows\" }, () => { assertEquals(rate(1), 2); });",
        "Deno.test(\"rate\");",
        "Deno.other(\"rate\", () => { assertEquals(rate(1), 2); });",
        "Deno.test(\"rate\", someFunction);",
        "Deno.test(\"rate\", { ignore: true }, () => { assertEquals(rate(1), 2); });",
        "Deno.test({ name: \"rate\", \"ignore\": true, fn() { assertEquals(rate(1), 2); } });",
        "Deno.test({ name: \"rate\", ignore, fn() { assertEquals(rate(1), 2); } });",
        "Deno.test.ignore(\"rate\", () => { assertEquals(rate(1), 2); });",
    ] {
        assert!(deno_tests(&format!("{body}\n")).is_empty(), "{body}");
    }
}

#[test]
fn deno_std_assertions_map_to_their_node_counterparts() {
    use crate::domain::{OracleKind, OracleStrength};
    for (module, import, call, kind, strength) in [
        (
            "@std/assert",
            "assertEquals",
            "assertEquals(rate(1), 2)",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        ),
        (
            "jsr:@std/assert@^1",
            "assertStrictEquals",
            "assertStrictEquals(rate(1), 2)",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        ),
        (
            "https://deno.land/std@0.224.0/assert/mod.ts",
            "assertEquals",
            "assertEquals(rate(1), 2)",
            OracleKind::ExactValue,
            OracleStrength::Strong,
        ),
        (
            "jsr:@std/assert",
            "assert",
            "assert(rate(1))",
            OracleKind::SmokeOnly,
            OracleStrength::Smoke,
        ),
        (
            "jsr:@std/assert",
            "assertThrows",
            "assertThrows(() => rate(1))",
            OracleKind::BroadError,
            OracleStrength::Weak,
        ),
    ] {
        let source = format!(
            "import {{ {import} }} from \"{module}\";\nDeno.test(\"t\", () => {{ {call}; }});\n"
        );
        let tests = deno_tests(&source);
        assert_eq!(tests.len(), 1, "{call}");
        assert_eq!(tests[0].assertions.len(), 1, "{call}");
        let got = &tests[0].assertions[0];
        assert_eq!(
            (&got.oracle_kind, &got.oracle_strength),
            (&kind, &strength),
            "{call}"
        );
    }
    // A same-named local helper, an unrelated module, a look-alike std
    // specifier, a namespace import, or a node-style member call on Deno's
    // plain `assert` function earns no credit.
    for source in [
        "import { assertEquals } from \"./helpers.ts\";\nDeno.test(\"t\", () => { assertEquals(rate(1), 2); });\n",
        "function assertEquals(a, b) {}\nDeno.test(\"t\", () => { assertEquals(rate(1), 2); });\n",
        "import { assertEquals } from \"@std/assertx\";\nDeno.test(\"t\", () => { assertEquals(rate(1), 2); });\n",
        "import { assertEquals } from \"https://deno.land/stdlib/assert/mod.ts\";\nDeno.test(\"t\", () => { assertEquals(rate(1), 2); });\n",
        "import { assertEquals } from \"https://deno.land/x/fork/assert/mod.ts\";\nDeno.test(\"t\", () => { assertEquals(rate(1), 2); });\n",
        "import * as asserts from \"jsr:@std/assert\";\nDeno.test(\"t\", () => { asserts.assertEquals(rate(1), 2); });\n",
        "import { assert } from \"jsr:@std/assert\";\nDeno.test(\"t\", () => { assert.equal(rate(1), 2); });\n",
    ] {
        let tests = deno_tests(source);
        assert_eq!(tests.len(), 1);
        assert!(tests[0].assertions.is_empty(), "{source}");
    }
}

#[test]
fn deno_ignore_false_and_aliased_std_assertions_still_register() {
    for source in [
        "import { assertEquals } from \"jsr:@std/assert\";\nDeno.test({ name: \"rate\", ignore: false, fn() { assertEquals(rate(1), 2); } });\n",
        "import { assertEquals as eq } from \"jsr:@std/assert/equals\";\nDeno.test(\"rate\", () => { eq(rate(1), 2); });\n",
    ] {
        let tests = deno_tests(source);
        assert_eq!(tests.len(), 1, "{source}");
        assert_eq!(tests[0].name, "rate", "{source}");
        assert_eq!(tests[0].assertions.len(), 1, "{source}");
        assert_eq!(
            tests[0].assertions[0].matcher, "deepStrictEqual",
            "{source}"
        );
    }
}

#[test]
fn a_shadowed_deno_namespace_registers_no_test() {
    let header = "import { assertEquals } from \"jsr:@std/assert\";\n";
    for shadow in [
        "const Deno = { test(name, callback) {} };\n",
        "import { Deno } from \"./fake_deno.ts\";\n",
        "function Deno() {}\n",
    ] {
        let source = format!(
            "{header}{shadow}Deno.test(\"rate\", () => {{ assertEquals(rate(1), 2); }});\n"
        );
        assert!(deno_tests(&source).is_empty(), "{shadow}");
    }
    // The unshadowed control registers.
    let source = format!("{header}Deno.test(\"rate\", () => {{ assertEquals(rate(1), 2); }});\n");
    assert_eq!(deno_tests(&source).len(), 1);
}

#[test]
fn an_unused_closure_in_a_deno_callback_is_masked_for_reach() {
    for (label, body) in [
        (
            "object fn",
            "Deno.test({ name: \"rate\", fn() { const unused = () => rate(1); } });",
        ),
        (
            "object fn arrow",
            "Deno.test({ name: \"rate\", fn: () => { const unused = () => rate(1); } });",
        ),
        (
            "named function",
            "Deno.test(function rate_test() { const unused = () => rate(1); });",
        ),
        (
            "options then fn",
            "Deno.test(\"rate\", { permissions: {} }, () => { const unused = () => rate(1); });",
        ),
    ] {
        let tests = deno_tests(&format!("{body}\n"));
        assert_eq!(tests.len(), 1, "{label}");
        let reach = tests[0].reach_body_text.as_deref();
        assert!(
            reach.is_some_and(|text| !text.contains("rate(1)")),
            "{label}: {reach:?}"
        );
    }
    // A closure the callback calls keeps the ordinary reach text.
    let tests = deno_tests(
        "Deno.test({ name: \"rate\", fn() { const used = () => rate(1); used(); } });\n",
    );
    assert_eq!(tests.len(), 1);
    assert!(tests[0].reach_body_text.is_none());
}

#[test]
fn an_unindexed_vitest_registration_alias_in_a_wrapper_is_disclosed() {
    let file = Path::new("test/wrapper.test.ts");
    let source = r#"import { describe as suite, it as vIt } from 'vitest';
const group = (name, define) => suite(name, () => {
    const register = (label, body) => {
        if (label === 'disabled') { vIt.skip(label, () => {}); return; }
        vIt(label, () => body({ check: Boolean }));
    };
    define(register);
});
group('suite', it => { it('active', t => t.check(true)); });"#;
    let tests = extract_tests(file, source);
    assert!(tests.is_empty());
    let gap = detect_partial_test_extraction(file, source, &tests);
    assert_eq!(gap.as_ref().map(|gap| gap.sample_line), Some(5));
    assert!(gap.is_some_and(|gap| gap.snippet.contains("vIt(label")));
    for control in [
        source.replace(
            "it as vIt } from 'vitest'",
            "} from 'vitest'; import { it as vIt } from './fake'",
        ),
        source.replace("vIt(label, () => body", "vIt.skip(label, () => body"),
        source.replace(
            "vIt(label, () => body",
            "vIt(label, { skip: true }, () => body",
        ),
        source.replace(
            "const register = (label, body)",
            "const register = (label, body, vIt)",
        ),
        source.replace(
            "vIt(label, () => body({ check: Boolean }));",
            "vIt(() => label, false);",
        ),
        "import { it as vIt } from 'vitest'; vIt('indexed', () => {});".to_string(),
    ] {
        let tests = extract_tests(file, &control);
        assert!(
            detect_partial_test_extraction(file, &control, &tests).is_none(),
            "{control}"
        );
    }
}
