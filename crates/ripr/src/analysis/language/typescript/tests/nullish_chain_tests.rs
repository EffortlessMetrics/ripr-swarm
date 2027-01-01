//! RIPR-SPEC-0246 rule 5: an edit to a non-first `??` operand needs a tested
//! input that reaches it.

use super::*;

const OWNER: &str = "export function displayName(person) {\n  return person?.nick ?? person?.nick ?? \"anonymous\";\n}\n";
const OWNER_LINE: (usize, &str) = (2, "  return person?.nick ?? person?.nick ?? \"anonymous\";");
const OWNER_LINE_TEXT: &str = "  return person?.nick ?? person?.nick ?? \"anonymous\";";
const OLD_MIDDLE: &str = "  return person?.nick ?? person?.name ?? \"anonymous\";";

fn finding(label: &str, body: &str) -> Result<Finding, String> {
    let test = format!(
        "import {{ displayName }} from \"../src/settings\";\ntest(\"name\", () => {{\n  {body}\n}});\n"
    );
    nested_callback_tests::settings_finding_in(label, OWNER, OWNER_LINE, &test, OLD_MIDDLE)
}

#[test]
fn middle_operand_edit_needs_an_input_that_reaches_it() -> Result<(), String> {
    for (label, body, expected) in [
        // The reported shape: nick set, or no person at all.
        (
            "nullish-unreached",
            "expect(displayName({ nick: \"kit\", name: \"K\" })).toBe(\"kit\");\n  expect(displayName(undefined)).toBe(\"anonymous\");",
            ExposureClass::WeaklyExposed,
        ),
        // A person with only a name reaches the middle operand.
        (
            "nullish-name-only",
            "expect(displayName({ nick: \"kit\", name: \"K\" })).toBe(\"kit\");\n  expect(displayName({ name: \"K\" })).toBe(\"K\");",
            ExposureClass::Exposed,
        ),
        (
            "nullish-null-nick",
            "expect(displayName({ nick: null, name: \"K\" })).toBe(\"K\");",
            ExposureClass::Exposed,
        ),
        // An argument the reader cannot see keeps the ladder result.
        (
            "nullish-non-literal",
            "const p = load();\n  expect(displayName(p)).toBe(\"K\");",
            ExposureClass::Exposed,
        ),
        (
            "nullish-spread-input",
            "expect(displayName({ ...base })).toBe(\"K\");",
            ExposureClass::Exposed,
        ),
        // An empty person reaches the middle operand but both versions read
        // nullish there: still no discriminating input.
        (
            "nullish-empty-object",
            "expect(displayName({})).toBe(\"anonymous\");",
            ExposureClass::WeaklyExposed,
        ),
        // One reaching input among others is enough.
        (
            "nullish-mixed",
            "expect(displayName(undefined)).toBe(\"anonymous\");\n  expect(displayName({ name: \"K\" })).toBe(\"K\");",
            ExposureClass::Exposed,
        ),
        // A local binding is read like an inline object.
        (
            "nullish-local-name-only",
            "const p = { name: \"K\" };\n  expect(displayName(p)).toBe(\"K\");",
            ExposureClass::Exposed,
        ),
    ] {
        let finding = finding(label, body)?;
        assert_eq!(finding.class, expected, "{label}");
    }
    Ok(())
}

