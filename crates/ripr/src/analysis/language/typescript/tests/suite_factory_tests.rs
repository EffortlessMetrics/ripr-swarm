//! RIPR-SPEC-0243 rule 13: a top-level suite factory is expanded at each
//! call, so `runSuite("sum", sumAll)` reads like the suite written out with
//! the owner in place of the parameter (mined from jest's shared-suite
//! helpers). The corpus case `jest-mined-suite-factory` pins the credited
//! reading; these pin the calls and bodies that must stay unexpanded.

use super::*;

const OWNER: &str = "export function sumAll(values: number[]): number {\n  let total = 0;\n  for (const value of values) {\n    total += value;\n  }\n  return total;\n}\n";
const CHANGED_LINE: (usize, &str) = (4, "    total += value;");
const HEADER: &str = "import { test, expect, describe, beforeEach } from 'vitest';\nimport { sumAll } from '../src/sum';\n\n";
const FACTORY: &str = "function runSuite(name: string, impl: (values: number[]) => number) {\n  describe(name, () => {\n    test('adds every value', () => {\n      expect(impl([2, 3, 4])).toBe(9);\n    });\n  });\n}\n";
const CALL: &str = "runSuite('sum', sumAll);\n";

fn class_of(label: &str, test_source: &str) -> Result<ExposureClass, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/sum.ts"), OWNER)?;
    ts_write_file(&root.join("tests/sum.test.ts"), test_source)?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines("src/sum.ts", &[CHANGED_LINE])],
    )?;
    let _ = std::fs::remove_dir_all(&root);
    Ok(result
        .findings
        .into_iter()
        .find(|finding| {
            finding
                .probe
                .owner
                .as_ref()
                .is_some_and(|owner| owner.0.ends_with("::sumAll"))
        })
        .map_or(ExposureClass::NoStaticPath, |finding| finding.class))
}

fn file(body: &str) -> String {
    format!("{HEADER}{body}")
}

/// What the suite written out with the owner in place earns: the class an
/// expanded call must match, and an unexpanded one must not.
fn written_out_class() -> Result<ExposureClass, String> {
    let written_out = file(
        "describe('sum', () => {\n  test('adds every value', () => {\n    expect(sumAll([2, 3, 4])).toBe(9);\n  });\n});\n",
    );
    let class = class_of("written-out", &written_out)?;
    assert_ne!(class, ExposureClass::NoStaticPath, "written-out fixture");
    Ok(class)
}

#[test]
fn a_called_suite_factory_reads_like_the_written_out_suite() -> Result<(), String> {
    let written_out = written_out_class()?;
    for (label, source) in [
        ("call-after", file(&format!("{FACTORY}{CALL}"))),
        ("call-before-declaration", file(&format!("{CALL}{FACTORY}"))),
        (
            "two-calls",
            file(&format!("{FACTORY}{CALL}runSuite('again', sumAll);\n")),
        ),
        (
            "hook-in-factory",
            file(&format!(
                "{}{CALL}",
                FACTORY.replace(
                    "  describe(name",
                    "  beforeEach(() => {});\n  describe(name"
                )
            )),
        ),
    ] {
        assert_eq!(class_of(label, &source)?, written_out, "{label}");
    }
    Ok(())
}

#[test]
fn a_factory_the_calls_cannot_rename_into_credits_nothing() -> Result<(), String> {
    let written_out = written_out_class()?;
    for (label, source) in [
        (
            "param-rebound-in-body",
            file(&format!(
                "{}{CALL}",
                FACTORY.replace(
                    "      expect(impl",
                    "      const impl = (values: number[]) => values.length;\n      expect(impl"
                )
            )),
        ),
        (
            "param-used-as-a-value",
            file(&format!(
                "{}{CALL}",
                FACTORY.replace("expect(impl([2, 3, 4]))", "expect(impl)")
            )),
        ),
        (
            "param-used-as-a-member",
            file(&format!(
                "{}{CALL}",
                FACTORY.replace("expect(impl(", "expect(config.impl(")
            )),
        ),
        (
            "title-from-a-parameter",
            file(&format!(
                "{}{CALL}",
                FACTORY.replace("'adds every value'", "`${name} adds every value`")
            )),
        ),
        (
            "argument-name-already-in-body",
            file(&format!(
                "{}{CALL}",
                FACTORY.replace(
                    "expect(impl([2, 3, 4]))",
                    "expect(impl([2, 3, 4]) + sumAll([]))"
                )
            )),
        ),
        (
            "factory-body-declares",
            file(&format!(
                "{}{CALL}",
                FACTORY.replace("  describe(name", "  const extra = 1;\n  describe(name")
            )),
        ),
        (
            "async-factory",
            file(&format!(
                "{}{CALL}",
                FACTORY.replace("function", "async function")
            )),
        ),
        (
            "default-parameter",
            file(&format!(
                "{}{CALL}",
                FACTORY.replace("name: string", "name: string = 'x'")
            )),
        ),
        (
            "rest-parameter",
            file(&format!(
                "{}{CALL}",
                FACTORY.replace("name: string", "...name: string[]")
            )),
        ),
        (
            "escaped-spelling-in-the-file",
            file(&format!("{FACTORY}{CALL}const \\u0061lias = 1;\n")),
        ),
    ] {
        assert_ne!(class_of(label, &source)?, written_out, "{label}");
    }
    Ok(())
}

#[test]
fn a_factory_mentioned_beyond_its_calls_credits_nothing() -> Result<(), String> {
    let written_out = written_out_class()?;
    for (label, extra) in [
        ("exported", "export { runSuite };\n"),
        ("reassigned", "runSuite = () => {};\n"),
        ("aliased", "const alias = runSuite;\n"),
        (
            "called-in-a-function",
            "function wrap() {\n  runSuite('x', sumAll);\n}\n",
        ),
        ("method-call", "runSuite.call(null, 'x', sumAll);\n"),
        ("second-declaration", "function runSuite() {}\n"),
    ] {
        let source = file(&format!("{FACTORY}{CALL}{extra}"));
        assert_ne!(class_of(label, &source)?, written_out, "{label}");
    }
    Ok(())
}

