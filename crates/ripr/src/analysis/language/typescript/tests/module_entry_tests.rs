//! Owners reached through a same-module entry: an exported wrapper, or a
//! value a same-module factory built (`export const defu = createDefu()`).
//! Tests of the entry reached the changed private helper at runtime but were
//! reported `no_static_path` (unjs/defu 11ba022, 2026-09-28 OSS replay).

use super::*;

const MERGE: &str = "function _merge(base: any, defaults: any): any {\n  const out = { ...defaults };\n  for (const key of Object.keys(base)) {\n    out[key] = base[key];\n  }\n  return out;\n}\n\nexport function createMerge(): (...args: any[]) => any {\n  return (...args) => args.reduce((p, c) => _merge(p, c), {});\n}\n\nexport const merge = createMerge() as (...args: any[]) => any;\nexport default merge;\n";
const LOOP_LINE: (usize, &str) = (3, "  for (const key of Object.keys(base)) {");

const MERGE_TEST: &str = "import { it, expect } from 'vitest';\nimport { merge } from '../src/merge';\n\nit('merges', () => {\n  expect(merge({ a: 1 }, { b: 2 })).toEqual({ a: 1, b: 2 });\n});\n";

fn merge_finding(label: &str, owner_source: &str, test_source: &str) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/merge.ts"), owner_source)?;
    ts_write_file(&root.join("tests/merge.test.ts"), test_source)?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines("src/merge.ts", &[LOOP_LINE])],
    )?;
    let _ = std::fs::remove_dir_all(&root);
    result
        .findings
        .into_iter()
        .find(|finding| {
            finding
                .probe
                .owner
                .as_ref()
                .is_some_and(|owner| owner.0.ends_with("::_merge"))
        })
        .ok_or_else(|| format!("{label}: expected a finding for `_merge`"))
}

fn relates_through_entry(finding: &Finding) -> bool {
    finding
        .related_tests
        .iter()
        .any(|test| test.relation_reason == Some(crate::domain::RelationReason::HelperOwnerCall))
}

fn assert_entry_related(label: &str, owner_source: &str, test_source: &str) -> Result<(), String> {
    let finding = merge_finding(label, owner_source, test_source)?;
    assert!(
        relates_through_entry(&finding),
        "{label}: the test calls an entry that reaches `_merge`, related: {:?}",
        finding.related_tests
    );
    assert_eq!(finding.ripr.reach.state, StageState::Yes, "{label}");
    // Indirect reach never reaches `exposed` on its own, and an exact oracle
    // behind an entry is unknown, not an actionable gap (#9290).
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
            .any(|line| line.contains("only through same-module callers")),
        "{label}: missing: {:?}",
        finding.missing
    );
    Ok(())
}

fn assert_not_entry_related(
    label: &str,
    owner_source: &str,
    test_source: &str,
) -> Result<(), String> {
    let finding = merge_finding(label, owner_source, test_source)?;
    assert!(
        !relates_through_entry(&finding),
        "{label}: the test does not reach `_merge` through an entry, related: {:?}",
        finding.related_tests
    );
    assert_ne!(finding.class, ExposureClass::Exposed, "{label}");
    Ok(())
}

