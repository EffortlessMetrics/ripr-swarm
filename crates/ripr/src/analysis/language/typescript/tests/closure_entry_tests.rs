//! Owners reached only through a closure edge (#13592, unjs/pathe, unjs/destr,
//! unjs/ohash): a function passed as a value (`JSON.parse(text, reviver)`,
//! `keys.sort(compare)`), a constant built by a call whose callbacks run when
//! the value is invoked (`const Rule = match(re, (s) => upper(s))`), or the
//! combinator that built it. The bare-call graph has no edge for any of
//! these, so the tests that run them read `no_static_path` (pathe's glob
//! matcher alone: 250 mutants Stryker caught).
//!
//! A closure edge records reach only. When, or whether, the value runs is
//! not modeled, so the finding reads `static_unknown` whatever the oracle,
//! never `exposed`, `weakly_exposed` or a repair start. Every negative
//! asserts its positive twin first, so the refusal is the single changed
//! element and not a parse accident.

use super::*;

type Files<'a> = Vec<(&'a str, String)>;

/// `reviver` is passed to `JSON.parse` as a value, never called by name.
const REVIVER: &str = "function reviver(key: string, value: any): any {\n  return key === \"__proto__\" ? undefined : value;\n}\n\nexport function parse(text: string): any {\n  return JSON.parse(text, reviver);\n}\n";
const REVIVER_LINE: &str = "  return key === \"__proto__\" ? undefined : value;";
const REVIVER_TEST: &str = "import { expect, it } from \"vitest\";\nimport { parse } from \"../src/parse\";\n\nit(\"drops proto keys\", () => {\n  expect(parse('{\"a\":1}')).toEqual({ a: 1 });\n});\n";

/// A parser-combinator module shaped like pathe's glob grammar: `Rule` is a
/// constant `match` builds from a callback, and `apply` hands it to `run`.
const GRAMMAR: &str = "const match = (re: RegExp, handler: (s: string) => string) => {\n  return (s: string): string => (re.test(s) ? handler(s) : s);\n};\n\nconst upper = (s: string): string => {\n  return s.toUpperCase();\n};\n\nconst Rule = match(/x/, (s) => upper(s) + \"!\");\n\nfunction run(input: string, rule: (s: string) => string): string {\n  return rule(input);\n}\n\nexport function apply(input: string): string {\n  return run(input, Rule);\n}\n";
const GRAMMAR_TEST: &str = "import { expect, it } from \"vitest\";\nimport { apply } from \"../src/grammar\";\n\nit(\"applies the rule\", () => {\n  expect(apply(\"x\")).toBe(\"X!\");\n});\n";

fn finding_at(
    label: &str,
    files: &Files<'_>,
    changed_path: &str,
    changed_line: &str,
    owner: &str,
) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    let mut changed_source = None;
    for (path, source) in files {
        ts_write_file(&root.join(path), source)?;
        if *path == changed_path {
            changed_source = Some(source.as_str());
        }
    }
    let line = changed_source
        .and_then(|source| source.lines().position(|line| line == changed_line))
        .map(|index| index + 1)
        .ok_or_else(|| format!("{label}: the changed line is missing from {changed_path}"))?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines(changed_path, &[(line, changed_line)])],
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

fn reviver_files(owner_source: &str, test_source: &str) -> Files<'static> {
    vec![
        ("src/parse.ts", owner_source.to_string()),
        ("tests/parse.test.ts", test_source.to_string()),
    ]
}

fn reviver_finding(label: &str, owner_source: &str, test_source: &str) -> Result<Finding, String> {
    finding_at(
        label,
        &reviver_files(owner_source, test_source),
        "src/parse.ts",
        REVIVER_LINE,
        "reviver",
    )
}

/// Entries of `owner` in `source` as `(name, closure)` pairs.
fn entries(source: &str, owner: &str) -> Vec<(String, bool, u8)> {
    extract_owners(Path::new("src/m.ts"), source)
        .into_iter()
        .find(|candidate| candidate.name == owner)
        .map(|candidate| {
            candidate
                .module_entries
                .into_iter()
                .map(|entry| (entry.name, entry.closure, entry.hops))
                .collect()
        })
        .unwrap_or_default()
}

fn closure_entry_names(source: &str, owner: &str) -> Vec<String> {
    entries(source, owner)
        .into_iter()
        .filter_map(|(name, closure, _)| closure.then_some(name))
        .collect()
}

fn relates_through_entry(finding: &Finding) -> bool {
    finding
        .related_tests
        .iter()
        .any(|test| test.relation_reason == Some(crate::domain::RelationReason::HelperOwnerCall))
}

/// Closure reach reads unknown, names its path, and never starts a repair.
fn assert_closure_related(label: &str, finding: &Finding) {
    assert!(
        relates_through_entry(finding),
        "{label}: the test reaches the owner through a closure edge, related: {:?}",
        finding.related_tests
    );
    assert_eq!(finding.ripr.reach.state, StageState::Yes, "{label}");
    assert_eq!(finding.class, ExposureClass::StaticUnknown, "{label}");
    assert_eq!(
        finding.stop_reasons,
        [StopReason::PropagationEvidenceUnknown],
        "{label}"
    );
    assert!(
        finding
            .missing
            .iter()
            .any(|line| line.contains("only through callback or value-passing callers")),
        "{label}: missing: {:?}",
        finding.missing
    );
    assert!(
        !finding
            .evidence
            .iter()
            .any(|line| line.contains("repair_packet_ready: true")),
        "{label}: closure reach never starts a repair: {:?}",
        finding.evidence
    );
}

