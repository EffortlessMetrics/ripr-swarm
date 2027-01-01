//! #17576: RIPR-SPEC-0243 rule 10 payloads beyond the all-literal object.
//! A `node:assert` built-in error instance (`new TypeError("x")`) and an
//! AVA expectation object that pairs `message` with `instanceOf` compare
//! the message by equality; the broad-error next step names the runner's
//! own assertion form.
//!
//! The subject is rule 4's `throw new Error("empty")` becoming
//! `throw new Error("blank")`. Each end-to-end test first checks the parsed
//! assertion, so a fixture slip cannot pass on nothing.

use super::*;
use crate::analysis::language::typescript::oracle::throws_advice::{
    ThrowsAdviceForm, broad_error_recommendation, throws_advice_form,
};

const OWNER: &str = "export function parse(s: string): string {\n  if (s === \"\") {\n    throw new Error(\"blank\");\n  }\n  return s;\n}\n";
const ADDED: (usize, &str) = (3, "    throw new Error(\"blank\");");
const REMOVED: &str = "    throw new Error(\"empty\");";

const NODE_IMPORTS: &str =
    "import { test } from \"node:test\";\nimport assert from \"node:assert\";";
const AVA_IMPORTS: &str = "import test from \"ava\";";

fn test_source(imports: &str, call: &str) -> String {
    format!(
        "{imports}\nimport {{ parse }} from \"../src/lib\";\n\ntest(\"parse\", async t => {{\n  {call};\n}});\n"
    )
}

fn parsed_tests(label: &str, imports: &str, call: &str) -> Result<Vec<TypeScriptTest>, String> {
    let tests = extract_tests(
        Path::new("tests/parse.test.ts"),
        &test_source(imports, call),
    );
    if tests.len() != 1 {
        return Err(format!("{label}: expected one test, got {tests:?}"));
    }
    Ok(tests)
}

fn only_assertion(label: &str, imports: &str, call: &str) -> Result<TypeScriptAssertion, String> {
    let tests = parsed_tests(label, imports, call)?;
    let [assertion] = tests[0].assertions.as_slice() else {
        return Err(format!(
            "{label}: expected one assertion, got {:?}",
            tests[0].assertions
        ));
    };
    Ok(assertion.clone())
}

fn class_for(label: &str, imports: &str, call: &str) -> Result<(ExposureClass, String), String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/lib.ts"), OWNER)?;
    ts_write_file(
        &root.join("tests/parse.test.ts"),
        &test_source(imports, call),
    )?;
    let changed = ChangedFile {
        path: PathBuf::from("src/lib.ts"),
        added_lines: vec![crate::analysis::diff::ChangedLine {
            line: ADDED.0,
            text: ADDED.1.to_string(),
            new_side_line: ADDED.0,
        }],
        removed_lines: vec![crate::analysis::diff::ChangedLine {
            line: ADDED.0,
            text: REMOVED.to_string(),
            new_side_line: ADDED.0,
        }],
    };
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed],
    );
    let _ = std::fs::remove_dir_all(&root);
    let finding = result?
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.line == ADDED.0)
        .ok_or_else(|| format!("{label}: expected a finding on the changed line"))?;
    Ok((
        finding.class,
        finding.recommended_next_step.unwrap_or_default(),
    ))
}

#[test]
fn a_node_assert_builtin_error_instance_reads_as_an_exact_error() -> Result<(), String> {
    for (label, call, kind, expected) in [
        (
            "throws",
            "assert.throws(() => parse(\"\"), new TypeError(\"blank\"))",
            TypeScriptErrorPayloadKind::AssertThrowsObject,
            "new TypeError(\"blank\")",
        ),
        (
            "context-assert",
            "t.assert.throws(() => parse(\"\"), new Error('blank'))",
            TypeScriptErrorPayloadKind::AssertThrowsObject,
            "new Error('blank')",
        ),
        (
            "rejects",
            "await assert.rejects(async () => parse(\"\"), new RangeError(\"blank\"))",
            TypeScriptErrorPayloadKind::AssertRejectsObject,
            "new RangeError(\"blank\")",
        ),
        (
            "comment-inside",
            "assert.throws(() => parse(\"\"), new Error(/* \"x\" */ \"blank\"))",
            TypeScriptErrorPayloadKind::AssertThrowsObject,
            "new Error(\"blank\")",
        ),
    ] {
        let assertion = only_assertion(label, NODE_IMPORTS, call)?;
        assert_eq!(
            assertion.oracle_kind,
            OracleKind::ExactErrorVariant,
            "{label}"
        );
        let payload = assertion
            .error_payload
            .ok_or_else(|| format!("{label}: expected an error payload"))?;
        assert_eq!(payload.kind, kind, "{label}");
        assert_eq!(payload.expected, expected, "{label}");
    }
    Ok(())
}

