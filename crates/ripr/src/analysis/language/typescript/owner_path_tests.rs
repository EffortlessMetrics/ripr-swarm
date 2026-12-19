#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
//! Typed owner-path disposition controls (#5523).
//!
//! Each case parses a real owner and a real test source, relates them through
//! the production `related_test_candidates` path, asserts the relation
//! provenance the case depends on, then asserts the typed disposition the
//! candidate carries. Every case also checks that the disposition projects to
//! the same boolean the pre-#5523 formula computed
//! (`legacy_candidate_observes_owner_call`), and that the public row shows an
//! oracle exactly when that boolean holds.

use super::*;

const OWNER_FILE: &str = "src/pricing.ts";
const OWNER_SOURCE: &str = "export function applyDiscount(total: number): number {\n  return total * 0.9;\n}\n\nexport class Cart {\n  items: number[];\n  constructor() {\n    this.items = [];\n  }\n  total(): number {\n    return 1;\n  }\n  static build(): Cart {\n    return new Cart();\n  }\n}\n";
const MERGE_FILE: &str = "src/merge.ts";
const MERGE_SOURCE: &str = "function _merge(base: any, defaults: any): any {\n  const out = { ...defaults };\n  for (const key of Object.keys(base)) {\n    out[key] = base[key];\n  }\n  return out;\n}\n\nexport function createMerge(): (...args: any[]) => any {\n  return (...args) => args.reduce((p, c) => _merge(p, c), {});\n}\n\nexport const merge = createMerge() as (...args: any[]) => any;\n";

/// Which owner of the fixture a case relates to.
#[derive(Clone, Copy)]
enum OwnerPick {
    Named(&'static str, &'static str),
    Constructor,
}

struct Case {
    name: &'static str,
    owner: OwnerPick,
    test_file: &'static str,
    test_source: &'static str,
    reexport_index: fn() -> ReExportIndex,
    relation: TypeScriptRelationKind,
    disposition: TypeScriptOwnerPathDisposition,
    observes: bool,
    /// The frozen pre-#5523 formula's answer when a later fix deliberately
    /// departs from it (#6940); `None` means it equals `observes`.
    legacy_observes: Option<bool>,
}

fn no_reexports() -> ReExportIndex {
    ReExportIndex::empty()
}

fn star_barrel() -> ReExportIndex {
    ReExportIndex::from_parts(
        Vec::new(),
        vec![("src/index".to_string(), "src/pricing".to_string())],
        vec![("src/pricing".to_string(), "applyDiscount".to_string())],
    )
}

fn pick_owner(pick: OwnerPick) -> Result<TypeScriptOwner, String> {
    let (file, source) = match pick {
        OwnerPick::Named(file, _) if file == MERGE_FILE => (MERGE_FILE, MERGE_SOURCE),
        _ => (OWNER_FILE, OWNER_SOURCE),
    };
    extract_owners(Path::new(file), source)
        .into_iter()
        .find(|owner| match pick {
            OwnerPick::Named(_, name) => owner.name == name,
            OwnerPick::Constructor => owner.method_kind == TypeScriptMethodKind::Constructor,
        })
        .ok_or_else(|| format!("fixture owner not extracted from {file}"))
}

fn parse_single_test(file: &str, source: &str) -> Result<Vec<TypeScriptTest>, String> {
    let tests = extract_tests(Path::new(file), source);
    if tests.len() != 1 {
        return Err(format!(
            "fixture must parse to one test, got {}: {source}",
            tests.len()
        ));
    }
    Ok(tests)
}

fn check(case: &Case) -> Result<(), String> {
    let owner = pick_owner(case.owner)?;
    let tests = parse_single_test(case.test_file, case.test_source)?;
    let index = (case.reexport_index)();
    let candidates =
        related_test_candidates(&owner, &tests, None, &index, None, &RelationIndex::empty());
    let [candidate] = candidates.as_slice() else {
        return Err(format!(
            "{}: expected one candidate, got {}",
            case.name,
            candidates.len()
        ));
    };
    assert_eq!(candidate.relation, case.relation, "{}: relation", case.name);
    assert_eq!(
        candidate.owner_path(),
        case.disposition,
        "{}: disposition",
        case.name
    );
    assert_eq!(
        candidate_observes_owner_call(candidate),
        case.observes,
        "{}: observes",
        case.name
    );
    assert_eq!(
        legacy_candidate_observes_owner_call(candidate, &owner, None, None),
        case.legacy_observes.unwrap_or(case.observes),
        "{}: the legacy formula must give the same answer",
        case.name
    );
    // The disposition is the gates' own answer: recomputing it from the
    // candidate's relation reproduces the retained value.
    assert_eq!(
        owner_path_disposition(
            candidate.test,
            candidate.relation,
            &owner,
            &index,
            None,
            None
        ),
        case.disposition,
        "{}: recomputed disposition",
        case.name
    );
    let rows = related_tests_for_candidates(&candidates, None);
    let [row] = rows.as_slice() else {
        return Err(format!("{}: expected one row", case.name));
    };
    assert_eq!(
        row.oracle.is_some(),
        case.observes,
        "{}: a row shows an oracle exactly when the candidate observes the owner",
        case.name
    );
    Ok(())
}