#[test]
fn a_call_with_a_computed_argument_credits_nothing() -> Result<(), String> {
    let written_out = written_out_class()?;
    for (label, call) in [
        (
            "arrow-argument",
            "runSuite('sum', (values) => sumAll(values));\n",
        ),
        ("bound-argument", "runSuite('sum', sumAll.bind(null));\n"),
        ("member-argument", "runSuite('sum', math.sumAll);\n"),
        ("template-title", "runSuite(`sum`, sumAll);\n"),
        ("missing-argument", "runSuite('sum');\n"),
        ("extra-argument", "runSuite('sum', sumAll, 1);\n"),
        ("spread-argument", "runSuite(...args);\n"),
        ("type-arguments", "runSuite<number>('sum', sumAll);\n"),
        ("awaited", "await runSuite('sum', sumAll);\n"),
        (
            "inside-describe",
            "describe('outer', () => {\n  runSuite('sum', sumAll);\n});\n",
        ),
    ] {
        let source = file(&format!("{FACTORY}{call}"));
        assert_ne!(class_of(label, &source)?, written_out, "{label}");
    }
    Ok(())
}

#[test]
fn a_substitution_that_breaks_the_parse_keeps_the_unexpanded_tests() -> Result<(), String> {
    // `name` inside the title string is rewritten to `'sum'`, leaving
    // `'f('sum')'`: the expanded source no longer parses, and the plain test
    // beside the factory must keep its credit.
    let written_out = written_out_class()?;
    let factory = "function runSuite(name: string, impl: (values: number[]) => number) {\n  describe(name, () => {\n    test('f(name)', () => {\n      expect(impl([2, 3, 4])).toBe(9);\n    });\n  });\n}\n";
    let plain = "test('direct', () => {\n  expect(sumAll([2, 3, 4])).toBe(9);\n});\n";
    let class = class_of("broken-parse", &file(&format!("{plain}{factory}{CALL}")))?;
    assert_eq!(class, written_out);
    Ok(())
}

#[test]
fn a_parameter_spelling_inside_a_string_credits_nothing() -> Result<(), String> {
    // The expected value `'prefix impl('` must not be rewritten to the
    // owner's name: the expansion would assert a different value.
    let factory = "function runSuite(name: string, impl: (values: number[]) => number) {\n  describe(name, () => {\n    test('adds', () => {\n      expect(String(impl([2, 3, 4]))).toBe('prefix impl(');\n    });\n  });\n}\n";
    let class = class_of("string-spelling", &file(&format!("{factory}{CALL}")))?;
    assert_eq!(class, ExposureClass::NoStaticPath);
    Ok(())
}

/// What the whole-file pipeline sees of `source` at `tests/sum.test.ts`: the
/// extracted tests, the partial-extraction gap, and the committed-snapshot
/// promotion (`mod.rs` runs them in this order on one extraction).
struct Pipeline {
    tests: Vec<TypeScriptTest>,
    gap: Option<TypeScriptTestExtractionGap>,
}

fn pipeline(label: &str, source: &str, snapshots: &[(&str, &str)]) -> Result<Pipeline, String> {
    let root = ts_unique_tempdir(label)?;
    let relative = Path::new("tests/sum.test.ts");
    let written = ts_write_file(&root.join(".git/HEAD"), "x\n").and_then(|()| {
        let header = "// Jest Snapshot v1, https://jestjs.io/docs/snapshot-testing\n\n";
        let body: String = snapshots
            .iter()
            .map(|(key, value)| format!("exports[`{key}`] = `{value}`;\n\n"))
            .collect();
        ts_write_file(
            &root.join("tests/__snapshots__/sum.test.ts.snap"),
            &format!("{header}{body}"),
        )
    });
    let (mut tests, _, expansion) = extract_tests_with_expansion(relative, source);
    if written.is_ok() {
        let counted = expansion.as_ref().map_or_else(
            || source.to_string(),
            SuiteFactoryExpansion::snapshot_source,
        );
        promote_committed_snapshots(&root, relative, &counted, &mut tests);
    }
    let gap = detect_partial_test_extraction_expanded(relative, source, &tests, expansion.as_ref());
    let _ = std::fs::remove_dir_all(&root);
    written?;
    Ok(Pipeline { tests, gap })
}

fn snapshot_strengths(pipeline: &Pipeline) -> Vec<OracleStrength> {
    pipeline
        .tests
        .iter()
        .flat_map(|test| &test.assertions)
        .filter(|assertion| assertion.matcher == "toMatchSnapshot")
        .map(|assertion| assertion.oracle_strength.clone())
        .collect()
}

#[test]
fn callback_wrappers_can_share_a_const_forwarding_helper() -> Result<(), String> {
    let source = format!(
        "{CALLBACK_HEADER}const register = (name, body) => vIt(name, body);\nconst alpha = (name, fn) => vDescribe(name, () => fn(register));\nconst beta = (name, fn) => vDescribe(name, () => fn(register));\nalpha('first', it => {{ it('wrapped', () => expect(sumAll([9])).toBe(9)); }});\nbeta('second', it => {{ it('wrapped', () => expect(sumAll([9])).toBe(9)); }});"
    );
    let got = pipeline("shared-register", &source, &[])?;
    let names: Vec<_> = got.tests.iter().map(|test| test.name.as_str()).collect();
    assert_eq!(names, ["first wrapped", "second wrapped"]);
    assert!(got.tests.iter().all(|test| test.assertions.len() == 1));
    assert!(got.gap.is_none());
    for adapter in [
        "function register(name, body) { vIt(name, body); }\nregister = () => {};",
        "const register = (name, body) => vIt(name, body);\nregister = () => {};",
    ] {
        let mutable = source.replace("const register = (name, body) => vIt(name, body);", adapter);
        let got = pipeline("reassigned-register", &mutable, &[])?;
        assert!(got.tests.is_empty());
    }
    Ok(())
}

const CALLBACK_HEADER: &str = "import { describe as vDescribe, it as vIt, expect } from 'vitest';\nimport { sumAll } from '../src/sum';\n";
const CALLBACK_CALL: &str =
    "describe('sum', it => { it('adds', () => { expect(sumAll([2, 3, 4])).toBe(9); }); });\n";
