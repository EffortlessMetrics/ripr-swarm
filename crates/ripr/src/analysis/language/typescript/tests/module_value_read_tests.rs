//! A module-level non-function `const` (regex, symbol, lookup object) reached
//! through a same-module function a test calls (#13592 cause B2). The edge
//! exists only for a provably read-only, unshadowed use; the verdict is the
//! bounded `static_unknown` entry reach, never `exposed`. Any other reference
//! from an exported function is a closure entry only (#18675), which also
//! reads `static_unknown` at most.

use super::*;

const SRC: &str = "const SLASH_RE = /%252F/g;\nexport function decodeThing(text: string): string {\n  return decodeURIComponent(text.replace(SLASH_RE, \"%2F\"));\n}\n";
const TEST: &str = "import { it, expect } from 'vitest';\nimport { decodeThing } from '../src/c';\n\nit('decodes', () => {\n  expect(decodeThing('a%252Fb')).toBe('a%2Fb');\n});\n";

/// Readers that give `owner` a value-read (call-strength) entry.
fn entry_names(source: &str, owner: &str) -> Vec<String> {
    entries_with_closure(source, owner, false)
}

/// Readers that give `owner` only a closure entry (#18675).
fn closure_entry_names(source: &str, owner: &str) -> Vec<String> {
    entries_with_closure(source, owner, true)
}

fn entries_with_closure(source: &str, owner: &str, closure: bool) -> Vec<String> {
    extract_owners(Path::new("src/c.ts"), source)
        .into_iter()
        .find(|candidate| candidate.name == owner)
        .map(|candidate| {
            candidate
                .module_entries
                .into_iter()
                .filter(|entry| entry.closure == closure)
                .map(|entry| entry.name)
                .collect()
        })
        .unwrap_or_default()
}

fn value_finding(label: &str, source: &str, test: &str, owner: &str) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/c.ts"), source)?;
    ts_write_file(&root.join("tests/c.test.ts"), test)?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines(
            "src/c.ts",
            &[(1, "const SLASH_RE = /%252X/g;")],
        )],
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

#[test]
fn read_only_const_is_reached_through_the_exported_reader() {
    assert_eq!(entry_names(SRC, "SLASH_RE"), ["decodeThing"]);
}

#[test]
fn reader_call_forms_are_the_allowlist() {
    for (label, body) in [
        ("test", "return SLASH_RE.test(text) ? \"y\" : \"n\";"),
        ("exec", "return String(SLASH_RE.exec(text));"),
        ("match", "return String(text.match(SLASH_RE));"),
        ("split", "return text.split(SLASH_RE).join(\"\");"),
        ("source", "return SLASH_RE.source;"),
    ] {
        let source = format!(
            "const SLASH_RE = /x/g;\nexport function f(text: string): string {{\n  {body}\n}}\n"
        );
        assert_eq!(entry_names(&source, "SLASH_RE"), ["f"], "{label}");
    }
    let symbol = "const KEY = Symbol(\"k\");\nexport function f(o: any) {\n  return o[KEY];\n}\n";
    assert_eq!(entry_names(symbol, "KEY"), ["f"]);
    let table = "const TABLE = { a: 1 };\nexport function f(k: string) {\n  return TABLE[k];\n}\n";
    assert_eq!(entry_names(table, "TABLE"), ["f"]);
}

#[test]
fn reach_follows_same_module_helpers_within_the_hop_bound() {
    let source = "const SLASH_RE = /x/g;\nfunction clean(t: string) {\n  return t.replace(SLASH_RE, \"\");\n}\nexport function f(t: string) {\n  return clean(t);\n}\n";
    assert_eq!(entry_names(source, "SLASH_RE"), ["f"]);
}