const DIRECT: Case = Case {
    name: "direct owner call",
    owner: OwnerPick::Named(OWNER_FILE, "applyDiscount"),
    test_file: "tests/pricing.test.ts",
    test_source: "import { applyDiscount } from '../src/pricing';\ntest('discounts', () => {\n  expect(applyDiscount(100)).toBe(90);\n});\n",
    reexport_index: no_reexports,
    relation: TypeScriptRelationKind::DirectOwnerCall,
    disposition: TypeScriptOwnerPathDisposition::TrustedOwnerPath,
    observes: true,
    legacy_observes: None,
};

#[test]
fn owner_path_direct_owner_call_is_trusted() -> Result<(), String> {
    check(&DIRECT)
}

#[test]
fn owner_path_imported_and_aliased_owner_calls_are_trusted() -> Result<(), String> {
    check(&Case {
        name: "import alias owner call",
        test_source: "import { applyDiscount as ad } from '../src/pricing';\ntest('discounts', () => {\n  expect(ad(100)).toBe(90);\n});\n",
        relation: TypeScriptRelationKind::ImportAliasOwnerCall,
        ..DIRECT
    })?;
    check(&Case {
        name: "namespace imported owner call",
        test_source: "import * as pricing from '../src/pricing';\ntest('discounts', () => {\n  expect(pricing.applyDiscount(100)).toBe(90);\n});\n",
        relation: TypeScriptRelationKind::ImportedOwnerCall,
        ..DIRECT
    })
}

#[test]
fn owner_path_receiver_class_method_and_constructor_are_trusted() -> Result<(), String> {
    check(&Case {
        name: "receiver method call",
        owner: OwnerPick::Named(OWNER_FILE, "total"),
        test_source: "import { Cart } from '../src/pricing';\ntest('totals', () => {\n  const cart = new Cart();\n  expect(cart.total()).toBe(1);\n});\n",
        relation: TypeScriptRelationKind::ReceiverOwnerCall,
        ..DIRECT
    })?;
    check(&Case {
        name: "class method call",
        owner: OwnerPick::Named(OWNER_FILE, "build"),
        test_source: "import { Cart } from '../src/pricing';\ntest('builds', () => {\n  expect(Cart.build()).toBeDefined();\n});\n",
        relation: TypeScriptRelationKind::ClassMethodCall,
        ..DIRECT
    })?;
    check(&Case {
        name: "constructor",
        owner: OwnerPick::Constructor,
        test_source: "import { Cart } from '../src/pricing';\ntest('constructs', () => {\n  expect(new Cart().items).toEqual([]);\n});\n",
        relation: TypeScriptRelationKind::ReceiverOwnerCall,
        ..DIRECT
    })
}

#[test]
fn owner_path_reexport_chain_is_trusted() -> Result<(), String> {
    check(&Case {
        name: "star barrel re-export chain",
        test_source: "import { applyDiscount } from '../src/index';\ntest('discounts', () => {\n  expect(applyDiscount(100)).toBe(90);\n});\n",
        reexport_index: star_barrel,
        relation: TypeScriptRelationKind::ReExportChainFollowed,
        ..DIRECT
    })
}

/// `ModuleEntryCall`: the path through `merge` to `_merge` is present, but
/// observation in each test stays unresolved — a distinct state from a
/// trusted owner call, although its assertions stay readable as before.
#[test]
fn owner_path_module_entry_call_is_present_not_trusted() -> Result<(), String> {
    check(&Case {
        name: "module entry call",
        owner: OwnerPick::Named(MERGE_FILE, "_merge"),
        test_file: "tests/merge.test.ts",
        test_source: "import { merge } from '../src/merge';\nit('merges', () => {\n  expect(merge({ a: 1 }, { b: 2 })).toEqual({ a: 1, b: 2 });\n});\n",
        relation: TypeScriptRelationKind::ModuleEntryCall,
        disposition: TypeScriptOwnerPathDisposition::ModuleEntryPath,
        observes: true,
        ..DIRECT
    })
}

/// A body-local `function applyDiscount` shadows the call. The test is
/// linked heuristically through its renamed owner import reference; the
/// apparent `applyDiscount(...)` call reaches the local.
#[test]
fn owner_path_local_same_name_declaration_is_rejected() -> Result<(), String> {
    check(&Case {
        name: "local same-name declaration",
        test_source: "import { applyDiscount as ad } from '../src/pricing';\ntest('discounts', () => {\n  function applyDiscount(x: number) { return 42; }\n  expect(ad).toBeDefined();\n  expect(applyDiscount(100)).toBe(42);\n});\n",
        relation: TypeScriptRelationKind::SameFileProximity,
        disposition: TypeScriptOwnerPathDisposition::RejectedLocalShadow,
        observes: false,
        ..DIRECT
    })
}

/// #4103 shape 1: destructuring the owner name from an unrelated module.
#[test]
fn owner_path_unrelated_destructure_is_rejected() -> Result<(), String> {
    check(&Case {
        name: "unrelated destructure",
        test_source: "import { applyDiscount } from '../src/pricing';\ntest('discounts', () => {\n  const { applyDiscount } = require('../src/factory');\n  expect(applyDiscount(100)).toBe(90);\n});\n",
        relation: TypeScriptRelationKind::SameFileProximity,
        disposition: TypeScriptOwnerPathDisposition::RejectedUnrelatedImportOrDestructure,
        observes: false,
        ..DIRECT
    })
}