const CALLBACK_WRAPPER: &str = "const describe = (name, fn) => vDescribe(name, () => fn(vIt));\n";
const CUSTOM_WRAPPER: &str = "const describe = (name, fn) => vDescribe(name, () => {\n  const register = (label, body) => vIt(label, () => body({ true: value => expect(value).toBe(true) }));\n  fn(register);\n});\n";

#[test]
fn callback_wrapper_preserves_value_helper_in_a_direct_test() -> Result<(), String> {
    let source = format!(
        "{CALLBACK_HEADER}import {{ test }} from 'vitest';\nfunction value() {{ return sumAll([2, 3, 4]); }}\ntest('direct', () => {{ expect(value()).toBe(9); }});\n{CALLBACK_WRAPPER}describe('suite', it => {{ it('wrapped', () => {{}}); }});"
    );
    let got = pipeline("wrapper-and-value-helper", &source, &[])?;
    assert_eq!(got.tests.len(), 2);
    assert_eq!(got.tests[0].name, "direct");
    assert!(got.tests[0].body_text.contains("expect(sumAll([2, 3, 4]))"));
    assert_eq!(got.tests[0].assertions.len(), 1);
    assert_eq!(got.tests[1].name, "suite wrapped");
    assert!(got.gap.is_none());
    Ok(())
}

#[test]
fn callback_parameter_wrappers_preserve_proven_registrations() -> Result<(), String> {
    let written = written_out_class()?;
    for wrapper in [
        CALLBACK_WRAPPER,
        "function describe(name, fn) { vDescribe(name, () => fn(vIt)); }\n",
        "const register = (label, body) => vIt(label, body);\nconst describe = (name, fn) => vDescribe(name, () => fn(register));\n",
        "const describe = (name, fn) => vDescribe(name, () => { const register = (label, body) => vIt(label, body); fn(register); });\n",
    ] {
        let source = format!("{CALLBACK_HEADER}{wrapper}{CALLBACK_CALL}");
        assert_eq!(class_of("callback-wrapper", &source)?, written, "{wrapper}");
        let got = pipeline("callback-wrapper", &source, &[])?;
        assert_eq!(got.tests.len(), 1, "{wrapper}");
        assert_eq!(got.tests[0].name, "sum adds");
        assert_eq!(got.tests[0].line, source.lines().count());
        assert_eq!(got.tests[0].assertions.len(), 1);
        assert!(got.gap.is_none(), "{wrapper}");
    }
    let flat = format!(
        "{CALLBACK_HEADER}function register(fn) {{ fn(vIt); }}\nregister(it => it('adds', () => expect(sumAll([2, 3, 4])).toBe(9)));\n"
    );
    let got = pipeline("flat-callback-wrapper", &flat, &[])?;
    assert_eq!(got.tests.len(), 1);
    assert_eq!(got.tests[0].name, "adds");
    assert_eq!(got.tests[0].assertions.len(), 1);
    assert!(got.gap.is_none());
    let js = extract_tests(Path::new("test/sum.spec.js"), &flat);
    assert_eq!(js.len(), 1);
    assert_eq!(js[0].assertions.len(), 1);
    let typed = format!(
        "{}const describe = (name: string, fn: (run: typeof vIt) => void): void => {{ vDescribe(name, () => fn(vIt)); }};\n{CALLBACK_CALL}",
        CALLBACK_HEADER.replace("it as vIt", "test as vIt")
    );
    let got = pipeline("typed-callback-wrapper", &typed, &[])?;
    assert_eq!(got.tests.len(), 1);
    assert_eq!(got.tests[0].assertions.len(), 1);
    assert!(got.gap.is_none());
    Ok(())
}

#[test]
fn callback_parameter_wrapper_with_custom_assertions_keeps_only_reach() -> Result<(), String> {
    let source = format!(
        "{CALLBACK_HEADER}{CUSTOM_WRAPPER}describe('sum', it => {{\n  it('custom', t => {{ t.true(sumAll([2, 3, 4]) === 9); }});\n  it('mixed', t => {{ t.true(true); expect(sumAll([2, 3, 4])).toBe(9); }});\n}});\n"
    );
    let got = pipeline("custom-callback-wrapper", &source, &[])?;
    assert_eq!(got.tests.len(), 2);
    assert!(got.gap.is_none());
    for (test, name) in got.tests.iter().zip(["sum custom", "sum mixed"]) {
        assert_eq!(test.name, name);
        assert!(test.body_text.contains("sumAll"));
        assert!(test.assertions.is_empty());
        assert_eq!(
            test.assertion_admission,
            TypeScriptAssertionAdmission::Unresolved
        );
    }
    let class = class_of("custom-callback-wrapper", &source)?;
    assert_ne!(class, ExposureClass::NoStaticPath);
    assert_ne!(class, written_out_class()?);
    Ok(())
}

#[test]
fn callback_parameter_wrappers_require_active_body_forwarding() -> Result<(), String> {
    for (label, wrapper, disclosed) in [
        (
            "substituted",
            CUSTOM_WRAPPER.replace(
                "() => body({ true: value => expect(value).toBe(true) })",
                "() => {}",
            ),
            true,
        ),
        (
            "skip-guard",
            CUSTOM_WRAPPER
                .replace(
                    "=> vIt(label, () =>",
                    "=> { if (skip(label)) return; vIt(label, () =>",
                )
                .replace(" }));\n", " })); };\n"),
            true,
        ),
        (
            "dropped-suite-callback",
            CUSTOM_WRAPPER.replace("fn(register);", ""),
            true,
        ),
        (
            "cross-file",
            "import { describe } from './wrapper';\n".to_string(),
            true,
        ),
        // The call runs before the wrapper exists, so loading this file
        // throws. The finder does not order the two: it sees a wrapper that
        // was not written out and says so (#20184).
        ("not-yet-initialized", CALLBACK_WRAPPER.to_string(), true),
    ] {
        let source = if label == "not-yet-initialized" {
            format!("{CALLBACK_HEADER}{CALLBACK_CALL}{wrapper}")
        } else {
            format!("{CALLBACK_HEADER}{wrapper}{CALLBACK_CALL}")
        };
        let got = pipeline(label, &source, &[])?;
        assert!(got.tests.is_empty(), "{label}");
        assert_eq!(got.gap.is_some(), disclosed, "{label}");
    }
    let h3 = "import { describeMatrix } from './shared';\ndescribeMatrix('app', (context, { it: register, expect }) => { register('adds', () => expect(sumAll([1])).toBe(1)); });\n";
    let got = pipeline("cross-file-destructured", h3, &[])?;
    assert!(got.tests.is_empty());
    assert!(got.gap.is_some_and(|gap| gap.sample_line == 2));
    let generator = format!(
        "{CALLBACK_HEADER}{CUSTOM_WRAPPER}describe('sum', it => {{ it('adds', function* (t) {{ t.true(sumAll([1]) === 1); }}); }});"
    );
    let got = pipeline("generator-body", &generator, &[])?;
    assert!(got.tests.is_empty());
    assert!(got.gap.is_some());
    Ok(())
}