/// Call-graph entries only; closure entries (#13592), which read unknown
/// whatever the oracle, are covered by `closure_entry_tests`.
fn entry_names(owner_source: &str, owner: &str) -> Vec<String> {
    extract_owners(Path::new("src/merge.ts"), owner_source)
        .into_iter()
        .find(|candidate| candidate.name == owner)
        .map(|candidate| {
            candidate
                .module_entries
                .into_iter()
                .filter(|entry| !entry.closure && !entry.beyond_call_bound())
                .map(|entry| entry.name)
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn factory_product_call_relates_to_private_helper() -> Result<(), String> {
    assert_entry_related("factory-product", MERGE, MERGE_TEST)?;
    let finding = merge_finding("factory-product-summary", MERGE, MERGE_TEST)?;
    assert!(
        finding
            .missing
            .iter()
            .any(|line| line.contains("(`merge`)")),
        "the summary names the entry the test calls: {:?}",
        finding.missing
    );
    Ok(())
}

#[test]
fn weak_oracle_through_an_entry_stays_an_actionable_gap() -> Result<(), String> {
    // A weak oracle's missing stronger assertion is actionable on any reach,
    // so only an exact oracle behind the entry reads unknown (#9290).
    let finding = merge_finding(
        "entry-weak-oracle",
        MERGE,
        "import { it, expect } from 'vitest';\nimport { merge } from '../src/merge';\n\nit('merges', () => {\n  expect(merge({ a: 1 }, { b: 2 })).toBeDefined();\n});\n",
    )?;
    assert!(
        relates_through_entry(&finding),
        "related: {:?}",
        finding.related_tests
    );
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(
        finding.stop_reasons.is_empty(),
        "{:?}",
        finding.stop_reasons
    );
    Ok(())
}

#[test]
fn unrelated_exact_assertion_beside_an_entry_call_stays_an_actionable_gap() -> Result<(), String> {
    // The entry is called but its result is never asserted: the exact
    // assertion on an unrelated value is no oracle for the entry, so the
    // missing assertion stays actionable (Devin review on #9465).
    let finding = merge_finding(
        "entry-unrelated-assertion",
        MERGE,
        "import { it, expect } from 'vitest';\nimport { merge } from '../src/merge';\n\nit('merges', () => {\n  merge({ a: 1 }, { b: 2 });\n  expect(1).toBe(1);\n});\n",
    )?;
    assert!(
        relates_through_entry(&finding),
        "related: {:?}",
        finding.related_tests
    );
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(
        finding.stop_reasons.is_empty(),
        "{:?}",
        finding.stop_reasons
    );
    Ok(())
}

#[test]
fn default_import_of_factory_product_relates() -> Result<(), String> {
    let test = "import { it, expect } from 'vitest';\nimport combine from '../src/merge';\n\nit('merges', () => {\n  expect(combine({ a: 1 }, { b: 2 })).toEqual({ a: 1, b: 2 });\n});\n";
    assert_entry_related("default-import", MERGE, test)?;
    // The summary names the export the default import binds (#18993: in
    // words, since the entry carries no name but `default`).
    let finding = merge_finding("default-import-summary", MERGE, test)?;
    assert!(
        finding
            .missing
            .iter()
            .any(|line| line.contains("same-module callers (the module's default export)")),
        "missing: {:?}",
        finding.missing
    );
    Ok(())
}

#[test]
fn exported_wrapper_call_relates_to_private_helper() -> Result<(), String> {
    let wrapper = "function _merge(base: any, defaults: any): any {\n  const out = { ...defaults };\n  for (const key of Object.keys(base)) {\n    out[key] = base[key];\n  }\n  return out;\n}\n\nexport function merge(base: any, defaults: any): any {\n  return _merge(base, defaults);\n}\n";
    assert_entry_related("wrapper", wrapper, MERGE_TEST)
}

#[test]
fn entry_imported_from_another_module_does_not_relate() -> Result<(), String> {
    assert_not_entry_related(
        "other-module",
        MERGE,
        "import { it, expect } from 'vitest';\nimport { merge } from 'lodash-es';\n\nit('merges', () => {\n  expect(merge({ a: 1 }, { b: 2 })).toEqual({ a: 1, b: 2 });\n});\n",
    )
}

#[test]
fn mocked_owner_module_does_not_relate_through_entry() -> Result<(), String> {
    assert_not_entry_related(
        "mocked",
        MERGE,
        "import { it, expect, vi } from 'vitest';\nimport { merge } from '../src/merge';\n\nvi.mock('../src/merge');\n\nit('merges', () => {\n  expect(merge({ a: 1 }, { b: 2 })).toEqual({ a: 1, b: 2 });\n});\n",
    )
}

#[test]
fn entry_shadowed_in_test_body_does_not_relate() -> Result<(), String> {
    assert_not_entry_related(
        "body-shadow",
        MERGE,
        "import { it, expect } from 'vitest';\nimport { merge } from '../src/merge';\n\nit('merges', () => {\n  const merge = (a: any, b: any) => ({ ...b, ...a });\n  expect(merge({ a: 1 }, { b: 2 })).toEqual({ a: 1, b: 2 });\n});\n",
    )
}

#[test]
fn direct_owner_relation_is_not_capped_by_entry_reach() -> Result<(), String> {
    let exported = MERGE.replacen("function _merge", "export function _merge", 1);
    let finding = merge_finding(
        "direct-and-entry",
        &exported,
        "import { it, expect } from 'vitest';\nimport { _merge, merge } from '../src/merge';\n\nit('merges', () => {\n  expect(_merge({ a: 1 }, { b: 2 })).toEqual({ a: 1, b: 2 });\n  expect(merge({ a: 1 }, { b: 2 })).toEqual({ a: 1, b: 2 });\n});\n",
    )?;
    assert!(
        finding.related_tests.iter().any(
            |test| test.relation_reason == Some(crate::domain::RelationReason::DirectOwnerCall)
        ),
        "the direct call leads: {:?}",
        finding.related_tests
    );
    assert!(
        !finding
            .missing
            .iter()
            .any(|line| line.contains("only through same-module callers")),
        "a direct relation is not reported as entry-only reach: {:?}",
        finding.missing
    );
    Ok(())
}

#[test]
fn entries_follow_factory_products_wrappers_and_export_lists() {
    // `createMerge` only returns the closure that calls `_merge`; calling the
    // factory itself does not run it (Codex review on #4526).
    assert_eq!(entry_names(MERGE, "_merge"), ["default", "merge"]);
    let listed = "function _merge(a: any): any {\n  return a;\n}\nconst combine = (a: any) => _merge(a);\nexport { combine as merge };\n";
    assert_eq!(entry_names(listed, "_merge"), ["merge"]);
    let curried = "function _merge(a: any): any {\n  return a;\n}\nconst make = () => (a: any) => _merge(a);\nexport const merge = make();\n";
    assert_eq!(entry_names(curried, "_merge"), ["merge"]);
}

#[test]
fn entries_are_not_invented_for_rebound_names() {
    // A parameter of the same name binds the call, not the top-level helper.
    let parameter = "function _merge(a: any): any {\n  return a;\n}\nexport function merge(_merge: (a: any) => any, a: any): any {\n  return _merge(a);\n}\n";
    assert!(entry_names(parameter, "_merge").is_empty());
    // So does a body-local declaration.
    let local = "function _merge(a: any): any {\n  return a;\n}\nexport function merge(a: any): any {\n  const _merge = (b: any) => b;\n  return _merge(a);\n}\n";
    assert!(entry_names(local, "_merge").is_empty());
    // A destructured parameter binds it too.
    let destructured = "function _merge(a: any): any {\n  return a;\n}\nexport function merge({ _merge }: any, a: any): any {\n  return _merge(a);\n}\n";
    assert!(entry_names(destructured, "_merge").is_empty());
    let array = "function _merge(a: any): any {\n  return a;\n}\nexport function merge([_merge]: any[], a: any): any {\n  return _merge(a);\n}\n";
    assert!(entry_names(array, "_merge").is_empty());
    // So does a nested callback's parameter.
    let callback = "function _merge(a: any): any {\n  return a;\n}\nexport function merge(fns: any[], a: any): any {\n  return fns.map((_merge) => _merge(a));\n}\n";
    assert!(entry_names(callback, "_merge").is_empty());
    // A factory parameter captured by the returned closure is not the helper.
    let captured = "function _merge(a: any): any {\n  return a;\n}\nfunction build(_merge: (a: any) => any) {\n  return (a: any) => _merge(a);\n}\nexport const merge = build((a: any) => a);\n";
    assert!(entry_names(captured, "_merge").is_empty());
}

#[test]
fn anonymous_default_exports_are_entries() {
    let function = "function _merge(a: any): any {\n  return a;\n}\nexport default function (a: any): any {\n  return _merge(a);\n}\n";
    assert_eq!(entry_names(function, "_merge"), ["default"]);
    let arrow =
        "function _merge(a: any): any {\n  return a;\n}\nexport default (a: any) => _merge(a);\n";
    assert_eq!(entry_names(arrow, "_merge"), ["default"]);
}

#[test]
fn test_calling_only_the_factory_does_not_relate() -> Result<(), String> {
    assert_not_entry_related(
        "factory-only",
        MERGE,
        "import { it, expect } from 'vitest';\nimport { createMerge } from '../src/merge';\n\nit('builds', () => {\n  expect(typeof createMerge()).toBe('function');\n});\n",
    )
}

#[test]
fn anonymous_default_wrapper_relates_through_default_import() -> Result<(), String> {
    let wrapper = "function _merge(base: any, defaults: any): any {\n  const out = { ...defaults };\n  for (const key of Object.keys(base)) {\n    out[key] = base[key];\n  }\n  return out;\n}\n\nexport default function (base: any, defaults: any): any {\n  return _merge(base, defaults);\n}\n";
    assert_entry_related(
        "anonymous-default",
        wrapper,
        "import { it, expect } from 'vitest';\nimport combine from '../src/merge';\n\nit('merges', () => {\n  expect(combine({ a: 1 }, { b: 2 })).toEqual({ a: 1, b: 2 });\n});\n",
    )
}

#[test]
fn factory_product_reaches_only_what_the_returned_function_calls() {
    // `build` calls `_merge` once while building, then returns a function
    // that never calls it: calling the product does not run `_merge`.
    let eager = "function _merge(a: any): any {\n  return a;\n}\nfunction build() {\n  _merge({});\n  return (a: any) => a;\n}\nexport const merge = build();\n";
    assert!(entry_names(eager, "_merge").is_empty());
    // A product of an imported factory has no same-module body to follow.
    let imported = "import { build } from './factory';\nfunction _merge(a: any): any {\n  return a;\n}\nexport const merge = build(_merge);\n";
    assert!(entry_names(imported, "_merge").is_empty());
}

#[test]
fn a_factory_returning_a_generator_gives_its_product_no_call_edge() {
    let generator = "function helper(x: number): number {\n  return x * 2;\n}\nfunction build() {\n  return function* (x: number) {\n    yield helper(x);\n  };\n}\nexport const stream = build();\n";
    let plain = generator
        .replace("function* (x", "function (x")
        .replace("yield helper(x)", "return helper(x)");
    assert!(entry_names(generator, "helper").is_empty());
    assert_eq!(entry_names(&plain, "helper"), ["stream"]);
}

#[test]
fn an_exported_factory_returning_a_generator_does_not_run_its_body() {
    // The generator's body runs for neither `build()` nor its product, so
    // `helper` stays unreached; a returned plain function still keeps its
    // body out of the factory's own calls.
    let generator = "function helper(x: number): number {\n  return x * 2;\n}\nexport function build() {\n  return function* (x: number) {\n    yield helper(x);\n  };\n}\nexport const arrow = () => function* (x: number) {\n  yield helper(x);\n};\n";
    assert!(entry_names(generator, "helper").is_empty());
    let plain = generator
        .replace("function* (x", "function (x")
        .replace("yield helper(x)", "return helper(x)");
    assert!(
        !entry_names(&plain, "helper")
            .iter()
            .any(|name| name == "build")
    );
    assert!(
        !entry_names(&plain, "helper")
            .iter()
            .any(|name| name == "arrow")
    );
    let inline = "function helper(x: number): number {\n  return x * 2;\n}\nexport function build() {\n  helper(1);\n  return function* (x: number) {\n    yield x;\n  };\n}\n";
    assert_eq!(entry_names(inline, "helper"), ["build"]);
}

#[test]
fn entries_stop_at_the_hop_bound_and_ignore_type_and_foreign_exports() {
    let three_hops = "function _merge(a: any): any {\n  return a;\n}\nfunction one(a: any) {\n  return _merge(a);\n}\nfunction two(a: any) {\n  return one(a);\n}\nexport function three(a: any) {\n  return two(a);\n}\n";
    assert_eq!(entry_names(three_hops, "_merge"), ["three"]);
    let four_hops = three_hops.replace("export function three", "function three")
        + "export function four(a: any) {\n  return three(a);\n}\n";
    assert!(entry_names(&four_hops, "_merge").is_empty());
    let foreign = "function _merge(a: any): any {\n  return a;\n}\nexport type { Merge } from './types';\nexport { merge } from './other';\n";
    assert!(entry_names(foreign, "_merge").is_empty());
}

/// #17562: a plain call chain longer than `MODULE_ENTRY_MAX_HOPS` still names
/// its export, marked past the bound so the reach reads unknown, up to
/// `MODULE_CLOSURE_MAX_HOPS` edges.
#[test]
fn a_call_chain_past_the_hop_bound_is_a_marked_entry_up_to_the_outer_bound() {
    fn chain(depth: usize) -> String {
        let mut source = "function _merge(a: any): any {\n  return a;\n}\n".to_string();
        let mut previous = "_merge".to_string();
        for step in 1..=depth {
            let name = format!("step{step}");
            let export = if step == depth { "export " } else { "" };
            source.push_str(&format!(
                "{export}function {name}(a: any) {{\n  return {previous}(a);\n}}\n"
            ));
            previous = name;
        }
        source
    }
    // `None` when the owner itself is missing, so an empty entry list below
    // is a present owner with no entries.
    let deep = |depth: usize| -> Option<Vec<(String, u8, bool)>> {
        extract_owners(Path::new("src/merge.ts"), &chain(depth))
            .into_iter()
            .find(|candidate| candidate.name == "_merge")
            .map(|candidate| {
                candidate
                    .module_entries
                    .into_iter()
                    .map(|entry| (entry.name.clone(), entry.hops, entry.beyond_call_bound()))
                    .collect()
            })
    };
    assert_eq!(deep(3), Some(vec![("step3".to_string(), 3, false)]));
    assert_eq!(deep(4), Some(vec![("step4".to_string(), 4, true)]));
    assert_eq!(deep(8), Some(vec![("step8".to_string(), 8, true)]));
    assert_eq!(deep(9), Some(Vec::new()), "past the outer bound");
}

/// #17562 review: entries past the call bound share the closure-entry budget
/// but are dropped first, so an owner keeps the closure entries it had
/// before them.
#[test]
fn past_bound_entries_never_cost_an_owner_its_closure_entries() {
    let source = |closures: usize, chain: bool| {
        let mut source =
            "function _merge(key: string, value: any): any {\n  return value;\n}\n".to_string();
        for index in 0..closures {
            source.push_str(&format!(
                "export function parse{index}(text: string): any {{\n  return JSON.parse(text, _merge);\n}}\n"
            ));
        }
        if chain {
            source.push_str(
                "function step1(a: any) {\n  return _merge(\"k\", a);\n}\nfunction step2(a: any) {\n  return step1(a);\n}\nfunction step3(a: any) {\n  return step2(a);\n}\nexport function step4(a: any) {\n  return step3(a);\n}\n",
            );
        }
        source
    };
    let counts = |source: &str| -> Option<(usize, usize)> {
        extract_owners(Path::new("src/merge.ts"), source)
            .into_iter()
            .find(|candidate| candidate.name == "_merge")
            .map(|candidate| {
                let entries = candidate.module_entries;
                (
                    entries.iter().filter(|entry| entry.closure).count(),
                    entries
                        .iter()
                        .filter(|entry| entry.beyond_call_bound())
                        .count(),
                )
            })
    };
    // Under the budget both kinds stay.
    assert_eq!(counts(&source(2, true)), Some((2, 1)));
    // At the closure cap, the past-bound entry is dropped and every closure
    // entry stays.
    assert_eq!(
        counts(&source(MAX_CLOSURE_ENTRIES_PER_OWNER, true)),
        Some((MAX_CLOSURE_ENTRIES_PER_OWNER, 0))
    );
    // Past the closure cap the owner keeps neither, as before #17562.
    assert_eq!(
        counts(&source(MAX_CLOSURE_ENTRIES_PER_OWNER + 1, true)),
        Some((0, 0))
    );
}

#[test]
fn a_generator_entry_gives_no_call_edge_from_its_dormant_body() -> Result<(), String> {
    let generator = "function helper(x: number): number {\n  return x * 2;\n}\n\nexport function* entry(x: number): Generator<number> {\n  yield helper(x);\n}\n";
    let plain = "function helper(x: number): number {\n  return x * 2;\n}\n\nexport function entry(x: number): number {\n  return helper(x);\n}\n";
    assert!(entry_names(generator, "helper").is_empty());
    assert_eq!(entry_names(plain, "helper"), ["entry"]);

    let test = "import { it, expect } from 'vitest';\nimport { entry } from '../src/gen';\n\nit('calls the entry without iterating it', () => {\n  entry(1);\n  expect(true).toBe(true);\n});\n";
    let finding = |label: &str, owner_source: &str| -> Result<Finding, String> {
        let root = ts_unique_tempdir(label)?;
        ts_write_file(&root.join("src/gen.ts"), owner_source)?;
        ts_write_file(&root.join("tests/gen.test.ts"), test)?;
        let result = TypeScriptAdapter.analyze_diff(
            &ts_analysis_options(root.clone()),
            &OraclePolicy::default(),
            &[changed_with_lines("src/gen.ts", &[(2, "  return x * 2;")])],
        )?;
        let _ = std::fs::remove_dir_all(&root);
        result
            .findings
            .into_iter()
            .find(|finding| {
                finding
                    .probe
                    .owner
                    .as_ref()
                    .is_some_and(|owner| owner.0.ends_with("::helper"))
            })
            .ok_or_else(|| format!("{label}: expected a finding for `helper`"))
    };

    let dormant = finding("generator-entry-dormant", generator)?;
    assert!(
        !relates_through_entry(&dormant),
        "calling a generator without advancing it runs none of its body: {:?}",
        dormant.related_tests
    );
    let active = finding("plain-entry-active", plain)?;
    assert!(
        relates_through_entry(&active),
        "the plain-function twin keeps its entry reach: {:?}",
        active.related_tests
    );
    Ok(())
}

#[test]
fn entry_tests_are_not_admitted_beside_a_direct_owner_test() -> Result<(), String> {
    // The direct test's weak oracle decides; the entry test's exact-value
    // assertion must not lend it strength.
    let exported = MERGE.replacen("function _merge", "export function _merge", 1);
    let finding = merge_finding(
        "direct-weak-entry-strong",
        &exported,
        "import { it, expect } from 'vitest';\nimport { _merge, merge } from '../src/merge';\n\nit('runs', () => {\n  expect(_merge({ a: 1 }, { b: 2 })).toBeDefined();\n});\n\nit('merges', () => {\n  expect(merge({ a: 1 }, { b: 2 })).toEqual({ a: 1, b: 2 });\n});\n",
    )?;
    assert!(
        !relates_through_entry(&finding),
        "related: {:?}",
        finding.related_tests
    );
    assert!(
        finding
            .related_tests
            .iter()
            .all(|test| test.name.contains("runs")),
        "only the direct test relates: {:?}",
        finding.related_tests
    );
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn template_substitution_calls_are_entry_edges() -> Result<(), String> {
    // A call inside `${...}` runs; only the template's own text is not code
    // (knitwork `genObjectFromRawEntries`, #13592 follow-up).
    let template = "function _merge(base: any, defaults: any): any {\n  const out = { ...defaults };\n  for (const key of Object.keys(base)) {\n    out[key] = base[key];\n  }\n  return out;\n}\n\nexport function merge(base: any, defaults: any): string {\n  return `merged: ${JSON.stringify(_merge(base, defaults))}`;\n}\n";
    assert_eq!(entry_names(template, "_merge"), ["merge"]);
    assert_entry_related(
        "template-substitution",
        template,
        "import { it, expect } from 'vitest';\nimport { merge } from '../src/merge';\n\nit('merges', () => {\n  expect(merge({ a: 1 }, { b: 2 })).toBe('merged: {\"b\":2,\"a\":1}');\n});\n",
    )?;
    // The same call spelled inside the template's text is not a call.
    let text_only = "function _merge(a: any): any {\n  return a;\n}\nexport function merge(a: any): string {\n  return `call _merge(a) by hand: ${a}`;\n}\n";
    assert!(entry_names(text_only, "_merge").is_empty());
    Ok(())
}

#[test]
fn a_block_comment_opener_inside_a_line_comment_hides_no_entry_edge() -> Result<(), String> {
    // `// ... /* ...` opens no block comment, so the call after it is code
    // (rou3 `regExpToRoute` -> `parseSegments`, #13592 follow-up).
    let commented = "function _merge(base: any, defaults: any): any {\n  const out = { ...defaults };\n  for (const key of Object.keys(base)) {\n    out[key] = base[key];\n  }\n  return out;\n}\n\nexport function merge(base: any, defaults: any): any {\n  // A trailing `*` after a segment (`/:x/*`) is a wildcard.\n  const separator = \"/*\";\n  return _merge(base, defaults);\n}\n";
    assert_eq!(entry_names(commented, "_merge"), ["merge"]);
    assert_entry_related("line-comment-opener", commented, MERGE_TEST)?;
    // A real, still-open block comment keeps hiding the call.
    let open = "function _merge(a: any): any {\n  return a;\n}\nexport function merge(a: any): any {\n  /* disabled:\n  return _merge(a);\n  */\n  return a;\n}\n";
    assert!(entry_names(open, "_merge").is_empty());
    Ok(())
}

// #6655 (zustand `create`, mined 2026-10): a module-private impl behind an
// exported dispatcher that returns either the impl's result or the impl
// itself. Tests call the export with explicit type arguments
// (`create<State>()(...)`), which the call scan did not see as a call.
const DISPATCH: &str = "const createImpl = <T>(init: () => T) => {\n  const state = { value: init() };\n  return state;\n};\n\nexport const create = <T>(init?: () => T) =>\n  init ? createImpl(init) : createImpl;\n";
const DISPATCH_LINE: (usize, &str) = (2, "  const state = { value: init() };");

fn dispatch_finding(label: &str, test_file: &str, test_source: &str) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/store.ts"), DISPATCH)?;
    ts_write_file(&root.join(test_file), test_source)?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines("src/store.ts", &[DISPATCH_LINE])],
    )?;
    let _ = std::fs::remove_dir_all(&root);
    result
        .findings
        .into_iter()
        .find(|finding| {
            finding
                .probe
                .owner
                .as_ref()
                .is_some_and(|owner| owner.0.ends_with("::createImpl"))
        })
        .ok_or_else(|| format!("{label}: expected a finding for `createImpl`"))
}

fn dispatch_test(call: &str) -> String {
    format!(
        "import {{ it, expect }} from 'vitest';\nimport {{ create }} from '../src/store';\n\nit('creates', () => {{\n  const store = {call};\n  expect(store.value).toBe(3);\n}});\n"
    )
}

#[test]
fn generic_call_of_an_exported_dispatcher_relates_to_private_impl() -> Result<(), String> {
    for (label, call) in [
        ("ts-6655-curried", "create<number>()(() => 3)"),
        ("ts-6655-direct", "create<number>(() => 3)"),
        (
            "ts-6655-object-type",
            "create<{ a: number; b: string }>()(() => ({ a: 3, b: '' }))",
        ),
        ("ts-6655-fn-type", "create<() => number>(() => () => 3)"),
        ("ts-6655-spaced", "create < number > (() => 3)"),
    ] {
        let finding = dispatch_finding(label, "tests/store.test.ts", &dispatch_test(call))?;
        assert!(
            relates_through_entry(&finding),
            "{label}: `{call}` calls the export that reaches `createImpl`, related: {:?}",
            finding.related_tests
        );
        assert_eq!(finding.ripr.reach.state, StageState::Yes, "{label}");
        // Reach through an entry stays unknown, never `exposed` (#9290).
        assert_eq!(finding.class, ExposureClass::StaticUnknown, "{label}");
    }
    Ok(())
}

#[test]
fn generic_call_text_that_is_no_call_does_not_relate() -> Result<(), String> {
    for (label, file, call) in [
        // In a JavaScript file the same text is two comparisons.
        (
            "ts-6655-js",
            "tests/store.test.js",
            "create < number > (() => 3)",
        ),
        // A comment or a string mentions the call; nothing runs it.
        (
            "ts-6655-comment",
            "tests/store.test.ts",
            "/* create<number>()(() => 3) */ { value: 3 }",
        ),
        (
            "ts-6655-string",
            "tests/store.test.ts",
            "{ value: 3, note: 'create<number>(() => 3)' }",
        ),
        // A member of another receiver with the same name.
        (
            "ts-6655-member",
            "tests/store.test.ts",
            "other.create<number>(() => 3)",
        ),
    ] {
        let finding = dispatch_finding(label, file, &dispatch_test(call))?;
        assert!(
            finding.related_tests.is_empty(),
            "{label}: `{call}` runs no export of the owner's module, related: {:?}",
            finding.related_tests
        );
        assert!(finds_no_call(&finding), "{label}: {:?}", finding.class);
        if finding.class != ExposureClass::NoStaticPath {
            continue;
        }
        // The next step never asks for a call of the private impl alone: it
        // names the export a test can call.
        let step = finding.recommended_next_step.clone().unwrap_or_default();
        assert!(
            step.contains("or the exports that reach it (`create`)")
                && step.contains("add a test that calls one of those exports"),
            "{label}: next step: {step}"
        );
    }
    Ok(())
}

#[test]
fn no_static_path_step_names_default_export_by_file_not_token() -> Result<(), String> {
    let mut owner = test_owner("_impl", "src/widget.ts");
    owner.module_entries = vec![TypeScriptModuleEntry {
        name: "default".to_string(),
        exported_as_default: true,
        class_member: None,
        decorated: None,
        instance_factory: false,
        instance_kind: TypeScriptInstanceKind::default(),
        hops: 1,
        cross_module: None,
        closure: false,
        callback_factory: None,
        commonjs_whole: false,
        object_property: None,
        exported_class: None,
    }];
    let root = std::path::Path::new("/repo");
    let step = no_static_path_recommendation(&owner, Some(root));
    assert!(
        step.contains("the module's default export"),
        "next step: {step}"
    );
    assert!(!step.contains("(`default`)"), "next step: {step}");
    Ok(())
}

#[test]
fn no_static_path_step_names_at_most_three_reaching_exports() -> Result<(), String> {
    let source = "function _h(x: number): number {\n  return x + 1;\n}\n\nexport function e(x: number) { return _h(x); }\nexport function d(x: number) { return _h(x); }\nexport function c(x: number) { return _h(x); }\nexport function b(x: number) { return _h(x); }\nexport function a(x: number) { return _h(x); }\n";
    let owner = extract_owners(Path::new("src/h.ts"), source)
        .into_iter()
        .find(|candidate| candidate.name == "_h")
        .ok_or("expected owner `_h`")?;
    let step = no_static_path_recommendation(&owner, None);
    assert!(
        step.contains("or the exports that reach it (`a`, `b`, `c`, 2 more)"),
        "next step: {step}"
    );
    Ok(())
}

// #18650 review: once a generic owner call relates, every reader of its
// arguments must see it too, or a test that pins the boundary reads as a
// ready repair for the discriminator it already has. A generic call bound to
// a local (`const r = pick<number>(2)`) reads like the plain spelling.
const PICK: &str = "export function pick<T>(x: number): number {\n  return x > 2 ? 1 : 0;\n}\n";
const PICK_LINE: (usize, &str) = (2, "  return x >= 2 ? 1 : 0;");

fn pick_finding(label: &str, body: &str) -> Result<Finding, String> {
    pick_finding_in(label, "tests/pick.test.ts", body)
}

fn pick_finding_in(label: &str, file: &str, body: &str) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/pick.ts"), PICK)?;
    ts_write_file(
        &root.join(file),
        &format!(
            "import {{ it, expect }} from 'vitest';\nimport {{ pick }} from '../src/pick';\n\nit('picks', () => {{\n  {body}\n}});\n"
        ),
    )?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines("src/pick.ts", &[PICK_LINE])],
    )?;
    let _ = std::fs::remove_dir_all(&root);
    result
        .findings
        .into_iter()
        .find(|finding| {
            finding
                .probe
                .owner
                .as_ref()
                .is_some_and(|owner| owner.0.ends_with("::pick"))
        })
        .ok_or_else(|| format!("{label}: expected a finding for `pick`"))
}