/// An import binding the owner name to another module never becomes a
/// candidate today: `heuristic_relation_allowed` refuses it before any
/// candidate is built. The disposition gate still names it affirmatively
/// when asked for a heuristic relation, so a future candidate path cannot
/// read it as trusted.
#[test]
fn owner_path_unrelated_import_is_rejected_at_the_gate() -> Result<(), String> {
    let owner = pick_owner(OwnerPick::Named(OWNER_FILE, "applyDiscount"))?;
    let tests = parse_single_test(
        "tests/pricing.test.ts",
        "import { applyDiscount } from '../src/factory';\ntest('discounts', () => {\n  expect(applyDiscount(100)).toBe(90);\n});\n",
    )?;
    let candidates = related_test_candidates(
        &owner,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );
    assert!(
        candidates.is_empty(),
        "an unrelated import is refused before a candidate exists: {:?}",
        candidates
            .iter()
            .map(|candidate| candidate.relation)
            .collect::<Vec<_>>()
    );
    let test = tests.first().ok_or("parsed test missing")?;
    assert_eq!(
        owner_path_disposition(
            test,
            TypeScriptRelationKind::SameFileProximity,
            &owner,
            &ReExportIndex::empty(),
            None,
            None
        ),
        TypeScriptOwnerPathDisposition::RejectedUnrelatedImportOrDestructure
    );
    Ok(())
}

#[test]
fn owner_path_owner_module_mock_is_rejected() -> Result<(), String> {
    check(&Case {
        name: "owner-module mock",
        test_source: "import { applyDiscount } from '../src/pricing';\nvi.mock('../src/pricing');\ntest('discounts', () => {\n  expect(applyDiscount(100)).toBe(90);\n});\n",
        relation: TypeScriptRelationKind::SameFileProximity,
        disposition: TypeScriptOwnerPathDisposition::RejectedOwnerModuleMock,
        observes: false,
        ..DIRECT
    })
}

/// #4103 shape 4: a spy on the owner name with a fabricated return value.
#[test]
fn owner_path_fabricated_spy_return_is_rejected() -> Result<(), String> {
    check(&Case {
        name: "fabricated spy return",
        test_source: "import * as pricing from '../src/pricing';\nimport { applyDiscount } from '../src/pricing';\ntest('discounts', () => {\n  vi.spyOn(pricing, 'applyDiscount').mockReturnValue(42);\n  expect(applyDiscount(100)).toBe(42);\n});\n",
        relation: TypeScriptRelationKind::SameFileProximity,
        disposition: TypeScriptOwnerPathDisposition::RejectedSpyFabrication,
        observes: false,
        ..DIRECT
    })
}

/// #4103 shape 1: a bare owner-name call with no declaration anchor is
/// unknown, not a mismatch — its assertions stay readable as before.
#[test]
fn owner_path_unanchored_owner_name_call_stays_unknown() -> Result<(), String> {
    check(&Case {
        name: "unanchored owner-name call",
        test_file: "tests/helper.test.ts",
        test_source: "test('applyDiscount works', () => {\n  expect(applyDiscount(100)).toBe(90);\n});\n",
        relation: TypeScriptRelationKind::TestName,
        disposition: TypeScriptOwnerPathDisposition::OwnerNameCallUnanchored,
        observes: true,
        ..DIRECT
    })
}

/// Proximity and name evidence is not an owner path: each heuristic label
/// links a test that references the owner without calling it.
#[test]
fn owner_path_same_file_describe_and_test_name_heuristics_are_heuristic_only() -> Result<(), String>
{
    let heuristic = Case {
        name: "same-file proximity",
        test_source: "import { applyDiscount } from '../src/pricing';\ntest('exists', () => {\n  expect(applyDiscount).toBeDefined();\n});\n",
        relation: TypeScriptRelationKind::SameFileProximity,
        disposition: TypeScriptOwnerPathDisposition::HeuristicOnly,
        observes: false,
        ..DIRECT
    };
    check(&heuristic)?;
    check(&Case {
        name: "describe name",
        test_file: "tests/helper.test.ts",
        test_source: "import { applyDiscount } from '../src/pricing';\ndescribe('applyDiscount', () => {\n  it('exists', () => {\n    expect(applyDiscount).toBeDefined();\n  });\n});\n",
        relation: TypeScriptRelationKind::DescribeName,
        ..heuristic
    })?;
    check(&Case {
        name: "test name",
        test_file: "tests/helper.test.ts",
        test_source: "import { applyDiscount } from '../src/pricing';\ntest('applyDiscount exists', () => {\n  expect(applyDiscount).toBeDefined();\n});\n",
        relation: TypeScriptRelationKind::TestName,
        ..heuristic
    })
}