#[test]
fn a_function_passed_as_a_value_is_a_closure_entry() {
    assert_eq!(
        entries(REVIVER, "reviver"),
        [("parse".to_string(), true, 1)]
    );
    // A sort comparator is a call edge (#15928: a synchronous array callback
    // runs the reference), so it is a call entry, not a closure one.
    let comparator = "function compare(a: string, b: string): number {\n  return a < b ? -1 : 1;\n}\nexport function sortKeys(o: object): string[] {\n  return Object.keys(o).sort(compare);\n}\n";
    assert_eq!(
        entries(comparator, "compare"),
        [("sortKeys".to_string(), false, 1)]
    );
    // A timer callback stays closure reach.
    let timer =
        "function tick(): void {}\nexport function start(): void {\n  setTimeout(tick);\n}\n";
    assert_eq!(closure_entry_names(timer, "tick"), ["start"]);
    let stored = "function onKey(k: string): string {\n  return k;\n}\nconst handlers = { key: onKey };\nexport function dispatch(k: string): string {\n  return handlers.key(k);\n}\n";
    // `handlers` is an object literal, not a call-built constant: it is no
    // node of the graph, so nothing reaches `onKey` through it.
    assert!(closure_entry_names(stored, "onKey").is_empty());
}

#[test]
fn a_test_of_the_caller_relates_to_a_passed_function_as_unknown() -> Result<(), String> {
    let finding = reviver_finding("reviver", REVIVER, REVIVER_TEST)?;
    assert_closure_related("reviver", &finding);
    Ok(())
}

#[test]
fn a_weak_oracle_through_a_closure_edge_is_still_unknown() -> Result<(), String> {
    // A same-module call entry keeps a weak oracle `weakly_exposed`; a
    // closure edge does not, because the value may never run.
    let weak = REVIVER_TEST.replace(
        "expect(parse('{\"a\":1}')).toEqual({ a: 1 });",
        "expect(parse('{\"a\":1}')).toBeTruthy();",
    );
    let finding = reviver_finding("reviver-weak", REVIVER, &weak)?;
    assert_closure_related("reviver-weak", &finding);
    Ok(())
}

#[test]
fn combinator_built_constants_reach_their_callbacks_and_combinator() -> Result<(), String> {
    // `apply` passes `Rule` (a value) to `run`; `Rule` was built by `match`
    // with a callback that calls `upper`.
    assert_eq!(closure_entry_names(GRAMMAR, "Rule"), ["apply"]);
    assert_eq!(closure_entry_names(GRAMMAR, "match"), ["apply"]);
    assert_eq!(closure_entry_names(GRAMMAR, "upper"), ["apply"]);
    // `run` is a bare call of `apply`: a call entry, not a closure one.
    assert_eq!(entries(GRAMMAR, "run"), [("apply".to_string(), false, 1)]);
    let files: Files<'_> = vec![
        ("src/grammar.ts", GRAMMAR.to_string()),
        ("tests/grammar.test.ts", GRAMMAR_TEST.to_string()),
    ];
    for (owner, line) in [
        ("upper", "  return s.toUpperCase();"),
        (
            "match",
            "  return (s: string): string => (re.test(s) ? handler(s) : s);",
        ),
        ("Rule", "const Rule = match(/x/, (s) => upper(s) + \"!\");"),
    ] {
        let label = format!("grammar-{owner}");
        let finding = finding_at(&label, &files, "src/grammar.ts", line, owner)?;
        assert_closure_related(&label, &finding);
    }
    Ok(())
}

fn callback_product_finding(
    label: &str,
    source: &str,
    import: &str,
    setup: &str,
    body: &str,
) -> Result<Finding, String> {
    let test = format!(
        "import {{ it, expect, vi }} from 'vitest';\n{import}\n{setup}\nit('checks values', () => {{\n  {body}\n}});\n"
    );
    finding_at(
            label,
            &vec![
                ("src/patterns.ts", source.to_owned()),
                (
                    "src/index.ts",
                    "import * as Pattern from './patterns';\nexport { Pattern as P };\nexport function match(value: unknown) {\n  return { with: (predicate, handler) => (typeof predicate === 'function' ? predicate(value) : predicate.test(value)) && handler(value) };\n}\n".to_owned(),
                ),
                ("tests/match.test.ts", test),
            ],
            "src/patterns.ts",
            "  return value === null;",
            "isNullish",
        )
}

