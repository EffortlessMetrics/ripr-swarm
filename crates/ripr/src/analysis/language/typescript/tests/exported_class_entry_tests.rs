//! Members of an exported class as module entries (#17560): a module-private
//! helper that only the constructor, a plain method or a getter of an
//! exported class calls is reached by tests that construct the class, call
//! the method or read the getter, as the bounded `static_unknown` entry
//! relation, never `exposed`. A member no test runs leaves the helper
//! `no_static_path`.

use super::*;

const SRC: &str = "const validate = (interval: number): void => {\n  if (interval === 0) {\n    throw new TypeError('zero interval');\n  }\n};\nfunction label(name: string): string {\n  return name.toUpperCase();\n}\nfunction drainLimit(size: number): number {\n  return size > 10 ? 10 : size;\n}\nfunction checkSize(size: number): void {\n  if (size < 0) {\n    throw new RangeError('negative');\n  }\n}\nfunction clamp(value: number): number {\n  return value < 1 ? 1 : value;\n}\nexport default class Queue {\n  interval: number;\n  name = 'q';\n  constructor(interval: number) {\n    validate(interval);\n    this.interval = interval;\n  }\n  get title(): string {\n    return label(this.name);\n  }\n  drain(): number {\n    return drainLimit(this.interval);\n  }\n  static make(size: number): Queue {\n    checkSize(size);\n    return new Queue(size);\n  }\n  set limit(value: number) {\n    this.interval = clamp(value);\n  }\n}\n";

const VALIDATE_LINE: usize = 3;
const LABEL_LINE: usize = 7;
const DRAIN_LINE: usize = 10;
const CHECK_LINE: usize = 13;
const CLAMP_LINE: usize = 18;