#[test]
fn shadowed_name_gets_no_edge() {
    // A parameter, a local and a nested-callback parameter of the same name.
    for (label, body) in [
        (
            "param",
            "export function f(SLASH_RE: RegExp, t: string) {\n  return t.replace(SLASH_RE, \"\");\n}\n",
        ),
        (
            "local",
            "export function f(t: string) {\n  const SLASH_RE = /y/;\n  return t.replace(SLASH_RE, \"\");\n}\n",
        ),
        (
            "callback",
            "export function f(t: string[]) {\n  return t.map((SLASH_RE) => SLASH_RE.length);\n}\n",
        ),
        (
            "mixed",
            "export function f(t: string) {\n  const SLASH_RE = /y/;\n  return t.replace(SLASH_RE, \"\") + /x/g.source;\n}\n",
        ),
    ] {
        let source = format!("const SLASH_RE = /x/g;\n{body}");
        assert!(entry_names(&source, "SLASH_RE").is_empty(), "{label}");
        assert!(
            closure_entry_names(&source, "SLASH_RE").is_empty(),
            "{label}"
        );
    }
}

#[test]
fn non_read_mentions_get_only_a_closure_entry() {
    for (label, body) in [
        ("passed", "return Object.freeze(SLASH_RE) && t;"),
        ("returned", "return SLASH_RE;"),
        ("spread", "return [...SLASH_RE];"),
        ("shorthand", "return { SLASH_RE };"),
        ("alias", "const r = SLASH_RE;\n  return r.test(t);"),
        (
            "assigned",
            "SLASH_RE.lastIndex = 0;\n  return SLASH_RE.test(t);",
        ),
        ("mutating call", "SLASH_RE.compile(\"y\");\n  return t;"),
        ("callee arg", "return t.replace(SLASH_RE, SLASH_RE);"),
    ] {
        let source =
            format!("const SLASH_RE = /x/g;\nexport function f(t: string) {{\n  {body}\n}}\n");
        assert!(entry_names(&source, "SLASH_RE").is_empty(), "{label}");
        // The reader may still observe the value (#18675): unknown at most.
        assert_eq!(closure_entry_names(&source, "SLASH_RE"), ["f"], "{label}");
    }
}

#[test]
fn reassigned_or_mutated_binding_gets_no_edge() {
    // #17783: a `let`/`var` binding nothing rebinds is followed like a
    // `const`; an assignment anywhere or a second declaration disables it.
    for keyword in ["let", "var"] {
        let reader = format!(
            "{keyword} SLASH_RE = /x/g;\nexport function f(t: string) {{\n  return t.replace(SLASH_RE, \"\");\n}}\n"
        );
        assert_eq!(entry_names(&reader, "SLASH_RE"), vec!["f"], "{keyword}");
        for rebind in [
            "export function reset() {\n  SLASH_RE = /y/g;\n}\n",
            "SLASH_RE = /y/g;\n",
            "var SLASH_RE = /y/g;\n",
            "[SLASH_RE] = [/y/g];\n",
        ] {
            if keyword == "let" && rebind.starts_with("var ") {
                continue;
            }
            let source = format!("{reader}{rebind}");
            assert!(
                entry_names(&source, "SLASH_RE").is_empty(),
                "{keyword}: {rebind}"
            );
        }
    }
    // A const object passed as an argument and then mutated elsewhere in the
    // module disables the edge, even though the reader only reads it.
    let mutated = "const TABLE = { a: 1 };\nexport function f(k: string) {\n  return TABLE[k];\n}\nexport function g() {\n  TABLE.a = 2;\n}\n";
    assert!(entry_names(mutated, "TABLE").is_empty());
    let pushed =
        "const LIST = [1];\nexport function f() {\n  return LIST.includes(1);\n}\nLIST.push(2);\n";
    assert!(entry_names(pushed, "LIST").is_empty());
    let assigned = "const OBJ = { a: 1 };\nexport function f() {\n  return OBJ.a;\n}\nObject.assign(OBJ, { a: 2 });\n";
    assert!(entry_names(assigned, "OBJ").is_empty());
    let updated = "const BOX = { n: 1 };\nexport function f() {\n  return BOX.n;\n}\nBOX.n++;\n";
    assert!(entry_names(updated, "BOX").is_empty());
    // A reader of a mutated value is still a closure entry (#18675): it may
    // observe the value, so its tests read unknown, never a credit.
    assert_eq!(closure_entry_names(updated, "BOX"), ["f"]);
    assert_eq!(closure_entry_names(mutated, "TABLE"), ["f", "g"]);
}