#[test]
fn an_imported_predicate_passed_to_a_call_reaches_its_private_callback() -> Result<(), String> {
    const SOURCE: &str = "function isNullish(value: unknown) {\n  return value === null;\n}\nfunction when(fn: (value: unknown) => boolean) {\n  return fn;\n}\nexport const nullish = when(isNullish);\n";
    let namespace = "import * as P from '../src/patterns';";
    let use_value = "expect([null].some(P.nullish)).toBe(true);";
    for (label, import, body) in [
        ("callback-product", namespace, use_value),
        (
            "callback-product-barrel",
            "import { P } from '../src/index';",
            use_value,
        ),
        (
            "callback-product-alias",
            "import { nullish as predicate } from '../src/patterns';",
            "expect([null].some(predicate)).toBe(true);",
        ),
        (
            "callback-product-match",
            "import { match as inspect, P } from '../src/index';",
            "expect(inspect<null | string>(null).with(P.nullish, () => true)).toBe(true);",
        ),
        (
            "callback-product-direct",
            namespace,
            "expect(P.nullish(null)).toBe(true);",
        ),
    ] {
        assert_closure_related(
            label,
            &callback_product_finding(label, SOURCE, import, "", body)?,
        );
    }
    for (label, import, setup, body) in [
        (
            "callback-product-foreign",
            "import * as P from '../src/other';",
            "",
            use_value,
        ),
        (
            "callback-product-shadow",
            namespace,
            "",
            "const P = { nullish: () => true }; expect([null].some(P.nullish)).toBe(true);",
        ),
        (
            "callback-product-negated-expected",
            namespace,
            "",
            "expect(undefined).not.toBe(P.nullish);",
        ),
        (
            "callback-product-node-actual",
            namespace,
            "import assert from 'node:assert/strict';",
            "assert.strictEqual(P.nullish, undefined);",
        ),
        (
            "callback-product-identity",
            namespace,
            "",
            "expect(Object.is(P.nullish, undefined)).toBe(false);",
        ),
        (
            "callback-product-array-search",
            namespace,
            "",
            "expect([undefined].includes(P.nullish)).toBe(false);",
        ),
        (
            "callback-product-this-argument",
            namespace,
            "",
            "expect([null].some(() => true, P.nullish)).toBe(true);",
        ),
        (
            "callback-product-array-with",
            namespace,
            "",
            "expect([null].with(P.nullish, true)).toBeDefined();",
        ),
        (
            "callback-product-local-match",
            namespace,
            "",
            "const match = () => []; expect(match(null).with(P.nullish, () => true)).toBeTruthy();",
        ),
        (
            "callback-product-member-only",
            namespace,
            "",
            "expect(P.nullish).toBeDefined();",
        ),
        (
            "callback-product-unused",
            namespace,
            "",
            "const unused = P.nullish; expect(true).toBe(true);",
        ),
        (
            "callback-product-string",
            namespace,
            "",
            "expect('[null].some(P.nullish)').toBeTruthy();",
        ),
        (
            "callback-product-mocked",
            namespace,
            "vi.mock('../src/patterns');",
            use_value,
        ),
        (
            "callback-product-spy",
            namespace,
            "vi.spyOn(P, 'nullish').mockReturnValue(true);",
            use_value,
        ),
        (
            "callback-product-spied-factory",
            namespace,
            "vi.spyOn(P, 'when').mockReturnValue(() => true);",
            use_value,
        ),
        (
            "callback-product-replaced",
            namespace,
            "P.nullish = () => true;",
            use_value,
        ),
    ] {
        let observed = callback_product_finding(label, SOURCE, import, setup, body)?;
        assert!(
            !relates_through_entry(&observed),
            "{label}: {:?}",
            observed.related_tests
        );
    }
    let matcher = SOURCE.replace("return fn;", "return { test: (value) => fn(value) };");
    let match_imports =
        "import * as P from '../src/patterns';\nimport { match } from '../src/index';";
    let match_body = "expect(match(null).with(P.nullish, () => true)).toBe(true);";
    let pattern = callback_product_finding(
        "callback-product-matcher",
        &matcher,
        match_imports,
        "",
        match_body,
    )?;
    assert_closure_related("callback-product-matcher", &pattern);
    for (label, source, import, body) in [
        (
            "callback-product-object-array",
            matcher,
            namespace,
            use_value,
        ),
        (
            "callback-product-discarded",
            SOURCE.replace("return fn;", "return {};"),
            match_imports,
            match_body,
        ),
        (
            "callback-product-metadata",
            SOURCE.replace("return fn;", "return { label: fn.name };"),
            match_imports,
            match_body,
        ),
        (
            "callback-product-replaced-argument",
            SOURCE.replace(
                "return fn;",
                "return { test: value => { fn = () => true; return fn(value); } };",
            ),
            match_imports,
            match_body,
        ),
        (
            "callback-product-assigned-group",
            SOURCE.replace(
                "return fn;",
                "return { test: value => { (fn) = () => true; return fn(value); } };",
            ),
            match_imports,
            match_body,
        ),
        (
            "callback-product-destructured-argument",
            SOURCE.replace(
                "return fn;",
                "return { test: value => { ({fn} = {fn: () => true}); return fn(value); } };",
            ),
            match_imports,
            match_body,
        ),
        (
            "callback-product-shadowed-argument",
            SOURCE.replace("return fn;", "return { test: (fn) => fn(null) };"),
            match_imports,
            match_body,
        ),
    ] {
        let observed = callback_product_finding(label, &source, import, "", body)?;
        assert!(
            !relates_through_entry(&observed),
            "{label}: {:?}",
            observed.related_tests
        );
    }
    // A module that reassigns the owner can omit the owner entirely.
    // Check the graph directly so a missing finding is a valid refusal.
    assert_eq!(closure_entry_names(SOURCE, "isNullish"), ["nullish"]);
    let replaced_owner = format!("{SOURCE}isNullish = () => true;\n");
    assert!(entries(&replaced_owner, "isNullish").is_empty());
    for (label, source) in [
        (
            "callback-product-rebound-factory",
            format!("{SOURCE}when = () => () => true;\n"),
        ),
        (
            "callback-product-different-argument",
            SOURCE.replace("when(isNullish)", "when(() => true)"),
        ),
    ] {
        let observed = callback_product_finding(label, &source, namespace, "", use_value)?;
        assert!(
            !relates_through_entry(&observed),
            "{label}: {:?}",
            observed.related_tests
        );
    }
    Ok(())
}