#[test]
fn generic_owner_call_bound_to_a_local_reads_like_the_plain_call() -> Result<(), String> {
    for (label, body, class) in [
        // The test pins the boundary input 2: both spellings are exposed.
        (
            "ts-18650-local-generic",
            "const r = pick<number>(2);\n  expect(r).toBe(0);",
            ExposureClass::Exposed,
        ),
        (
            "ts-18650-local-plain",
            "const r = pick(2);\n  expect(r).toBe(0);",
            ExposureClass::Exposed,
        ),
        (
            "ts-18650-observed-generic",
            "expect(pick<number>(2)).toBe(0);",
            ExposureClass::Exposed,
        ),
        // A const-bound argument reaches the same boundary in every
        // spelling (#18650 round 2): the local reader resolves `b`, and the
        // inline form, wrong on main for the generic spelling, agrees too.
        (
            "ts-18650-const-arg-local-generic",
            "const b = 2;\n  const r = pick<number>(b);\n  expect(r).toBe(0);",
            ExposureClass::Exposed,
        ),
        (
            "ts-18650-const-arg-local-plain",
            "const b = 2;\n  const r = pick(b);\n  expect(r).toBe(0);",
            ExposureClass::Exposed,
        ),
        (
            "ts-18650-const-arg-inline-generic",
            "const b = 2;\n  expect(pick<number>(b)).toBe(0);",
            ExposureClass::Exposed,
        ),
        (
            "ts-18650-const-arg-inline-nested-generic",
            "const b = 2;\n  expect(pick<Array<Map<string, number>>>(b)).toBe(0);",
            ExposureClass::Exposed,
        ),
        (
            "ts-18650-const-arg-inline-plain",
            "const b = 2;\n  expect(pick(b)).toBe(0);",
            ExposureClass::Exposed,
        ),
        // Off the boundary both spellings keep the same weak reading.
        (
            "ts-18650-off-boundary-generic",
            "const r = pick<number>(3);\n  expect(r).toBe(1);",
            ExposureClass::WeaklyExposed,
        ),
        (
            "ts-18650-off-boundary-plain",
            "const r = pick(3);\n  expect(r).toBe(1);",
            ExposureClass::WeaklyExposed,
        ),
    ] {
        let finding = pick_finding(label, body)?;
        assert_eq!(finding.class, class, "{label}: {:?}", finding.evidence);
        if class == ExposureClass::Exposed {
            assert!(
                !finding
                    .evidence
                    .iter()
                    .any(|line| line.contains("repair_packet_ready: true")),
                "{label}: a pinned boundary is no repair: {:?}",
                finding.evidence
            );
        }
    }
    Ok(())
}

