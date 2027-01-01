//! A mock call count is not the argument the mock received (#9684): for a
//! changed side-effect call it reads `mock_expectation` / weak under any
//! matcher, while a pin on the recorded arguments keeps its reading.

use super::*;

const OWNER: &str = "export function notify(id: number, sender: { send: (value: number) => void }): void {\n  sender.send(id * 2);\n}\n";
const OWNER_LINE: (usize, &str) = (2, "  sender.send(id * 2);");

fn node_test(assertion: &str) -> String {
    format!(
        "import {{ test, mock }} from \"node:test\";\nimport assert from \"node:assert/strict\";\nimport {{ notify }} from \"../src/notify\";\n\ntest(\"notify\", () => {{\n  const fn = mock.fn();\n  notify(4, {{ send: fn }});\n  {assertion}\n}});\n"
    )
}

/// A real `sinon.spy()` receiver; the same shape as `node_test` otherwise.
fn sinon_test(assertion: &str) -> String {
    format!(
        "import sinon from \"sinon\";\nimport assert from \"node:assert/strict\";\nimport {{ notify }} from \"../src/notify\";\n\ntest(\"notify\", () => {{\n  const fn = sinon.spy();\n  notify(4, {{ send: fn }});\n  {assertion}\n}});\n"
    )
}

fn jest_test(assertion: &str) -> String {
    format!(
        "import {{ notify }} from \"../src/notify\";\n\ntest(\"notify\", () => {{\n  const fn = jest.fn();\n  notify(4, {{ send: fn }});\n  {assertion}\n}});\n"
    )
}

fn done_test(assertion: &str) -> String {
    format!(
        "import {{ notify }} from \"../src/notify\";\nit(\"notify\", done => {{\n const fn = jest.fn();\n notify(4, {{send: fn}});\n setTimeout(() => {{\n {assertion}\n done();\n }}, 0);\n}});\n"
    )
}

fn notify_class(label: &str, source: &str) -> Result<ExposureClass, String> {
    notify_class_for(label, source, Some("  sender.send(id + 1);"))
}

/// `old_line` is the removed counterpart; `None` makes the changed line a
/// pure addition.
fn notify_class_for(
    label: &str,
    source: &str,
    old_line: Option<&str>,
) -> Result<ExposureClass, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/notify.ts"), OWNER)?;
    ts_write_file(&root.join("tests/notify.test.ts"), source)?;
    let mut changed = changed_with_lines("src/notify.ts", &[OWNER_LINE]);
    changed.removed_lines = old_line
        .map(|text| crate::analysis::diff::ChangedLine {
            line: OWNER_LINE.0,
            text: text.to_string(),
            new_side_line: OWNER_LINE.0,
        })
        .into_iter()
        .collect();
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed],
    );
    let _ = std::fs::remove_dir_all(&root);
    result?
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.line == OWNER_LINE.0)
        .map(|finding| finding.class)
        .ok_or_else(|| format!("{label}: expected a finding on the changed line"))
}

#[test]
fn a_call_count_does_not_see_the_arguments_of_a_changed_call() -> Result<(), String> {
    for (label, source) in [
        (
            "node-callcount",
            node_test("assert.equal(fn.mock.callCount(), 1);"),
        ),
        (
            "node-calls-length",
            node_test("assert.strictEqual(fn.mock.calls.length, 1);"),
        ),
        (
            "jest-calls-length",
            jest_test("expect(fn.mock.calls.length).toBe(1);"),
        ),
    ] {
        assert_eq!(
            notify_class(label, &source)?,
            ExposureClass::WeaklyExposed,
            "{label}"
        );
    }
    Ok(())
}

