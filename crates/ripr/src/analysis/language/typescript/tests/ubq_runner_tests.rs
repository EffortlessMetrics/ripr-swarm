//! #21703: tests written for the ubq runner (`import { assert, test } from
//! "ubqtest"`) are read, and a runner ripr does not read is named as such.

use super::*;
use crate::analysis_outcome::AnalysisLimitation;

const BIG: &str = "export function big(n: number) {\n  return n >= 10;\n}\n";
const PACKAGE: &str = r#"{"name":"x","devDependencies":{"ubqtest":"2"},"scripts":{"test":"ubq"}}"#;

/// The finding for the changed second line of `src/t.ts`, and the run's
/// limitations.
fn analyze(
    package: &str,
    source: &str,
    test: &str,
) -> Result<(Finding, Vec<AnalysisLimitation>), String> {
    let root = ts_unique_tempdir("ubq")?;
    ts_write_file(&root.join("package.json"), package)?;
    ts_write_file(&root.join("src/t.ts"), source)?;
    ts_write_file(&root.join("test/t.test.ts"), test)?;
    let changed = source.lines().nth(1).unwrap_or_default();
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines("src/t.ts", &[(2, changed)])],
    );
    let _ = std::fs::remove_dir_all(&root);
    let mut result = result?;
    let limitations = std::mem::take(&mut result.limitations);
    let finding = result
        .findings
        .into_iter()
        .next()
        .ok_or_else(|| format!("expected a finding for:\n{test}"))?;
    Ok((finding, limitations))
}

/// A file with one ubq test whose body is `body`.
fn ubq_test(options: &str, body: &str) -> String {
    format!(
        "import {{ assert, passes, spyOn, stub, test }} from 'ubqtest'\nimport {{ big }} from '../src/t.ts'\ntest('b', {options}() => {{\n  {body}\n}})\n"
    )
}

#[test]
fn ubq_assertions_read_by_their_own_strength() -> Result<(), String> {
    use ExposureClass::{Exposed, WeaklyExposed};
    for (body, class) in [
        ("assert.equal(big(10), true)", Exposed),
        ("assert.deepEqual(big(10), true)", Exposed),
        ("assert(big(10) === true)", Exposed),
        // Not at the boundary, or not the whole value.
        ("assert.equal(big(50), true)", WeaklyExposed),
        ("assert(big(10))", WeaklyExposed),
        ("assert.notEqual(big(10), false)", WeaklyExposed),
        ("assert.match(big(10), true)", WeaklyExposed),
        // ubq has no `assert.ok`: the call throws whatever the value is.
        ("assert.ok(big(10))", WeaklyExposed),
        // A failed assertion inside `passes` does not fail the test.
        (
            "passes(() => assert.equal(big(10), true)); assert(true)",
            WeaklyExposed,
        ),
        // A local `assert` is not ubq's.
        (
            "const assert = { equal() {} }; assert.equal(big(10), true)",
            WeaklyExposed,
        ),
    ] {
        let (finding, _) = analyze(PACKAGE, BIG, &ubq_test("", body))?;
        assert_eq!(finding.class, class, "{body}");
    }
    Ok(())
}

#[test]
fn a_ubq_test_that_is_skipped_or_must_fail_gives_no_credit() -> Result<(), String> {
    let check = "assert.equal(big(10), true)";
    let running = analyze(PACKAGE, BIG, &ubq_test("{ timeout: 9000 }, ", check))?.0;
    assert_eq!(running.class, ExposureClass::Exposed);
    let import = "import { assert, beforeEach, describe, test } from 'ubqtest'\nimport { big } from '../src/t.ts'\n";
    for test in [
        ubq_test("{ skip: 'later' }, ", check),
        ubq_test("{ fails: 'issue 12' }, ", check),
        format!(
            "{import}describe('g', {{ fails: 'issue 12' }}, () => {{\n  test('b', () => {{\n    {check}\n  }})\n}})\n"
        ),
        format!("{import}test('b', ({{ skip }}) => {{\n  skip('no')\n  {check}\n}})\n"),
        format!(
            "{import}beforeEach(({{ skip }}) => {{\n  skip('no')\n}})\ntest('b', () => {{\n  {check}\n}})\n"
        ),
    ] {
        let (finding, _) = analyze(PACKAGE, BIG, &test)?;
        assert!(
            !matches!(
                finding.class,
                ExposureClass::Exposed | ExposureClass::WeaklyExposed
            ),
            "{:?} for:\n{test}",
            finding.class
        );
    }
    Ok(())
}