// #19354. The relation and the boundary reader use the same wrapped inputs.
#[test]
fn wrapped_generic_local_preserves_the_pinned_input() -> Result<(), String> {
    for (label, body) in [
        (
            "ts-18650-multi-line-type-arguments",
            "const r = pick<\n    number\n  >(2);\n  expect(r).toBe(0);",
        ),
        (
            "ts-18650-break-before-paren",
            "const r = pick<number>\n  (2);\n  expect(r).toBe(0);",
        ),
        (
            "ts-19354-multi-line-both",
            "const r = pick<\n number\n >(\n 2\n ); expect(r).toBe(0);",
        ),
        (
            "ts-19354-wrap-before-open",
            "const r = pick<number>\n (\n 2\n ); expect(r).toBe(0);",
        ),
        (
            "ts-19354-wrap-before-type",
            "const r = pick\n <number>(2); expect(r).toBe(0);",
        ),
        (
            "ts-19354-wrap-asserted-integer",
            "const r = pick<\n number\n >(\n 2 as number,\n ); expect(r).toBe(0);",
        ),
        (
            "ts-18650-break-inside-arguments",
            "const r = pick<number>(\n    2\n  );\n  expect(r).toBe(0);",
        ),
        (
            "ts-19354-wrapped-constant",
            "const b = 2; const r = pick<Array<number>>(\n ((b)),\n ); expect(r).toBe(0);",
        ),
        (
            "ts-19354-wrapped-comment",
            "const r = pick<() => number>(\n /*;*/ 2,\n ); expect(r).toBe(0);",
        ),
        (
            "ts-19354-wrapped-unmodified-let",
            "let r = pick<number>(\n 2,\n ); expect(r).toBe(0);",
        ),
    ] {
        let finding = pick_finding(label, body)?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            finding.evidence
        );
        assert!(
            finding.related_tests.iter().any(|test| {
                test.relation_reason == Some(crate::domain::RelationReason::DirectOwnerCall)
            }),
            "{label}: {:?}",
            finding.related_tests
        );
        assert!(
            !finding
                .evidence
                .iter()
                .any(|line| line.contains("repair_packet_ready: true")),
            "{label}"
        );
    }
    Ok(())
}