#[test]
fn unused_const_and_a_callable_const_get_no_edge() {
    let unused = "const SLASH_RE = /x/g;\nexport function f(t: string) {\n  return t;\n}\n";
    assert!(entry_names(unused, "SLASH_RE").is_empty());
    // A comment is not a read.
    let comment = "const SLASH_RE = /x/g;\nexport function f(t: string) {\n  // SLASH_RE.test(t)\n  return t;\n}\n";
    assert!(entry_names(comment, "SLASH_RE").is_empty());
    // A member of another receiver is not the binding.
    let member = "const SLASH_RE = /x/g;\nexport function f(o: any) {\n  return o.SLASH_RE.test(\"x\");\n}\n";
    assert!(entry_names(member, "SLASH_RE").is_empty());
    for (label, source) in [("unused", unused), ("comment", comment), ("member", member)] {
        assert!(
            closure_entry_names(source, "SLASH_RE").is_empty(),
            "{label}"
        );
    }
}

#[test]
fn factory_const_is_reached_only_as_a_closure() {
    // A factory product is a function node, not a value: bare-call reach to it
    // never gives its `ModuleFunction` owner a call entry. What a call of it
    // runs is the code it was built from, so every entry is a closure entry
    // (#13592 closure continuation), which reads `static_unknown` at most.
    let source = "function build() {\n  return (a: number) => a;\n}\nconst made = build();\nexport function f() {\n  return made(1);\n}\n";
    let entries = extract_owners(Path::new("src/c.ts"), source)
        .into_iter()
        .find(|candidate| candidate.name == "made")
        .map(|candidate| candidate.module_entries)
        .unwrap_or_default();
    assert_eq!(
        entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>(),
        ["f"]
    );
    assert!(entries.iter().all(|entry| entry.closure), "{entries:?}");
}

#[test]
fn called_reader_reads_static_unknown_never_exposed() -> Result<(), String> {
    let finding = value_finding("b2-called", SRC, TEST, "SLASH_RE")?;
    assert!(
        finding.related_tests.iter().any(
            |test| test.relation_reason == Some(crate::domain::RelationReason::HelperOwnerCall)
        ),
        "related: {:?}",
        finding.related_tests
    );
    assert_ne!(finding.class, ExposureClass::NoStaticPath);
    assert_ne!(finding.class, ExposureClass::Exposed);
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    Ok(())
}

#[test]
fn uncalled_reader_stays_no_static_path() -> Result<(), String> {
    // The reader is exported but no test calls it.
    let finding = value_finding(
        "b2-uncalled",
        SRC,
        "import { it, expect } from 'vitest';\nimport { other } from '../src/other';\n\nit('x', () => {\n  expect(other()).toBe(1);\n});\n",
        "SLASH_RE",
    )?;
    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    assert!(
        finding.related_tests.is_empty(),
        "{:?}",
        finding.related_tests
    );
    Ok(())
}

#[test]
fn shadowed_reader_stays_no_static_path() -> Result<(), String> {
    let shadowed = "const SLASH_RE = /%252F/g;\nexport function decodeThing(text: string, SLASH_RE: RegExp): string {\n  return text.replace(SLASH_RE, \"%2F\");\n}\n";
    let finding = value_finding("b2-shadowed", shadowed, TEST, "SLASH_RE")?;
    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    Ok(())
}

#[test]
fn destructuring_pattern_is_not_an_index_access() {
    for (label, head) in [
        ("const", "const[SLASH_RE] = arr;"),
        ("let", "let[SLASH_RE] = arr;"),
        ("for-of", "for (const[SLASH_RE] of arr) {}"),
    ] {
        let source = format!(
            "const SLASH_RE = /x/g;\nconst arr = [/y/];\nexport function f(t: string) {{\n  {head}\n  return SLASH_RE.test(t);\n}}\n"
        );
        assert!(entry_names(&source, "SLASH_RE").is_empty(), "{label}");
    }
}