#[test]
fn a_function_ubq_replaces_is_not_the_changed_one() -> Result<(), String> {
    let source = "export const api = { big(n: number) {\n  return n >= 10;\n} };\n";
    let test = |replace: &str| {
        ubq_test("", &format!("{replace}\n  assert.equal(api.big(10), true)"))
            .replace("{ big }", "{ api }")
    };
    let (kept, _) = analyze(PACKAGE, source, &test(""))?;
    assert_eq!(kept.related_tests.len(), 1, "the plain call relates");
    for replace in [
        "spyOn(api, 'big', () => true)",
        "spyOn(api, 'big', () => label('other'))",
        "const s = spyOn(api, 'big')\n  s.impl = () => true",
        "const s = spyOn(api, 'big')\n  s.next.push(() => true)",
        "stub(api, 'big', () => true)",
    ] {
        let (finding, _) = analyze(PACKAGE, source, &test(replace))?;
        assert!(finding.related_tests.is_empty(), "{replace}");
    }
    Ok(())
}

/// ubq tests a regex against `error.message`, never `String(error)`.
#[test]
fn a_ubq_throws_payload_reads_the_message() {
    use TypeScriptErrorPayloadKind as Kind;
    for (check, kind) in [
        (
            "assert.throws(() => big(1), /^too big$/)",
            Some(Kind::ThrowsRegex),
        ),
        (
            "assert.rejects(() => big(1), /^too big$/)",
            Some(Kind::RejectsThrowRegex),
        ),
        (
            "assert.throws(() => big(1), { message: 'too big' })",
            Some(Kind::AssertThrowsObject),
        ),
        ("assert.throws(() => big(1), /too big/)", None),
        ("assert.throws(() => big(1), RangeError)", None),
        (
            "assert.throws(() => big(1), new RangeError('too big'))",
            None,
        ),
    ] {
        let tests = extract_tests(Path::new("test/t.test.ts"), &ubq_test("", check));
        let payloads: Vec<_> = tests
            .iter()
            .flat_map(|test| &test.assertions)
            .map(|assertion| assertion.error_payload.as_ref().map(|payload| payload.kind))
            .collect();
        assert_eq!(payloads, [kind], "{check}");
    }
}

/// A package that also runs Vitest must not lend its command, or a
/// `node:assert` spelling ubq refuses, to a ubq test.
#[test]
fn a_ubq_test_takes_no_other_runners_command() -> Result<(), String> {
    let package = r#"{"name":"x","devDependencies":{"vitest":"4","ubqtest":"2"},"scripts":{"test":"vitest run && ubq"}}"#;
    let (finding, _) = analyze(package, BIG, &ubq_test("", "assert.equal(big(50), true)"))?;
    assert_eq!(finding.related_tests.len(), 1);
    for line in &finding.evidence {
        assert!(
            !line.starts_with("typescript_verify_command")
                && !line.starts_with("typescript_test_runner:"),
            "{line}"
        );
    }
    Ok(())
}