#[test]
fn a_decorator_preserving_an_exported_predicate_keeps_the_callback_path() -> Result<(), String> {
    let source = r#"function isNullish(value: unknown) {
  return value === null;
}
function when(fn) { return fn; }
function chainable(p) {
  return Object.assign(p, { optional: () => p }) as typeof p;
}
export const nullish = chainable(when(isNullish));
"#;
    let import = "import { P, match } from '../src/index';";
    let use_pattern = "expect(match(null).with(P.nullish, () => true)).toBe(true);";
    let finding = |label: &str, source: &str, setup: &str| {
        callback_product_finding(label, source, import, setup, use_pattern)
    };
    assert_closure_related(
        "decorated-callback",
        &finding("decorated-callback", source, "")?,
    );
    let matcher = source.replace("return fn;", "return { test: (value) => fn(value) };");
    assert_closure_related(
        "decorated-matcher",
        &finding("decorated-matcher", &matcher, "")?,
    );
    for property in ["name", "length", "caller", "arguments"] {
        let property_source = source.replace("optional: () => p", &format!("{property}: () => p"));
        let observed = finding(property, &property_source, "")?;
        assert!(!relates_through_entry(&observed), "{property}");
    }
    let replaces_matcher = matcher.replace("optional: () => p", "test: () => p");
    let overwritten = finding("decorated-matcher-overwritten", &replaces_matcher, "")?;
    assert!(!relates_through_entry(&overwritten));
    let array_use = callback_product_finding(
        "decorated-matcher-array",
        &matcher,
        import,
        "",
        "expect([null].some(P.nullish)).toBe(true);",
    )?;
    assert!(!relates_through_entry(&array_use));

    for (label, from, to) in [
        ("discarded", "Object.assign(p,", "Object.assign({},"),
        ("primitive-product", "return fn;", "return fn.length;"),
        (
            "unrelated-product",
            "return fn;",
            "return { match: () => false };",
        ),
        ("async", "function chainable", "async function chainable"),
        (
            "shadowed-intrinsic",
            "function chainable",
            "const Object = { assign: () => ({}) };\nfunction chainable",
        ),
        (
            "assigned-intrinsic",
            "function chainable",
            "Object.assign = () => ({});\nfunction chainable",
        ),
        (
            "rebound-wrapper",
            "export const",
            "chainable = () => ({});\nexport const",
        ),
        (
            "rebound-inner",
            "export const",
            "when = () => ({});\nexport const",
        ),
        ("computed", "optional: () => p", "[getKey()]: () => p"),
        ("spread", "optional: () => p", "...getReplacements()"),
        ("shadowed-input", "optional: () => p", "optional: (p) => p"),
        (
            "wrong-slot",
            "chainable(when(isNullish))",
            "chainable({}, when(isNullish))",
        ),
    ] {
        let alternative = source.replace(from, to);
        assert_ne!(alternative, source, "{label}");
        assert!(
            !relates_through_entry(&finding(label, &alternative, "")?),
            "{label}"
        );
    }
    for member in ["when", "chainable", "assign"] {
        let observed = finding(
            &format!("decorated-callback-spy-{member}"),
            source,
            &format!(
                "vi.spyOn({}, '{member}').mockReturnValue(() => false);",
                if member == "assign" { "Object" } else { "P" }
            ),
        )?;
        assert!(!relates_through_entry(&observed), "{member}");
    }
    Ok(())
}