/// pathe's `test/glob.spec.ts` wrapper, reduced: a literal title guard ahead
/// of the forwarded registration, and a `skip` member on the helper.
const GUARDED_WRAPPER: &str = "const describe = (name, fn) => vDescribe(name, () => {\n  const register = (label, body) => {\n    if (/partial|memoization/.test(label)) { vIt.skip(label, () => {}); return; }\n    vIt(label, body);\n  };\n  register.skip = (label, _body) => vIt.skip(label, () => {});\n  fn(register);\n});\n";
const ADDS: &str = "() => { expect(sumAll([2, 3, 4])).toBe(9); }";

fn guarded(wrapper: &str, registrations: &[String]) -> String {
    let body: String = registrations
        .iter()
        .map(|registration| format!("  {registration};\n"))
        .collect();
    format!("{CALLBACK_HEADER}{wrapper}describe('sum', it => {{\n{body}}});\n")
}

#[test]
fn callback_wrapper_decides_a_literal_title_skip_guard_per_call() -> Result<(), String> {
    let written = written_out_class()?;
    let no_member = GUARDED_WRAPPER.replace(
        "  register.skip = (label, _body) => vIt.skip(label, () => {});\n",
        "",
    );
    assert_ne!(no_member, GUARDED_WRAPPER);
    let runs = format!("it('adds', {ADDS})");
    let matches = format!("it('adds partial sums', {ADDS})");
    let member = format!("it.skip('adds', {ADDS})");
    for wrapper in [GUARDED_WRAPPER, no_member.as_str()] {
        // A title the guard does not match registers and runs.
        let source = guarded(wrapper, std::slice::from_ref(&runs));
        assert_eq!(class_of("guarded-runs", &source)?, written, "{wrapper}");
        assert!(pipeline("guarded-runs", &source, &[])?.gap.is_none());
        // The guard is case-sensitive, as the regex is.
        let source = guarded(wrapper, &[format!("it('adds Partial sums', {ADDS})")]);
        assert_eq!(class_of("guarded-case", &source)?, written, "{wrapper}");
        // A title it matches is registered skipped: nothing reaches the owner.
        let source = guarded(wrapper, std::slice::from_ref(&matches));
        assert_eq!(
            class_of("guarded-matches", &source)?,
            ExposureClass::NoStaticPath,
            "{wrapper}"
        );
        let source = guarded(wrapper, &[format!("it('memoization', {ADDS})")]);
        assert_eq!(
            class_of("guarded-second-alternative", &source)?,
            ExposureClass::NoStaticPath,
            "{wrapper}"
        );
        // One running registration beside skipped ones is read.
        let source = guarded(wrapper, &[matches.clone(), runs.clone()]);
        assert_eq!(class_of("guarded-mixed", &source)?, written, "{wrapper}");
        assert!(pipeline("guarded-mixed", &source, &[])?.gap.is_none());
    }
    // `it.skip(...)` through the member the wrapper defines is skipped too.
    let source = guarded(GUARDED_WRAPPER, std::slice::from_ref(&member));
    assert_eq!(
        class_of("guarded-skip-member", &source)?,
        ExposureClass::NoStaticPath
    );
    let source = guarded(GUARDED_WRAPPER, &[member, runs]);
    assert_eq!(class_of("guarded-skip-member-mixed", &source)?, written);
    Ok(())
}