// #18650. An opaque input or a local that no longer holds the call gets no
// credit and starts no repair. The call itself relates its test, as the same
// call on one line does (#23023); a comment or a comparison is no call.
#[test]
fn multi_line_generic_call_bound_to_a_local_starts_no_repair() -> Result<(), String> {
    for (label, body) in [
        (
            "ts-19354-wrapped-opaque",
            "const r = pick<number>(\n Number(2)\n ); expect(r).toBe(0);",
        ),
        (
            "ts-19354-wrapped-comma",
            "const r = pick<number>(\n (9,2)\n ); expect(r).toBe(0);",
        ),
        (
            "ts-19354-wrapped-multiply",
            "const r = pick<number>(\n 2\n )\n * 0; expect(r).toBe(0);",
        ),
        (
            "ts-19354-wrapped-overwritten",
            "let r = pick<number>(\n 2\n ); [r] = [0]; expect(r).toBe(0);",
        ),
        (
            "ts-19354-wrapped-write",
            "let r = pick<number>(\n 2\n ); (r as number) = 0; expect(r).toBe(0);",
        ),
        (
            "ts-19354-wrapped-shadow",
            "const r = pick<number>(\n 2\n ); { const {r} = {r:0}; expect(r).toBe(0); }",
        ),
        (
            "ts-19354-wrapped-loop",
            "const r = pick<number>(\n 2\n ); for(const r of [0]) { expect(r).toBe(0); }",
        ),
        (
            "ts-19354-wrapped-decoy",
            "const r = 0; /* pick<number>(\n 2\n ) */ expect(r).toBe(0);",
        ),
        (
            "ts-19354-wrapped-comparison",
            "const r = pick.length < 1 && 3 > (\n 2\n ); expect(r).toBe(false);",
        ),
    ] {
        let called = !label.ends_with("decoy") && !label.ends_with("comparison");
        assert_multi_line_starts_no_repair(label, body, called)?;
    }
    Ok(())
}