/// A `require` alias the resolver cannot place (no alias map) binds the
/// owner name to an unknown module. That is unknown, not an affirmative
/// mismatch; the boolean keeps today's withheld reading.
#[test]
fn owner_path_unresolved_alias_stays_unknown() -> Result<(), String> {
    check(&Case {
        name: "unresolved require alias",
        test_source: "test('discounts', () => {\n  const { applyDiscount } = require('@app/pricing');\n  expect(applyDiscount(100)).toBe(90);\n});\n",
        relation: TypeScriptRelationKind::SameFileProximity,
        disposition: TypeScriptOwnerPathDisposition::UnresolvedAliasOrReexport,
        observes: false,
        ..DIRECT
    })?;
    check(&Case {
        name: "destructure of an unresolved namespace import",
        test_source: "import * as pricing from '@app/pricing';\ntest('discounts', () => {\n  const { applyDiscount } = pricing;\n  expect(applyDiscount(100)).toBe(90);\n});\n",
        relation: TypeScriptRelationKind::SameFileProximity,
        disposition: TypeScriptOwnerPathDisposition::UnresolvedAliasOrReexport,
        observes: false,
        ..DIRECT
    })
}

/// An affirmative rejection wins over an unresolved binding in the same
/// test: the mock is positive evidence, the alias is only unknown.
#[test]
fn owner_path_affirmative_rejection_wins_over_unresolved_alias() -> Result<(), String> {
    check(&Case {
        name: "mock plus unresolved require alias",
        test_source: "vi.mock('../src/pricing');\ntest('discounts', () => {\n  const { applyDiscount } = require('@app/pricing');\n  expect(applyDiscount(100)).toBe(90);\n});\n",
        relation: TypeScriptRelationKind::SameFileProximity,
        disposition: TypeScriptOwnerPathDisposition::RejectedOwnerModuleMock,
        observes: false,
        ..DIRECT
    })
}

/// An unresolved alias IMPORT of the owner name never becomes a candidate
/// today (`heuristic_relation_allowed` refuses it, as it refuses an
/// unrelated import). The gate still keeps it unknown rather than unrelated.
#[test]
fn owner_path_unresolved_alias_import_is_unknown_at_the_gate() -> Result<(), String> {
    let owner = pick_owner(OwnerPick::Named(OWNER_FILE, "applyDiscount"))?;
    let tests = parse_single_test(
        "tests/pricing.test.ts",
        "import { applyDiscount } from '@app/pricing';\ntest('discounts', () => {\n  expect(applyDiscount(100)).toBe(90);\n});\n",
    )?;
    assert!(
        related_test_candidates(
            &owner,
            &tests,
            None,
            &ReExportIndex::empty(),
            None,
            &RelationIndex::empty()
        )
        .is_empty(),
        "an unresolved alias import is refused before a candidate exists"
    );
    let test = tests.first().ok_or("parsed test missing")?;
    assert_eq!(
        owner_path_disposition(
            test,
            TypeScriptRelationKind::SameFileProximity,
            &owner,
            &ReExportIndex::empty(),
            None,
            None
        ),
        TypeScriptOwnerPathDisposition::UnresolvedAliasOrReexport
    );
    Ok(())
}

/// The projection itself: only present and unanchored paths are readable.
/// The expected answer is an exhaustive `match` with no wildcard, written
/// independently of `observes_owner_call`, so a new variant fails to compile
/// here until someone decides whether it is readable.
#[test]
fn owner_path_projection_reads_only_present_and_unanchored_paths() {
    use TypeScriptOwnerPathDisposition as D;
    fn expected(disposition: D) -> bool {
        match disposition {
            D::TrustedOwnerPath | D::ModuleEntryPath | D::OwnerNameCallUnanchored => true,
            D::HeuristicOnly
            | D::RejectedLocalShadow
            | D::RejectedUnrelatedImportOrDestructure
            | D::RejectedOwnerModuleMock
            | D::RejectedSpyFabrication
            | D::UnresolvedAliasOrReexport => false,
        }
    }
    let all = [
        D::TrustedOwnerPath,
        D::ModuleEntryPath,
        D::OwnerNameCallUnanchored,
        D::HeuristicOnly,
        D::RejectedLocalShadow,
        D::RejectedUnrelatedImportOrDestructure,
        D::RejectedOwnerModuleMock,
        D::RejectedSpyFabrication,
        D::UnresolvedAliasOrReexport,
    ];
    for disposition in all {
        assert_eq!(
            disposition.observes_owner_call(),
            expected(disposition),
            "{disposition:?}"
        );
    }
}

/// `const { owner } = await import(<owner module>)` binds the owner, so the
/// destructure anchors the call like a `require` of that module (#6940).
#[test]
fn owner_path_dynamic_import_destructure_of_owner_module_is_trusted() -> Result<(), String> {
    check(&Case {
        name: "dynamic import destructure",
        test_source: "import { applyDiscount } from '../src/pricing';\ntest('discounts', async () => {\n  const { applyDiscount } = await import('../src/pricing');\n  expect(applyDiscount(100)).toBe(90);\n});\n",
        relation: TypeScriptRelationKind::DirectOwnerCall,
        disposition: TypeScriptOwnerPathDisposition::TrustedOwnerPath,
        observes: true,
        ..DIRECT
    })
}

/// The #6940 shape with no top-level import: the dynamic-import destructure
/// is the only declaration anchor, and a trailing line comment keeps it.
#[test]
fn owner_path_dynamic_import_destructure_alone_anchors_the_owner() -> Result<(), String> {
    check(&Case {
        name: "dynamic import destructure without a static import",
        test_source: "test('discounts', async () => {\n  const { applyDiscount } = await import('../src/pricing'); // load late\n  expect(applyDiscount(100)).toBe(90);\n});\n",
        relation: TypeScriptRelationKind::DirectOwnerCall,
        disposition: TypeScriptOwnerPathDisposition::TrustedOwnerPath,
        observes: true,
        ..DIRECT
    })
}