#[test]
fn a_computed_matcher_key_must_resolve_to_a_symbol() -> Result<(), String> {
    let patterns = r#"import { key } from './key';
function isNullish(x) {
  return x === null;
}
function when(fn) { return { [key]: x => fn(x) }; }
const chainable = p => Object.assign(p, { optional: () => p });
export const nullish = chainable(when(isNullish));
"#;
    let symbol = "export const key = Symbol.for('matcher');";
    let observe = |label: &str, declaration: &str, setup: &str| {
        let files = vec![
            ("src/patterns.ts", patterns.to_owned()),
            ("src/key.ts", declaration.to_owned()),
            ("src/match.ts", "import { key } from './key';\nexport function match(x) { return { with: (p, handler) => p[key](x) && handler(x) }; }".to_owned()),
            ("tests/guard.test.ts", format!("import {{ it, expect, vi }} from 'vitest';\nimport {{ nullish }} from '../src/patterns';\nimport {{ match }} from '../src/match';\n{setup}\nit('matches null', () => {{ expect(match(null).with(nullish, () => true)).toBe(true); }});")),
        ];
        finding_at(
            label,
            &files,
            "src/patterns.ts",
            "  return x === null;",
            "isNullish",
        )
    };
    assert_closure_related("computed-symbol", &observe("computed-symbol", symbol, "")?);
    for (label, declaration, setup) in [
        ("computed-string", "export const key = 'optional';", ""),
        ("computed-opaque", "export const key = getKey();", ""),
        (
            "computed-shadowed-symbol",
            "const Symbol = {for: () => 'optional'}; export const key = Symbol.for('matcher');",
            "",
        ),
        ("computed-symbol-mocked", symbol, "vi.mock('../src/key');"),
        (
            "computed-symbol-spy",
            symbol,
            "vi.spyOn(Symbol, 'for').mockReturnValue('optional');",
        ),
        (
            "computed-object-stub",
            symbol,
            "vi.stubGlobal('Object', { assign: () => ({}) });",
        ),
    ] {
        assert!(
            !relates_through_entry(&observe(label, declaration, setup)?),
            "{label}"
        );
    }
    Ok(())
}

#[test]
fn persisted_closure_entries_require_callback_product_metadata() -> Result<(), String> {
    let entry = extract_owners(Path::new("src/m.ts"), REVIVER)
        .into_iter()
        .find(|owner| owner.name == "reviver")
        .and_then(|owner| owner.module_entries.into_iter().find(|entry| entry.closure))
        .ok_or("missing closure entry")?;
    let mut json = serde_json::to_value(&entry).map_err(|err| err.to_string())?;
    assert_eq!(
        serde_json::from_value::<TypeScriptModuleEntry>(json.clone())
            .map_err(|err| err.to_string())?,
        entry
    );
    json.as_object_mut()
        .ok_or("expected an entry object")?
        .remove("callback_factory")
        .ok_or("missing callback_factory")?;
    let Err(error) = serde_json::from_value::<TypeScriptModuleEntry>(json) else {
        return Err("an entry without callback_factory deserialized".into());
    };
    assert!(
        error.to_string().contains("callback_factory"),
        "unexpected error: {error}"
    );
    Ok(())
}

#[test]
fn a_function_both_called_and_passed_is_a_closure_entry() {
    // The bare-call graph refuses a name with any non-call mention (it may be
    // an alias); the closure edge still records the reach, as unknown.
    let both = "function reviver(key: string, value: any): any {\n  return value;\n}\nexport function parse(text: string): any {\n  reviver(\"\", text);\n  return JSON.parse(text, reviver);\n}\n";
    assert_eq!(entries(both, "reviver"), [("parse".to_string(), true, 1)]);
}

#[test]
fn closure_edges_are_not_invented_for_rebound_names() {
    assert_eq!(closure_entry_names(REVIVER, "reviver"), ["parse"]);
    // A parameter of the same name is what `JSON.parse` receives.
    let parameter = REVIVER.replace(
        "export function parse(text: string): any {",
        "export function parse(text: string, reviver: any): any {",
    );
    assert!(entries(&parameter, "reviver").is_empty());
    // So is a body-local declaration, even after the reference.
    let local = REVIVER.replace(
        "  return JSON.parse(text, reviver);\n}",
        "  return JSON.parse(text, reviver);\n  function reviver() {}\n}",
    );
    assert!(entries(&local, "reviver").is_empty());
    // A nested callback's parameter binds it too.
    let callback = REVIVER.replace(
        "  return JSON.parse(text, reviver);",
        "  return [text].map((reviver) => JSON.parse(text, reviver));",
    );
    assert!(entries(&callback, "reviver").is_empty());
    // A module that reassigns the name may hold another function.
    let reassigned = REVIVER.replace("function reviver", "let reviver = function")
        + "reviver = (key: string, value: any) => value;\n";
    assert!(entries(&reassigned, "reviver").is_empty());
    // A type position runs nothing.
    let typed = REVIVER.replace(
        "  return JSON.parse(text, reviver);",
        "  const r: typeof reviver | undefined = undefined;\n  return JSON.parse(text, r);",
    );
    assert!(entries(&typed, "reviver").is_empty());
}

