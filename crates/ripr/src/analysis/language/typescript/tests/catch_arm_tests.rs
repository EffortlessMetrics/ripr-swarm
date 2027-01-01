//! #9437 / RIPR-SPEC-0246 rule 6: a changed line in a `catch` arm keeps
//! `exposed` only when a related test can make the guarded call throw.

use super::*;

const LOAD: &str = "export async function load(read: () => Promise<number>, fallback: number): Promise<number> {\n  try {\n    return await read();\n  } catch {\n    return fallback + 1;\n  }\n}\n";
const HEAD: &str =
    "import { expect, it } from \"vitest\";\nimport { load } from \"../src/load\";\n";

fn run(
    label: &str,
    source: &str,
    line: usize,
    removed: &str,
    added: &str,
    test: &str,
) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/load.ts"), source)?;
    ts_write_file(&root.join("tests/load.test.ts"), test)?;
    let changed = ChangedFile {
        path: PathBuf::from("src/load.ts"),
        added_lines: vec![crate::analysis::diff::ChangedLine {
            line,
            text: added.to_string(),
            new_side_line: line,
        }],
        removed_lines: vec![crate::analysis::diff::ChangedLine {
            line,
            text: removed.to_string(),
            new_side_line: line,
        }],
    };
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed],
    );
    let _ = std::fs::remove_dir_all(&root);
    result?
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.line == line)
        .ok_or_else(|| format!("{label}: expected a finding on the changed line"))
}

fn catch_edit(label: &str, test_body: &str) -> Result<Finding, String> {
    let test = format!("{HEAD}\nit(\"x\", async () => {{\n{test_body}\n}});\n");
    run(
        label,
        LOAD,
        5,
        "    return fallback;",
        "    return fallback + 1;",
        &test,
    )
}

#[test]
fn an_unreached_catch_arm_withdraws_exposed() -> Result<(), String> {
    let finding = catch_edit(
        "catch-unreached",
        "  await expect(load(async () => 42, 0)).resolves.toBe(42);",
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "{:?}",
        finding.missing
    );
    assert!(
        finding
            .missing
            .iter()
            .any(|line| line.contains("catch arm is never exercised")),
        "{:?}",
        finding.missing
    );
    Ok(())
}

#[test]
fn a_rejecting_test_keeps_exposed() -> Result<(), String> {
    let finding = catch_edit(
        "catch-reached",
        "  await expect(load(async () => { throw new Error('x'); }, 7)).resolves.toBe(7);",
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "{:?}",
        finding.missing
    );
    let rejected = catch_edit(
        "catch-rejected",
        "  await expect(load(() => Promise.reject(1), 7)).resolves.toBe(7);",
    )?;
    assert_eq!(
        rejected.class,
        ExposureClass::Exposed,
        "{:?}",
        rejected.missing
    );
    Ok(())
}

#[test]
fn an_edit_outside_the_catch_arm_is_unchanged() -> Result<(), String> {
    let source = LOAD.replace("await read()", "(await read()) + 1");
    let test = format!(
        "{HEAD}\nit(\"x\", async () => {{\n  await expect(load(async () => 42, 0)).resolves.toBe(43);\n}});\n"
    );
    let finding = run(
        "catch-outside",
        &source,
        3,
        "    return await read();",
        "    return (await read()) + 1;",
        &test,
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "{:?}",
        finding.missing
    );
    Ok(())
}

const HAPPY: &str = "  await expect(load(async () => 42, 0)).resolves.toBe(42);";

fn edit_with_test(label: &str, owner: &str, line: usize, test: &str) -> Result<Finding, String> {
    run(
        label,
        owner,
        line,
        "    return fallback;",
        "    return fallback + 1;",
        test,
    )
}

fn plain_test(body: &str) -> String {
    format!("{HEAD}\nit(\"x\", async () => {{\n{body}\n}});\n")
}

