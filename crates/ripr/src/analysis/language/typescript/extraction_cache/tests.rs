#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::language::typescript"))]
use super::*;
use crate::domain::ProbeFamily;

const BARREL_SOURCE: &str = "export { helper } from './helper';\nexport * from './other';\n";
const ENUM_SOURCE: &str = "export enum Plan {\n    Basic = 1,\n    Pro = 2,\n}\n";
// One owner (the function) plus one runtime enum: covers every combined
// fact in a single parse (#10071).
const FUNCTION_AND_ENUM_SOURCE: &str = "export function alpha(): number {\n    return 1;\n}\nexport enum Plan {\n    Basic = 1,\n    Pro = 2,\n}\n";

fn default_facts() -> FileFacts {
    FileFacts {
        parse_error: None,
        owners: Vec::new(),
        export_facts: ModuleExportFacts::default(),
        phase_two: PhaseTwoFacts::default(),
    }
}

fn key_for(path: &str, source: &str) -> CacheKey {
    CacheKey {
        path: path.to_string(),
        source_len: source.len(),
        fingerprint: facts_fingerprint(Path::new("."), (0, 0), path, source),
    }
}

#[test]
fn identical_content_hits_the_cache() {
    let root = Path::new(".");
    let first = file_facts_cached(Path::new("src/a.ts"), FUNCTION_AND_ENUM_SOURCE, root, None);
    assert!(first.is_ok(), "fixture must parse");
    let Ok(first) = first else {
        return;
    };
    assert!(!first.owners.is_empty(), "fixture must yield owners");
    assert!(
        !first.phase_two.enum_members.is_empty(),
        "fixture must yield enum members"
    );
    let second = file_facts_cached(Path::new("src/a.ts"), FUNCTION_AND_ENUM_SOURCE, root, None);
    assert!(second.is_ok());
    let Ok(second) = second else {
        return;
    };
    assert_eq!(first.owners, second.owners);
    assert_eq!(first.export_facts, second.export_facts);
    assert_eq!(first.phase_two, second.phase_two);
    assert_eq!(first.parse_error, second.parse_error);
}

fn ast_shape_at(
    source: &str,
    line: usize,
) -> Option<super::super::probe_shape::TypeScriptProbeShape> {
    let facts = file_facts_cached(Path::new("src/a.ts"), source, Path::new("."), None).ok()?;
    facts.phase_two.probe_shape_for_line(line).cloned()
}

#[test]
fn ast_shape_string_ternary_return_is_return_value() {
    let source = "export function f(): string {\n  return \"a ? b : c\";\n}\n";
    let shape = ast_shape_at(source, 2);
    assert_eq!(
        shape.as_ref().map(|shape| &shape.family),
        Some(&ProbeFamily::ReturnValue)
    );
    assert_eq!(shape.map(|shape| shape.specific), Some(true));
}

#[test]
fn ast_shape_statement_inside_switch_arm_takes_own_family() {
    let source = "export function f(x: number): number {\n  switch (x) {\n    case 1: throw new Error(\"one\");\n    default: return x;\n  }\n}\n";
    assert_eq!(
        ast_shape_at(source, 3).map(|shape| shape.family),
        Some(ProbeFamily::ErrorPath)
    );
    assert_eq!(
        ast_shape_at(source, 4).map(|shape| shape.family),
        Some(ProbeFamily::ReturnValue)
    );
}

#[test]
fn ast_shape_multiline_return_ternary_continuation_is_return_value() {
    let source =
        "export function f(n: number): number {\n  return n > 100\n    ? n - 20\n    : n;\n}\n";
    assert_eq!(
        ast_shape_at(source, 2).map(|shape| shape.family),
        Some(ProbeFamily::Predicate)
    );
    let continuation = ast_shape_at(source, 3);
    assert_eq!(
        continuation.as_ref().map(|shape| &shape.family),
        Some(&ProbeFamily::ReturnValue)
    );
    assert_eq!(continuation.map(|shape| shape.specific), Some(true));
}

#[test]
fn ast_shape_block_arrow_inside_concise_arrow_keeps_side_effect() {
    // The inner block-bodied arrow starts a fresh statement context:
    // `foo(y);` is a side-effect statement, not the outer concise
    // arrow's returned value.
    let source =
        "export const f = (items: number[]): void => items.forEach((y) => {\n  foo(y);\n});\n";
    assert_eq!(
        ast_shape_at(source, 2).map(|shape| shape.family),
        Some(ProbeFamily::SideEffect)
    );
}