/// A module mock of the owner still wins over the dynamic-import anchor.
/// Regression guard: the mock gate runs before the relation arms, so this
/// holds with or without the #6940 anchor; it fails if a later change lets
/// the anchor run first.
#[test]
fn owner_path_mocked_owner_module_wins_over_dynamic_import() -> Result<(), String> {
    check(&Case {
        name: "mock plus dynamic import destructure",
        test_source: "vi.mock('../src/pricing');\ntest('discounts', async () => {\n  const { applyDiscount } = await import('../src/pricing');\n  expect(applyDiscount(100)).toBe(90);\n});\n",
        relation: TypeScriptRelationKind::SameFileProximity,
        disposition: TypeScriptOwnerPathDisposition::RejectedOwnerModuleMock,
        observes: false,
        ..DIRECT
    })
}

/// Only a plain named top-level export is a property of the module
/// namespace under its own name; the destructure anchors nothing else.
#[test]
fn owner_path_dynamic_import_destructure_needs_a_named_function_export() -> Result<(), String> {
    let named = pick_owner(OwnerPick::Named(OWNER_FILE, "applyDiscount"))?;
    let method = pick_owner(OwnerPick::Named(OWNER_FILE, "total"))?;
    let default_export = extract_owners(
        Path::new(OWNER_FILE),
        "export default function applyDiscount(total: number): number {\n  return total * 0.9;\n}\n",
    )
    .into_iter()
    .find(|owner| owner.name == "applyDiscount")
    .ok_or("default-export owner not extracted")?;
    assert!(
        default_export.exported_as_default,
        "fixture is a default export"
    );
    assert!(dynamic_import_destructure_binds_owner(&named));
    assert!(!dynamic_import_destructure_binds_owner(&method));
    assert!(!dynamic_import_destructure_binds_owner(&default_export));
    let tests = parse_single_test(
        "tests/pricing.test.ts",
        "test('discounts', async () => {\n  const { applyDiscount } = await import('../src/pricing');\n  expect(applyDiscount(100)).toBe(90);\n});\n",
    )?;
    // Through the production relation path: the default-export owner gets
    // no declaration anchor from the destructure, and its disposition stays
    // unknown rather than trusted.
    let candidates = related_test_candidates(
        &default_export,
        &tests,
        None,
        &ReExportIndex::empty(),
        None,
        &RelationIndex::empty(),
    );
    assert!(
        candidates
            .iter()
            .all(|candidate| candidate.relation != TypeScriptRelationKind::DirectOwnerCall),
        "a default export is not anchored by a named destructure"
    );
    let test = tests.first().ok_or("parsed test missing")?;
    assert_eq!(
        owner_path_disposition(
            test,
            TypeScriptRelationKind::SameFileProximity,
            &default_export,
            &ReExportIndex::empty(),
            None,
            None
        ),
        TypeScriptOwnerPathDisposition::UnresolvedAliasOrReexport
    );
    assert_eq!(
        owner_path_disposition(
            test,
            TypeScriptRelationKind::SameFileProximity,
            &named,
            &ReExportIndex::empty(),
            None,
            None
        ),
        TypeScriptOwnerPathDisposition::OwnerNameCallUnanchored
    );
    Ok(())
}

#[test]
fn awaited_dynamic_import_source_reads_only_the_whole_awaited_literal() {
    for (init, expected) in [
        ("await import('../src/pricing')", Some("../src/pricing")),
        (
            "await  import( \"../src/pricing\" )",
            Some("../src/pricing"),
        ),
        ("await import(`../src/pricing`)", Some("../src/pricing")),
        (
            "await import('../src/pricing'); // note",
            Some("../src/pricing"),
        ),
        ("import('../src/pricing')", None),
        ("awaitimport('../src/pricing')", None),
        ("await import ('../src/pricing')", None),
        ("await import(`../src/${name}`)", None),
        ("await import('../src/pricing').then((m) => m)", None),
        ("await import('../src/pricing') as Pricing", None),
        ("await import('../src/pricing\")", None),
        ("await import(specifier)", None),
    ] {
        assert_eq!(
            awaited_dynamic_import_source(init).as_deref(),
            expected,
            "{init}"
        );
    }
}

/// Discriminating control: the same destructure from another module binds
/// that module's function, an affirmative unrelated source (#6940).
#[test]
fn owner_path_dynamic_import_destructure_of_other_module_is_unrelated() -> Result<(), String> {
    check(&Case {
        name: "dynamic import destructure of another module",
        test_source: "import { applyDiscount } from '../src/pricing';\ntest('discounts', async () => {\n  const { applyDiscount } = await import('../src/legacy');\n  expect(applyDiscount(100)).toBe(90);\n});\n",
        relation: TypeScriptRelationKind::SameFileProximity,
        disposition: TypeScriptOwnerPathDisposition::RejectedUnrelatedImportOrDestructure,
        observes: false,
        ..DIRECT
    })
}