#[test]
fn closure_paths_stop_at_their_hop_bound() {
    // `reviver` passed by `p0`, which `p1`..`p7` call in turn: the export
    // `p7` is 8 edges away, inside the total bound, but its path starts with
    // seven bare calls, past the three a path may take before its first
    // closure edge.
    let mut chain = String::from(
        "function reviver(key: string, value: any): any {\n  return value;\n}\nfunction p0(text: string): any {\n  return JSON.parse(text, reviver);\n}\n",
    );
    for hop in 1..=7 {
        chain.push_str(&format!(
            "function p{hop}(text: string): any {{\n  return p{}(text);\n}}\n",
            hop - 1
        ));
    }
    let within = format!("{chain}export {{ p7 }};\n");
    // The call prefix `p7 -> p6 -> p5 -> p4` passes the bare-call bound of
    // three before the closure edge, which is not followed.
    assert!(entries(&within, "reviver").is_empty());
    let mut short = String::from(
        "function reviver(key: string, value: any): any {\n  return value;\n}\nconst r1 = (text: string): any => JSON.parse(text, reviver);\n",
    );
    for hop in 2..=8 {
        short.push_str(&format!(
            "const r{hop} = (text: string): any => wrap(text, r{});\n",
            hop - 1
        ));
    }
    short.push_str(
        "function wrap(text: string, f: (t: string) => any): any {\n  return f(text);\n}\n",
    );
    // `r8 -> r7 -> .. -> r1 -> reviver` is eight closure edges.
    let eight = format!("{short}export {{ r8 }};\n");
    assert_eq!(closure_entry_names(&eight, "reviver"), ["r8"]);
    let nine =
        format!("{short}const r9 = (text: string): any => wrap(text, r8);\nexport {{ r9 }};\n");
    assert!(closure_entry_names(&nine, "reviver").is_empty());
}

#[test]
fn a_test_that_calls_nothing_reaching_the_value_does_not_relate() -> Result<(), String> {
    let twin = reviver_finding("unrelated-twin", REVIVER, REVIVER_TEST)?;
    assert_closure_related("unrelated-twin", &twin);
    let other = REVIVER.to_string()
        + "export function size(text: string): number {\n  return text.length;\n}\n";
    let test = "import { expect, it } from \"vitest\";\nimport { size } from \"../src/parse\";\n\nit(\"sizes\", () => {\n  expect(size(\"ab\")).toBe(2);\n});\n";
    let finding = reviver_finding("unrelated", &other, test)?;
    assert!(
        !relates_through_entry(&finding),
        "a test of an export that never reaches `reviver` does not relate: {:?}",
        finding.related_tests
    );
    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    Ok(())
}

#[test]
fn a_mocked_caller_module_voids_closure_reach() -> Result<(), String> {
    let twin = reviver_finding("mocked-twin", REVIVER, REVIVER_TEST)?;
    assert_closure_related("mocked-twin", &twin);
    let mocked = REVIVER_TEST
        .replace(
            "import { parse } from \"../src/parse\";\n",
            "import { parse } from \"../src/parse\";\nvi.mock(\"../src/parse\");\n",
        )
        .replace(
            "import { expect, it } from \"vitest\";",
            "import { expect, it, vi } from \"vitest\";",
        );
    let finding = reviver_finding("mocked", REVIVER, &mocked)?;
    assert!(
        !relates_through_entry(&finding),
        "a mocked module runs no closure: {:?}",
        finding.related_tests
    );
    Ok(())
}

#[test]
fn closure_reach_crosses_into_an_importing_module() -> Result<(), String> {
    // pathe: `matchesGlob` (in `_path.ts`) calls the imported `matchGlob`,
    // which reaches the grammar callbacks only through closure edges.
    let barrel = "import { apply } from \"./grammar\";\nexport function applyAll(input: string): string {\n  return apply(input);\n}\n";
    let test = "import { expect, it } from \"vitest\";\nimport { applyAll } from \"../src/all\";\n\nit(\"applies\", () => {\n  expect(applyAll(\"x\")).toBe(\"X!\");\n});\n";
    let files: Files<'_> = vec![
        ("src/grammar.ts", GRAMMAR.to_string()),
        ("src/all.ts", barrel.to_string()),
        ("tests/all.test.ts", test.to_string()),
    ];
    let finding = finding_at(
        "cross-closure",
        &files,
        "src/grammar.ts",
        "  return s.toUpperCase();",
        "upper",
    )?;
    assert_closure_related("cross-closure", &finding);
    Ok(())
}

#[test]
fn member_names_object_keys_and_labels_are_not_references() {
    let twin = REVIVER.to_string();
    assert_eq!(closure_entry_names(&twin, "reviver"), ["parse"]);
    let named = REVIVER.replace(
        "  return JSON.parse(text, reviver);",
        "  const o: any = { reviver: 1 };\n  reviver: for (const c of text) {\n    break reviver;\n  }\n  return JSON.parse(text, o.reviver);",
    );
    assert!(entries(&named, "reviver").is_empty());
}

#[test]
fn a_bare_called_combinator_constant_reads_as_a_closure_entry() {
    // `Rule(s)` is a bare call, but what runs is the callback `match` was
    // given: the entry reads as closure reach, never a call entry.
    let direct =
        GRAMMAR.to_string() + "export function direct(s: string): string {\n  return Rule(s);\n}\n";
    assert!(
        entries(&direct, "Rule").contains(&("direct".to_string(), true, 1)),
        "{:?}",
        entries(&direct, "Rule")
    );
}