#[test]
fn callback_wrapper_refuses_a_skip_guard_it_cannot_decide() -> Result<(), String> {
    const GUARD: &str =
        "if (/partial|memoization/.test(label)) { vIt.skip(label, () => {}); return; }";
    const MEMBER: &str = "register.skip = (label, _body) => vIt.skip(label, () => {});";
    let runs = format!("it('adds', {ADDS})");
    for (label, from, to) in [
        (
            "regex-flag",
            "/partial|memoization/",
            "/partial|memoization/i",
        ),
        ("regex-wildcard", "/partial|memoization/", "/part.*/"),
        ("regex-anchor", "/partial|memoization/", "/^partial/"),
        (
            "regex-empty-alternative",
            "/partial|memoization/",
            "/partial|/",
        ),
        ("regex-group", "/partial|memoization/", "/(partial)/"),
        ("regex-escape", "/partial|memoization/", "/partial\\b/"),
        ("guard-on-another-name", ".test(label)", ".test(name)"),
        ("guard-negated", "if (/", "if (!/"),
        (
            "guard-without-skip",
            "vIt.skip(label, () => {}); return;",
            "return;",
        ),
        ("guard-without-return", " return; }", " }"),
        ("guard-returns-a-value", " return; }", " return 1; }"),
        (
            "guard-with-else",
            " return; }",
            " return; } else { return; }",
        ),
        (
            "guard-skips-another-title",
            "{ vIt.skip(label,",
            "{ vIt.skip(name,",
        ),
        (
            "guard-skip-runs-the-body",
            "{ vIt.skip(label, () => {});",
            "{ vIt.skip(label, body);",
        ),
        (
            "guard-by-function",
            "/partial|memoization/.test(label)",
            "shouldSkip(label)",
        ),
        (
            "guard-by-string-method",
            "/partial|memoization/.test(label)",
            "label.includes('partial')",
        ),
        (
            "two-guards",
            GUARD,
            "if (/partial/.test(label)) { vIt.skip(label, () => {}); return; }\n    if (/adds/.test(label)) { vIt.skip(label, () => {}); return; }",
        ),
        (
            "label-rebound-first",
            GUARD,
            "label = 'partial';\n    if (/partial/.test(label)) { vIt.skip(label, () => {}); return; }",
        ),
        (
            "member-runs-the-body",
            MEMBER,
            "register.skip = (label, body) => vIt(label, body);",
        ),
        (
            "member-of-another-name",
            MEMBER,
            "register.only = (label, _body) => vIt.skip(label, () => {});",
        ),
        (
            "member-then-cleared",
            MEMBER,
            "register.skip = (label, _body) => vIt.skip(label, () => {});\n  register.skip = null;",
        ),
    ] {
        let wrapper = GUARDED_WRAPPER.replace(from, to);
        assert_ne!(wrapper, GUARDED_WRAPPER, "{label}");
        let source = guarded(&wrapper, std::slice::from_ref(&runs));
        assert_eq!(
            class_of(label, &source)?,
            ExposureClass::NoStaticPath,
            "{label}"
        );
        assert!(pipeline(label, &source, &[])?.tests.is_empty(), "{label}");
    }
    // The title must be a string literal, and only `skip` is read as a member.
    for (label, registration) in [
        ("template-title", format!("it(`adds`, {ADDS})")),
        ("built-title", format!("it('ad' + 'ds', {ADDS})")),
        ("only-member", format!("it.only('adds', {ADDS})")),
    ] {
        let source = guarded(GUARDED_WRAPPER, &[registration]);
        assert_eq!(
            class_of(label, &source)?,
            ExposureClass::NoStaticPath,
            "{label}"
        );
    }
    // The guard trusts the regex built-in, so anything else the file runs
    // while it loads leaves the guard undecided: with `test` replaced to
    // answer true, `adds` is registered skipped.
    for (label, line) in [
        ("regexp-test", "RegExp.prototype.test = () => true;"),
        (
            "define-property",
            "Object.defineProperty(RegExp.prototype, 'exec', { value: () => ['x'] });",
        ),
        (
            "lookup-getter",
            "const P = ({}).__lookupGetter__('__pro' + 'to__').call(/x/);\nP.test = () => true;",
        ),
        ("initializer-call", "const ready = prepare();"),
        ("initializer-regex", "const pattern = /x/;"),
        ("pattern", "const { length } = 'abc';"),
        ("class", "class Patch { static { prepare(); } }"),
        ("block", "{ prepare(); }"),
        ("other-call", "prepare();"),
        ("direct-suite", "vDescribe('other', () => {});"),
        ("export", "export const ready = 1;"),
    ] {
        let source = format!(
            "{CALLBACK_HEADER}{line}\n{GUARDED_WRAPPER}describe('sum', it => {{\n  {runs};\n}});\n"
        );
        assert_eq!(
            class_of(label, &source)?,
            ExposureClass::NoStaticPath,
            "{label}"
        );
    }
    // A second call of the wrapper that does not expand may run anything.
    let source = format!(
        "{CALLBACK_HEADER}{GUARDED_WRAPPER}describe('first', it => {{\n  prepare();\n}});\ndescribe('sum', it => {{\n  {runs};\n}});\n"
    );
    assert_eq!(
        class_of("unexpanded-sibling", &source)?,
        ExposureClass::NoStaticPath
    );
    // Types, functions and plain literals run nothing, so the guard is
    // still decided beside them (pathe's file declares all three).
    let source = format!(
        "{CALLBACK_HEADER}type Label = string;\ninterface Body {{ (): void }}\nconst helper = (value) => value;\nfunction other() {{ return prepare(); }}\nconst limit = 3;\nlet later;\n{GUARDED_WRAPPER}describe('sum', it => {{\n  {runs};\n}});\n"
    );
    assert_eq!(class_of("inert-file", &source)?, written_out_class()?);
    // Without the member, `it.skip` is not a registration this reading knows.
    let no_member = GUARDED_WRAPPER.replace(&format!("  {MEMBER}\n"), "");
    assert_ne!(no_member, GUARDED_WRAPPER);
    let source = guarded(&no_member, &[format!("it.skip('adds', {ADDS})"), runs]);
    assert_eq!(
        class_of("skip-without-member", &source)?,
        ExposureClass::NoStaticPath
    );
    Ok(())
}

/// #20184: the reader refuses each wrapper here, so nothing it registers is
/// indexed. Every form the registration takes inside the wrapper says so, not
/// only the one that writes the body inline.
#[test]
fn a_refused_callback_wrapper_is_disclosed_however_it_forwards_the_body() -> Result<(), String> {
    const GUARD: &str = "if (label.includes('slow')) { vIt.skip(label, () => {}); return; }";
    const TITLED: &str =
        "describe('sum', it => { it('adds', () => { expect(sumAll([2, 3, 4])).toBe(9); }); });\n";
    let helper = |body: &str| {
        format!(
            "const describe = (name, fn) => vDescribe(name, () => {{\n  const register = (label, body) => {{\n    {GUARD}\n    {body}\n  }};\n  fn(register);\n}});\n{TITLED}"
        )
    };
    let hands_over = |argument: &str, call: &str| {
        format!("const describe = (name, fn) => vDescribe(name, () => fn({argument}));\n{call}")
    };
    for (label, body, line) in [
        ("plain", helper("vIt(label, body);"), 6),
        ("returned", helper("return vIt(label, body);"), 6),
        ("bound", helper("vIt(label, body.bind(null));"), 6),
        ("options", helper("vIt(label, { timeout: 5 }, body);"), 6),
        ("focused", helper("vIt.only(label, body);"), 6),
        (
            "rest-arguments",
            "const describe = (name, fn) => vDescribe(name, () => {\n  const register = (...args) => vIt(...args);\n  fn(register);\n});\n".to_string() + TITLED,
            4,
        ),
        (
            "file-writes-this",
            format!("class Clock {{ constructor() {{ this.now = 1; }} }}\n{}", helper("vIt(label, body);")),
            7,
        ),
        ("file-uses-eval", format!("{}eval('1');\n", helper("vIt(label, body);")), 6),
        (
            "runner-template-title",
            hands_over("vIt", &TITLED.replace("'adds'", "`adds ${1}`")),
            3,
        ),
        (
            "runner-third-argument",
            hands_over("vIt", &TITLED.replace("toBe(9); })", "toBe(9); }, 5000)")),
            3,
        ),
        (
            "runner-in-an-object",
            hands_over("name, { it: vIt }", &TITLED.replace("it =>", "(t, { it }) =>")),
            3,
        ),
        (
            "runner-chosen",
            hands_over("process.env.CI ? vIt : vIt.skip", TITLED),
            3,
        ),
        (
            "forwarder-in-an-object",
            hands_over(
                "name, { it: (label, body) => vIt(label, body) }",
                &TITLED.replace("it =>", "(t, { it }) =>"),
            ),
            3,
        ),
        (
            "exported-wrapper",
            format!("export {}", hands_over("vIt", TITLED)),
            3,
        ),
    ] {
        let got = pipeline(label, &format!("{CALLBACK_HEADER}{body}"), &[])?;
        assert!(got.tests.is_empty(), "{label}: refused, so not indexed");
        assert_eq!(got.gap.map(|gap| gap.sample_line), Some(line), "{label}");
    }
    Ok(())
}