#[test]
fn a_guarded_call_that_can_fail_by_itself_keeps_exposed() -> Result<(), String> {
    let parse = "export function load(s: string, fallback: number): number {\n  try {\n    return JSON.parse(s);\n  } catch {\n    return fallback + 1;\n  }\n}\n";
    // A text the reader cannot read may be anything; #17777 reads only
    // literal arguments (see `json_parse_given_only_valid_json_*` below).
    let test = format!(
        "{HEAD}\nconst seven = String(7);\n\nit(\"x\", () => {{\n  expect(load(seven, 0)).toBe(7);\n}});\n"
    );
    let finding = edit_with_test("catch-json-parse", parse, 5, &test)?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "{:?}",
        finding.missing
    );
    // Bad input reaches the catch with no throw keyword in the test.
    let test = format!("{HEAD}\nit(\"x\", () => {{\n  expect(load(\"nope\", 0)).toBe(1);\n}});\n");
    let finding = edit_with_test("catch-json-parse-bad-input", parse, 5, &test)?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "{:?}",
        finding.missing
    );
    let deref = "export function load(o: { v: number } | null, fallback: number): number {\n  try {\n    return o.v;\n  } catch {\n    return fallback + 1;\n  }\n}\n";
    let test =
        format!("{HEAD}\nit(\"x\", () => {{\n  expect(load({{ v: 7 }}, 0)).toBe(7);\n}});\n");
    let finding = edit_with_test("catch-null-deref", deref, 5, &test)?;
    // `o.v` reads on this input, so the run of both versions never comes to
    // the changed line (#20873).
    assert_eq!(
        finding.class,
        ExposureClass::ReachableUnrevealed,
        "{:?}",
        finding.missing
    );
    Ok(())
}

#[test]
fn a_dot_catch_handler_is_a_catch_arm() -> Result<(), String> {
    let owner = "export function load(read: () => Promise<number>, fallback: number): Promise<number> {\n  return read().catch(() => {\n    return fallback + 1;\n  });\n}\n";
    let weak = edit_with_test("dotcatch-unreached", owner, 3, &plain_test(HAPPY))?;
    assert_eq!(
        weak.class,
        ExposureClass::WeaklyExposed,
        "{:?}",
        weak.missing
    );
    let reached = edit_with_test(
        "dotcatch-reached",
        owner,
        3,
        &plain_test("  await expect(load(() => Promise.reject(1), 7)).resolves.toBe(7);"),
    )?;
    assert_eq!(
        reached.class,
        ExposureClass::Exposed,
        "{:?}",
        reached.missing
    );
    Ok(())
}

#[test]
fn a_signal_in_a_comment_does_not_keep_an_unrun_arm_exposed() -> Result<(), String> {
    // The text scan counts the comment. Running the owner shows that no
    // assertion comes to the arm all the same (#20873).
    let body = format!("  // the reader could reject here\n{HAPPY}");
    let finding = catch_edit("catch-comment-signal", &body)?;
    assert_eq!(
        finding.class,
        ExposureClass::ReachableUnrevealed,
        "{:?}",
        finding.missing
    );
    Ok(())
}

#[test]
fn a_module_mock_keeps_exposed() -> Result<(), String> {
    let test = format!(
        "{HEAD}vi.mock(\"../src/dep\", () => ({{}}));\nit(\"x\", async () => {{\n{HAPPY}\n}});\n"
    );
    let finding = edit_with_test("catch-mocked", LOAD, 5, &test)?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "{:?}",
        finding.missing
    );
    Ok(())
}