#[test]
fn mixed_call_and_closure_reach_keeps_the_same_module_reading() -> Result<(), String> {
    // `helper` is called by `a` and passed by `b`: a weak oracle on the call
    // path stays `weakly_exposed`, and the text does not claim the reach is
    // only through callbacks.
    let owner = "function helper(key: string, value: any): any {\n  return key === \"x\" ? null : value;\n}\nexport function a(key: string): any {\n  return helper(key, 1);\n}\nexport function b(text: string): any {\n  return JSON.parse(text, helper);\n}\n";
    let test = "import { expect, it } from \"vitest\";\nimport { a, b } from \"../src/parse\";\n\nit(\"a\", () => {\n  expect(a(\"y\")).toBeTruthy();\n});\n\nit(\"b\", () => {\n  expect(b(\"1\")).toBeTruthy();\n});\n";
    assert_eq!(
        entries(owner, "helper"),
        [("a".to_string(), false, 1), ("b".to_string(), true, 1)]
    );
    let finding = finding_at(
        "mixed",
        &reviver_files(owner, test),
        "src/parse.ts",
        "  return key === \"x\" ? null : value;",
        "helper",
    )?;
    assert!(
        relates_through_entry(&finding),
        "{:?}",
        finding.related_tests
    );
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(
        finding
            .missing
            .iter()
            .any(|line| line.contains("only through same-module or callback callers")),
        "missing: {:?}",
        finding.missing
    );
    Ok(())
}

#[test]
fn a_cross_module_closure_chain_takes_the_closure_bound() -> Result<(), String> {
    // `shout` is three edges from `apply` (Rule, upper, shout) and the
    // import makes four: past the call bound, inside the closure bound.
    let grammar = GRAMMAR.replace(
        "const upper = (s: string): string => {\n  return s.toUpperCase();\n};",
        "const shout = (s: string): string => {\n  return s + \"?\";\n};\n\nconst upper = (s: string): string => {\n  return shout(s.toUpperCase());\n};",
    );
    assert_eq!(entries(&grammar, "shout"), [("apply".to_string(), true, 3)]);
    let importer = "import { apply } from \"./grammar\";\nexport function applyAll(input: string): string {\n  return apply(input);\n}\n";
    let test = "import { expect, it } from \"vitest\";\nimport { applyAll } from \"../src/all\";\n\nit(\"applies\", () => {\n  expect(applyAll(\"x\")).toBe(\"X?!\");\n});\n";
    let files: Files<'_> = vec![
        ("src/grammar.ts", grammar),
        ("src/all.ts", importer.to_string()),
        ("tests/all.test.ts", test.to_string()),
    ];
    let finding = finding_at(
        "cross-closure-bound",
        &files,
        "src/grammar.ts",
        "  return s + \"?\";",
        "shout",
    )?;
    assert_closure_related("cross-closure-bound", &finding);
    Ok(())
}

#[test]
fn member_writes_do_not_count_as_rebinding() {
    // `cache.reviver = ...` mutates `cache`, it does not rebind `reviver`;
    // `({ reviver } = other)` does.
    let member = REVIVER.to_string()
        + "const cache: any = {};\nexport function remember(): void {\n  cache.reviver = 1;\n  cache[reviver.name] = 2;\n}\n";
    assert_eq!(
        closure_entry_names(&member, "reviver"),
        ["parse", "remember"]
    );
    let destructured = REVIVER.replace("function reviver", "let reviver = function")
        + "export function reset(other: any): void {\n  ({ reviver } = other);\n}\n";
    assert!(entries(&destructured, "reviver").is_empty());
}

#[test]
fn an_owner_past_the_closure_entry_cap_keeps_none() {
    let exports = |count: usize| {
        let mut source =
            String::from("function reviver(key: string, value: any): any {\n  return value;\n}\n");
        for index in 0..count {
            source.push_str(&format!(
                "export function parse{index}(text: string): any {{\n  return JSON.parse(text, reviver);\n}}\n"
            ));
        }
        source
    };
    assert_eq!(
        closure_entry_names(&exports(MAX_CLOSURE_ENTRIES_PER_OWNER), "reviver").len(),
        MAX_CLOSURE_ENTRIES_PER_OWNER
    );
    assert!(entries(&exports(MAX_CLOSURE_ENTRIES_PER_OWNER + 1), "reviver").is_empty());
}

/// `stop` is a call-built constant (a factory product, so a graph node; a
/// `Symbol(...)` constant is a B2 value instead) that `collect` reads. A test
/// that names `stop` itself keeps the `module_value_use` reading (#8568);
/// only a test that reaches it solely through `collect` reads the closure
/// path.
const SENTINEL: &str = "function sentinel(name: string): object {\n  return { name };\n}\n\nexport const skip = sentinel('skip');\nexport const stop = sentinel('stop');\n\nexport function collect(values: unknown[]): unknown[] {\n  const out: unknown[] = [];\n  for (const value of values) {\n    if (value === stop) break;\n    if (value === skip) continue;\n    out.push(value);\n  }\n  return out;\n}\n";
const SENTINEL_LINE: &str = "export const stop = sentinel('stop');";

fn sentinel_finding(label: &str, test_source: &str) -> Result<Finding, String> {
    finding_at(
        label,
        &vec![
            ("src/sentinel.ts", SENTINEL.to_string()),
            ("tests/sentinel.test.ts", test_source.to_string()),
        ],
        "src/sentinel.ts",
        SENTINEL_LINE,
        "stop",
    )
}