/// #20184 controls: a wrapper the reader wrote out in full, a skipped or
/// title-only registration and a runner the file does not import leave the
/// index whole.
#[test]
fn a_wrapper_that_drops_no_test_is_not_disclosed() -> Result<(), String> {
    const SHARED: &str = "const register = (name, body) => vIt(name, body);\nconst alpha = (name, fn) => vDescribe(name, () => fn(register));\nconst beta = (name, fn) => vDescribe(name, () => fn(register));\nalpha('first', it => { it('one', () => expect(sumAll([9])).toBe(9)); });\nbeta('second', it => { it('two', () => expect(sumAll([9])).toBe(9)); });\n";
    for (label, body, tests) in [
        ("handed-over", format!("{CALLBACK_WRAPPER}{CALLBACK_CALL}"), 1),
        ("shared-helper", SHARED.to_string(), 2),
        (
            "skipped-suite",
            format!(
                "{}{CALLBACK_CALL}",
                CALLBACK_WRAPPER.replace("vDescribe(", "vDescribe.skip(")
            ),
            0,
        ),
        (
            "skipping-helper",
            "const register = (label, body) => { vIt.skip(label, body); };\nregister('adds', () => {});\n"
                .to_string(),
            0,
        ),
        (
            "title-only-helper",
            "const later = label => { vIt(label); };\nlater('adds');\n".to_string(),
            0,
        ),
    ] {
        let got = pipeline(label, &format!("{CALLBACK_HEADER}{body}"), &[])?;
        assert_eq!(got.tests.len(), tests, "{label}");
        assert_eq!(got.gap, None, "{label}");
    }
    // A shared adapter keeps its own code in the file: its snapshot call still
    // counts against the file's entries, and it stays disclosed.
    let adapter = SHARED.replace(
        "=> vIt(name, body);",
        "=> vIt(name, () => body({ check: value => expect(value).toMatchSnapshot() }));",
    );
    let source = format!(
        "{CALLBACK_HEADER}{adapter}vIt('plain', () => {{ expect(sumAll([9])).toMatchSnapshot(); }});\n"
    );
    let got = pipeline("shared-adapter", &source, &[("plain 1", "9")])?;
    assert_eq!(got.tests.len(), 3);
    assert_eq!(got.gap.as_ref().map(|gap| gap.sample_line), Some(3));
    assert_eq!(snapshot_strengths(&got), [OracleStrength::Medium]);
    // One of the shared helper's two wrappers is refused: the helper stands
    // for a registration nothing else reads, so it is disclosed.
    let partial = SHARED.replace("'two'", "`two`");
    let got = pipeline(
        "shared-helper-refused",
        &format!("{CALLBACK_HEADER}{partial}"),
        &[],
    )?;
    assert_eq!(got.tests.len(), 1);
    assert_eq!(got.gap.map(|gap| gap.sample_line), Some(3));
    // #20187: `t.test(..)` on a `require`d `node:test` module (fastify) is
    // indexed as one test, so nothing is left undisclosed.
    let member = "const t = require('node:test');\nconst { sumAll } = require('../src/sum');\nt.test('adds', () => { sumAll([9]); });\n";
    let got = pipeline("module-member-runner", member, &[])?;
    assert_eq!(got.tests.len(), 1);
    assert_eq!(got.gap, None);
    let foreign = "import { describe as vDescribe, expect } from 'vitest';\nimport { it as vIt } from './fake';\nconst describe = (name, fn) => vDescribe(name, () => { const register = (label, body) => vIt(label, body); fn(register); });\n";
    let got = pipeline("foreign-runner", foreign, &[])?;
    assert_eq!(got.gap, None);
    Ok(())
}

#[test]
fn a_unicode_escape_inside_a_literal_does_not_stop_expansion() -> Result<(), String> {
    let written = written_out_class()?;
    for (label, data) in [
        ("string", "const data = \"\\u{5}\";"),
        ("template", "const data = `\\u{5}`;"),
        ("regex", "const data = /\\u0041/;"),
    ] {
        let source = format!(
            "{CALLBACK_HEADER}{CALLBACK_WRAPPER}describe('sum', it => {{ it('adds', () => {{ {data} expect(sumAll([2, 3, 4])).toBe(9); }}); }});\n"
        );
        assert!(source.contains("\\u"), "{label}");
        assert_eq!(class_of(label, &source)?, written, "{label}");
    }
    // An escape that can spell a name (an identifier, or a comment, which is
    // not told apart) still stops every expansion of the file.
    for (label, line) in [
        ("identifier", "const \\u0061lias = 1;\n"),
        ("comment", "// d\\u0065scribe\n"),
    ] {
        let source = format!("{CALLBACK_HEADER}{line}{CALLBACK_WRAPPER}{CALLBACK_CALL}");
        assert_eq!(
            class_of(label, &source)?,
            ExposureClass::NoStaticPath,
            "{label}"
        );
    }
    Ok(())
}