#[test]
fn an_aliased_mock_call_count_is_not_an_argument_pin() -> Result<(), String> {
    let source = node_test("const calls = fn.mock.calls; assert.equal(calls.length, 1);");
    assert_eq!(
        notify_class("count-alias", &source)?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn an_optional_mock_call_count_is_not_an_argument_pin() -> Result<(), String> {
    let source = node_test("assert.equal(fn?.mock.calls.length, 1);");
    assert_eq!(
        notify_class("count-optional", &source)?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn a_computed_mock_call_count_is_not_an_argument_pin() -> Result<(), String> {
    let source = node_test("assert.equal(fn[\"mock\"][\"calls\"][\"length\"], 1);");
    assert_eq!(
        notify_class("count-computed", &source)?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn an_added_call_keeps_the_count_because_the_count_sees_it() -> Result<(), String> {
    let source = node_test("assert.equal(fn.mock.callCount(), 1);");
    assert_eq!(
        notify_class_for("added-call", &source, None)?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn a_pin_on_the_recorded_arguments_still_exposes_the_change() -> Result<(), String> {
    let source = node_test("assert.deepEqual(fn.mock.calls[0].arguments, [8]);");
    assert_eq!(notify_class("args-pin", &source)?, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn only_the_classifier_demotes_a_count_so_other_families_keep_it() {
    let tests = extract_tests(
        Path::new("tests/notify.test.ts"),
        &node_test("assert.equal(fn.mock.callCount(), 2);"),
    );
    let assertions: Vec<_> = tests
        .iter()
        .flat_map(|test| test.assertions.iter())
        .collect();
    assert_eq!(assertions.len(), 1);
    assert_eq!(assertions[0].oracle_kind, OracleKind::ExactValue);
    assert_eq!(assertions[0].oracle_strength, OracleStrength::Strong);
    assert!(mock_call_count_assertion(assertions[0], &tests[0]));
}

#[test]
fn an_expression_that_is_not_a_plain_mock_count_is_left_alone() {
    for assertion in [
        "assert.equal(counter.count(), 1);",
        "assert.equal(fn.callCounts, 1);",
        "assert.equal(fn.callCount.value, 1);",
        "assert.equal(fn.callCount(1), 1);",
        "assert.equal(fn.getCalls()[0].length, 1);",
        "assert.equal(fn.mock.callCount() + 1, 2);",
        "assert.equal(fn.mock.callCount[\"()\"], 1);",
        "assert.equal(fn.mock.calls[0].arguments.length, 1);",
    ] {
        let tests = extract_tests(Path::new("tests/notify.test.ts"), &node_test(assertion));
        let found: Vec<_> = tests
            .iter()
            .flat_map(|test| test.assertions.iter())
            .collect();
        assert_eq!(found.len(), 1, "{assertion}");
        assert!(
            !mock_call_count_assertion(found[0], &tests[0]),
            "{assertion}"
        );
    }
}

#[test]
fn more_mock_call_count_paths_and_aliases_are_not_argument_pins() -> Result<(), String> {
    for (index, assertion) in [
        "const m = fn.mock; const calls = m.calls; const n = calls.length; assert.equal(n, 1);",
        "const m = fn[\"mock\"]; assert.equal(m.callCount(), 1);",
        "assert.equal(fn.mock?.callCount?.(), 1);",
        "assert.equal(fn?.[\"mock\"]?.calls?.length, 1);",
        "assert.equal(fn[\"mo\\u0063k\"].calls.length, 1);",
        "const calls = fn.mock.calls; { assert.equal(calls.length, 1); }",
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(
            notify_class(&format!("count-path-{index}"), &node_test(assertion))?,
            ExposureClass::WeaklyExposed,
            "{assertion}"
        );
    }
    Ok(())
}

#[test]
fn new_mock_call_count_spellings_preserve_added_call_credit() -> Result<(), String> {
    for assertion in [
        "const calls = fn.mock.calls; assert.equal(calls.length, 1);",
        "assert.equal(fn?.mock.calls.length, 1);",
        "assert.equal(fn[\"mock\"].calls.length, 1);",
    ] {
        assert_eq!(
            notify_class_for("added-count-path", &node_test(assertion), None)?,
            ExposureClass::Exposed,
            "{assertion}"
        );
    }
    Ok(())
}

#[test]
fn mock_call_count_aliases_do_not_absorb_argument_pins_or_other_values() -> Result<(), String> {
    let source =
        node_test("const calls = fn[\"mock\"].calls; assert.deepEqual(calls[0].arguments, [8]);");
    assert_eq!(
        notify_class("alias-argument-pin", &source)?,
        ExposureClass::Exposed
    );
    for assertion in [
        "const calls = [8]; assert.equal(calls.length, 1);",
        "const calls = \"fn.mock.calls\"; assert.equal(calls.length, 13);",
        "const calls = fn.mock.calls; { const calls = [8]; assert.equal(calls.length, 1); }",
        "const key = \"arguments\"; assert.equal(fn.mock.calls[0][key].length, 1);",
    ] {
        let tests = extract_tests(Path::new("tests/notify.test.ts"), &node_test(assertion));
        assert_eq!(tests.len(), 1, "{assertion}");
        assert_eq!(tests[0].assertions.len(), 1, "{assertion}");
        assert!(
            !mock_call_count_assertion(&tests[0].assertions[0], &tests[0]),
            "{assertion}"
        );
    }
    Ok(())
}

#[test]
fn called_times_matchers_already_keep_mock_call_count_evidence_weak() -> Result<(), String> {
    assert_eq!(
        notify_class(
            "called-times",
            &jest_test("expect(fn).toHaveBeenCalledTimes(1);")
        )?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn named_callback_mock_call_count_aliases_use_body_order() -> Result<(), String> {
    let header = "import { test, mock } from \"node:test\";\nimport assert from \"node:assert/strict\";\nimport { notify } from \"../src/notify\";\n";
    let callback = "function notifyCallback() {\n const fn = mock.fn();\n notify(4, { send: fn });\n const calls = fn.mock.calls;\n assert.equal(calls.length, 1);\n}\n";
    let registration = "test(\"notify\", notifyCallback);\n";
    for source in [
        format!("{header}{callback}{registration}"),
        format!("{header}{registration}{callback}"),
    ] {
        assert_eq!(
            notify_class("named-count-alias", &source)?,
            ExposureClass::WeaklyExposed
        );
    }
    Ok(())
}

#[test]
fn a_late_mock_call_count_binding_still_is_not_an_argument_pin() {
    let source = node_test("assert.equal(calls.length, 1); const calls = fn.mock.calls;");
    let tests = extract_tests(Path::new("tests/notify.test.ts"), &source);
    assert_eq!(tests.len(), 1);
    assert_eq!(mock_call_count_assertions(&tests[0]), vec![true]);
}

#[test]
fn mock_call_count_batch_preserves_many_ordinary_argument_pins() {
    let pins = "assert.equal(fn.mock.calls[0].arguments[0], 8);\n".repeat(1000);
    let source = node_test(&pins);
    let tests = extract_tests(Path::new("tests/notify.test.ts"), &source);
    assert_eq!(tests.len(), 1);
    assert_eq!(tests[0].assertions.len(), 1000);
    assert_eq!(mock_call_count_assertions(&tests[0]), vec![false; 1000]);
}

#[test]
fn a_long_receiver_does_not_resurrect_mock_call_count_credit() {
    let assertion = format!(
        "assert.equal(fn.{}mock.calls.length, 1);",
        "nested.".repeat(100)
    );
    let tests = extract_tests(Path::new("tests/notify.test.ts"), &node_test(&assertion));
    assert_eq!(tests.len(), 1);
    assert_eq!(mock_call_count_assertions(&tests[0]), vec![true]);
}

#[test]
fn shadowed_argument_pin_keeps_credit_beside_an_unused_mock_call_count() -> Result<(), String> {
    let source = node_test(
        "const count = fn.mock.calls.length; { const count = fn.mock.calls[0].arguments[0]; assert.equal(count, 8); }",
    );
    assert_eq!(
        notify_class("shadowed-argument-pin", &source)?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn unused_callback_mentions_do_not_steal_mock_call_count_alias_identity() -> Result<(), String> {
    for assertion in [
        "const unused = () => console.log(calls.length); const calls = fn.mock.calls; assert.equal(calls.length, 1);",
        "const unused = () => console.log(count); const count = fn.mock.calls.length; assert.equal(count, 1);",
        "const unused = () => assert.equal(calls.length, 1); const calls = fn.mock.calls; assert.equal(calls.length, 1);",
    ] {
        assert_eq!(
            notify_class("unused-mention-count", &node_test(assertion))?,
            ExposureClass::WeaklyExposed,
            "{assertion}"
        );
    }
    Ok(())
}

#[test]
fn admitted_nested_mock_call_count_aliases_are_not_argument_pins() -> Result<(), String> {
    for assertion in [
        "const calls = fn.mock.calls; expect(calls.length).toBe(1);",
        "const count = fn.mock.calls.length; expect(count).toBe(1);",
        "const calls = fn[\"mock\"][\"calls\"]; const count = calls[\"length\"]; expect(count).toBe(1);",
        "const count = fn?.mock.calls.length; expect(count).toBe(1);",
    ] {
        let source = done_test(assertion);
        let tests = extract_tests(Path::new("tests/notify.test.ts"), &source);
        assert_eq!(tests.len(), 1, "{assertion}");
        assert_eq!(tests[0].assertions.len(), 1, "{assertion}");
        assert_eq!(
            notify_class("nested-count-alias", &source)?,
            ExposureClass::WeaklyExposed,
            "{assertion}"
        );
    }
    Ok(())
}

#[test]
fn nested_mock_call_count_aliases_preserve_argument_and_added_call_credit() -> Result<(), String> {
    assert_eq!(
        notify_class(
            "nested-argument-pin",
            &done_test("const calls = fn.mock.calls; expect(calls[0][0]).toBe(8);")
        )?,
        ExposureClass::Exposed
    );
    assert_eq!(
        notify_class_for(
            "nested-added-call",
            &done_test("const calls = fn.mock.calls; expect(calls.length).toBe(1);"),
            None,
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn unused_nested_mock_call_count_alias_does_not_capture_an_outer_argument_pin() -> Result<(), String>
{
    let source = "import { notify } from \"../src/notify\";\nlet count = 0;\nit(\"notify\", () => {\n const fn = jest.fn((value: number) => { count = value; });\n notify(4, {send: fn});\n const unused = () => { const count = fn.mock.calls.length; };\n expect(count).toBe(8);\n});\n";
    let tests = extract_tests(Path::new("tests/notify.test.ts"), source);
    assert_eq!(tests.len(), 1);
    assert_eq!(tests[0].assertions.len(), 1);
    assert_eq!(mock_call_count_assertions(&tests[0]), vec![false]);
    assert_eq!(
        notify_class("nested-alias-scope-refusal", source)?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn nested_mock_call_count_aliases_resolve_forward_captures() -> Result<(), String> {
    let source = "import { notify } from \"../src/notify\";\nit(\"notify\", done => {\n const fn = jest.fn();\n notify(4, {send: fn});\n setTimeout(() => {\n const count = calls.length;\n expect(count).toBe(1);\n done();\n }, 0);\n const calls = fn.mock.calls;\n});\n";
    assert_eq!(
        notify_class("nested-forward-count-alias", source)?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn mock_call_count_alias_dependencies_refuse_cycles_and_keep_long_chains() {
    let tests = extract_tests(
        Path::new("tests/notify.test.ts"),
        &node_test("const calls = count; const count = calls; assert.equal(count, 1);"),
    );
    assert_eq!(tests.len(), 1);
    assert_eq!(tests[0].assertions.len(), 1);
    assert_eq!(mock_call_count_assertions(&tests[0]), vec![false]);

    let mut aliases = String::from("const calls0 = fn.mock.calls;\n");
    for index in 1..=256 {
        aliases.push_str(&format!("const calls{index} = calls{};\n", index - 1));
    }
    aliases.push_str("assert.equal(calls256.length, 1);");
    let tests = extract_tests(Path::new("tests/notify.test.ts"), &node_test(&aliases));
    assert_eq!(tests.len(), 1);
    assert_eq!(tests[0].assertions.len(), 1);
    assert_eq!(mock_call_count_assertions(&tests[0]), vec![true]);
}

#[test]
fn capped_mock_call_count_alias_receivers_do_not_become_identifier_dependencies()
-> Result<(), String> {
    for (suffix, observation) in [
        (".calls.length", "count"),
        (".calls", "count.length"),
        ("", "count.calls.length"),
    ] {
        let source = node_test(&format!(
            "fn.nested = fn; const count = fn.{}mock{suffix}; const nested = count; assert.equal({observation}, 1);",
            "nested.".repeat(100)
        ));
        assert_eq!(
            notify_class("capped-count-alias-root", &source)?,
            ExposureClass::WeaklyExposed,
            "{suffix}"
        );
    }
    Ok(())
}

#[test]
fn unconditional_block_mock_call_count_aliases_are_not_argument_pins() -> Result<(), String> {
    for assertion in [
        "{ const calls = fn.mock.calls; assert.equal(calls.length, 1); }",
        "{ const count = fn.mock.calls.length; assert.equal(count, 1); }",
        "{ const calls = fn?.[\"mock\"][\"calls\"]; assert.equal(calls[\"length\"], 1); }",
        "{ { const count = fn.mock.callCount?.(); assert.equal(count, 1); } }",
    ] {
        let source = node_test(assertion);
        let tests = extract_tests(Path::new("tests/notify.test.ts"), &source);
        assert_eq!(tests.len(), 1, "{assertion}");
        assert_eq!(tests[0].assertions.len(), 1, "{assertion}");
        assert_eq!(
            notify_class("block-count-alias", &source)?,
            ExposureClass::WeaklyExposed,
            "{assertion}"
        );
        assert_eq!(mock_call_count_assertions(&tests[0]), vec![true]);
    }
    Ok(())
}

#[test]
fn unconditional_block_mock_call_count_aliases_preserve_argument_and_added_call_credit()
-> Result<(), String> {
    let argument =
        node_test("{ const calls = fn.mock.calls; assert.equal(calls[0].arguments[0], 8); }");
    let tests = extract_tests(Path::new("tests/notify.test.ts"), &argument);
    assert_eq!(tests.len(), 1);
    assert_eq!(tests[0].assertions.len(), 1);
    assert_eq!(mock_call_count_assertions(&tests[0]), vec![false]);
    assert_eq!(
        notify_class("block-argument-pin", &argument)?,
        ExposureClass::Exposed
    );
    assert_eq!(
        notify_class_for(
            "block-added-call",
            &node_test("{ const calls = fn.mock.calls; assert.equal(calls.length, 1); }"),
            None,
        )?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn worker_refusal_falls_back_to_textual_mock_count_demotion() {
    let source = node_test(
        "assert.equal(fn.mock.calls.length, 1); assert.equal(fn.mock.callCount(), 1); assert.deepEqual(fn.mock.calls[0].arguments, [8]);",
    );
    let mut tests = extract_tests(Path::new("tests/notify.test.ts"), &source);
    assert_eq!(tests.len(), 1);
    assert_eq!(tests[0].assertions.len(), 3);
    // Force parse_on_worker's nesting-budget refusal without losing the
    // already-extracted assertions.
    tests[0].body_text = "(".repeat(3000);
    assert_eq!(
        mock_call_count_assertions(&tests[0]),
        vec![true, true, false]
    );
}

#[test]
fn worker_refusal_fallback_demotes_plain_sinon_counts_only() {
    let source = sinon_test(
        "assert.equal(fn.callCount, 1); assert.equal(fn.callCount(), 1); assert.equal(fn.getCalls().length, 1); assert.equal(fn?.callCount, 1); assert.equal(fn.firstCall.args[0], 8); assert.equal(fn.args.length, 1); assert.equal(fn.calls.count(), 1); assert.equal(fn.firstCall.args.length, 1);",
    );
    let mut tests = extract_tests(Path::new("tests/notify.test.ts"), &source);
    assert_eq!(tests.len(), 1);
    assert_eq!(tests[0].assertions.len(), 8);
    tests[0].body_text = "(".repeat(3000);
    assert_eq!(
        mock_call_count_assertions(&tests[0]),
        vec![true, true, true, false, false, true, true, false]
    );
}

#[test]
fn unused_block_mock_call_count_alias_does_not_capture_an_outer_argument_pin() -> Result<(), String>
{
    let source = "import { test, mock } from \"node:test\";\nimport assert from \"node:assert/strict\";\nimport { notify } from \"../src/notify\";\nlet count = 0;\ntest(\"notify\", () => {\n const fn = mock.fn((value: number) => { count = value; });\n notify(4, {send: fn});\n { const count = fn.mock.calls.length; }\n assert.equal(count, 8);\n});\n";
    let tests = extract_tests(Path::new("tests/notify.test.ts"), source);
    assert_eq!(tests.len(), 1);
    assert_eq!(tests[0].assertions.len(), 1);
    assert_eq!(mock_call_count_assertions(&tests[0]), vec![false]);
    assert_eq!(
        notify_class("block-alias-scope-refusal", source)?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn sinon_style_call_counts_are_mock_counts() {
    for assertion in [
        "assert.equal(fn.callCount, 1);",
        "assert.equal(fn.callCount(), 1);",
        "assert.equal(fn?.callCount, 1);",
        "assert.equal(fn[\"callCount\"], 1);",
        "assert.equal(spies.send.callCount, 1);",
        "assert.equal(fn.getCalls().length, 1);",
        "assert.equal(fn.args.length, 1);",
        "assert.equal(fn.calls.count(), 1);",
        "const n = fn.callCount; assert.equal(n, 1);",
    ] {
        let tests = extract_tests(Path::new("tests/notify.test.ts"), &sinon_test(assertion));
        let found: Vec<_> = tests
            .iter()
            .flat_map(|test| test.assertions.iter())
            .collect();
        assert_eq!(found.len(), 1, "{assertion}");
        assert!(
            mock_call_count_assertion(found[0], &tests[0]),
            "{assertion}"
        );
    }
}

/// #13766: one call's `args.length` is that call's arity, a discriminator for
/// an added or dropped argument, so only the spy's own `args.length` counts.
#[test]
fn single_call_arity_is_not_a_mock_count() {
    for assertion in [
        "assert.equal(fn.firstCall.args.length, 1);",
        "assert.equal(fn.lastCall.args.length, 1);",
        "assert.equal(fn.getCall(0).args.length, 1);",
        "assert.equal(fn.calls.mostRecent().args.length, 1);",
    ] {
        let tests = extract_tests(Path::new("tests/notify.test.ts"), &sinon_test(assertion));
        let found: Vec<_> = tests
            .iter()
            .flat_map(|test| test.assertions.iter())
            .collect();
        assert_eq!(found.len(), 1, "{assertion}");
        assert!(
            !mock_call_count_assertion(found[0], &tests[0]),
            "{assertion}"
        );
    }
}

#[test]
fn sinon_style_call_counts_do_not_credit_a_changed_side_effect() -> Result<(), String> {
    for (index, assertion) in [
        "assert.equal(fn.callCount, 1);",
        "assert.equal(fn.callCount(), 1);",
        "assert.equal(fn.getCalls().length, 1);",
        "assert.equal(fn.args.length, 1);",
        "assert.equal(fn.calls.count(), 1);",
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(
            notify_class(&format!("sinon-count-{index}"), &sinon_test(assertion))?,
            ExposureClass::WeaklyExposed,
            "{assertion}"
        );
    }
    // A non-count pin on the same call keeps its reading.
    assert_ne!(
        notify_class(
            "sinon-count-pin",
            &sinon_test("assert.equal(fn.firstCall.args[0], 8);")
        )?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}