#[test]
fn ast_shape_catch_body_statement_is_not_error_path() {
    // Only the catch header is the error-path shape; a plain statement
    // in the body must not be stamped ErrorPath by the enclosing clause.
    let source = "export function f(): number {\n  try { g(); } catch (e) {\n    const x = 1;\n    return x;\n  }\n}\n";
    assert_ne!(
        ast_shape_at(source, 3).map(|shape| shape.family),
        Some(ProbeFamily::ErrorPath)
    );
}

#[test]
fn ast_shape_minified_line_with_disjoint_owners_is_none() {
    // Several exports share one line: no single AST shape describes a
    // change on that line, so the classifier must keep its line-text
    // fallback instead of crediting a sibling owner's shape.
    let source =
        "export const total=(n:number):number=>n*2;export const flag=(n:number):boolean=>n>10;\n";
    assert_eq!(ast_shape_at(source, 1), None);
}

#[test]
fn edited_source_misses_and_reextracts() {
    let root = Path::new(".");
    let edited =
        format!("{FUNCTION_AND_ENUM_SOURCE}export function beta(): number {{\n    return 2;\n}}\n");
    let before = file_facts_cached(Path::new("src/a.ts"), FUNCTION_AND_ENUM_SOURCE, root, None);
    let after = file_facts_cached(Path::new("src/a.ts"), &edited, root, None);
    assert!(before.is_ok() && after.is_ok(), "fixtures must parse");
    let (Ok(before), Ok(after)) = (before, after) else {
        return;
    };
    assert!(
        after.owners.len() > before.owners.len(),
        "an edit must re-extract, not serve stale owners"
    );
    assert!(
        after.phase_two.enum_members.len() >= before.phase_two.enum_members.len(),
        "an edit must re-extract, not serve stale facts"
    );
}

#[test]
fn same_content_under_different_paths_are_distinct_entries() {
    let root = Path::new(".");
    let _ = file_facts_cached(Path::new("src/a.ts"), ENUM_SOURCE, root, None);
    let _ = file_facts_cached(Path::new("src/b.ts"), ENUM_SOURCE, root, None);
    FILE_FACTS_CACHE.with(|cache| {
        let cache = cache.borrow();
        let Some(cache) = cache.as_ref() else {
            return;
        };
        assert_eq!(
            cache.entries.len(),
            2,
            "different paths must not share a facts entry"
        );
    });
}

#[test]
fn same_content_under_different_roots_are_distinct_entries() {
    let _ = file_facts_cached(
        Path::new("src/barrel.ts"),
        BARREL_SOURCE,
        Path::new("a"),
        None,
    );
    let _ = file_facts_cached(
        Path::new("src/barrel.ts"),
        BARREL_SOURCE,
        Path::new("b"),
        None,
    );
    FILE_FACTS_CACHE.with(|cache| {
        let cache = cache.borrow();
        let Some(cache) = cache.as_ref() else {
            return;
        };
        assert_eq!(
            cache.entries.len(),
            2,
            "different workspace roots must not share a facts entry"
        );
    });
}

#[test]
fn parse_error_content_caches_reason_and_default_facts() {
    let root = Path::new(".");
    let source = "const x = ;\n";
    let first = file_facts_cached(Path::new("src/broken.ts"), source, root, None);
    assert!(first.is_ok(), "parse errors still cache facts");
    let Ok(first) = first else {
        return;
    };
    assert!(
        first.parse_error.is_some(),
        "parse-error content must carry the reason"
    );
    let Some(reason) = first.parse_error.as_ref() else {
        return;
    };
    assert!(
        reason.contains("parser error(s):"),
        "reason mirrors parse_error_reason: {reason}"
    );
    assert!(first.owners.is_empty(), "default owners on parse error");
    assert_eq!(
        first.export_facts,
        ModuleExportFacts::default(),
        "default export facts on parse error"
    );
    assert_eq!(
        first.phase_two,
        PhaseTwoFacts::default(),
        "default phase-2 facts on parse error"
    );
    let second = file_facts_cached(Path::new("src/broken.ts"), source, root, None);
    assert!(second.is_ok());
    let Ok(second) = second else {
        return;
    };
    assert_eq!(second.parse_error, first.parse_error);
}