#[test]
fn destructuring_and_reflect_writes_get_no_edge() {
    for (label, tail) in [
        ("array target", "[TABLE.a] = [2];"),
        ("object target", "({ k: TABLE.a } = { k: 2 });"),
        ("for-of target", "for (TABLE.a of [1, 2]) {}"),
        ("reflect delete", "Reflect.deleteProperty(TABLE, \"a\");"),
        ("reflect set", "Reflect.set(TABLE, \"a\", 2);"),
        (
            "reflect define",
            "Reflect.defineProperty(TABLE, \"a\", {});",
        ),
        ("object define", "Object.defineProperty(TABLE, \"a\", {});"),
    ] {
        let source = format!(
            "const TABLE = {{ a: 1 }};\nexport function f(k: string) {{\n  return TABLE[k];\n}}\nexport function g() {{\n  {tail}\n}}\n"
        );
        assert!(entry_names(&source, "TABLE").is_empty(), "{label}");
    }
}

#[test]
fn escaping_aliasing_or_exported_value_gets_no_edge() {
    let reader = "export function f(k: string) {\n  return TABLE[k];\n}\n";
    for (label, extra, closures) in [
        (
            "module alias",
            "const alias = TABLE;\nalias.a = 2;\n",
            vec!["f"],
        ),
        ("passed to unknown", "mutate(TABLE);\n", vec!["f"]),
        (
            "call chain write",
            "TABLE.get(\"x\").prop = 1;\n",
            vec!["f"],
        ),
        // An export-list name keeps the read-only rule: no closure entry.
        ("re-export", "export { TABLE as T };\n", vec![]),
    ] {
        let source = format!("const TABLE = {{ a: 1 }};\n{reader}{extra}");
        assert!(entry_names(&source, "TABLE").is_empty(), "{label}");
        assert_eq!(closure_entry_names(&source, "TABLE"), closures, "{label}");
    }
    // An exported value is no followable value node: its reader is only a
    // closure entry (#18431), which never reads stronger than unknown.
    let exported =
        "export const TABLE = { a: 1 };\nexport function f(k: string) {\n  return TABLE[k];\n}\n";
    let entries: Vec<(String, bool)> = extract_owners(Path::new("src/c.ts"), exported)
        .into_iter()
        .find(|candidate| candidate.name == "TABLE")
        .map(|candidate| {
            candidate
                .module_entries
                .into_iter()
                .map(|entry| (entry.name, entry.closure))
                .collect()
        })
        .unwrap_or_default();
    assert_eq!(entries, [("f".to_string(), true)]);
}

#[test]
fn weak_oracle_through_same_module_caller_names_the_caller_not_an_exported_value()
-> Result<(), String> {
    let weak = TEST.replace(".toBe('a%2Fb')", ".toBeDefined()");
    let finding = value_finding("b2-weak", SRC, &weak, "SLASH_RE")?;
    let step = finding.recommended_next_step.clone().unwrap_or_default();
    assert!(step.contains("only through a same-module caller"), "{step}");
    assert!(!step.contains("exported value"), "{step}");
    Ok(())
}

#[test]
fn optional_and_computed_calls_are_not_reads() {
    for (label, tail) in [
        ("optional known mutator", "LIST.push?.(2);"),
        ("optional unknown method", "LIST.custom?.(2);"),
        ("computed-name call", "LIST[\"push\"](2);"),
        ("computed optional call", "LIST[\"push\"]?.(2);"),
    ] {
        let source = format!(
            "const LIST = [1];\nexport function f() {{\n  return LIST.includes(1);\n}}\nexport function g() {{\n  {tail}\n}}\n"
        );
        assert!(entry_names(&source, "LIST").is_empty(), "{label}");
    }
    // The same reader without the mutation keeps its edge.
    let clean = "const LIST = [1];\nexport function f() {\n  return LIST.includes(1);\n}\n";
    assert_eq!(entry_names(clean, "LIST"), ["f"]);
}