#[test]
fn every_related_test_must_lack_a_signal() -> Result<(), String> {
    let both_quiet = format!(
        "{HEAD}\nit(\"a\", async () => {{\n{HAPPY}\n}});\nit(\"b\", async () => {{\n  await expect(load(async () => 5, 0)).resolves.toBe(5);\n}});\n"
    );
    let weak = edit_with_test("catch-two-quiet", LOAD, 5, &both_quiet)?;
    assert_eq!(
        weak.class,
        ExposureClass::WeaklyExposed,
        "{:?}",
        weak.missing
    );
    let one_throws = format!(
        "{HEAD}\nit(\"a\", async () => {{\n{HAPPY}\n}});\nit(\"b\", async () => {{\n  await expect(load(async () => {{ throw 1; }}, 5)).resolves.toBe(5);\n}});\n"
    );
    let kept = edit_with_test("catch-one-throws", LOAD, 5, &one_throws)?;
    assert_eq!(kept.class, ExposureClass::Exposed, "{:?}", kept.missing);
    Ok(())
}

#[test]
fn an_operator_on_the_call_result_keeps_exposed() -> Result<(), String> {
    // `0 in 42` throws, so the catch runs with no throw-capable word in the test.
    let owner = "export function load(read: () => number, fallback: number): boolean {\n  try {\n    return 0 in read();\n  } catch {\n    return fallback + 1;\n  }\n}\n";
    let test = format!("{HEAD}\nit(\"x\", () => {{\n  expect(load(() => 42, 0)).toBe(1);\n}});\n");
    let finding = edit_with_test("catch-in-operator", owner, 5, &test)?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "{:?}",
        finding.missing
    );
    Ok(())
}

const PARSE: &str = "export function load(s: string, fallback: number): number {\n  try {\n    return JSON.parse(s);\n  } catch {\n    return fallback + 1;\n  }\n}\n";

fn parse_test(calls: &[&str]) -> String {
    let mut test = String::from(HEAD);
    for (index, call) in calls.iter().enumerate() {
        test.push_str(&format!(
            "\nit(\"parses {index}\", () => {{\n  expect({call}).toEqual({{ a: 1 }});\n}});\n"
        ));
    }
    test
}

/// #17777: `JSON.parse` of a string throws only on text that is not JSON, so
/// a catch arm guarding it never runs when every call passes valid JSON.
#[test]
fn json_parse_given_only_valid_json_leaves_the_catch_arm_unreached() -> Result<(), String> {
    let test = parse_test(&["load('{\"a\":1}', 0)", "load(\"[1, 2]\", 0)"]);
    let finding = edit_with_test("catch-json-valid", PARSE, 5, &test)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(
        finding
            .missing
            .iter()
            .any(|line| line.contains("runs only when `JSON.parse(s)` throws")),
        "{:?}",
        finding.missing
    );
    // No semicolons, an assignment in the try, a bare `catch` and a parameter
    // read in the arm: the try is still read, and the bare `catch` binds
    // nothing (secure-json-parse style).
    let asi = "export function safeParse (text, fallback) {\n  let result\n  try {\n    result = JSON.parse(text)\n  } catch {\n    result = undefined\n  }\n  return result ?? fallback\n}\n";
    let root = ts_unique_tempdir("catch-json-asi")?;
    ts_write_file(
        &root.join("src/load.js"),
        &asi.replace("result = undefined", "result = null"),
    )?;
    ts_write_file(
        &root.join("tests/load.test.js"),
        "import test from 'node:test'\nimport assert from 'node:assert'\nimport { safeParse } from '../src/load.js'\n\ntest('parses valid json', () => {\n  assert.deepStrictEqual(safeParse('{\"a\":1}', 0), { a: 1 })\n})\n",
    )?;
    let line = |text: &str| crate::analysis::diff::ChangedLine {
        line: 6,
        text: text.to_string(),
        new_side_line: 6,
    };
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[ChangedFile {
            path: PathBuf::from("src/load.js"),
            added_lines: vec![line("    result = null")],
            removed_lines: vec![line("    result = undefined")],
        }],
    );
    let _ = std::fs::remove_dir_all(&root);
    let class = result?
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.line == 6)
        .map(|finding| finding.class);
    assert_eq!(class, Some(ExposureClass::WeaklyExposed));
    Ok(())
}