#[test]
fn over_budget_source_is_not_cached_and_still_errs() {
    // Balanced at budget+1: the oxc worker would parse this cleanly, so
    // any `Err` can only come from the pre-parse nesting budget (#4101).
    let source = format!(
        "const over = {}v{};",
        "(".repeat(super::super::parse::PARSE_NESTING_BUDGET + 1),
        ")".repeat(super::super::parse::PARSE_NESTING_BUDGET + 1)
    );
    let root = Path::new(".");
    let first = file_facts_cached(Path::new("src/over.ts"), &source, root, None);
    let Err(reason) = first else {
        return;
    };
    assert!(
        reason.contains("expression_nesting_budget"),
        "typed budget refusal expected, got: {reason}"
    );
    let second = file_facts_cached(Path::new("src/over.ts"), &source, root, None);
    assert!(
        second.is_err(),
        "a refused source must not be served from the cache"
    );
    // The refusal left no entry behind.
    let path = normalized_path(Path::new("src/over.ts"));
    let key = CacheKey {
        fingerprint: facts_fingerprint(root, (0, 0), &path, &source),
        source_len: source.len(),
        path,
    };
    FILE_FACTS_CACHE.with(|cache| {
        let cache = cache.borrow();
        if let Some(cache) = cache.as_ref() {
            assert!(
                !cache.entries.contains_key(&key),
                "refused source must not be cached"
            );
        }
    });
}

#[test]
fn owners_match_plain_extract_owners_for_clean_content() {
    let root = Path::new(".");
    let facts = file_facts_cached(Path::new("src/a.ts"), FUNCTION_AND_ENUM_SOURCE, root, None);
    assert!(facts.is_ok(), "fixture must parse");
    let Ok(facts) = facts else {
        return;
    };
    let expected =
        super::super::owners::extract_owners(Path::new("src/a.ts"), FUNCTION_AND_ENUM_SOURCE);
    assert!(!expected.is_empty(), "fixture must yield owners");
    assert_eq!(
        facts.owners, expected,
        "one-parse owners must equal the dedicated extraction (#10044)"
    );
}

#[test]
fn export_facts_match_previous_barrel_contract() {
    let root = Path::new(".");
    let facts = file_facts_cached(Path::new("src/barrel.ts"), BARREL_SOURCE, root, None);
    assert!(facts.is_ok(), "fixture must parse");
    let Ok(facts) = facts else {
        return;
    };
    // Named re-export edge (`helper` -> `./helper`) and the star edge
    // (`./other`) must both survive the combined extraction (#10063).
    assert!(
        !facts.export_facts.entries.is_empty(),
        "named re-export must be recorded"
    );
    assert!(
        facts
            .export_facts
            .entries
            .iter()
            .any(|((_, name), (_, _))| name == "helper"),
        "named re-export of `helper` expected: {:?}",
        facts.export_facts.entries
    );
    assert!(
        facts
            .export_facts
            .star_edges
            .iter()
            .any(|(_, target)| target.contains("other")),
        "star edge to `./other` expected: {:?}",
        facts.export_facts.star_edges
    );
}

#[test]
fn phase_two_enum_fixture_yields_enum_members() {
    let root = Path::new(".");
    let facts = file_facts_cached(Path::new("src/a.ts"), ENUM_SOURCE, root, None);
    assert!(facts.is_ok(), "fixture must parse");
    let Ok(facts) = facts else {
        return;
    };
    let identities: Vec<&str> = facts
        .phase_two
        .enum_members
        .iter()
        .map(|member| member.identity.as_str())
        .collect();
    assert!(
        identities.contains(&"Plan::Basic") && identities.contains(&"Plan::Pro"),
        "enum members expected, got: {identities:?}"
    );
}

#[test]
fn entry_overflow_clears_and_starts_over() {
    let mut cache = FileFactsCache::with_bounds(2, usize::MAX);
    for index in 0..3 {
        let key = key_for(&format!("src/f{index}.ts"), ENUM_SOURCE);
        cache.insert(key, Rc::new(default_facts()));
    }
    assert_eq!(
        cache.entries.len(),
        1,
        "inserting past the entry bound clears, then keeps the newest"
    );
    assert!(cache.approx_bytes > 0);
}