fn assert_multi_line_starts_no_repair(label: &str, body: &str, called: bool) -> Result<(), String> {
    let finding = pick_finding(label, body)?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{label}");
    assert_eq!(
        finding.related_tests.iter().any(|test| {
            test.relation_reason == Some(crate::domain::RelationReason::DirectOwnerCall)
        }),
        called,
        "{label}: related: {:?}",
        finding.related_tests
    );
    assert!(
        !finding
            .evidence
            .iter()
            .any(|line| line.contains("repair_packet_ready: true")),
        "{label}: a pinned boundary is no repair: {:?}",
        finding.evidence
    );
    Ok(())
}

/// A boundary argument the runtime reads as `2` is read as `2` when the call
/// wraps over several lines or the argument carries redundant parentheses.
/// On main every row below read `weakly_exposed` with a ready repair packet
/// asking for the `x == 2` check the test already makes.
#[test]
fn split_or_parenthesized_boundary_argument_reads_like_the_plain_call() -> Result<(), String> {
    for (label, body) in [
        ("ts-paren-inline", "expect(pick((2))).toBe(0);"),
        (
            "ts-paren-local",
            "const r = pick((2));\n  expect(r).toBe(0);",
        ),
        (
            "ts-paren-twice-local",
            "const r = pick(((2)));\n  expect(r).toBe(0);",
        ),
        (
            "ts-split-arguments-local",
            "const r = pick(\n    2,\n  );\n  expect(r).toBe(0);",
        ),
        (
            "ts-split-callback-local",
            "const r = pick(2, () => {\n    return 1;\n  });\n  expect(r).toBe(0);",
        ),
        (
            "ts-paren-const-local",
            "const b = 2;\n  const r = pick((b));\n  expect(r).toBe(0);",
        ),
        (
            "ts-paren-const-inline",
            "const b = 2;\n  expect(pick((b))).toBe(0);",
        ),
        (
            "ts-split-const-local",
            "const b = 2;\n  const r = pick(\n    b,\n  );\n  expect(r).toBe(0);",
        ),
        // A `;` inside a string no longer cuts the initializer short.
        (
            "ts-string-semicolon-local",
            "const r = pick(2, \";\" as any);\n  expect(r).toBe(0);",
        ),
    ] {
        let finding = pick_finding(label, body)?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            finding.evidence
        );
        assert!(
            !finding
                .evidence
                .iter()
                .any(|line| line.contains("repair_packet_ready: true")),
            "{label}: a pinned boundary is no repair: {:?}",
            finding.evidence
        );
    }
    // Off the boundary, and through a comma expression no reader evaluates,
    // the same spellings keep the weak reading.
    for (label, body) in [
        (
            "ts-paren-far-local",
            "const r = pick((9));\n  expect(r).toBe(1);",
        ),
        (
            "ts-split-far-local",
            "const r = pick(\n    9,\n  );\n  expect(r).toBe(1);",
        ),
        ("ts-paren-comma-inline", "expect(pick((9, 2))).toBe(0);"),
        (
            "ts-paren-shadowed-const",
            "const b = 2;\n  {\n    const b = 9;\n    expect(pick((b))).toBe(0);\n  }",
        ),
    ] {
        let finding = pick_finding(label, body)?;
        assert_eq!(
            finding.class,
            ExposureClass::WeaklyExposed,
            "{label}: {:?}",
            finding.evidence
        );
    }
    Ok(())
}

/// The local's value continues on the next line, so the assertion does not
/// observe the bare owner call. Main cut the initializer at the newline and
/// read `const r = pick(2)\n  * 0` as `exposed`, though no edit of `pick` can
/// change `r`.
#[test]
fn initializer_continued_on_the_next_line_is_not_the_owner_call() -> Result<(), String> {
    for (label, body) in [
        (
            "ts-continued-times-zero",
            "const r = pick(2)\n    * 0;\n  expect(r).toBe(0);",
        ),
        (
            "ts-continued-after-block-comment",
            "const r = pick(2)\n    /* c */ * 0;\n  expect(r).toBe(0);",
        ),
        (
            "ts-continued-after-line-comment",
            "const r = pick(2)\n    // c\n    * 0;\n  expect(r).toBe(0);",
        ),
    ] {
        let finding = pick_finding(label, body)?;
        assert_ne!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            finding.evidence
        );
    }
    // Statements without semicolons still end at the newline.
    let finding = pick_finding(
        "ts-no-semicolon-local",
        "const r = pick(2)\n  expect(r).toBe(0)",
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "{:?}",
        finding.evidence
    );
    Ok(())
}

/// The assertion starts on the line of `expect`, which can precede
/// the identifier that actually reads the result.
#[test]
fn an_expect_argument_on_its_own_line_reads_the_same_local() -> Result<(), String> {
    for (label, body) in [
        ("plain", "const r = pick(2); expect(\n    r\n  ).toBe(0);"),
        ("paren", "const r = pick((2)); expect(\n    r\n  ).toBe(0);"),
        (
            "split",
            "const r = pick(\n  2,\n); expect(\n    r\n  ).toBe(0);",
        ),
        (
            "comments",
            "const r = pick(2); expect( /* ) */\n    r,\n  ).toBe(0);",
        ),
        (
            "nested",
            "{ const r = pick(2); expect(\n    r\n  ).toBe(0); }",
        ),
    ] {
        let finding = pick_finding(label, body)?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{label}");
    }
    Ok(())
}

#[test]
fn a_wrapped_observer_still_needs_the_same_live_result() -> Result<(), String> {
    for (label, body) in [
        (
            "replacement",
            "let r = pick(2); [r] = [0]; expect(\n    r\n  ).toBe(0);",
        ),
        (
            "shadow",
            "const r = pick(2); { const [r] = [0]; expect(\n    r\n  ).toBe(0); }",
        ),
        (
            "other",
            "const r = pick(2); const z = 0; expect(\n    z\n  ).toBe(0);",
        ),
        ("nearby", "const r = pick(1); expect(\n    r\n  ).toBe(0);"),
        (
            "weak",
            "const r = pick(2); expect(\n    r\n  ).toBeDefined();",
        ),
        (
            "product",
            "const r = pick(2); expect(\n    r * 0\n  ).toBe(0);",
        ),
        (
            "key",
            "const r = pick(2); const o = {r: 0}; expect(\n    o.r\n  ).toBe(0);",
        ),
    ] {
        let finding = pick_finding(label, body)?;
        assert_ne!(finding.class, ExposureClass::Exposed, "{label}");
    }
    Ok(())
}