#[test]
fn other_node_assert_error_instances_stay_broad() -> Result<(), String> {
    for (label, call) in [
        (
            "user-class",
            "assert.throws(() => parse(\"\"), new ParseError(\"blank\"))",
        ),
        (
            "no-message",
            "assert.throws(() => parse(\"\"), new Error())",
        ),
        (
            "second-argument",
            "assert.throws(() => parse(\"\"), new Error(\"blank\", { cause: 1 }))",
        ),
        (
            "variable-message",
            "assert.throws(() => parse(\"\"), new Error(expected))",
        ),
        (
            "template-message",
            "assert.throws(() => parse(\"\"), new Error(`blank ${n}`))",
        ),
        (
            "member-class",
            "assert.throws(() => parse(\"\"), new errors.TypeError(\"blank\"))",
        ),
        ("class-only", "assert.throws(() => parse(\"\"), TypeError)"),
    ] {
        let assertion = only_assertion(label, NODE_IMPORTS, call)?;
        assert_eq!(assertion.oracle_kind, OracleKind::BroadError, "{label}");
        assert!(assertion.error_payload.is_none(), "{label}");
    }
    Ok(())
}

#[test]
fn an_ava_instance_of_with_a_message_reads_as_an_exact_error() -> Result<(), String> {
    for (label, call, kind) in [
        (
            "throws",
            "t.throws(() => parse(\"\"), { instanceOf: Error, message: \"blank\" })",
            TypeScriptErrorPayloadKind::AvaThrowsObject,
        ),
        (
            "message-first",
            "t.throws(() => parse(\"\"), { message: \"blank\", instanceOf: Error })",
            TypeScriptErrorPayloadKind::AvaThrowsObject,
        ),
        (
            "throws-async",
            "await t.throwsAsync(async () => parse(\"\"), { instanceOf: Error, message: \"blank\" })",
            TypeScriptErrorPayloadKind::AvaThrowsAsyncObject,
        ),
    ] {
        let assertion = only_assertion(label, AVA_IMPORTS, call)?;
        assert_eq!(
            assertion.oracle_kind,
            OracleKind::ExactErrorVariant,
            "{label}"
        );
        let payload = assertion
            .error_payload
            .ok_or_else(|| format!("{label}: expected an error payload"))?;
        assert_eq!(payload.kind, kind, "{label}");
        assert_eq!(
            payload.expected, "{ instanceOf: Error, message: \"blank\" }",
            "{label}"
        );
    }
    // `instanceOf` alone pins no message.
    let class_only = only_assertion(
        "class-only",
        AVA_IMPORTS,
        "t.throws(() => parse(\"\"), { instanceOf: Error })",
    )?;
    assert_eq!(class_only.oracle_kind, OracleKind::BroadError);
    Ok(())
}