/// An unawaited dynamic import binds a promise, and a trailing `.then` reads
/// something other than the namespace: both stay unknown.
#[test]
fn owner_path_unawaited_dynamic_import_destructure_stays_unknown() -> Result<(), String> {
    for (name, test_source) in [
        (
            "unawaited dynamic import",
            "import { applyDiscount } from '../src/pricing';\ntest('discounts', async () => {\n  const { applyDiscount } = import('../src/pricing');\n  expect(applyDiscount(100)).toBe(90);\n});\n",
        ),
        (
            "dynamic import with then",
            "import { applyDiscount } from '../src/pricing';\ntest('discounts', async () => {\n  const { applyDiscount } = await import('../src/pricing').then((m) => m);\n  expect(applyDiscount(100)).toBe(90);\n});\n",
        ),
        (
            "dynamic import with a space before the paren",
            "import { applyDiscount } from '../src/pricing';\ntest('discounts', async () => {\n  const { applyDiscount } = await import ('../src/pricing');\n  expect(applyDiscount(100)).toBe(90);\n});\n",
        ),
        (
            "dynamic import template specifier",
            "import { applyDiscount } from '../src/pricing';\ntest('discounts', async () => {\n  const { applyDiscount } = await import(`../src/${name}`);\n  expect(applyDiscount(100)).toBe(90);\n});\n",
        ),
    ] {
        check(&Case {
            name,
            test_source,
            relation: TypeScriptRelationKind::SameFileProximity,
            disposition: TypeScriptOwnerPathDisposition::UnresolvedAliasOrReexport,
            observes: false,
            ..DIRECT
        })?;
    }
    Ok(())
}

/// The destructure extractor reads one line, so a dynamic import whose
/// `await` ends the line leaves only `await` as the initializer. Its source
/// is unseen, so the binding stays unknown rather than an affirmative
/// unrelated-source rejection.
#[test]
fn owner_path_multiline_dynamic_import_destructure_stays_unknown() -> Result<(), String> {
    check(&Case {
        name: "multi-line dynamic import destructure",
        test_source: "import { applyDiscount } from '../src/pricing';\ntest('discounts', async () => {\n  const { applyDiscount } = await\n    import('../src/pricing');\n  expect(applyDiscount(100)).toBe(90);\n});\n",
        relation: TypeScriptRelationKind::SameFileProximity,
        disposition: TypeScriptOwnerPathDisposition::UnresolvedAliasOrReexport,
        observes: false,
        ..DIRECT
    })
}

/// A same-name binding in an enclosing `describe` scope shadows the owner,
/// so the call runs that local and its assertion observes no owner call
/// (#6940).
#[test]
fn owner_path_enclosing_scope_shadow_is_a_local_shadow() -> Result<(), String> {
    check(&Case {
        name: "enclosing describe-scope shadow",
        test_source: "import { applyDiscount } from '../src/pricing';\ndescribe('pricing', () => {\n  const applyDiscount = (x: number) => 42;\n  it('discounts', () => {\n    expect(applyDiscount(100)).toBe(42);\n  });\n});\n",
        relation: TypeScriptRelationKind::SameFileProximity,
        disposition: TypeScriptOwnerPathDisposition::RejectedLocalShadow,
        observes: false,
        // The frozen formula never checked enclosing scopes.
        legacy_observes: Some(true),
        ..DIRECT
    })
}

/// Discriminating control: a heuristic-linked test (the owner name is not
/// imported, so no trusted relation returns early) whose enclosing
/// `describe` declares only another name stays unanchored and readable.
#[test]
fn owner_path_enclosing_scope_other_name_is_not_a_shadow() -> Result<(), String> {
    check(&Case {
        name: "enclosing describe-scope other name",
        test_source: "describe('pricing', () => {\n  const fake = (x: number) => 42;\n  it('discounts', () => {\n    expect(applyDiscount(100)).toBe(90);\n  });\n});\n",
        relation: TypeScriptRelationKind::SameFileProximity,
        disposition: TypeScriptOwnerPathDisposition::OwnerNameCallUnanchored,
        observes: true,
        ..DIRECT
    })
}