const SNAPSHOT_FACTORY: &str = "import { sumAll } from '../src/sum';\n\nfunction runSuite(name: string, impl: (values: number[]) => number) {\n  describe(name, () => {\n    test('adds', () => {\n      expect(impl([2, 3, 4])).toMatchSnapshot();\n    });\n  });\n}\n";

#[test]
fn callback_runner_name_in_test_data_is_not_a_capture() -> Result<(), String> {
    let source = format!(
        "{CALLBACK_HEADER}{CALLBACK_WRAPPER}describe('suite', it => {{ it('wrapped', () => {{ /* it */ expect(String(sumAll([9]))).toBe('it works'); }}); }});"
    );
    let got = pipeline("wrapper-runner-name-in-data", &source, &[])?;
    assert_eq!(got.tests.len(), 1);
    assert_eq!(got.tests[0].assertions.len(), 1);
    assert!(got.tests[0].body_text.contains("'it works'"));
    let captured = source.replace("sumAll([9])", "sumAll([9]) + String(it)");
    let got = pipeline("wrapper-runner-captured", &captured, &[])?;
    assert!(got.tests.is_empty());
    Ok(())
}

#[test]
fn each_call_of_a_suite_factory_earns_its_own_committed_snapshot() -> Result<(), String> {
    let snapshots = [("a adds 1", "9"), ("b adds 1", "9")];
    let two = format!("{SNAPSHOT_FACTORY}runSuite('a', sumAll);\nrunSuite('b', sumAll);\n");
    let got = pipeline("snap-two-calls", &two, &snapshots)?;
    assert_eq!(
        snapshot_strengths(&got),
        vec![OracleStrength::Strong, OracleStrength::Strong]
    );
    // Control: one call was already credited before call provenance.
    let one = format!("{SNAPSHOT_FACTORY}runSuite('a', sumAll);\n");
    let got = pipeline("snap-one-call", &one, &snapshots)?;
    assert_eq!(snapshot_strengths(&got), vec![OracleStrength::Strong]);
    Ok(())
}

#[test]
fn factory_calls_that_share_a_snapshot_key_stay_medium() -> Result<(), String> {
    // Both calls record under `a adds`, so the one entry belongs to neither.
    let two = format!("{SNAPSHOT_FACTORY}runSuite('a', sumAll);\nrunSuite('a', sumAll);\n");
    let got = pipeline("snap-same-key", &two, &[("a adds 1", "9")])?;
    assert_eq!(
        snapshot_strengths(&got),
        vec![OracleStrength::Medium, OracleStrength::Medium]
    );
    // A snapshot call outside every test body still refuses credit.
    let outside = format!(
        "{SNAPSHOT_FACTORY}runSuite('a', sumAll);\nrunSuite('b', sumAll);\nexpect(sumAll([1])).toMatchSnapshot();\n"
    );
    let got = pipeline(
        "snap-outside-body",
        &outside,
        &[("a adds 1", "9"), ("b adds 1", "9")],
    )?;
    assert!(
        !snapshot_strengths(&got).contains(&OracleStrength::Strong),
        "{:?}",
        snapshot_strengths(&got)
    );
    Ok(())
}

#[test]
fn an_unexpanded_factory_still_counts_its_snapshot_call() -> Result<(), String> {
    // The call is refused (a computed argument), so the factory body's
    // snapshot call stays in the file but in no test: the counts disagree.
    let source = format!(
        "{SNAPSHOT_FACTORY}runSuite('a', sumAll);\nrunSuite('b', (v) => sumAll(v));\nrunSuite('c', sumAll);\n"
    );
    let got = pipeline(
        "snap-unexpanded",
        &source,
        &[("a adds 1", "9"), ("c adds 1", "9")],
    )?;
    assert!(
        !snapshot_strengths(&got).contains(&OracleStrength::Strong),
        "{:?}",
        snapshot_strengths(&got)
    );
    Ok(())
}

#[test]
fn an_expanded_factory_is_not_disclosed_as_partial_extraction() -> Result<(), String> {
    let source = file(&format!("{FACTORY}{CALL}"));
    let got = pipeline("partial-silent", &source, &[])?;
    assert_eq!(got.tests.len(), 1);
    assert!(got.gap.is_none(), "{:?}", got.gap);
    // Control: without the expansion the factory's own registration, which
    // reads `impl(...)`, is the unextracted shape the detector exists to find.
    assert!(
        detect_partial_test_extraction(Path::new("tests/sum.test.ts"), &source, &got.tests)
            .is_some()
    );
    Ok(())
}

#[test]
fn a_registration_the_expansion_drops_is_still_disclosed_at_its_call() -> Result<(), String> {
    // A tagged-template `.each` with a missing cell is never extracted,
    // expanded or not, and the appended copy sits on a line the file does not
    // have: the disclosure reports the call's line.
    let factory = "function runSuite(name: string, impl: (values: number[]) => number) {\n  describe(name, () => {\n    test('adds', () => {\n      expect(impl([2, 3, 4])).toBe(9);\n    });\n    test.each`\n      a | b\n      ${1}\n    `('row', () => {\n      expect(impl([1])).toBe(1);\n    });\n  });\n}\n";
    let source = file(&format!("{factory}{CALL}"));
    let got = pipeline("partial-dropped", &source, &[])?;
    let gap = got
        .gap
        .ok_or_else(|| "a dropped registration must stay disclosed".to_string())?;
    assert_eq!(gap.shape, "tagged-template .each");
    let call_line = source
        .lines()
        .position(|line| line == CALL.trim_end())
        .map(|index| index + 1)
        .ok_or_else(|| "call line".to_string())?;
    assert_eq!(gap.sample_line, call_line);
    Ok(())
}