#[test]
fn an_error_instance_credits_only_a_separating_message_and_class() -> Result<(), String> {
    let (credited, _) = class_for(
        "node-instance-new",
        NODE_IMPORTS,
        "assert.throws(() => parse(\"\"), new Error(\"blank\"))",
    )?;
    assert_eq!(credited, ExposureClass::Exposed);

    // `TypeError` is neither side's class: the check fails on both.
    let (wrong_class, next) = class_for(
        "node-instance-wrong-class",
        NODE_IMPORTS,
        "assert.throws(() => parse(\"\"), new TypeError(\"blank\"))",
    )?;
    assert_eq!(wrong_class, ExposureClass::WeaklyExposed, "{next}");

    // A message neither version throws separates nothing.
    let (neither, next) = class_for(
        "node-instance-neither",
        NODE_IMPORTS,
        "assert.throws(() => parse(\"\"), new Error(\"x\"))",
    )?;
    assert_eq!(neither, ExposureClass::WeaklyExposed, "{next}");
    assert!(next.contains("`assert.throws`"), "{next}");
    assert!(!next.contains("`toThrow`"), "{next}");

    let (ava, _) = class_for(
        "ava-instance-of-new",
        AVA_IMPORTS,
        "t.throws(() => parse(\"\"), { instanceOf: Error, message: \"blank\" })",
    )?;
    assert_eq!(ava, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn the_broad_error_next_step_names_the_runner_form() -> Result<(), String> {
    for (label, imports, call, form) in [
        (
            "node",
            NODE_IMPORTS,
            "assert.throws(() => parse(\"\"), TypeError)",
            ThrowsAdviceForm::NodeAssert,
        ),
        (
            "node-context",
            "import { test } from \"node:test\";",
            "t.assert.throws(() => parse(\"\"))",
            ThrowsAdviceForm::NodeAssert,
        ),
        (
            "ava",
            AVA_IMPORTS,
            "t.throws(() => parse(\"\"))",
            ThrowsAdviceForm::Ava,
        ),
        (
            "jest",
            "import { test, expect } from \"@jest/globals\";",
            "expect(() => parse(\"\")).toThrow()",
            ThrowsAdviceForm::Jest,
        ),
        (
            "jest awaited rejection",
            "import { test, expect } from \"@jest/globals\";",
            "await expect(parse(\"\")).rejects.toThrow()",
            ThrowsAdviceForm::Jest,
        ),
        (
            "jest returned rejection",
            "import { test, expect } from \"@jest/globals\";",
            "return expect(parse(\"\")).rejects.toThrow()",
            ThrowsAdviceForm::Jest,
        ),
        (
            "chai",
            "import { test } from \"node:test\";\nimport { assert } from \"chai\";",
            "assert.throws(() => parse(\"\"))",
            ThrowsAdviceForm::Other,
        ),
        (
            "node value only",
            NODE_IMPORTS,
            "assert.ok(parse(\"ok\"))",
            ThrowsAdviceForm::NodeAssert,
        ),
        (
            "ava value only",
            AVA_IMPORTS,
            "t.is(parse(\"ok\"), \"ok\")",
            ThrowsAdviceForm::Ava,
        ),
    ] {
        let tests = parsed_tests(label, imports, call)?;
        assert_eq!(throws_advice_form(&tests), form, "{label}");
    }

    let jest = broad_error_recommendation(ThrowsAdviceForm::Jest, "throws Error matching 'x'");
    assert!(jest.contains("`toThrow`"), "{jest}");
    for form in [
        ThrowsAdviceForm::NodeAssert,
        ThrowsAdviceForm::Ava,
        ThrowsAdviceForm::Other,
    ] {
        let next = broad_error_recommendation(form, "throws Error matching 'x'");
        assert!(!next.contains("toThrow"), "{form:?}: {next}");
        assert!(
            next.contains("throws Error matching 'x'"),
            "{form:?}: {next}"
        );
    }
    assert!(broad_error_recommendation(ThrowsAdviceForm::Ava, "d").contains("`t.throws`"));
    let mismatch = super::super::oracle::throws_advice::payload_callback_mismatch_recommendation(
        "parse",
        ThrowsAdviceForm::NodeAssert,
        "throws TypeError matching 'invalid media-type'",
    );
    assert!(
        mismatch.contains("callback does not call the edited function `parse`"),
        "{mismatch}"
    );
    assert!(
        mismatch.contains("assert the thrown error of a call of `parse`"),
        "{mismatch}"
    );
    assert!(
        !mismatch.contains("pass the exact expected error as the second argument"),
        "{mismatch}"
    );
    Ok(())
}