#[test]
fn first_operand_edit_is_unchanged() -> Result<(), String> {
    let owner = "export function displayName(person) {\n  return person?.name ?? person?.name ?? \"anonymous\";\n}\n";
    let test = "import { displayName } from \"../src/settings\";\ntest(\"name\", () => {\n  expect(displayName({ nick: \"kit\", name: \"K\" })).toBe(\"K\");\n  expect(displayName(undefined)).toBe(\"anonymous\");\n});\n";
    let finding = nested_callback_tests::settings_finding_in(
        "nullish-first-operand",
        owner,
        (2, "  return person?.name ?? person?.name ?? \"anonymous\";"),
        test,
        "  return person?.nick ?? person?.name ?? \"anonymous\";",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn chain_reader_refuses_what_it_cannot_parse() {
    let params = vec!["person".to_string()];
    let read = |old: &str, new: &str| NullishChainChange::read(old, new, &params);
    assert!(
        read(
            "return person?.nick ?? person?.name ?? \"x\";",
            "return person?.nick ?? person?.nick ?? \"x\";"
        )
        .is_some()
    );
    // `||` chains, calls, ternaries and first-operand edits fail open.
    assert!(
        read(
            "return person?.a || person?.b;",
            "return person?.a || person?.c;"
        )
        .is_none()
    );
    assert!(
        read(
            "return f(person) ?? person?.b;",
            "return f(person) ?? person?.c;"
        )
        .is_none()
    );
    assert!(
        read(
            "return person?.a ?? person?.b;",
            "return person?.c ?? person?.b;"
        )
        .is_none()
    );
    assert!(read("return person?.a ?? x?.b;", "return person?.a ?? x?.c;").is_none());
}

const UNREACHED: &str = "expect(displayName({ nick: \"kit\", name: \"K\" })).toBe(\"kit\");\n  expect(displayName(undefined)).toBe(\"anonymous\");";

fn finding_for(
    label: &str,
    owner: &str,
    line: &str,
    removed: &str,
    body: &str,
) -> Result<Finding, String> {
    let test = format!(
        "import {{ displayName }} from \"../src/settings\";\ntest(\"name\", () => {{\n  {body}\n}});\n"
    );
    let at = owner.lines().position(|l| l == line).map_or(2, |i| i + 1);
    nested_callback_tests::settings_finding_in(label, owner, (at, line), &test, removed)
}

#[test]
fn a_direct_comparison_must_observe_the_returned_option_value() -> Result<(), String> {
    let direct = "assert.equal(slugify('Hello World'), 'hello-world');";
    for (label, declaration, tail, assertion, expected) in [
        (
            "plain",
            "function",
            "",
            "assert.equal(slugify('Hello World'), true);",
            ExposureClass::Exposed,
        ),
        (
            "promise",
            "async function",
            "",
            direct,
            ExposureClass::WeaklyExposed,
        ),
        (
            "iterator",
            "function*",
            "",
            direct,
            ExposureClass::WeaklyExposed,
        ),
        (
            "async-iterator",
            "async function*",
            "",
            direct,
            ExposureClass::WeaklyExposed,
        ),
        (
            "trailing",
            "function",
            " + 'x'",
            direct,
            ExposureClass::WeaklyExposed,
        ),
        (
            "transformed-pin",
            "function",
            " + 'x'",
            "assert.equal(slugify('Hello World'), 'truex');",
            ExposureClass::Exposed,
        ),
        (
            "awaited",
            "async function",
            "",
            "assert.equal(await slugify('Hello World'), true);",
            ExposureClass::Exposed,
        ),
        (
            "advanced",
            "function*",
            "",
            "assert.equal(slugify('Hello World').next().value, true);",
            ExposureClass::Exposed,
        ),
        (
            "second-use",
            "async function",
            "",
            "assert.equal(slugify('Hello World'), 'x'); assert.equal(await slugify('Hello World'), true);",
            ExposureClass::Exposed,
        ),
    ] {
        let line = format!("  return options.lowercase ?? true{tail};");
        let source = format!(
            "export {declaration} slugify(text: string, options: Options = {{}}) {{\n{line}\n}}\n"
        );
        let test = format!(
            "import assert from 'node:assert/strict';\nimport {{ test }} from 'node:test';\nimport {{ slugify }} from '../src/settings';\ntest('slug', async () => {{\n  {assertion}\n}});\n"
        );
        let found = nested_callback_tests::settings_finding_in(
            label,
            &source,
            (2, &line),
            &test,
            &line.replace("?? true", "?? false"),
        )?;
        assert_eq!(found.class, expected, "{label}");
    }
    Ok(())
}

#[test]
fn a_literal_pin_on_the_computed_option_result_keeps_credit() -> Result<(), String> {
    let line = "  return options.count ?? 2 + 3;";
    let owner = format!("export function displayName(options = {{}}) {{\n{line}\n}}\n");
    for (expected, class) in [
        (5, ExposureClass::Exposed),
        (9, ExposureClass::WeaklyExposed),
    ] {
        let finding = finding_for(
            "computed-option-result",
            &owner,
            line,
            "  return options.count ?? 1 + 3;",
            &format!("expect(displayName()).toBe({expected});"),
        )?;
        assert_eq!(finding.class, class, "pin {expected}");
    }
    Ok(())
}

#[test]
fn null_argument_reads_as_nullish() -> Result<(), String> {
    let finding = finding(
        "nullish-null-argument",
        "expect(displayName({ nick: \"kit\", name: \"K\" })).toBe(\"kit\");\n  expect(displayName(null)).toBe(\"anonymous\");",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn non_optional_read_of_undefined_fails_open() -> Result<(), String> {
    let line = "  return person.nick ?? person.nick ?? \"anonymous\";";
    let owner = format!("export function displayName(person) {{\n{line}\n}}\n");
    let finding = finding_for(
        "nullish-non-optional",
        &owner,
        line,
        "  return person.nick ?? person.name ?? \"anonymous\";",
        UNREACHED,
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn rebound_parameter_fails_open() -> Result<(), String> {
    let owner = format!(
        "export function displayName(person) {{\n  person = normalize(person);\n{OWNER_LINE_TEXT}\n}}\n"
    );
    let finding = finding_for(
        "nullish-rebound",
        &owner,
        OWNER_LINE_TEXT,
        OLD_MIDDLE,
        UNREACHED,
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn member_only_pin_keeps_the_ladder_result() -> Result<(), String> {
    let finding = finding(
        "nullish-member-pin",
        "expect(displayName({ nick: \"kit\" }).length).toBe(3);",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn or_chain_is_read_by_running_both_versions() -> Result<(), String> {
    let line = "  return person?.nick || person?.nick || \"anonymous\";";
    let owner = format!("export function displayName(person) {{\n{line}\n}}\n");
    let finding = finding_for(
        "nullish-or-chain",
        &owner,
        line,
        "  return person?.nick || person?.name || \"anonymous\";",
        UNREACHED,
    )?;
    // The `??` rule does not read `||`; `kit` and `anonymous` come back from
    // both versions all the same.
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(
        finding
            .missing
            .iter()
            .any(|line| line.contains("return the same value")),
        "{:?}",
        finding.missing
    );
    Ok(())
}

#[test]
fn final_operand_keeps_null_distinct_from_undefined() -> Result<(), String> {
    let line = "  return person?.a ?? person?.c;";
    let owner = format!("export function displayName(person) {{\n{line}\n}}\n");
    let finding = finding_for(
        "nullish-final-null",
        &owner,
        line,
        "  return person?.a ?? person?.b;",
        "expect(displayName({ a: null, b: null })).toBe(null);",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn defaulted_parameter_fails_open() -> Result<(), String> {
    let line = "  return person?.nick ?? person?.nick ?? \"anonymous\";";
    let owner = format!("export function displayName(person = {{ name: \"d\" }}) {{\n{line}\n}}\n");
    let finding = finding_for("nullish-defaulted", &owner, line, OLD_MIDDLE, UNREACHED)?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn inherited_member_is_not_absent() -> Result<(), String> {
    let line = "  return person?.nick ?? person?.constructor ?? \"x\";";
    let owner = format!("export function displayName(person) {{\n{line}\n}}\n");
    let finding = finding_for(
        "nullish-inherited",
        &owner,
        line,
        "  return person?.nick ?? person?.name ?? \"x\";",
        "expect(displayName({})).toBe(\"x\");",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn default_parameter_reader() {
    assert!(parameter_may_have_default(
        "function f(p = { a: 1 }) {}",
        "p"
    ));
    // An empty-object default leaves a property read nullish (#15357).
    assert!(!parameter_may_have_default("function f(p = {}) {}", "p"));
    assert!(!parameter_may_have_default(
        "function f(p: Opts = {}) {}",
        "p"
    ));
    assert!(parameter_may_have_default(
        "const f = (a, p: T = x) => p",
        "p"
    ));
    assert!(!parameter_may_have_default(
        "function f(a = 1, p: T) {}",
        "p"
    ));
    assert!(!parameter_may_have_default(
        "function f(p: Map<string, number>) {}",
        "p"
    ));
}

#[test]
fn proto_entry_in_the_argument_fails_open() -> Result<(), String> {
    let finding = finding(
        "nullish-proto-entry",
        "expect(displayName({ __proto__: { name: \"K\" } })).toBe(\"K\");",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn default_reader_skips_a_generic_list() {
    assert!(parameter_may_have_default(
        "function f<T = {}>(p: T = x) {}",
        "p"
    ));
    assert!(!parameter_may_have_default(
        "function f<T = {}>(p: T) {}",
        "p"
    ));
}

// #15357: a changed `const x = options.p ?? <literal>` default names the call
// that omits `p` when every observed call passes it.
const SLUG_OWNER: &str = "export function slugify(text: string, options: Opts = {}): string {\n  const lowercase = options.lowercase ?? true;\n  return lowercase ? text.toLowerCase() : text;\n}\n";
const SLUG_LINE: &str = "  const lowercase = options.lowercase ?? true;";
const SLUG_OLD: &str = "  const lowercase = options.lowercase ?? false;";

fn slug_finding(label: &str, owner: &str, line: &str, body: &str) -> Result<Finding, String> {
    let test = format!(
        "import {{ slugify }} from \"../src/settings\";\ntest(\"slug\", () => {{\n  {body}\n}});\n"
    );
    nested_callback_tests::settings_finding_in(label, owner, (2, line), &test, SLUG_OLD)
}

fn omission_facts(finding: &Finding) -> Vec<&str> {
    finding
        .activation
        .missing_discriminators
        .iter()
        .map(|fact| fact.value.as_str())
        .collect()
}

#[test]
fn changed_default_names_the_call_that_omits_the_option() -> Result<(), String> {
    let finding = slug_finding(
        "default-explicit",
        SLUG_OWNER,
        SLUG_LINE,
        "expect(slugify(\"Hello World\", { lowercase: true })).toBe(\"hello world\");\n  expect(slugify(\"a\", { lowercase: false })).toBe(\"a\");",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(
        omission_facts(&finding),
        vec![
            "call `slugify` with an object that omits `lowercase` for `options` and check the `true` fallback"
        ]
    );
    Ok(())
}

#[test]
fn changed_default_names_nothing_when_a_call_may_reach_it() -> Result<(), String> {
    for (label, owner, body) in [
        // A call that omits the option reaches the default.
        (
            "default-omitted",
            SLUG_OWNER,
            "expect(slugify(\"Hello World\")).toBe(\"hello world\");",
        ),
        // One call among several omits it.
        (
            "default-mixed",
            SLUG_OWNER,
            "expect(slugify(\"a\", { lowercase: true })).toBe(\"a\");\n  expect(slugify(\"B\")).toBe(\"b\");",
        ),
        // `undefined` is not shown to be a readable object.
        (
            "default-undefined",
            SLUG_OWNER,
            "expect(slugify(\"a\", undefined)).toBe(\"a\");",
        ),
        // The option object is not readable at the call.
        (
            "default-opaque",
            SLUG_OWNER,
            "const o = load();\n  expect(slugify(\"a\", o)).toBe(\"a\");",
        ),
        // A non-empty default object can supply the property.
        (
            "default-nonempty",
            "export function slugify(text: string, options: Opts = { lowercase: false }): string {\n  const lowercase = options.lowercase ?? true;\n  return lowercase ? text.toLowerCase() : text;\n}\n",
            "expect(slugify(\"a\", { lowercase: true })).toBe(\"a\");",
        ),
    ] {
        let finding = slug_finding(label, owner, SLUG_LINE, body)?;
        assert!(omission_facts(&finding).is_empty(), "{label}");
    }
    Ok(())
}

// Review of 95df1b989e: a call that omits the option leaves through the guard.
#[test]
fn changed_default_names_nothing_behind_an_earlier_exit() -> Result<(), String> {
    for (label, before, named) in [
        (
            "exit-return",
            "if (options.lowercase === undefined) return text;",
            0,
        ),
        (
            "exit-nullish",
            "if (options.lowercase == null) return text;",
            0,
        ),
        (
            "exit-throw",
            "if (!(\"lowercase\" in options)) throw new Error();",
            0,
        ),
        ("exit-comment", "// return early? no", 1),
        ("exit-word", "const returned = 1;", 1),
    ] {
        let owner = SLUG_OWNER.replacen("{\n", &format!("{{ {before}\n"), 1);
        let body = "expect(slugify(\"a\", { lowercase: true })).toBe(\"a\");";
        let finding = slug_finding(label, &owner, SLUG_LINE, body)?;
        assert_eq!(omission_facts(&finding).len(), named, "{label}");
    }
    Ok(())
}

// CodeRabbit on 89530ed3e2: a call that omits the option skips the condition
// that holds the changed fallback.
#[test]
fn changed_default_names_nothing_inside_a_condition() -> Result<(), String> {
    let head = "export function slugify(text: string, options: Opts = {}): string {";
    let arrow = "export const slugify = (text: string, options: Opts = {}): string => {";
    let guard = "if (options.lowercase !== undefined)";
    let tail = "  return text;\n}\n";
    for (label, open, close, named) in [
        ("cond-block", format!("{head} {guard} {{"), "}", 0),
        ("cond-arrow", format!("{arrow} {guard} {{"), "}", 0),
        ("cond-braceless", format!("{head} {guard}"), "", 0),
        (
            "cond-else",
            format!("{head} if (!options.lowercase) text; else"),
            "",
            0,
        ),
        ("cond-loop", format!("{head} for (const c of text)"), "", 0),
        (
            "cond-case",
            format!("{head} switch (options.lowercase) {{ case true:"),
            "}",
            0,
        ),
        (
            "cond-callback",
            format!("{head} const f = () => {{"),
            "};",
            0,
        ),
        ("own-statement", head.to_string(), "", 1),
        ("own-arrow", arrow.to_string(), "", 1),
        (
            "own-after-block",
            format!("{head} {guard} {{ log(); }}"),
            "",
            1,
        ),
        ("own-after-call", format!("{head} log(text)"), "", 1),
    ] {
        let owner = format!("{open}\n{SLUG_LINE}\n{close}\n{tail}");
        let body = "expect(slugify(\"a\", { lowercase: true })).toBe(\"a\");";
        let finding = slug_finding(label, &owner, SLUG_LINE, body)?;
        assert_eq!(omission_facts(&finding).len(), named, "{label}");
    }
    Ok(())
}

#[test]
fn changed_default_reader_is_closed() {
    let params = vec!["options".to_string()];
    let read = |old: &str, new: &str| NullishChainChange::read(old, new, &params);
    let default = |old: &str, new: &str| {
        read(old, new).and_then(|change| change.changed_default().map(|(p, v)| (p.to_string(), v)))
    };
    assert_eq!(
        default(SLUG_OLD, SLUG_LINE),
        Some(("lowercase".to_string(), "true".to_string()))
    );
    assert_eq!(
        default(
            "const sep = options.sep ?? \"-\";",
            "const sep = options.sep ?? \"_\";"
        ),
        Some(("sep".to_string(), "\"_\"".to_string()))
    );
    // The statement head must match on both sides (`return` vs `const`).
    assert!(read("return options.a ?? 1;", "const x = options.a ?? 2;").is_none());
    assert!(read("const x = options.a ?? 1;", "return options.a ?? 2;").is_none());
    // A renamed local, another keyword or a typed declaration is not read.
    assert!(read(SLUG_OLD, "  const lower = options.lowercase ?? true;").is_none());
    assert!(read(SLUG_OLD, "  var lowercase = options.lowercase ?? true;").is_none());
    assert!(
        read(
            "const x: boolean = options.a ?? false;",
            "const x: boolean = options.a ?? true;"
        )
        .is_none()
    );
    // A non-literal default names no value; a longer chain is not a default.
    assert!(default(SLUG_OLD, "  const lowercase = options.lowercase ?? other;").is_none());
    assert!(
        default(
            "const x = options.a ?? options.b ?? 1;",
            "const x = options.a ?? options.b ?? 2;"
        )
        .is_none()
    );
}

#[test]
fn an_omitted_property_must_distinguish_the_fallback_literals() {
    let params = vec!["options".to_string()];
    let omitted = |key: &str, old: &str, new: &str| {
        NullishChainChange::read(
            &format!("return options.{key} ?? {old};"),
            &format!("return options.{key} ?? {new};"),
            &params,
        )
        .map(|change| change.input("{}"))
    };
    assert_eq!(omitted("max", "10", "20"), Some(ChainInput::Differs));
    assert_eq!(omitted("max", "1", "1.0"), Some(ChainInput::Unreached));
    for key in ["toString", "__lookupGetter__", "__defineSetter__"] {
        assert_eq!(omitted(key, "10", "20"), Some(ChainInput::Unknown), "{key}");
    }
}

// #15357 review: with `p = {}`, an explicit `undefined` binds `{}`, whose
// inherited `constructor` the changed operand reads, so the call can tell the
// versions apart and the verdict stays put.
#[test]
fn empty_object_default_keeps_inherited_reads_for_undefined() -> Result<(), String> {
    const DEFAULT_OWNER: &str = "export function displayName(person = {}) {\n  return person?.nick ?? person?.constructor ?? \"x\";\n}\n";
    const DEFAULT_LINE: &str = "  return person?.nick ?? person?.constructor ?? \"x\";";
    const DEFAULT_OLD: &str = "  return person?.nick ?? person?.name ?? \"x\";";
    let finding_for = |label: &str, body: &str| -> Result<Finding, String> {
        let test = format!(
            "import {{ displayName }} from \"../src/settings\";\ntest(\"name\", () => {{\n  {body}\n}});\n"
        );
        nested_callback_tests::settings_finding_in(
            label,
            DEFAULT_OWNER,
            (2, DEFAULT_LINE),
            &test,
            DEFAULT_OLD,
        )
    };
    let inherited = finding_for(
        "default-undefined-inherited",
        "expect(displayName(undefined)).toBe(\"x\");",
    )?;
    assert_eq!(inherited.class, ExposureClass::Exposed);
    // Control: the same owner without a default reads both operands as
    // nullish for `undefined`, so the downgrade still applies.
    let control = nested_callback_tests::settings_finding_in(
        "default-undefined-control",
        &DEFAULT_OWNER.replace("person = {}", "person"),
        (2, DEFAULT_LINE),
        "import { displayName } from \"../src/settings\";\ntest(\"name\", () => {\n  expect(displayName(undefined)).toBe(\"x\");\n});\n",
        DEFAULT_OLD,
    )?;
    assert_eq!(control.class, ExposureClass::WeaklyExposed);
    assert!(parameter_has_empty_object_default(DEFAULT_OWNER, "person"));
    assert!(!parameter_has_empty_object_default(
        "function f(p = { a: 1 }) {}",
        "p"
    ));
    assert!(!parameter_has_empty_object_default("function f(p) {}", "p"));
    Ok(())
}

// #15357: the call that omits the option, whose whole result an exact literal
// oracle pins, closes the changed default; every other shape stays weak.
#[test]
fn omitted_option_with_exact_whole_result_closes_the_changed_default() -> Result<(), String> {
    for (label, body) in [
        (
            "omit-closes-none",
            "expect(slugify(\"Hello World\")).toBe(\"hello world\");",
        ),
        (
            "omit-closes-literal",
            "expect(slugify(\"Hello World\", { separator: \"_\" })).toEqual(\"hello_world\");",
        ),
    ] {
        let finding = slug_finding(label, SLUG_OWNER, SLUG_LINE, body)?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{label}");
        assert!(omission_facts(&finding).is_empty(), "{label}");
    }
    Ok(())
}

#[test]
fn omitted_option_without_a_whole_exact_oracle_stays_weak() -> Result<(), String> {
    for (label, body) in [
        // A projection of the result.
        (
            "weak-length",
            "expect(slugify(\"Hello World\").length).toBe(11);",
        ),
        // The option is passed explicitly.
        (
            "weak-explicit",
            "expect(slugify(\"Hello World\", { lowercase: true })).toBe(\"hello world\");",
        ),
        // The options object is a variable.
        (
            "weak-variable",
            "const o = { separator: \"_\" };\n  expect(slugify(\"Hello World\", o)).toBe(\"hello_world\");",
        ),
        // A spread can carry the key.
        (
            "weak-spread",
            "const o = { lowercase: true };\n  expect(slugify(\"Hello World\", { ...o })).toBe(\"hello world\");",
        ),
        // A spread of the argument list.
        (
            "weak-arg-spread",
            "const a = [\"Hello World\"];\n  expect(slugify(...a)).toBe(\"hello world\");",
        ),
        // A truthiness check observes no value.
        (
            "weak-truthy",
            "expect(slugify(\"Hello World\")).toBeTruthy();",
        ),
        // The result is discarded.
        (
            "weak-discarded",
            "slugify(\"Hello World\");\n  expect(1).toBe(1);",
        ),
        // The expected side is not a literal.
        (
            "weak-dynamic",
            "expect(slugify(\"Hello World\")).toBe(slugify(\"Hello World\"));",
        ),
    ] {
        let finding = slug_finding(label, SLUG_OWNER, SLUG_LINE, body)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{label}");
    }
    // A declared local the owner never reads feeds nothing the result shows.
    let dead = slug_finding(
        "omit-dead-local",
        "export function slugify(text: string, options: Opts = {}): string {\n  const lowercase = options.lowercase ?? true;\n  return text;\n}\n",
        SLUG_LINE,
        "expect(slugify(\"Hello World\")).toBe(\"Hello World\");",
    )?;
    assert_eq!(dead.class, ExposureClass::WeaklyExposed);
    Ok(())
}

// #19024 review: the owner must run the changed statement on every completed
// call and carry its value into the result.
#[test]
fn omitted_option_owner_shapes_that_may_skip_the_default_stay_weak() -> Result<(), String> {
    const HELLO: &str = "expect(slugify(\"Hello World\")).toBe(\"hello-world\");";
    for (label, owner) in [
        // The local is only logged.
        (
            "owner-logged",
            "export function slugify(text: string, options: Opts = {}): string {\n  const lowercase = options.lowercase ?? true;\n  console.log(lowercase);\n  return \"hello-world\";\n}\n",
        ),
        // The call may not take the branch.
        (
            "owner-branch",
            "export function slugify(text: string, options: Opts = {}): string {\n  if (text.length > 100) {\n  const lowercase = options.lowercase ?? true;\n  return lowercase ? \"a\" : \"b\";\n  }\n  return \"hello-world\";\n}\n",
        ),
        // A destructured twin supplies the read.
        (
            "owner-twin",
            "export function slugify(text: string, options: Opts = {}): string {\n  const { lowercase: lc } = options;\n  const lowercase = options.lowercase ?? true;\n  return lc ? \"hello-world\" : \"b\";\n}\n",
        ),
        // The local is reassigned before the read.
        (
            "owner-reassigned",
            "export function slugify(text: string, options: Opts = {}): string {\n  let lowercase = options.lowercase ?? true;\n  lowercase = false;\n  return lowercase ? \"a\" : \"hello-world\";\n}\n",
        ),
        // An inner declaration supplies the second mention.
        (
            "owner-shadowed",
            "export function slugify(text: string, options: Opts = {}): string {\n  const lowercase = options.lowercase ?? true;\n  const f = () => {\n    const lowercase = 5;\n    return lowercase;\n  };\n  return \"hello-world\";\n}\n",
        ),
        // An earlier return skips the read.
        (
            "owner-early-return",
            "export function slugify(text: string, options: Opts = {}): string {\n  const lowercase = options.lowercase ?? true;\n  if (text) return \"hello-world\";\n  return lowercase ? \"hello-world\" : \"b\";\n}\n",
        ),
        // A `var` declaration is not read.
        (
            "owner-var",
            "export function slugify(text: string, options: Opts = {}): string {\n  var lowercase = options.lowercase ?? true;\n  return lowercase ? \"hello-world\" : \"b\";\n}\n",
        ),
    ] {
        let line = if label == "owner-var" {
            "  var lowercase = options.lowercase ?? true;"
        } else if label == "owner-reassigned" {
            "  let lowercase = options.lowercase ?? true;"
        } else {
            SLUG_LINE
        };
        let old = line.replace("?? true", "?? false");
        let test = format!(
            "import {{ slugify }} from \"../src/settings\";\ntest(\"slug\", () => {{\n  {HELLO}\n}});\n"
        );
        let finding =
            nested_callback_tests::settings_finding_in(label, owner, (2, line), &test, &old)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{label}");
    }
    Ok(())
}

// A computed or quoted key is not shown to omit the option.
#[test]
fn omitted_option_computed_or_quoted_key_stays_weak() -> Result<(), String> {
    for (label, body) in [
        (
            "key-computed",
            "expect(slugify(\"Hello World\", { [\"lowercase\"]: false })).toBe(\"Hello World\");",
        ),
        (
            "key-quoted",
            "expect(slugify(\"Hello World\", { \"lowercase\": false })).toBe(\"Hello World\");",
        ),
    ] {
        let finding = slug_finding(label, SLUG_OWNER, SLUG_LINE, body)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{label}");
    }
    Ok(())
}

// The direct top-level `return options.p ?? <literal>` form closes too.
#[test]
fn omitted_option_direct_return_default_closes_the_finding() -> Result<(), String> {
    let owner = "export function slugify(text: string, options: Opts = {}): string {\n  return options.lowercase ?? true;\n}\n";
    let line = "  return options.lowercase ?? true;";
    let finding = slug_finding(
        "direct-return",
        owner,
        line,
        "expect(slugify(\"Hello World\")).toBe(true);",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

fn omitted_owner(body: &str) -> String {
    format!(
        "export function slugify(text: string, options: Opts = {{}}): string {{\n  const lowercase = options.lowercase ?? true;\n{body}}}\n"
    )
}

// #19024 review: the closed grammar. A read that does not feed the result, a
// `return` that is not a statement of its own, and an async or generator owner
// stay weak even though the test pins the whole result.
#[test]
fn omitted_option_return_that_does_not_carry_the_default_stays_weak() -> Result<(), String> {
    const HELLO: &str = "expect(slugify(\"Hello World\")).toBe(\"hello-world\");";
    let slug = "text.toLowerCase().replace(/ /g, \"-\")";
    let cases = [
        // A bare `return` then a newline returns `undefined`.
        (
            "ctl-asi",
            omitted_owner("  return\n  lowercase ? \"a\" : \"b\";\n"),
        ),
        (
            "ctl-braceless-if",
            omitted_owner(&format!(
                "  if (text.length < 0) return lowercase ? \"a\" : \"b\";\n  return {slug};\n"
            )),
        ),
        (
            "ctl-braceless-for",
            omitted_owner(&format!(
                "  for (const c of text) return {slug} + (lowercase ? \"\" : \"\");\n  return \"\";\n"
            )),
        ),
        (
            "ctl-if-else-return",
            omitted_owner(&format!(
                "  if (text.length > 0) return {slug} + (lowercase ? \"\" : \"\");\n  else return \"q\";\n"
            )),
        ),
        (
            "ctl-ignored-argument",
            omitted_owner(&format!("  return ignore(lowercase, {slug});\n")),
        ),
        (
            "ctl-shorthand-object",
            omitted_owner(&format!("  return {slug} + {{ lowercase }}.x;\n")),
        ),
        (
            "ctl-type-cast",
            omitted_owner(&format!(
                "  return {slug} as unknown as typeof lowercase & string;\n"
            )),
        ),
        (
            "ctl-void",
            omitted_owner(&format!("  return {slug} + void lowercase;\n")),
        ),
        (
            "ctl-typeof",
            omitted_owner(&format!(
                "  return {slug} + (typeof lowercase === \"boolean\" ? \"\" : \"z\");\n"
            )),
        ),
        (
            "ctl-generator",
            omitted_owner(&format!(
                "  yield 1;\n  return {slug} + (lowercase ? \"\" : \"\");\n"
            ))
            .replace("function slugify", "function* slugify"),
        ),
        (
            "ctl-async",
            omitted_owner(&format!(
                "  await Promise.resolve();\n  return {slug} + (lowercase ? \"\" : \"\");\n"
            ))
            .replace("export function", "export async function"),
        ),
    ];
    for (label, owner) in cases {
        let finding = slug_finding(label, &owner, SLUG_LINE, HELLO)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{label}");
    }
    Ok(())
}

// The three expression forms the grammar admits close the finding.
#[test]
fn omitted_option_admitted_return_forms_close_the_finding() -> Result<(), String> {
    for (label, ret, expected) in [
        ("form-name", "  return lowercase;\n", "true"),
        (
            "form-conditional",
            "  return lowercase ? \"a\" : \"b\";\n",
            "\"a\"",
        ),
        (
            "form-negated",
            "  return !lowercase ? \"a\" : \"b\";\n",
            "\"b\"",
        ),
    ] {
        let owner = omitted_owner(ret);
        let body = format!("expect(slugify(\"Hello World\")).toBe({expected});");
        let finding = slug_finding(label, &owner, SLUG_LINE, &body)?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{label}");
    }
    Ok(())
}