#[test]
fn byte_overflow_clears_and_starts_over() {
    let mut cache = FileFactsCache::with_bounds(usize::MAX, 8);
    cache.insert(key_for("src/a.ts", ENUM_SOURCE), Rc::new(default_facts()));
    assert_eq!(cache.entries.len(), 1);
    cache.insert(key_for("src/b.ts", ENUM_SOURCE), Rc::new(default_facts()));
    assert_eq!(
        cache.entries.len(),
        1,
        "exceeding the byte bound clears, then keeps the newest"
    );
    assert!(
        cache
            .entries
            .contains_key(&key_for("src/b.ts", ENUM_SOURCE))
    );
}

#[test]
fn fingerprint_separates_path_and_content() {
    let base = facts_fingerprint(Path::new("."), (0, 0), "src/a.ts", ENUM_SOURCE);
    assert_eq!(
        base,
        facts_fingerprint(Path::new("."), (0, 0), "src/a.ts", ENUM_SOURCE)
    );
    assert_ne!(
        base,
        facts_fingerprint(Path::new("."), (0, 0), "src/b.ts", ENUM_SOURCE),
        "different paths must not share a fingerprint"
    );
    assert_ne!(
        base,
        facts_fingerprint(Path::new("."), (0, 0), "src/a.ts", BARREL_SOURCE),
        "different content must not share a fingerprint"
    );
}

#[test]
fn fingerprint_separates_alias_and_root_and_content() {
    let base = facts_fingerprint(Path::new("."), (0, 0), "src/a.ts", BARREL_SOURCE);
    assert_ne!(
        base,
        facts_fingerprint(Path::new("."), (1, 0), "src/a.ts", BARREL_SOURCE),
        "alias-map digest must be part of the key"
    );
    assert_ne!(
        base,
        facts_fingerprint(Path::new("other"), (0, 0), "src/a.ts", BARREL_SOURCE),
        "workspace root must be part of the key"
    );
    assert_ne!(
        base,
        facts_fingerprint(Path::new("."), (0, 0), "src/a.ts", "export const x = 1;\n"),
        "content must be part of the key"
    );
}

const TEST_FILE: &str =
    "import { add } from '../src/add';\nit('adds', () => {\n  expect(add(1, 2)).toBe(3);\n});\n";

#[test]
fn test_extraction_cache_serves_unchanged_content_and_misses_on_any_edit() {
    let path = Path::new("tests/cache_probe.test.ts");
    let first = test_extraction_cached(path, TEST_FILE);
    assert_eq!(first.0.len(), 1, "the fixture must extract its one test");
    let again = test_extraction_cached(path, TEST_FILE);
    assert!(
        Rc::ptr_eq(&first, &again),
        "unchanged path and bytes must be served from the cache"
    );
    let edited = TEST_FILE.replace("toBe(3)", "toBe(4)");
    let after_edit = test_extraction_cached(path, &edited);
    assert!(
        !Rc::ptr_eq(&first, &after_edit),
        "a changed byte must miss the cache"
    );
    assert!(
        after_edit.0[0].body_text.contains("toBe(4)"),
        "the edited extraction must reflect the new bytes, not the cached ones"
    );
    let other_path = test_extraction_cached(Path::new("tests/other_probe.test.ts"), TEST_FILE);
    assert!(
        !Rc::ptr_eq(&first, &other_path),
        "the same bytes under another path must not share an entry"
    );
    assert!(test_extraction_cache_len() >= 3);
}

#[test]
fn test_extraction_cache_matches_the_uncached_extraction() {
    let path = Path::new("tests/cache_parity.test.ts");
    let cached = test_extraction_cached(path, TEST_FILE);
    let direct = super::super::tests_extract::extract_tests_with_expansion(path, TEST_FILE);
    assert_eq!(cached.0, direct.0);
    assert_eq!(cached.1, direct.1);
    assert_eq!(cached.2.is_some(), direct.2.is_some());
}

#[test]
fn worker_failures_are_environmental_and_budget_refusals_are_not() {
    use super::super::parse::is_worker_failure;
    assert!(is_worker_failure(
        "static limit parse_worker_failed: TypeScript parse worker thread failed; syntax facts unavailable"
    ));
    assert!(is_worker_failure(
        "static limit parse_worker_unavailable: TypeScript parse worker thread could not start: boom"
    ));
    assert!(!is_worker_failure(
        "static limit expression_nesting_budget: estimated expression nesting depth 9999 exceeds the 2000-level parse budget; parse refused to avoid a parser stack overflow"
    ));
}