#[test]
fn a_test_naming_a_call_built_constant_keeps_its_value_use_reading() -> Result<(), String> {
    let through_caller = sentinel_finding(
        "closure-sentinel-caller",
        "import { expect, it } from \"vitest\";\nimport { collect } from \"../src/sentinel\";\n\nit(\"keeps plain values\", () => {\n  expect(collect([1, 2])).toEqual([1, 2]);\n});\n",
    )?;
    assert_closure_related("closure-sentinel-caller", &through_caller);

    let named = sentinel_finding(
        "closure-sentinel-named",
        "import { expect, it } from \"vitest\";\nimport { collect, skip, stop } from \"../src/sentinel\";\n\nit(\"halts at stop\", () => {\n  expect(collect([1, skip, 2, stop, 3])).toEqual([1, 2]);\n});\n",
    )?;
    assert_eq!(
        named.class,
        ExposureClass::WeaklyExposed,
        "a test that names the constant reads module_value_use, not the closure path: {named:?}"
    );
    assert!(
        !relates_through_entry(&named),
        "the named use must not relate through a module entry: {named:?}"
    );
    Ok(())
}

#[test]
fn a_named_function_expression_self_reference_is_not_the_outer_declaration() {
    // Positive twin: an anonymous function expression that reads the outer
    // `helper` as a value reaches it through a closure edge.
    let anonymous = "function helper(): string {\n  return \"outer\";\n}\n\nexport const label = function (): string {\n  return helper.name;\n};\n";
    assert_eq!(closure_entry_names(anonymous, "helper"), ["label"]);
    // The expression's own name binds inside its body, so `helper` there is
    // the expression itself, not the top-level declaration.
    let self_named = anonymous.replace(
        "const label = function ()",
        "const label = function helper()",
    );
    assert!(
        self_named.contains("function helper(): string {\n  return helper.name;"),
        "the self-named twin must parse the changed shape"
    );
    assert!(entries(&self_named, "helper").is_empty());
}

#[test]
fn a_reassigned_factory_lends_no_returned_references() {
    // Positive twin: the product of `build()` reaches what the function
    // `build` returns references (`helper`, passed to `JSON.parse`).
    let kept = "function helper(key: string, value: any): any {\n  return value;\n}\n\nlet build = () => (text: string) => JSON.parse(text, helper);\n\nexport const parse = build();\n";
    assert_eq!(closure_entry_names(kept, "helper"), ["parse"]);
    // Once the module reassigns `build`, the product may come from the new
    // factory, so the original returned function's references are not
    // inherited.
    let reassigned = kept.replace(
        "\n\nexport const parse",
        "\nbuild = () => (text: string) => text;\n\nexport const parse",
    );
    assert!(reassigned.contains("build = () => (text: string) => text;"));
    assert!(entries(&reassigned, "helper").is_empty());
}

#[test]
fn computed_year_constant_has_only_indirect_reach() -> Result<(), String> {
    let source = "const d = 86400000;\nconst y = d * 365;\nconst mo = y / 12;\nexport function parse(unit: string) {\n  switch (unit) { case 'y': return 1 * y; default: return 0; }\n}\n";
    let test = "import { parse } from '../src/parse';\nit('year', () => { expect(parse('y')).toBe(31557600000); });\n";
    assert_eq!(closure_entry_names(source, "y"), ["parse"]);
    let check = |label: &str, text: &str| {
        finding_at(
            label,
            &reviver_files(text, test),
            "src/parse.ts",
            "const y = d * 365;",
            "y",
        )
    };
    let related = check("year-constant", source)?;
    assert!(relates_through_entry(&related));
    assert_eq!(related.class, ExposureClass::StaticUnknown);
    let unlinked = check("year-only-in-string", &source.replace("1 * y", "1 * d"))?;
    assert_eq!(unlinked.class, ExposureClass::NoStaticPath);
    Ok(())
}

#[test]
fn arithmetic_constant_entries_respect_binding_and_module_guards() {
    for op in ["*", "/", "-", "%", "**"] {
        let code =
            format!("const y = 3 {op} 2;\nexport function parse(n: number) {{ return n * y; }}\n");
        assert_eq!(closure_entry_names(&code, "y"), ["parse"], "{op}");
        for (label, source) in [
            (
                "parameter",
                code.replace("n: number", "n: number, y: number"),
            ),
            ("local", code.replace("return", "const y = 2; return")),
            ("property", code.replace("n * y", "n * other.y")),
            ("type", code.replace("n * y", "n as typeof y")),
            ("assigned", code.replace("const y", "let y") + "y = 1;\n"),
            ("alias", format!("{code}export {{ y as years }};\n")),
            ("default", format!("{code}export default y;\n")),
            ("dynamic", format!("{code}eval(data);\n")),
        ] {
            assert!(entries(&source, "y").is_empty(), "{label}: {op}");
        }
        // An exported value is no arithmetic node, but its same-module
        // reader is a closure-only entry (#18431).
        let exported = format!("export {code}");
        assert_eq!(
            closure_entry_names(&exported, "y"),
            ["parse"],
            "export: {op}"
        );
        assert!(
            entries(&exported, "y")
                .iter()
                .all(|(_, closure, _)| *closure),
            "export: {op}"
        );
    }
}