#[test]
fn later_declarator_in_a_multi_declarator_const_is_followed() {
    let source = "const OTHER = 0, TABLE = { a: 1 };\nexport function f(k: string) {\n  return TABLE[k] + OTHER;\n}\n";
    assert_eq!(entry_names(source, "TABLE"), ["f"]);
    // A write elsewhere still disables it.
    let mutated = "const OTHER = 0, TABLE = { a: 1 };\nexport function f(k: string) {\n  return TABLE[k];\n}\nexport function g() {\n  TABLE.a = 2;\n}\n";
    assert!(entry_names(mutated, "TABLE").is_empty());
}

#[test]
fn non_ascii_text_does_not_disable_value_edges() {
    let comment =
        "// caf\u{e9}\nconst RE = /x/g;\nexport function f(s: string) { return RE.test(s); }\n";
    assert_eq!(entry_names(comment, "RE"), ["f"], "comment");
    let string = "const GREETING = \"\u{597d}\u{4e16}\u{754c}\";\nconst RE = /x/g;\nexport function f(s: string) { return RE.test(s) && GREETING.length > 0; }\n";
    assert_eq!(entry_names(string, "RE"), ["f"], "string literal");
    // ufo-shaped: several consts, a CJK comment between them, helpers reading them.
    let ufo = "const PROTOCOL_REGEX = /^[\\s\\w\\0+.-]{2,}:([/\\\\]{1,2})/;\nconst TRAILING_SLASH_RE = /\\/$|\\/\\?|\\/#/;\n// \u{597d} comment\nconst JOIN_LEADING_SLASH_RE = /^\\.?\\//;\nexport function hasProtocol(input: string) {\n  return PROTOCOL_REGEX.test(input);\n}\nexport function hasTrailingSlash(input: string) {\n  return TRAILING_SLASH_RE.test(input);\n}\nexport function joinURL(a: string, b: string) {\n  return a.replace(JOIN_LEADING_SLASH_RE, \"\") + b;\n}\n";
    assert_eq!(entry_names(ufo, "PROTOCOL_REGEX"), ["hasProtocol"]);
    assert_eq!(entry_names(ufo, "TRAILING_SLASH_RE"), ["hasTrailingSlash"]);
    assert_eq!(entry_names(ufo, "JOIN_LEADING_SLASH_RE"), ["joinURL"]);
    // The multi-byte text must not hide a real write.
    let mutated = "// \u{597d}\nconst TABLE = { a: 1 };\nexport function f(k: string) { return TABLE[k]; }\nexport function g() { TABLE.a = 2; }\n";
    assert!(entry_names(mutated, "TABLE").is_empty());
}

#[test]
fn calling_the_value_itself_is_not_a_read() {
    let source = "const RE = /x/g;\nexport function f(s: string) { return RE?.(s); }\n";
    assert!(entry_names(source, "RE").is_empty());
    assert_eq!(closure_entry_names(source, "RE"), ["f"]);
}

#[test]
fn template_and_concatenation_mentions_follow_only_real_reads() {
    // Whitespace inside the interpolation and tight `a+X` are still reads.
    let spaced = "const X = 'hi';\nexport function f(n: string) { return `${ X }, ${n}`; }\n";
    assert_eq!(entry_names(spaced, "X"), ["f"], "spaced interpolation");
    let tight = "const X = 'hi';\nexport function f(n: string) { return n+X; }\n";
    assert_eq!(entry_names(tight, "X"), ["f"], "tight concatenation");
    // A parameter of the same name shadows the module value.
    let shadow = "const X = 'hi';\nexport function f(X: string) { return `${X}`; }\n";
    assert!(entry_names(shadow, "X").is_empty(), "parameter shadow");
    // An update writes the binding and is not a read.
    let update = "const X = 0;\nexport function f() { X++; return 1; }\n";
    assert!(entry_names(update, "X").is_empty(), "postfix update");
}