/// A matching call in the initializer cannot witness a boundary after
/// the test has replaced the binding, even when the same value is asserted.
#[test]
fn a_replaced_local_result_never_pins_the_owner_boundary() -> Result<(), String> {
    let mut credited = Vec::new();
    for (label, rewrite) in [
        ("object", "({r} = {r: 0});"),
        ("renamed", "({x: r} = {x: 0});"),
        ("array", "[r] = [0];"),
        ("loop", "for (r of [0]) {}"),
        ("typed", "(r as number) = 0;"),
        ("nested", "[r!] = [0];"),
        ("eval", "eval('r=0');"),
        ("grouped-eval", "(eval)('r=0');"),
        ("simple", "r = 0;"),
        ("compound", "r %= 1;"),
        ("closed-over", "const clear = () => { r = 0; }; clear();"),
    ] {
        for call in ["pick(2)", "pick((2))", "pick(\n    2,\n  )"] {
            let body = format!("let r = {call}; {rewrite} expect(r).toBe(0);");
            let finding = pick_finding(label, &body)?;
            if finding.class == ExposureClass::Exposed {
                credited.push((label, call));
            }
        }
    }
    for (label, body) in [
        (
            "shadow",
            "let r = pick(2); { const {r} = {r: 0}; expect(r).toBe(0); }",
        ),
        ("var", "var r = pick(2); [r] = [0]; expect(r).toBe(0);"),
        (
            "comment",
            "let r = pick(2) /* keep */\n * 0; expect(r).toBe(0);",
        ),
    ] {
        let finding = pick_finding(label, body)?;
        assert_ne!(finding.class, ExposureClass::Exposed, "{label}");
    }
    assert!(credited.is_empty(), "{credited:?}");
    Ok(())
}

#[test]
fn a_property_write_does_not_replace_the_asserted_local() -> Result<(), String> {
    for (label, body) in [
        ("unchanged", "let r = pick((2)); expect(r).toBe(0);"),
        (
            "comment",
            "let r = pick(\n /*;*/ 2,\n ); expect(r).toBe(0);",
        ),
        ("var", "var r = pick(2); expect(r).toBe(0);"),
        (
            "property",
            "const o = {r: 0}; let r = pick((2)); o.r = 1; expect(r).toBe(0);",
        ),
        (
            "index",
            "const a = [0, 0]; let r = pick((2)); a[r] = 1; expect(r).toBe(0);",
        ),
        (
            "method",
            "const o = {eval() {}}; let r = pick((2)); o.eval(); expect(r).toBe(0);",
        ),
    ] {
        let finding = pick_finding(label, body)?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{label}");
    }
    Ok(())
}

#[test]
fn an_inner_binding_cannot_borrow_an_outer_result() -> Result<(), String> {
    for (label, inner) in [
        ("object", "{ const {r} = {r: 0}; expect(r).toBe(0); }"),
        ("alias", "{ const {x: r} = {x: 0}; expect(r).toBe(0); }"),
        ("catch", "try { throw 0; } catch (r) { expect(r).toBe(0); }"),
        ("callback", "[0].forEach((r) => { expect(r).toBe(0); });"),
        ("loop", "for (const [r] of [[0]]) { expect(r).toBe(0); }"),
        ("escaped", r"{ const \u0072 = 0; expect(r).toBe(0); }"),
    ] {
        for call in ["pick(2)", "pick(\n  2,\n)"] {
            let body = format!("const r = {call};\n  {inner}");
            let finding = pick_finding(label, &body)?;
            assert_ne!(finding.class, ExposureClass::Exposed, "{label}: {call}");
        }
    }
    let body = "const r = pick(2); { const {k} = {k: 0}; expect(r).toBe(0); }";
    assert_eq!(pick_finding("other", body)?.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn grouping_the_local_call_or_its_callee_preserves_the_observed_boundary() -> Result<(), String> {
    let mut wrong = Vec::new();
    for (label, call, exposed) in [
        ("whole", "(pick(2))", true),
        ("callee", "(pick)(2)", true),
        ("nested", "(((pick))((2)))", true),
        ("wrapped", "(\n pick(\n 2,\n )\n)", true),
        ("comment", "((/*a*/pick/*b*/)(2))", true),
        ("continued", "(pick(2))\n * 0", false),
        ("derived", "((pick(2)) * 0)", false),
        ("earlier", "(pick(2), pick(1))", false),
        ("substitute", "(pick, () => 0)(2)", false),
        ("nearby", "(pick)(1)", false),
        ("wrapper", "((x: number) => 0)(pick(2))", false),
    ] {
        let body = format!("const r = {call};\n  expect(r).toBe(0);");
        let finding = pick_finding(label, &body)?;
        if (finding.class == ExposureClass::Exposed) != exposed {
            wrong.push((label, finding.class.clone()));
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
    Ok(())
}

// #19354. Grouping the whole call leaves both its type and value arguments
// intact. Grouping a longer expression does not identify the observed value.
#[test]
fn grouped_generic_local_preserves_only_the_direct_boundary() -> Result<(), String> {
    for (label, call) in [
        ("type-split", "(pick<\n number\n >(\n 2\n ))"),
        ("name-split", "(pick\n <number>(\n 2\n ))"),
        ("open-split", "(pick<number>\n (\n 2\n ))"),
        ("whole", "(pick<number>(\n 2,\n ))"),
        ("nested", "((pick<Array<number>>(\n ((2)),\n )))"),
        ("spaced", "(pick < () => number > (\n /* input */ 2,\n ))"),
        ("inline", "(pick<number>(2))"),
    ] {
        let body = format!("const r = {call};\n  expect(r).toBe(0);");
        let finding = pick_finding(label, &body)?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            finding.evidence
        );
        assert!(
            finding.related_tests.iter().any(|test| {
                test.relation_reason == Some(crate::domain::RelationReason::DirectOwnerCall)
            }),
            "{label}"
        );
        assert!(
            finding.activation.missing_discriminators.is_empty(),
            "{label}"
        );
    }
    for (label, call, called) in [
        (
            "false-end",
            r#"(pick<">(">(
            2
        ))"#,
            false,
        ),
        ("type-cr", "(pick<\rnumber>(\n 2\n ))", false),
        ("name-separator", "(pick\u{2028}<number>(\n 2\n ))", false),
        ("opaque", "(pick<number>(\n Number(2)\n ))", true),
        ("spread", "(pick<number>(\n ...[2]\n ))", true),
        ("comma", "(pick<number>(\n (9, 2)\n ))", true),
        ("optional", "(pick?.<number>(\n 2\n ))", false),
        ("derived", "(pick<number>(\n 2\n ) * 0)", true),
        ("continued", "(pick<number>(\n 2\n ))\n * 0", true),
        ("substitute", "((pick, () => 0)<number>(\n 2\n ))", false),
    ] {
        let body = format!("const r = {call};\n  expect(r).toBe(0);");
        assert_multi_line_starts_no_repair(label, &body, called)?;
    }
    for (label, body) in [
        (
            "off-boundary",
            "const r = (pick<number>(\n 1\n )); expect(r).toBe(0);",
        ),
        (
            "shadow",
            "const pick = () => 0; const r = (pick<number>(\n 2\n )); expect(r).toBe(0);",
        ),
        (
            "overwritten",
            "let r = (pick<number>(\n 2\n )); [r] = [0]; expect(r).toBe(0);",
        ),
    ] {
        assert_ne!(
            pick_finding(label, body)?.class,
            ExposureClass::Exposed,
            "{label}"
        );
    }
    // JavaScript parses the same angle brackets as two comparisons.
    let comparison = pick_finding_in(
        "js-comparison",
        "tests/pick.test.js",
        "const number = 1; const r = (pick<number>(\n 2\n )); expect(r).toBe(false);",
    )?;
    assert_ne!(comparison.class, ExposureClass::Exposed);
    assert!(!comparison.related_tests.iter().any(|test| {
        test.relation_reason == Some(crate::domain::RelationReason::DirectOwnerCall)
    }));
    Ok(())
}

// An "as number" assertion erases at runtime. It does not convert a value.
#[test]
fn generic_local_reads_only_a_literal_asserted_as_number() -> Result<(), String> {
    for (label, call) in [
        ("number", "pick<number>(\n 2 as number,\n )"),
        ("grouped", "(pick<number>(\n ((2) as number),\n ))"),
        ("comments", "pick<number>(\n 2 /*a*/ as /*b*/ number,\n )"),
    ] {
        let body = format!("const r = {call}; expect(r).toBe(0);");
        let finding = pick_finding(label, &body)?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            finding.evidence
        );
        assert!(
            finding.related_tests.iter().any(|test| {
                test.relation_reason == Some(crate::domain::RelationReason::DirectOwnerCall)
            }),
            "{label}"
        );
        assert!(
            finding.activation.missing_discriminators.is_empty(),
            "{label}"
        );
    }
    for (label, input) in [
        ("string", "'2' as number"),
        ("computed", "(1 + 1) as number"),
        ("call", "Number(2) as number"),
        ("comma", "(9, 2) as number"),
        ("spread", "...[2 as number]"),
        ("nested", "2 as any as number"),
        ("other-type", "2 as any"),
        ("union", "2 as number | string"),
        ("bigint", "2n as number"),
        ("unsafe", "9007199254740993 as number"),
        ("derived", "2 as number * 0"),
        ("replaced", "(2 as number, 0)"),
        ("extra", "2 as number, 0"),
    ] {
        let body = format!("const r = pick<number>(\n {input},\n ); expect(r).toBe(0);");
        assert_multi_line_starts_no_repair(label, &body, true)?;
    }
    for (label, body) in [
        (
            "off-boundary",
            "const r = pick<number>(\n 1 as number\n ); expect(r).toBe(0);",
        ),
        (
            "shadow",
            "const pick = () => 0; const r = pick<number>(\n 2 as number\n ); expect(r).toBe(0);",
        ),
        (
            "overwritten",
            "let r = pick<number>(\n 2 as number\n ); [r] = [0]; expect(r).toBe(0);",
        ),
        (
            "transformed",
            "const r = pick<number>(\n 2 as number\n ) * 0; expect(r).toBe(0);",
        ),
    ] {
        assert_ne!(
            pick_finding(label, body)?.class,
            ExposureClass::Exposed,
            "{label}"
        );
    }
    Ok(())
}