#[test]
fn an_unread_runner_is_named_instead_of_a_nested_test() -> Result<(), String> {
    let japa = "import { test } from '@japa/runner'\nimport { big } from '../src/t.ts'\ntest('b', ({ assert }) => {\n  assert.equal(big(10), true)\n})\n";
    for (package, class) in [
        (
            r#"{"name":"x","devDependencies":{"@japa/runner":"5"}}"#,
            ExposureClass::StaticUnknown,
        ),
        (
            r#"{"name":"x","devDependencies":{"vitest":"4"}}"#,
            ExposureClass::NoStaticPath,
        ),
    ] {
        let (finding, limitations) = analyze(package, BIG, japa)?;
        assert_eq!(finding.class, class, "{package}");
        let text = format!("{limitations:?}");
        assert!(
            text.contains("imported from a module ripr does not read as a test runner"),
            "{text}"
        );
        assert!(!text.contains("nested body"), "{text}");
        assert!(!text.contains("plain string titles"), "{text}");
    }
    // A test ripr could not index for its shape keeps the shape's wording.
    let nested = "import { test } from 'vitest'\nimport { big } from '../src/t.ts'\nfunction later() {\n  test('b', () => {\n    big(10)\n  })\n}\nwindow.onload = later\n";
    let (_, limitations) = analyze(r#"{"devDependencies":{"vitest":"4"}}"#, BIG, nested)?;
    let text = format!("{limitations:?}");
    assert!(
        text.contains("nested body") && text.contains("plain string titles"),
        "{text}"
    );
    Ok(())
}

#[test]
fn a_static_method_ubq_replaces_anywhere_in_the_file_is_not_credited() -> Result<(), String> {
    let source = "export class C { static big(n: number) {\n  return n >= 10;\n} }\n";
    let file = |import: &str, setup: &str, body: &str| {
        format!(
            "import {{ {import} }} from 'ubqtest'\nimport {{ C }} from '../src/t.ts'\n{setup}\ntest('b', () => {{\n  {body}assert.equal(C.big(10), true)\n}})\n"
        )
    };
    let all = "assert, beforeEach, spyOn, stub, test";
    for unused in ["", "beforeEach(() => { spyOn(console, 'log', () => {}) })"] {
        let (finding, _) = analyze(PACKAGE, source, &file(all, unused, ""))?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{unused}");
    }
    let hook = "beforeEach(() => { spyOn(C, 'big', () => true) })";
    for (import, setup, body) in [
        (all, hook, ""),
        (all, "spyOn(C, 'big', () => true)", ""),
        (all, "beforeEach(() => { stub(C, 'big', () => true) })", ""),
        (all, "beforeEach(() => { C.big = () => true })", ""),
        (
            all,
            "beforeEach(() => { const s = spyOn(C, 'big'); s.impl = () => true })",
            "",
        ),
        (
            all,
            "const fake = (key) => spyOn(C, key, () => true)",
            "fake('big'); ",
        ),
        (all, "", "spyOn<typeof C, 'big'>(C, 'big', () => true); "),
        (
            "assert, spyOn as watch, test",
            "",
            "watch(C, 'big', () => true); ",
        ),
        (
            "assert, stub as put, test",
            "",
            "put(C, 'big', () => true); ",
        ),
    ] {
        let test = file(import, setup, body);
        let (finding, _) = analyze(PACKAGE, source, &test)?;
        assert!(
            !matches!(
                finding.class,
                ExposureClass::Exposed | ExposureClass::WeaklyExposed
            ),
            "{:?} for:\n{test}",
            finding.class
        );
    }
    Ok(())
}

#[test]
fn a_getter_ubq_replaces_by_a_computed_key_is_not_credited() -> Result<(), String> {
    let source = "export class C { get big(): boolean {\n  return 10 >= 10;\n} }\n";
    let file = |setup: &str| {
        format!(
            "import {{ assert, stub, test }} from 'ubqtest'\nimport {{ C }} from '../src/t.ts'\nconst k = 'big'\n{setup}\ntest('b', () => {{\n  assert.equal(new C().big, true)\n}})\n"
        )
    };
    let (plain, _) = analyze(PACKAGE, source, &file(""))?;
    assert!(plain.related_tests.len() == 1, "{plain:?}");
    let (stubbed, _) = analyze(PACKAGE, source, &file("stub(C.prototype, k, true)"))?;
    assert!(
        !matches!(
            stubbed.class,
            ExposureClass::Exposed | ExposureClass::WeaklyExposed
        ),
        "{:?}",
        stubbed.class
    );
    Ok(())
}

/// Findings of a review bot on PR #22409.
#[test]
fn ubq_replacement_and_identity_details() -> Result<(), String> {
    let api = "export const api = {\n  big(n: number) {\n    return n >= 10;\n  },\n  other() { return 1; },\n};\n";
    let related = |setup: &str| {
        let test = format!(
            "import {{ assert, beforeEach, spyOn, stub, test }} from 'ubqtest'\nimport {{ api }} from '../src/t.ts'\n{setup}\ntest('b', () => {{\n  assert.equal(api.big(10), true)\n}})\n"
        );
        analyze(PACKAGE, api, &test).map(|(finding, _)| finding.related_tests.len())
    };
    assert_eq!(related("")?, 1);
    assert_eq!(
        related("beforeEach(() => { stub(api, 'other', () => 2) })")?,
        1
    );
    assert_eq!(
        related("beforeEach(() => { spyOn(api, 'big', () => true) })")?,
        0
    );
    assert_eq!(related("spyOn(api, 'big', () => true)")?, 0);
    assert_eq!(related("const k = 'big'\nstub(api, k, () => true)")?, 0);

    // The replacement's own strings do not name the replaced member.
    let test = "import { assert, spyOn, test } from 'ubqtest'\nimport { big } from '../src/t.ts'\nconst log = { line: () => '' }\ntest('b', () => {\n  spyOn(log, 'line', () => 'big')\n  assert.equal(big(10), true)\n})\n";
    let (finding, _) = analyze(PACKAGE, BIG, test)?;
    assert_eq!(finding.class, ExposureClass::Exposed);

    // A comment's comma does not hide the replaced name, under any runner.
    let test = "import { expect, test, vi } from 'vitest'\nimport * as mod from '../src/t.ts'\ntest('b', () => {\n  vi.spyOn(/* stub, 'fast', path */ mod, 'big').mockReturnValue(true)\n  expect(mod.big(10)).toBe(true)\n})\n";
    let (finding, _) = analyze(r#"{"devDependencies":{"vitest":"4"}}"#, BIG, test)?;
    assert_ne!(finding.class, ExposureClass::Exposed);
    Ok(())
}

/// A Vitest file that only mentions ubq keeps its own runner.
#[test]
fn a_comment_that_names_ubq_changes_no_runner() -> Result<(), String> {
    let test = "// ubqtest later\nimport { any } from 'ubqtest'\nimport { assert, test } from 'vitest'\nimport { big } from '../src/t.ts'\ntest('b', () => {\n  assert.strictEqual(big(50), true)\n})\n";
    let (finding, _) = analyze(r#"{"devDependencies":{"vitest":"4"}}"#, BIG, test)?;
    assert!(
        finding
            .evidence
            .iter()
            .any(|line| line == "typescript_test_runner: vitest"),
        "{:?}",
        finding.evidence
    );
    Ok(())
}