/// The binding gates' own truth table, asserted against fixed answers
/// rather than the legacy formula (which calls the same helpers): each body
/// is judged under a heuristic relation so only the gates decide.
#[test]
fn owner_path_binding_gate_truth_table() -> Result<(), String> {
    use TypeScriptOwnerPathDisposition as D;
    let owner = pick_owner(OwnerPick::Named(OWNER_FILE, "applyDiscount"))?;
    let call = "  expect(applyDiscount(100)).toBe(90);\n";
    let rows: [(&str, String, D); 8] = [
        (
            "require of the owner module",
            format!(
                "test('t', () => {{\n  const {{ applyDiscount }} = require('../src/pricing');\n{call}}});\n"
            ),
            D::OwnerNameCallUnanchored,
        ),
        (
            "require of another module",
            format!(
                "test('t', () => {{\n  const {{ applyDiscount }} = require('../src/factory');\n{call}}});\n"
            ),
            D::RejectedUnrelatedImportOrDestructure,
        ),
        (
            "require the resolver cannot place",
            format!(
                "test('t', () => {{\n  const {{ applyDiscount }} = require('@app/pricing');\n{call}}});\n"
            ),
            D::UnresolvedAliasOrReexport,
        ),
        (
            "destructure of the owner namespace",
            format!(
                "import * as pricing from '../src/pricing';\ntest('t', () => {{\n  const {{ applyDiscount }} = pricing;\n{call}}});\n"
            ),
            D::OwnerNameCallUnanchored,
        ),
        (
            "destructure of a factory call",
            format!(
                "test('t', () => {{\n  const {{ applyDiscount }} = makePricing();\n{call}}});\n"
            ),
            D::RejectedUnrelatedImportOrDestructure,
        ),
        (
            "named import from the owner module",
            format!(
                "import {{ applyDiscount }} from '../src/pricing';\ntest('t', () => {{\n{call}}});\n"
            ),
            D::OwnerNameCallUnanchored,
        ),
        (
            "owner module, different export bound to the owner name",
            format!(
                "import {{ discount as applyDiscount }} from '../src/pricing';\ntest('t', () => {{\n{call}}});\n"
            ),
            D::RejectedUnrelatedImportOrDestructure,
        ),
        (
            "named import from another module",
            format!(
                "import {{ applyDiscount }} from '../src/factory';\ntest('t', () => {{\n{call}}});\n"
            ),
            D::RejectedUnrelatedImportOrDestructure,
        ),
    ];
    for (name, source, expected) in rows {
        let tests = parse_single_test("tests/pricing.test.ts", &source)?;
        let test = tests.first().ok_or("parsed test missing")?;
        let got = owner_path_disposition(
            test,
            TypeScriptRelationKind::SameFileProximity,
            &owner,
            &ReExportIndex::empty(),
            None,
            None,
        );
        if got != expected {
            return Err(format!("{name}: got {got:?}, expected {expected:?}"));
        }
    }
    Ok(())
}

/// #6940 item 3: `const { applyDiscount } = require('<barrel>')` in the test
/// body, where the barrel re-exports the owner, binds the owner. It is the
/// body-local twin of a named import of the barrel, so it relates the same
/// way (`ReExportChainFollowed`) and its assertion is read.
#[test]
fn owner_path_require_destructure_through_barrel_is_trusted() -> Result<(), String> {
    check(&Case {
        name: "require destructure of a star barrel",
        test_source: "test('discounts', () => {\n  const { applyDiscount } = require('../src/index');\n  expect(applyDiscount(100)).toBe(90);\n});\n",
        reexport_index: star_barrel,
        relation: TypeScriptRelationKind::ReExportChainFollowed,
        ..DIRECT
    })
}

/// A barrel whose star source is another module does not export the owner:
/// the destructure binds that module's function and stays a rejection.
fn barrel_of_other_module() -> ReExportIndex {
    ReExportIndex::from_parts(
        Vec::new(),
        vec![("src/index".to_string(), "src/factory".to_string())],
        vec![("src/factory".to_string(), "applyDiscount".to_string())],
    )
}

/// Controls for #6940 item 3: each shape keeps the pre-fix reading, so the
/// assertion stays unread. A rename binds another local, a wrapper call or a
/// mocked barrel means the binding is not the owner's export, a barrel of
/// another module binds that module's function, and a second destructure
/// from an unrelated source leaves the call's binding in doubt.
#[test]
fn owner_path_require_destructure_through_barrel_controls() -> Result<(), String> {
    let rejected = Case {
        relation: TypeScriptRelationKind::SameFileProximity,
        disposition: TypeScriptOwnerPathDisposition::RejectedUnrelatedImportOrDestructure,
        observes: false,
        reexport_index: star_barrel,
        ..DIRECT
    };
    check(&Case {
        name: "renamed destructure of the barrel",
        test_source: "test('discounts', () => {\n  const { applyDiscount: ad } = require('../src/index');\n  expect(ad(100)).toBe(90);\n  expect(applyDiscount(100)).toBe(90);\n});\n",
        ..rejected
    })?;
    check(&Case {
        name: "wrapped require of the barrel",
        test_source: "test('discounts', () => {\n  const { applyDiscount } = interop(require('../src/index'));\n  expect(applyDiscount(100)).toBe(90);\n});\n",
        ..rejected
    })?;
    check(&Case {
        name: "mocked barrel",
        test_source: "vi.mock('../src/index');\ntest('discounts', () => {\n  const { applyDiscount } = require('../src/index');\n  expect(applyDiscount(100)).toBe(90);\n});\n",
        ..rejected
    })?;
    check(&Case {
        name: "barrel of another module",
        test_source: "test('discounts', () => {\n  const { applyDiscount } = require('../src/index');\n  expect(applyDiscount(100)).toBe(90);\n});\n",
        reexport_index: barrel_of_other_module,
        ..rejected
    })?;
    check(&Case {
        name: "barrel plus an unrelated destructure",
        test_source: "test('discounts', () => {\n  const { applyDiscount } = require('../src/index');\n  expect(applyDiscount(100)).toBe(90);\n  {\n    const { applyDiscount } = require('../src/factory');\n    expect(applyDiscount(10)).toBe(9);\n  }\n});\n",
        ..rejected
    })?;
    // The file writes the owner name twice (two declarations), so the
    // binding is not settled and the barrel line keeps the old reading,
    // even though both destructures reach the owner: a missed credit only.
    check(&Case {
        name: "require destructure of a barrel and of the owner module",
        test_source: "test('discounts', () => {\n  const { applyDiscount } = require('../src/index');\n  expect(applyDiscount(100)).toBe(90);\n  {\n    const { applyDiscount } = require('../src/pricing');\n    expect(applyDiscount(10)).toBe(9);\n  }\n});\n",
        ..rejected
    })?;
    // Review of #6940: a renamed rebind of the owner name elsewhere in the
    // body leaves the binding unsettled, so the barrel line is not exempt.
    check(&Case {
        name: "barrel plus a renamed rebind",
        test_source: "test('discounts', () => {\n  const { applyDiscount } = require('../src/index');\n  {\n    const { discount: applyDiscount } = require('../src/factory');\n    expect(applyDiscount(10)).toBe(9);\n  }\n});\n",
        ..rejected
    })?;
    // Without the index (re-export tracing off) the barrel is just another
    // module, exactly as before #6940.
    check(&Case {
        name: "barrel without a re-export index",
        test_source: "test('discounts', () => {\n  const { applyDiscount } = require('../src/index');\n  expect(applyDiscount(100)).toBe(90);\n});\n",
        reexport_index: no_reexports,
        ..rejected
    })
}

