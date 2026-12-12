//! RIPR-SPEC-0250 rule 4 (#18986). Replay the same return edit with each
//! matcher shape in isolation so a stronger sibling cannot hide a weak one.

#![cfg(feature = "lang-typescript")]

use serde_json::Value;
use std::{error::Error, fs, process::Command};

const VITEST: &str = "import { test, expect } from 'vitest';";

fn finding(imports: &str, test: &str, array: bool) -> Result<Value, Box<dyn Error>> {
    let workspace = tempfile::tempdir()?;
    let root = workspace.path();
    fs::create_dir(root.join("src"))?;
    fs::create_dir(root.join("test"))?;
    fs::write(
        root.join("package.json"),
        r#"{"private":true,"type":"module","devDependencies":{"vitest":"^1.5.3"}}"#,
    )?;
    let value = if array {
        "[str.toUpperCase(), '?']"
    } else {
        "str.toUpperCase() + '?'"
    };
    let source = format!("export function shout(str: string) {{\n  return {value};\n}}\n");
    fs::write(root.join("src/index.ts"), source)?;
    fs::write(
        root.join("test/a.test.ts"),
        format!("{imports}\nimport {{ shout }} from '../src';\n{test}\n"),
    )?;
    fs::write(
        root.join("diff.patch"),
        format!(
            "diff --git a/src/index.ts b/src/index.ts\n--- a/src/index.ts\n+++ b/src/index.ts\n@@ -1,3 +1,3 @@\n export function shout(str: string) {{\n-  return {};\n+  return {value};\n }}\n",
            value.replace('?', "!")
        ),
    )?;
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--root", ".", "--diff", "diff.patch", "--json"])
        .output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout)?;
    let [finding] = report["findings"]
        .as_array()
        .ok_or("missing findings")?
        .as_slice()
    else {
        return Err(format!("expected one finding for {test}: {}", report["summary"]).into());
    };
    Ok(finding.clone())
}

#[test]
fn vitest_string_match_object_observes_the_changed_return() -> Result<(), Box<dyn Error>> {
    for (array, test) in [
        (
            false,
            "test('literal', () => { expect(shout('b')).toMatchObject('B!'); });",
        ),
        (
            false,
            "test.each([['a','A!'],['foo','FOO!']])('%s', (input, expected) => { expect(shout(input)).toMatchObject(expected); });",
        ),
        (
            true,
            "test.each([['a',['A','!']],['foo',['FOO','!']]])('%s', (input, expected) => { expect(shout(input)).toMatchObject(expected); });",
        ),
        (true, "test('array', () => { expect(shout('b')).toMatchObject(['B', '!']); });"),
        (true, "test.each([['a',['A','!']], ['foo',['FOO','!'],[]]])('%s', (input, expected, extra?) => {
            if (extra) {
                expect(shout(input, extra)).toMatchObject(expected);
            } else {
                expect(shout(input)).toMatchObject(expected);
            }
        });"),
        (true, "test.each([['a',['A','!'],[]]])('%s', (input, expected, extra?) => {
            if (extra) { expect(shout(input, extra)).toMatchObject(expected); }
            else { return; }
        });"),
        (true, "test.each([['a',['A','!']]])('%s', (input, expected, extra?) => {
            if (extra) { return; }
            else { expect(shout(input)).toMatchObject(expected); }
        });"),
    ] {
        let row = finding(VITEST, test, array)?;
        assert_eq!(
            row["classification"], "exposed",
            "{test}: {}",
            row["evidence_path"]
        );
        let oracle = &row["related_tests"][0];
        assert_eq!(oracle["oracle_kind"], "exact_value", "{test}");
        assert_eq!(oracle["oracle_strength"], "strong", "{test}");
        assert_eq!(oracle["oracle"], "expect(...).toMatchObject(...)", "{test}");
        let evidence = row["evidence"].to_string();
        assert!(!evidence.contains("typescript_match_object_scalar_unresolved"));
        assert!(!evidence.contains("typescript_dynamic_assertion_unresolved"));
        assert!(!evidence.contains("typescript_table_case_unresolved"));
    }
    Ok(())
}

#[test]
fn match_object_requires_vitest_and_literal_string_elements() -> Result<(), Box<dyn Error>> {
    let positive = "expect(shout('b')).toMatchObject('B!');";
    for (imports, body) in [
        ("import { test, expect } from '@jest/globals';", positive),
        ("", positive),
        ("import type { expect } from 'vitest';", positive),
        ("export { expect } from 'vitest';", positive),
        (
            VITEST,
            "const expect = local; expect(shout('b')).toMatchObject('B!');",
        ),
        (
            VITEST,
            "expect.extend(custom); expect(shout('b')).toMatchObject('B!');",
        ),
        (
            VITEST,
            "expect.addEqualityTesters(custom); expect(shout('b')).toMatchObject('B!');",
        ),
        (VITEST, "expect(shout('b')).not.toMatchObject('B!');"),
        (
            VITEST,
            "await expect(shout('b')).resolves.toMatchObject('B!');",
        ),
        (
            VITEST,
            "await expect(shout('b')).rejects.toMatchObject('B!');",
        ),
        (VITEST, "expect(shout('b')).toMatchObject('B!', extra);"),
        (VITEST, "expect(shout('b')).toMatchObject(['B!', 1]);"),
        (VITEST, "expect(shout('b')).toMatchObject([['B!']]);"),
        (VITEST, "expect(shout('b')).toMatchObject(expected);"),
        (VITEST, "expect(shout('b')).toMatchObject({ name: 'B!' });"),
        (
            VITEST,
            "expect(shout('b')).toMatchObject([{ name: 'B!' }]);",
        ),
        (VITEST, "expect(shout('b')).toMatchObject(['B!', ...rest]);"),
        (VITEST, "expect(shout('b')).toMatchObject(['B!', ,]);"),
        (VITEST, "expect(typeof shout('b')).toMatchObject('string');"),
    ] {
        let row = finding(
            imports,
            &format!("test('control', async () => {{ {body} }});"),
            false,
        )?;
        assert_ne!(row["classification"], "exposed", "{imports} {body}");
        assert_ne!(
            row["related_tests"][0]["oracle_kind"], "exact_value",
            "{imports} {body}"
        );
    }
    Ok(())
}

#[test]
fn array_rows_require_one_safe_read_in_the_selected_branch() -> Result<(), Box<dyn Error>> {
    for test in [
        "test.each([['a',['A','!']]])('%s', (input, expected) => { expected.push('x'); expect(shout(input)).toMatchObject(expected); });",
        "test.each([['a',['A','!']]])('%s', (input, expected) => { expect(shout(input, expected)).toMatchObject(expected); });",
        "test.each([['a',['A','!']],['foo',[dynamic]]])('%s', (input, expected) => { expect(shout(input)).toMatchObject(expected); });",
        "test.each([['a',['A','!']],['foo',['FOO','!'],'x']])('%s', (input, expected, extra?) => {
            if (extra) { expect(shout(input, extra)).toMatchObject(expected); }
            else { expect(shout(input)).toMatchObject(expected); }
        });",
        "test.each([['a',['A','!']],['foo',['FOO','!'],[]]])('%s', (input, expected, extra?) => {
            if (extra) { expect(shout(input, extra)).toMatchObject(expected); }
            else { expected.push('x'); expect(shout(input)).toMatchObject(expected); }
        });",
    ] {
        let row = finding(VITEST, test, true)?;
        assert_ne!(row["classification"], "exposed", "{test}");
        assert_eq!(
            row["related_tests"][0]["oracle_kind"], "relational_check",
            "{test}"
        );
    }
    Ok(())
}