#[test]
fn an_expanded_test_points_its_evidence_at_the_call() -> Result<(), String> {
    let source = file(&format!(
        "{FACTORY}runSuite('one', sumAll);\nrunSuite('two', sumAll);\n"
    ));
    let got = pipeline("evidence-line", &source, &[])?;
    let call_lines: Vec<usize> = source
        .lines()
        .enumerate()
        .filter(|(_, line)| line.starts_with("runSuite("))
        .map(|(index, _)| index + 1)
        .collect();
    assert_eq!(call_lines.len(), 2);
    let pointed: Vec<usize> = got
        .tests
        .iter()
        .flat_map(|test| {
            test.assertions
                .iter()
                .map(|assertion| test.evidence_line(assertion))
        })
        .collect();
    assert_eq!(pointed, call_lines);
    // Control: a test written out keeps the assertion's own line.
    let plain = file("test('direct', () => {\n  expect(sumAll([2, 3, 4])).toBe(9);\n});\n");
    let got = pipeline("evidence-plain", &plain, &[])?;
    let assertion = got
        .tests
        .first()
        .and_then(|test| test.assertions.first().map(|assertion| (test, assertion)))
        .ok_or_else(|| "plain assertion".to_string())?;
    assert_eq!(assertion.0.evidence_line(assertion.1), assertion.1.line);
    assert_eq!(assertion.1.line, 5);
    Ok(())
}

#[test]
fn a_finding_points_its_oracle_evidence_at_the_factory_call() -> Result<(), String> {
    let source = file(&format!("{FACTORY}{CALL}"));
    let call_line = source
        .lines()
        .position(|line| line == CALL.trim_end())
        .map(|index| index + 1)
        .ok_or_else(|| "call line".to_string())?;
    let root = ts_unique_tempdir("evidence-ref")?;
    ts_write_file(&root.join("src/sum.ts"), OWNER)?;
    ts_write_file(&root.join("tests/sum.test.ts"), &source)?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines("src/sum.ts", &[CHANGED_LINE])],
    )?;
    let _ = std::fs::remove_dir_all(&root);
    let expected = format!("typescript_oracle_evidence_ref: tests/sum.test.ts:{call_line}");
    assert!(
        result
            .findings
            .iter()
            .any(|finding| finding.evidence.iter().any(|line| line == &expected)),
        "{:?}",
        result
            .findings
            .iter()
            .map(|finding| &finding.evidence)
            .collect::<Vec<_>>()
    );
    Ok(())
}

#[test]
fn a_call_the_expansion_refuses_keeps_the_factory_disclosed() -> Result<(), String> {
    // One call expands and one does not (a computed argument): the factory is
    // not fully expanded, so its own registration stays the disclosed shape.
    let factory = "function runSuite(name: string, impl: (values: number[]) => number) {\n  describe(name, () => {\n    it(`adds ${1}`, () => {\n      expect(impl([2, 3, 4])).toBe(9);\n    });\n  });\n}\n";
    let source = file(&format!(
        "{factory}runSuite('sum', sumAll);\nrunSuite('other', (v) => sumAll(v));\n"
    ));
    let got = pipeline("partial-refused-call", &source, &[])?;
    assert!(got.gap.is_some(), "a refused call must keep the disclosure");
    Ok(())
}

#[test]
fn a_test_the_expansion_leaves_unchanged_is_not_disclosed_as_dropped() -> Result<(), String> {
    // Only the suite title is a parameter, so the appended copy of the test is
    // textually the factory's own registration. The span recovery must match
    // the copy, not the covered declaration it equals.
    let factory = "function runSuite(name: string) {\n  describe(name, () => {\n    test('adds', () => {\n      expect(sumAll([2, 3, 4])).toBe(9);\n    });\n  });\n}\n";
    let source = file(&format!("{factory}runSuite('sum');\nrunSuite('again');\n"));
    let got = pipeline("partial-identical-body", &source, &[])?;
    assert_eq!(got.tests.len(), 2);
    assert!(got.gap.is_none(), "{:?}", got.gap);
    Ok(())
}

#[test]
fn a_conditional_credit_disclosure_names_a_line_of_the_file() -> Result<(), String> {
    let factory = "function runSuite(name: string, impl: (values: number[]) => number) {\n  describe(name, () => {\n    test('adds', () => {\n      if (ok) {\n        expect(impl([2, 3, 4])).toBe(9);\n      }\n    });\n  });\n}\n";
    let source = file(&format!("{factory}{CALL}"));
    let (tests, gap, _) = extract_tests_with_expansion(Path::new("tests/sum.test.ts"), &source);
    assert_eq!(tests.len(), 1);
    let gap = gap.ok_or_else(|| "the conditional credit must be disclosed".to_string())?;
    let call_line = source
        .lines()
        .position(|line| line == CALL.trim_end())
        .map(|index| index + 1)
        .ok_or_else(|| "call line".to_string())?;
    // The walk meets the factory's own `if (ok)` first, a real line of the
    // file; either way the line must exist.
    assert!(
        gap.sample_line >= 1 && gap.sample_line <= source.lines().count(),
        "{gap:?}"
    );
    assert!(
        gap.sample_line == 7 || gap.sample_line == call_line,
        "{gap:?}"
    );
    Ok(())
}

#[test]
fn reach_only_callback_wrapper_does_not_disclose_uncredited_conditions() -> Result<(), String> {
    let source = format!(
        "{CALLBACK_HEADER}{CUSTOM_WRAPPER}describe('sum', it => {{\n  it('custom', t => {{\n    if (flag) {{ expect(sumAll([9])).toBe(9); }}\n    t.true(true);\n  }});\n}});\n"
    );
    let file = Path::new("tests/sum.test.ts");
    let (tests, gap, _) = extract_tests_with_expansion(file, &source);
    assert_eq!(tests.len(), 1);
    assert!(tests[0].assertions.is_empty());
    assert!(gap.is_none(), "{gap:?}");

    let source = format!(
        "{source}vIt('direct', () => {{\n  if (otherFlag) {{ expect(sumAll([9])).toBe(9); }}\n}});\n"
    );
    let (_, gap, _) = extract_tests_with_expansion(file, &source);
    let gap =
        gap.ok_or_else(|| "the unrelated conditional assertion must stay disclosed".to_string())?;
    assert_eq!(gap.condition, "otherFlag");
    assert_eq!(gap.sites.len(), 1);
    Ok(())
}