// #19354. A complete parsed local can identify a split numeric call.
// The general scanner still cannot establish a call from its prefix alone.
#[test]
fn split_number_prefix_only_observes_the_whole_literal_call() -> Result<(), String> {
    for (label, call) in [
        ("crlf", "pick<\r\n number\r\n >(2)"),
        ("all", "((pick\n <\n number\n >\n (((2)),)))"),
        ("asserted", "(pick<number>\n ((2) as number))"),
    ] {
        assert!(!super::super::related_tests::contains_generic_call_name(
            call, "pick"
        ));
        let body = format!("const r = {call}; expect(r).toBe(0);");
        let finding = pick_finding(label, &body)?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            finding.evidence
        );
        assert!(
            finding.activation.missing_discriminators.is_empty(),
            "{label}"
        );
    }
    for (label, call) in [
        ("other-type", "pick<\n string>(2)"),
        ("nested-type", "pick<\n Array<number>>(2)"),
        ("type-comment", "pick<\n /* type */ number>(2)"),
        ("multi-type", "pick<\n number, number>(2)"),
        ("false-end", "pick<\n '>('>(2)"),
        ("optional", "pick?.<\n number>(2)"),
        ("callee", "(pick)<\n number>(2)"),
        ("comma", "pick<\n number>((9, 2))"),
        ("string", "pick<\n number>('2' as number)"),
        ("opaque", "pick<\n number>(Number(2))"),
        ("spread", "pick<\n number>(...[2])"),
        ("extra", "pick<\n number>(2, 0)"),
        ("unsafe", "pick<\n number>(9007199254740993)"),
        ("continued", "pick<\n number>(2)\n * 0"),
        ("earlier", "(pick<\n number>(2), 0)"),
        ("substitute", "(pick, () => 0)<\n number>(2)"),
    ] {
        let body = format!("const r = {call}; expect(r).toBe(0);");
        assert_multi_line_starts_no_repair(label, &body, false)?;
    }
    for (label, body) in [
        ("near", "const r = pick<\n number>(1); expect(r).toBe(0);"),
        (
            "shadow",
            "const pick = () => 0; const r = pick<\n number>(2); expect(r).toBe(0);",
        ),
        (
            "write",
            "let r = pick<\n number>(2); [r] = [0]; expect(r).toBe(0);",
        ),
        (
            "comparison",
            "const r = pick.length <\n 3 && 5 > (2); expect(r).toBe(true);",
        ),
    ] {
        assert_ne!(
            pick_finding(label, body)?.class,
            ExposureClass::Exposed,
            "{label}"
        );
    }
    // "<\nnumber>" occupies nine bytes before padding.
    let padded = |width| {
        format!(
            "const r = pick<\n{}number>(2); expect(r).toBe(0);",
            " ".repeat(width)
        )
    };
    assert_eq!(
        pick_finding("at-limit", &padded(503))?.class,
        ExposureClass::Exposed
    );
    assert_multi_line_starts_no_repair("over-limit", &padded(504), false)?;
    for call in [
        "pick<\n number>(2)",
        "pick\n <number>(2)",
        "pick<number>\n (2)",
    ] {
        let js = pick_finding_in(
            "js-split-comparison",
            "tests/pick.test.js",
            &format!("const number = 1; const r = {call}; expect(r).toBe(false);"),
        )?;
        assert_ne!(js.class, ExposureClass::Exposed, "{call}");
        assert!(
            !js.related_tests.iter().any(|test| {
                test.relation_reason == Some(crate::domain::RelationReason::DirectOwnerCall)
            }),
            "{call}"
        );
    }
    Ok(())
}

// #19354. Erasing a number assertion cannot depend on explicit type arguments.
#[test]
fn ordinary_local_reads_only_an_integer_asserted_as_number() -> Result<(), String> {
    for (label, call) in [
        ("ordinary", "pick(2 as number)"),
        ("lines", "pick(\n ((2) as number),\n )"),
        ("grouped", "(pick(2 /*a*/ as /*b*/ number))"),
    ] {
        let body = format!("const r = {call}; expect(r).toBe(0);");
        let finding = pick_finding(label, &body)?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            finding.evidence
        );
        assert!(
            finding.activation.missing_discriminators.is_empty(),
            "{label}"
        );
    }
    for (label, call) in [
        ("off-boundary", "pick(1 as number)"),
        ("coercion", "pick('2' as number)"),
        ("computed", "pick((1 + 1) as number)"),
        ("sequence", "pick((2, 1) as number)"),
        ("second", "pick(1, 2 as number)"),
        ("transformed", "pick(2 as number)\n * 0"),
        ("reassigned", "pick(2 as number); r = 0"),
    ] {
        let body = format!("let r = {call}; expect(r).toBe(0);");
        assert_ne!(
            pick_finding(label, &body)?.class,
            ExposureClass::Exposed,
            "{label}"
        );
    }
    Ok(())
}