/// `(entry name, class name, method kind)` of the owner's class member
/// entries.
fn class_entries(source: &str, owner: &str) -> Vec<(String, String, TypeScriptMethodKind)> {
    extract_owners(Path::new("src/q.ts"), source)
        .into_iter()
        .find(|candidate| candidate.name == owner)
        .map(|candidate| {
            candidate
                .module_entries
                .into_iter()
                .filter_map(|entry| {
                    let member = entry.exported_class?;
                    Some((entry.name, member.class_name, member.method_kind))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn finding_for(
    label: &str,
    source: &str,
    test: &str,
    line: usize,
    owner: &str,
) -> Result<Finding, String> {
    let text = source
        .lines()
        .nth(line - 1)
        .ok_or_else(|| format!("{label}: no line {line}"))?;
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/q.ts"), source)?;
    ts_write_file(&root.join("tests/q.test.ts"), test)?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines("src/q.ts", &[(line, text)])],
    )?;
    let _ = std::fs::remove_dir_all(&root);
    let suffix = format!("::{owner}");
    result
        .findings
        .into_iter()
        .find(|finding| {
            finding
                .probe
                .owner
                .as_ref()
                .is_some_and(|candidate| candidate.0.ends_with(&suffix))
        })
        .ok_or_else(|| format!("{label}: expected a finding for `{owner}`"))
}

fn test_source(body: &str) -> String {
    format!(
        "import {{ it, expect, vi }} from 'vitest';\nimport * as mod from '../src/q';\nimport Queue from '../src/q';\n\nit('runs', () => {{\n{body}\n}});\n"
    )
}

fn assert_reached(label: &str, line: usize, owner: &str, body: &str) -> Result<(), String> {
    let finding = finding_for(label, SRC, &test_source(body), line, owner)?;
    assert_eq!(finding.ripr.reach.state, StageState::Yes, "{label}");
    assert_eq!(finding.class, ExposureClass::StaticUnknown, "{label}");
    assert!(
        finding
            .missing
            .iter()
            .any(|line| line.contains("only through same-module callers (`Queue.")),
        "{label}: missing: {:?}",
        finding.missing
    );
    Ok(())
}

fn assert_not_reached(label: &str, line: usize, owner: &str, body: &str) -> Result<(), String> {
    let finding = finding_for(label, SRC, &test_source(body), line, owner)?;
    assert_eq!(finding.class, ExposureClass::NoStaticPath, "{label}");
    Ok(())
}

#[test]
fn fixture_parses_the_intended_owners() {
    let owners = extract_owners(Path::new("src/q.ts"), SRC);
    for expected in ["validate", "label", "drainLimit", "checkSize", "clamp"] {
        assert!(
            owners
                .iter()
                .any(|owner| owner.name == expected && owner.class_name.is_none()),
            "missing top-level owner {expected}"
        );
    }
    for (line, text) in [
        (VALIDATE_LINE, "zero interval"),
        (LABEL_LINE, "toUpperCase"),
        (DRAIN_LINE, "size > 10"),
        (CHECK_LINE, "size < 0"),
        (CLAMP_LINE, "value < 1"),
    ] {
        assert!(
            SRC.lines().nth(line - 1).is_some_and(|l| l.contains(text)),
            "line {line} is not `{text}`"
        );
    }
}

#[test]
fn constructor_method_and_getter_are_entries_of_their_helpers() {
    let queue = |name: &str, kind| (name.to_string(), "Queue".to_string(), kind);
    assert_eq!(
        class_entries(SRC, "validate"),
        [queue("constructor", TypeScriptMethodKind::Constructor)]
    );
    assert_eq!(
        class_entries(SRC, "label"),
        [queue("title", TypeScriptMethodKind::Getter)]
    );
    assert_eq!(
        class_entries(SRC, "drainLimit"),
        [queue("drain", TypeScriptMethodKind::Ordinary)]
    );
}

#[test]
fn static_method_and_setter_are_no_entries() {
    assert!(class_entries(SRC, "checkSize").is_empty());
    assert!(class_entries(SRC, "clamp").is_empty());
}

#[test]
fn an_extends_class_still_gives_entries() {
    let source = format!(
        "class Base {{}}\n{}",
        SRC.replacen(
            "export default class Queue {",
            "export default class Queue extends Base {",
            1,
        )
    );
    assert_eq!(
        class_entries(&source, "validate"),
        [(
            "constructor".to_string(),
            "Queue".to_string(),
            TypeScriptMethodKind::Constructor
        )]
    );
}

#[test]
fn a_decorated_or_reassigned_class_gives_no_entries() {
    let decorated = SRC.replacen("  drain(): number {", "  @log\n  drain(): number {", 1);
    assert_ne!(decorated, SRC);
    assert!(class_entries(&decorated, "drainLimit").is_empty());
    let replaced = format!("{SRC}Queue.prototype.drain = () => 0;\n");
    assert!(class_entries(&replaced, "drainLimit").is_empty());
    // The constructor still runs on `new Queue(...)`.
    assert_eq!(class_entries(&replaced, "validate").len(), 1);
}

#[test]
fn constructing_the_class_reaches_the_constructor_helper() -> Result<(), String> {
    assert_reached(
        "exported-class-ctor",
        VALIDATE_LINE,
        "validate",
        "  expect(() => new Queue(0)).toThrow('zero interval');",
    )
}

#[test]
fn calling_the_method_reaches_its_helper() -> Result<(), String> {
    assert_reached(
        "exported-class-method",
        DRAIN_LINE,
        "drainLimit",
        "  expect(new Queue(12).drain()).toBe(10);",
    )
}

#[test]
fn reading_the_getter_reaches_its_helper() -> Result<(), String> {
    assert_reached(
        "exported-class-getter",
        LABEL_LINE,
        "label",
        "  expect(new Queue(1).title).toBe('Q');",
    )
}

#[test]
fn a_method_no_test_calls_leaves_its_helper_without_a_path() -> Result<(), String> {
    assert_not_reached(
        "exported-class-uncalled-method",
        DRAIN_LINE,
        "drainLimit",
        "  expect(new Queue(12).interval).toBe(12);",
    )
}

#[test]
fn static_method_and_setter_helpers_stay_without_a_path() -> Result<(), String> {
    assert_not_reached(
        "exported-class-static",
        CHECK_LINE,
        "checkSize",
        "  expect(() => Queue.make(-1)).toThrow('negative');",
    )?;
    assert_not_reached(
        "exported-class-setter",
        CLAMP_LINE,
        "clamp",
        "  const q = new Queue(1);\n  q.limit = 0;\n  expect(q.interval).toBe(1);",
    )
}

#[test]
fn a_fabricated_class_or_method_is_not_related() -> Result<(), String> {
    assert_not_reached(
        "exported-class-fabricated",
        VALIDATE_LINE,
        "validate",
        "  vi.spyOn(mod, 'default').mockImplementation(() => ({}) as any);\n  expect(() => new Queue(0)).toThrow('zero interval');",
    )?;
    assert_not_reached(
        "exported-class-replaced-method",
        DRAIN_LINE,
        "drainLimit",
        "  const q = new Queue(12);\n  vi.spyOn(q, 'drain').mockReturnValue(10);\n  expect(q.drain()).toBe(10);",
    )
}

#[test]
fn a_weak_oracle_behind_the_entry_is_never_exposed() -> Result<(), String> {
    let finding = finding_for(
        "exported-class-weak",
        SRC,
        &test_source("  expect(() => new Queue(0)).toThrow();"),
        VALIDATE_LINE,
        "validate",
    )?;
    assert_ne!(finding.class, ExposureClass::Exposed);
    Ok(())
}

/// A method that returns a callback runs none of the callback's body:
/// `makeTask(n)` builds `() => runTask(n)` and returns it uncalled, so
/// `runTask` is no call of `makeTask` (Devin, PR #18254). A helper the
/// method calls before returning still is.
const CALLBACK_SRC: &str = "const runTask = (n: number): number => {\n  return n + 1;\n};\nconst prepare = (n: number): number => {\n  return n * 2;\n};\nconst drainTask = (n: number): number => {\n  return n - 1;\n};\nexport default class Queue {\n  makeTask(n: number): () => number {\n    prepare(n);\n    return () => runTask(n);\n  }\n  makeDrain(n: number) {\n    return function* () {\n      yield drainTask(n);\n    };\n  }\n}\n";

const RUN_TASK_LINE: usize = 2;

#[test]
fn a_returned_callback_is_no_call_of_the_method() {
    assert!(
        class_entries(CALLBACK_SRC, "runTask").is_empty(),
        "the returned arrow's call must not make `makeTask` an entry of `runTask`"
    );
    assert!(
        class_entries(CALLBACK_SRC, "drainTask").is_empty(),
        "a returned generator's body must not make `makeDrain` an entry"
    );
    // Positive control: the helper called before the return is a call.
    assert_eq!(
        class_entries(CALLBACK_SRC, "prepare"),
        [(
            "makeTask".to_string(),
            "Queue".to_string(),
            TypeScriptMethodKind::Ordinary
        )]
    );
}

#[test]
fn a_test_of_the_returned_callback_type_does_not_reach_its_body() -> Result<(), String> {
    assert!(
        CALLBACK_SRC
            .lines()
            .nth(RUN_TASK_LINE - 1)
            .is_some_and(|line| line.contains("n + 1"))
    );
    let test = test_source("  expect(typeof new Queue().makeTask(1)).toBe('function');");
    let finding = finding_for(
        "exported-class-returned-callback",
        CALLBACK_SRC,
        &test,
        RUN_TASK_LINE,
        "runTask",
    )?;
    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    Ok(())
}

/// `Object.defineProperty(Queue.prototype, 'drain', ...)` names the member
/// in a string literal, which the masked source blanks; the replacement is
/// still a replacement, so the member is no entry (Devin, PR #18254).
#[test]
fn a_descriptor_replacement_withholds_the_member() {
    for (member, helper) in [("drain", "drainLimit"), ("title", "label")] {
        for quote in ['\'', '"', '`'] {
            let replaced = format!(
                "{SRC}Object.defineProperty(Queue.prototype, {quote}{member}{quote}, {{ get: () => () => 0 }});\n"
            );
            assert!(
                class_entries(&replaced, helper).is_empty(),
                "{member} with {quote}: a replaced member must give no entry"
            );
        }
    }
    let defined = format!(
        "{SRC}Object.defineProperties(Queue.prototype, {{ drain: {{ value: () => 0 }} }});\n"
    );
    assert!(class_entries(&defined, "drainLimit").is_empty());
    // Control: a descriptor on another property keeps the member, and the
    // constructor always runs on `new Queue(...)`.
    let other =
        format!("{SRC}Object.defineProperty(Queue.prototype, 'size', {{ get: () => 0 }});\n");
    assert_eq!(class_entries(&other, "drainLimit").len(), 1);
    assert_eq!(class_entries(&other, "label").len(), 1);
    let ctor = format!(
        "{SRC}Object.defineProperty(Queue.prototype, 'constructor', {{ value: Queue }});\n"
    );
    assert_eq!(class_entries(&ctor, "validate").len(), 1);
}

/// A module-private helper with the same name as the method may be called from
/// the method without the member header counting as a shadowing declaration
/// (#19507).
const SAME_NAMED_HELPER_SRC: &str = "function parse(s: string) {\n  return s.trim();\n}\nexport class Parser {\n  parse(s: string) {\n    return parse(s);\n  }\n}\n";

const PARSE_HELPER_LINE: usize = 2;

const IDENTITY_PARSE_SRC: &str = "function parse(s: string) {\n  return s.trim();\n}\nexport class Parser {\n  parse(s: string) {\n    return s;\n  }\n}\n";

#[test]
fn a_same_named_method_that_never_calls_the_helper_is_not_an_entry() {
    assert!(
        class_entries(IDENTITY_PARSE_SRC, "parse").is_empty(),
        "the method header must not create a call edge to the top-level parse helper"
    );
}

#[test]
fn a_same_named_helper_is_an_entry_of_the_method() {
    assert_eq!(
        class_entries(SAME_NAMED_HELPER_SRC, "parse"),
        [(
            "parse".to_string(),
            "Parser".to_string(),
            TypeScriptMethodKind::Ordinary
        )]
    );
}

fn parser_test_source(body: &str) -> String {
    format!(
        "import {{ it, expect }} from 'vitest';\nimport {{ Parser }} from '../src/q';\n\nit('runs', () => {{\n{body}\n}});\n"
    )
}

#[test]
fn a_test_of_the_same_named_wrapper_relates() -> Result<(), String> {
    let finding = finding_for(
        "exported-class-same-named-helper",
        SAME_NAMED_HELPER_SRC,
        &parser_test_source("  expect(new Parser().parse('  hi  ')).toBe('hi');"),
        PARSE_HELPER_LINE,
        "parse",
    )?;
    assert_eq!(finding.ripr.reach.state, StageState::Yes);
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    Ok(())
}

#[test]
fn a_nested_same_named_function_in_the_body_blocks_the_edge() {
    let nested = "function parse(s: string) {\n  return s.trim();\n}\nexport class Shadowed {\n  run() {\n    function parse(s: string) {\n      return s;\n    }\n    return parse('');\n  }\n}\n";
    assert!(
        class_entries(nested, "parse").is_empty(),
        "a nested function parse must not make run an entry of the top-level parse"
    );
    let shadowed_param = "function parse(s: string) {\n  return s.trim();\n}\nexport class Shadowed {\n  wrap(parse: string) {\n    return parse(parse);\n  }\n}\n";
    assert!(
        class_entries(shadowed_param, "parse").is_empty(),
        "a shadowing parameter must not relate the helper through the method"
    );
    let second_param = "function parse(s: string) {\n  return s.trim();\n}\nexport class Shadowed {\n  wrap(a: number, parse: string) {\n    return parse(a);\n  }\n}\n";
    assert!(
        class_entries(second_param, "parse").is_empty(),
        "a second formal parameter named parse must not relate the helper"
    );
    let rest_param = "function parse(s: string) {\n  return s.trim();\n}\nexport class Shadowed {\n  wrap(...parse: string[]) {\n    return parse[0];\n  }\n}\n";
    assert!(
        class_entries(rest_param, "parse").is_empty(),
        "a rest parameter named parse must not relate the helper"
    );
}

#[test]
fn a_spy_on_an_unrelated_modules_default_does_not_withhold_the_class() -> Result<(), String> {
    let clock = "export default function now() {\n  return 1;\n}\n";
    let root = ts_unique_tempdir("exported-class-unrelated-default-spy")?;
    ts_write_file(&root.join("src/q.ts"), SRC)?;
    ts_write_file(&root.join("src/clock.ts"), clock)?;
    let test = "import { it, expect, vi } from 'vitest';\nimport Queue from '../src/q';\nimport * as clockModule from '../src/clock';\n\nit('runs', () => {\n  vi.spyOn(clockModule, 'default').mockReturnValue(0 as any);\n  expect(() => new Queue(0)).toThrow('zero interval');\n});\n"
        .to_string();
    ts_write_file(&root.join("tests/q.test.ts"), &test)?;
    let line = SRC
        .lines()
        .nth(VALIDATE_LINE - 1)
        .ok_or("missing validate line")?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines("src/q.ts", &[(VALIDATE_LINE, line)])],
    )?;
    let _ = std::fs::remove_dir_all(&root);
    let finding = result
        .findings
        .into_iter()
        .find(|f| {
            f.probe
                .owner
                .as_ref()
                .is_some_and(|o| o.0.ends_with("::validate"))
        })
        .ok_or("expected validate finding")?;
    assert_eq!(
        finding.ripr.reach.state,
        StageState::Yes,
        "unrelated default spy must not withhold Queue.constructor -> validate"
    );
    Ok(())
}

#[test]
fn a_spy_on_the_class_module_default_still_withholds() -> Result<(), String> {
    assert_not_reached(
        "exported-class-own-module-default-spy",
        VALIDATE_LINE,
        "validate",
        "  vi.spyOn(mod, 'default').mockImplementation(() => ({}) as any);\n  expect(() => new Queue(0)).toThrow('zero interval');",
    )
}

#[test]
fn a_commented_spy_target_on_the_class_module_still_withholds() -> Result<(), String> {
    assert_not_reached(
        "exported-class-commented-spy-target",
        VALIDATE_LINE,
        "validate",
        "  vi.spyOn(mod /* ns */, 'default').mockImplementation(() => ({}) as any);\n  expect(() => new Queue(0)).toThrow('zero interval');",
    )
}

#[test]
fn a_dynamic_import_fabricated_default_spy_withholds_the_class() -> Result<(), String> {
    let root = ts_unique_tempdir("exported-class-dynamic-import-spy")?;
    ts_write_file(&root.join("src/q.ts"), SRC)?;
    let test = "import { it, expect, vi } from 'vitest';\nimport Queue from '../src/q';\n\nit('runs', async () => {\n  const mod = await import('../src/q');\n  vi.spyOn(mod, 'default').mockImplementation(() => ({}) as any);\n  expect(() => new Queue(0)).toThrow('zero interval');\n});\n"
        .to_string();
    ts_write_file(&root.join("tests/q.test.ts"), &test)?;
    let line = SRC
        .lines()
        .nth(VALIDATE_LINE - 1)
        .ok_or("missing validate line")?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines("src/q.ts", &[(VALIDATE_LINE, line)])],
    )?;
    let _ = std::fs::remove_dir_all(&root);
    let finding = result
        .findings
        .into_iter()
        .find(|f| {
            f.probe
                .owner
                .as_ref()
                .is_some_and(|o| o.0.ends_with("::validate"))
        })
        .ok_or("expected validate finding")?;
    assert_ne!(
        finding.ripr.reach.state,
        StageState::Yes,
        "dynamic-import fabricated default spy must withhold constructor reach"
    );
    Ok(())
}