#[test]
fn json_parse_given_invalid_or_unreadable_text_keeps_exposed() -> Result<(), String> {
    for (label, calls) in [
        (
            "catch-json-one-invalid",
            vec!["load('{\"a\":1}', 0)", "load('{a:1}', 0)"],
        ),
        ("catch-json-escape", vec!["load('{\"a\":\\u0031}', 0)"]),
        ("catch-json-template", vec!["load(`{\"a\":1}`, 0)"]),
        ("catch-json-spread", vec!["load(...['{\"a\":1}', 0])"]),
        ("catch-json-empty", vec!["load('', 0)"]),
    ] {
        let finding = edit_with_test(label, PARSE, 5, &parse_test(&calls))?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{label}");
    }
    // More guarded code than the one parse keeps the textual rule's refusal.
    let two = "export function load(s: string, fallback: number): number {\n  try {\n    const v = JSON.parse(s);\n    return v.a;\n  } catch {\n    return fallback + 1;\n  }\n}\n";
    let finding = edit_with_test(
        "catch-json-two-statements",
        two,
        6,
        &parse_test(&["load('{\"a\":1}', 0)"]),
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn json_parse_catch_guard_reads_one_parse_of_a_parameter() {
    use super::super::catch_arm_guard::{
        argument_is_valid_json_literal, catch_arm_guarding_json_parse,
    };
    let params = vec!["s".to_string(), "fallback".to_string()];
    let owner = |body: &str| {
        format!(
            "function load(s, fallback) {{\n  try {{\n    {body}\n  }} catch {{\n    return fallback;\n  }}\n}}\n"
        )
    };
    for body in [
        "return JSON.parse(s);",
        "const v = JSON.parse(s)",
        "result = JSON.parse(s);",
    ] {
        assert_eq!(
            catch_arm_guarding_json_parse(&owner(body), 1, 5, "    return fallback;", &params),
            Some("s".to_string()),
            "{body}"
        );
    }
    for body in [
        "return JSON.parse(other);",
        "return JSON.parse(s, reviver);",
        "return JSON.parse(s.trim());",
        "log(s); return JSON.parse(s);",
        "return parse(s);",
        "return JSON.parse(s) + 1;",
    ] {
        assert_eq!(
            catch_arm_guarding_json_parse(&owner(body), 1, 5, "    return fallback;", &params),
            None,
            "{body}"
        );
    }
    // Outside the catch arm.
    assert_eq!(
        catch_arm_guarding_json_parse(
            &owner("return JSON.parse(s);"),
            1,
            3,
            "    return JSON.parse(s);",
            &params
        ),
        None
    );
    for valid in ["'{\"a\":1}'", "\"[1, 2]\"", "'7'", "'null'", "' true '"] {
        assert!(argument_is_valid_json_literal(valid), "{valid}");
    }
    for invalid in [
        "'{a:1}'",
        "''",
        "'{\"a\":\\u0031}'",
        "`{}`",
        "text",
        "'{}' + x",
        "'\"a'",
    ] {
        assert!(!argument_is_valid_json_literal(invalid), "{invalid}");
    }
}

const ERROR_CLASS: &str = "export class SearchError extends Error {
  constructor(public input: unknown) {
    let shown;
    try {
      shown = JSON.stringify(input);
    } catch (e) {
      shown = '[obj]';
    }
    super(`no match for ${shown}`);
  }
}
";

fn message_finding(label: &str, source: &str, check: &str) -> Result<Finding, String> {
    let test = format!(
        "import {{ describe, expect, it }} from 'vitest';\nimport {{ SearchError as Failure }} from '../src/settings';\ndescribe('search', () => {{\n  it('error message', () => {{\n    {check}\n  }});\n}});\n"
    );
    super::nested_callback_tests::settings_finding_in(
        label,
        source,
        (7, source.lines().nth(6).ok_or("missing catch assignment")?),
        &test,
        "      shown = String(input);",
    )
}

#[test]
fn exact_message_can_observe_a_constructor_catch_local() -> Result<(), String> {
    for (label, check) in [
        (
            "bigint-old",
            "expect(new Failure(1n).message).toBe('no match for 1');",
        ),
        (
            "bigint-hex",
            "expect(new Failure(0x10n).message).toBe('no match for 16');",
        ),
        (
            "bigint-new",
            "expect(new Failure(1n).message).toBe('no match for [obj]');",
        ),
        (
            "cycle",
            "const circular: any = {}; circular.self = circular; expect(new Failure(circular).message).toBe('no match for [object Object]');",
        ),
    ] {
        let finding = message_finding(label, ERROR_CLASS, check)?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{label}");
        assert_eq!(finding.probe.family, ProbeFamily::ReturnValue, "{label}");
        assert!(
            finding.activation.missing_discriminators.is_empty(),
            "{label}"
        );
    }
    Ok(())
}

#[test]
fn constructor_message_needs_the_throw_the_flow_and_a_distinguishing_pin() -> Result<(), String> {
    let pin = "expect(new Failure(1n).message).toBe('no match for 1');";
    for (label, check) in [
        ("number", pin.replace("1n", "1")),
        ("separate-object", "const c: any = {}; c.self = {}; expect(new Failure(c).message).toBe('no match for [object Object]');".to_string()),
        ("wrong-message", pin.replace("for 1", "for 3")),
        ("wrong-property", pin.replace(".message", ".name")),
        ("hidden-global", format!("BigInt.prototype.toJSON = () => '1'; {pin}")),
    ] {
        let finding = message_finding(label, ERROR_CLASS, &check)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{label}");
    }
    for (label, from, to) in [
        ("shadowed-local", "catch (e)", "catch (shown)"),
        ("overwritten", "super(", "shown = 'ignored'; super("),
        ("unused-local", "${shown}", "unknown"),
        ("wrong-conversion", "JSON.stringify(input)", "String(input)"),
        ("same-value", "'[obj]'", "'1'"),
    ] {
        let finding = message_finding(label, &ERROR_CLASS.replace(from, to), pin)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{label}");
    }
    Ok(())
}

#[test]
fn nested_conversion_guard_can_be_observed_from_a_suite() -> Result<(), String> {
    let source = ERROR_CLASS.replace(
        "      shown = '[obj]';",
        "      try {\n        shown = '[obj]';\n      } catch {\n        shown = 'unknown';\n      }",
    );
    let test = "import { SearchError } from '../src/settings';
describe('search', () => {
  describe('errors', () => {
    it('simple', () => { expect(1).toBe(1); });
    it('message', () => {
      const c: { self?: unknown } = {};
      c.self = c;
      expect(new SearchError(c).message).toBe('no match for [object Object]');
      expect(new SearchError(1n).message).toBe('no match for 1');
    });
  });
});
";
    for (label, source, test, expected) in [
        (
            "nested-conversion",
            source.clone(),
            test.to_string(),
            ExposureClass::Exposed,
        ),
        (
            "conversion-finally",
            source.replace("} catch {", "} finally {"),
            test.to_string(),
            ExposureClass::WeaklyExposed,
        ),
        (
            "sibling-overrides",
            source,
            test.replace(
                "expect(1).toBe(1);",
                "BigInt.prototype.toJSON = () => '1'; Object.prototype.toJSON = () => 'ok';",
            ),
            ExposureClass::WeaklyExposed,
        ),
    ] {
        let finding = super::nested_callback_tests::settings_finding_in(
            label,
            &source,
            (8, "        shown = '[obj]';"),
            &test,
            "        shown = String(input);",
        )?;
        assert_eq!(finding.class, expected, "{label}");
    }
    Ok(())
}