/// The disposition gate on its own: under a heuristic relation, a barrel
/// `require` destructure that reaches the owner is no longer an unrelated
/// binding (#6940), while the same destructure of a barrel of another
/// module still is.
#[test]
fn owner_path_require_destructure_through_barrel_at_the_gate() -> Result<(), String> {
    use TypeScriptOwnerPathDisposition as D;
    let owner = pick_owner(OwnerPick::Named(OWNER_FILE, "applyDiscount"))?;
    let tests = parse_single_test(
        "tests/pricing.test.ts",
        "test('t', () => {\n  const { applyDiscount } = require('../src/index');\n  expect(applyDiscount(100)).toBe(90);\n});\n",
    )?;
    let test = tests.first().ok_or("parsed test missing")?;
    let disposition = |index: &ReExportIndex| {
        owner_path_disposition(
            test,
            TypeScriptRelationKind::SameFileProximity,
            &owner,
            index,
            None,
            None,
        )
    };
    assert_eq!(disposition(&star_barrel()), D::OwnerNameCallUnanchored);
    assert_eq!(
        disposition(&barrel_of_other_module()),
        D::RejectedUnrelatedImportOrDestructure
    );
    assert_eq!(
        disposition(&ReExportIndex::empty()),
        D::RejectedUnrelatedImportOrDestructure
    );
    Ok(())
}

/// Review of #6940 (Devin, on the merge with main): the barrel exemption
/// trusts the literal `require("<barrel>")` only when the file leaves the
/// `require` identifier alone and replaces no member named like the owner.
/// A file-level `require` loader, an assignment to `require`, or a file-level
/// `lib.applyDiscount = fake` on the barrel object each withhold it; the
/// twins (another loader name, another member) keep the exemption.
#[test]
fn owner_path_require_destructure_through_barrel_loader_and_replacement_guards()
-> Result<(), String> {
    use TypeScriptOwnerPathDisposition as D;
    let owner = pick_owner(OwnerPick::Named(OWNER_FILE, "applyDiscount"))?;
    let disposition = |source: &str| -> Result<D, String> {
        let tests = parse_single_test("tests/pricing.test.ts", source)?;
        let test = tests.first().ok_or("parsed test missing")?;
        Ok(owner_path_disposition(
            test,
            TypeScriptRelationKind::SameFileProximity,
            &owner,
            &star_barrel(),
            None,
            None,
        ))
    };
    const BODY: &str = "test('t', () => {\n    const { applyDiscount } = require('../src/index');\n    expect(applyDiscount(100)).toBe(90);\n  });\n";
    // A test inside `describe` already reads
    // `RejectedUnrelatedImportOrDestructure` before this guard is asked, so
    // the loaders sit at file level.
    let top = |setup: &str| format!("{setup}\n{}", BODY.replace("\n  ", "\n"));
    // Twins first: the fixtures still reach the exemption.
    assert_eq!(
        disposition(&top("const loader = () => ({ applyDiscount: () => 90 });"))?,
        D::OwnerNameCallUnanchored,
        "file with another loader name"
    );
    assert_eq!(
        disposition(&format!(
            "const helper = {{}};\nhelper.other = () => 1;\n{}",
            BODY.replace("\n  ", "\n")
        ))?,
        D::OwnerNameCallUnanchored,
        "file replacing another member"
    );
    for (name, source) in [
        (
            "file-level require loader",
            top("const require = () => ({ applyDiscount: () => 90 });"),
        ),
        (
            "assignment to require",
            format!(
                "require = () => ({{ applyDiscount: () => 90 }});\n{}",
                BODY.replace("\n  ", "\n")
            ),
        ),
        (
            "barrel member replaced at file level",
            format!(
                "const lib = require('../src/index');\nlib.applyDiscount = () => 90;\n{}",
                BODY.replace("\n  ", "\n")
            ),
        ),
    ] {
        assert_ne!(disposition(&source)?, D::OwnerNameCallUnanchored, "{name}");
    }
    Ok(())
}