#[test]
fn over_budget_test_source_caches_its_deterministic_empty_result() {
    let path = Path::new("tests/deep_probe.test.ts");
    let deep = format!(
        "it('d', () => {{ expect({}1{}).toBe(1); }});\n",
        "(".repeat(2_500),
        ")".repeat(2_500)
    );
    let first = test_extraction_cached(path, &deep);
    assert!(first.0.is_empty());
    let second = test_extraction_cached(path, &deep);
    assert!(
        Rc::ptr_eq(&first, &second),
        "the budget refusal is a function of the bytes, so it may be cached"
    );
}

#[test]
fn test_extraction_cache_keeps_distinct_spellings_of_a_path_apart() {
    // On Unix `a\\b.test.ts` is one filename and `a/b.test.ts` another;
    // each must keep its own `file`.
    let slash = test_extraction_cached(Path::new("tests/a/b.test.ts"), TEST_FILE);
    let backslash = test_extraction_cached(Path::new("tests/a\\b.test.ts"), TEST_FILE);
    assert!(!Rc::ptr_eq(&slash, &backslash));
    assert_eq!(slash.0[0].file, Path::new("tests/a/b.test.ts"));
    assert_eq!(backslash.0[0].file, Path::new("tests/a\\b.test.ts"));
}

#[test]
fn test_extraction_cache_counts_a_shared_file_wide_list_once() {
    let many_imports: String = (0..40)
        .map(|n| format!("import {{ f{n} }} from '../src/f{n}';\n"))
        .collect();
    let tests: String = (0..50)
        .map(|n| format!("it('t{n}', () => {{ expect(f0({n})).toBe({n}); }});\n"))
        .collect();
    let source = format!("{many_imports}{tests}");
    let extraction = test_extraction_cached(Path::new("tests/bytes.test.ts"), &source);
    assert_eq!(extraction.0.len(), 50);
    let key = CacheKey {
        path: "tests/bytes.test.ts".to_string(),
        source_len: source.len(),
        fingerprint: (0, 0),
    };
    let bytes = TestExtractionCache::entry_bytes(&key, &extraction);
    let one_test_imports = extraction.0[0].imports_in_file.len()
        * std::mem::size_of::<super::super::types::TypeScriptImport>();
    assert!(one_test_imports > 0);
    assert!(
        bytes >= one_test_imports,
        "the file's imports must be counted: {bytes} < {one_test_imports}"
    );
    assert!(
        bytes < 50 * one_test_imports,
        "the tests share one import list, so it is not charged per test: {bytes}"
    );
}

#[test]
fn test_extraction_cache_skips_an_entry_larger_than_its_bound() {
    let extraction = Rc::new(super::super::tests_extract::extract_tests_with_expansion(
        Path::new("tests/bound.test.ts"),
        TEST_FILE,
    ));
    let key = CacheKey {
        path: "tests/bound.test.ts".to_string(),
        source_len: TEST_FILE.len(),
        fingerprint: (1, 1),
    };
    let mut cache = TestExtractionCache::with_bounds(8, 16);
    cache.insert(key.clone(), Rc::clone(&extraction));
    assert!(
        cache.entries.is_empty(),
        "an oversize entry must not be stored"
    );
    let mut roomy = TestExtractionCache::with_bounds(8, 1 << 30);
    roomy.insert(key, extraction);
    assert_eq!(roomy.entries.len(), 1);
}

#[test]
fn a_worker_failure_is_served_empty_but_never_stored() {
    let path = Path::new("tests/worker_failure.test.ts");
    let before = test_extraction_cache_len();
    let failed = test_extraction_cached_with(path, TEST_FILE, || {
        Err("static limit parse_worker_failed: forced".to_string())
    });
    assert!(
        failed.0.is_empty(),
        "the failing call serves an empty result"
    );
    assert_eq!(
        test_extraction_cache_len(),
        before,
        "the failure must not be stored"
    );
    // The persistent store (#10725) persists an extraction only when this
    // probe finds it, so the empty failure result never reaches disk.
    assert!(!test_extraction_in_memory(path, TEST_FILE));
    let recovered = test_extraction_cached(path, TEST_FILE);
    assert_eq!(
        recovered.0.len(),
        1,
        "after the worker recovers, the same bytes must extract their test"
    );
    assert!(test_extraction_in_memory(path, TEST_FILE));
}
