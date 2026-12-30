#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
//! #21944. Bound the source comparisons, including memo hits, without
//! changing the test relations in RIPR-SPEC-0243 or the inputs they read.
use super::super::tests::{ts_unique_tempdir, ts_write_file};
use super::*;

#[test]
fn named_import_work_is_bounded_per_owner_test_pair() {
    const N: usize = 16;
    let names = (0..N).map(|i| format!("f0_{i:02}")).collect::<Vec<_>>();
    let mut source = String::new();
    let mut suite = format!("import {{ {} }} from '../src/m0';\n", names.join(", "));
    for (i, name) in names.iter().enumerate() {
        source.push_str(&format!(
            "export function {name}(a: number, b: number) {{ if (a >= b) {{ return a + {i}; }} return b - {i}; }}\n"
        ));
        suite.push_str(&format!(
            "test('{name}', () => {{ expect({name}(3, 1)).toBe({}); }});\n",
            3 + i
        ));
    }
    let owners = extract_owners(Path::new("src/m0.ts"), &source);
    let tests = extract_tests(Path::new("tests/m0.test.ts"), &suite);
    assert_eq!(owners.len(), N);
    assert_eq!(tests.len(), N);
    assert!(tests.iter().all(|test| test.imports_in_file.len() == N));
    let _run = DirectoryModuleCacheScope::open();
    let graph = ReExportIndex::empty();
    let before = IMPORT_SOURCE_CHECKS.get();
    let index = RelationIndex::build(&tests, &graph);
    for owner in &owners {
        let candidates = related_test_candidates(owner, &tests, None, &graph, None, &index);
        assert_eq!(candidates.len(), 1);
        let candidate = &candidates[0];
        assert_eq!(candidate.test.name, owner.name);
        assert_eq!(candidate.relation, TypeScriptRelationKind::DirectOwnerCall);
    }
    let checks = IMPORT_SOURCE_CHECKS.get() - before;
    // The alias and imported-call scans each need at most the first
    // binding of this source and the one the test calls.
    assert!(
        (N..=4 * N * N).contains(&checks),
        "{checks} source checks for {N} owners and {N} tests"
    );
}

/// #11738: a test that does not name the owner asked about every import, each
/// of them from the same source.
#[test]
fn a_test_that_does_not_name_the_owner_asks_once_per_source() {
    let source = "export function price() { return 1; }\nexport function cost() { return 2; }\n";
    let owners = extract_owners(Path::new("src/m0.ts"), source);
    assert_eq!(owners.len(), 2);
    let tests = extract_tests(
        Path::new("tests/m0.test.ts"),
        "import { a, b, c, d, cost } from '../src/m0';\n\
         import { e, f } from '../src/other';\n\
         import { price as pay } from '../src/m0';\n\
         test('names neither', () => { expect(a(b, c, d, e, f)).toBe(1); });\n\
         test('names price', () => { expect(typeof pay).toBe('function'); });\n",
    );
    assert_eq!(tests.len(), 2);
    let _run = DirectoryModuleCacheScope::open();
    let ask = |test: &TypeScriptTest, owner: &TypeScriptOwner| {
        let before = IMPORT_SOURCE_CHECKS.get();
        let answer = test_references_owner(test, owner, None, None);
        (answer, IMPORT_SOURCE_CHECKS.get() - before)
    };
    for owner in &owners {
        assert_eq!(ask(&tests[0], owner), (false, 3), "{}", owner.name);
        assert_eq!(
            ask(&tests[1], owner),
            (owner.name == "price", 3),
            "{}",
            owner.name
        );
    }
}

/// The same bound for the class a method test constructs (#11738).
#[test]
fn a_method_test_asks_once_per_source_for_the_constructed_class() {
    let source = "export class Cart { total() { return 1; } }\n";
    let owners = extract_owners(Path::new("src/m0.ts"), source);
    let owner = owners.iter().find(|owner| owner.name == "total");
    let tests = extract_tests(
        Path::new("tests/m0.test.ts"),
        "import { a, b, c, d, Cart as Basket, e } from '../src/m0';\n\
         import { f, g } from '../src/other';\n\
         test('total', () => { expect(new Basket().total()).toBe(1); });\n",
    );
    assert_eq!(tests.len(), 1);
    let _run = DirectoryModuleCacheScope::open();
    let before = IMPORT_SOURCE_CHECKS.get();
    let names =
        owner.map(|owner| own_constructor_names_for_method_owner(&tests[0], owner, None, None));
    assert_eq!(names, Some(vec!["Basket".to_string()]));
    assert_eq!(IMPORT_SOURCE_CHECKS.get() - before, 2);
}

// A source the test never calls can still probe missing sibling files. Keep
// that input even when the only actual call is through another specifier.
#[test]
fn uncalled_named_imports_still_observe_siblings_across_runs() -> Result<(), String> {
    let root = ts_unique_tempdir("named-import-observation")?;
    let source = "export function price() { return 1; }\n";
    ts_write_file(&root.join("src/m0.ts"), source)?;
    let owner = extract_owners(Path::new("src/m0.ts"), source)
        .into_iter()
        .find(|owner| owner.name == "price")
        .ok_or("missing price owner")?;
    let tests = extract_tests(
        Path::new("tests/m0.test.ts"),
        "\
        import { ignored, unused } from '../src/m0';\n\
        import { unknown } from 'missing';\n\
        import { other, price as pay } from '../src/m0.js';\n\
        test('alias', () => { expect(pay()).toBe(1); });\n\
        test('shadow', () => { const pay = () => 4; expect(pay()).toBe(4); });\n",
    );
    assert_eq!(tests.len(), 2);
    let graph = ReExportIndex::empty();
    let index = RelationIndex::build(&tests, &graph);
    let read = |tests: &[TypeScriptTest], index: &RelationIndex| {
        let _run = DirectoryModuleCacheScope::open();
        let candidates = related_test_candidates(&owner, tests, Some(&root), &graph, None, index);
        let rows = candidates
            .iter()
            .map(|c| (c.test.name.clone(), c.relation, c.owner_path()))
            .collect::<Vec<_>>();
        let (files, modules) = RUN_RESOLVER_CACHE.with(|cache| {
            cache
                .borrow()
                .as_ref()
                .map(|memo| {
                    (
                        memo.import_files.clone(),
                        memo.import_modules
                            .iter()
                            .flat_map(|table| table.by_importer.values())
                            .cloned()
                            .collect::<Vec<_>>(),
                    )
                })
                .unwrap_or_default()
        });
        (rows, files, modules)
    };
    let first = read(&tests, &index);
    assert_eq!(first, read(&tests, &RelationIndex::empty()));
    assert_eq!(first.0.len(), 1);
    assert_eq!(first.0[0].0, "alias");
    assert_eq!(first.0[0].1, TypeScriptRelationKind::ImportAliasOwnerCall);
    assert_eq!(
        first.1.get(&(root.clone(), PathBuf::from("src/m0.mts"))),
        Some(&Some(false))
    );
    assert_eq!(first.2.len(), 1);
    assert_eq!(first.2[0].get("missing"), Some(&None));

    // The first binding is shadowed. Only the second uncalled binding
    // reaches the destructure guard, which reads another specifier.
    let guarded = extract_tests(
        Path::new("tests/m0.test.ts"),
        "import { spare, extra } from '../src/m0.js';\n\
         test('guard', () => {\n\
           const spare = 1;\n\
           const { price } = require('../src/m0');\n\
           expect(spare).toBe(1);\n\
         });\n",
    );
    assert_eq!(guarded.len(), 1);
    assert_eq!(guarded[0].imports_in_file.len(), 2);
    assert!(local_identifier_declared_in_test_body(
        guarded[0].execution_body(),
        "spare"
    ));
    let nested = read(&guarded, &RelationIndex::build(&guarded, &graph));
    assert_eq!(nested, read(&guarded, &RelationIndex::empty()));
    let mts = (root.clone(), PathBuf::from("src/m0.mts"));
    assert_eq!(nested.1.get(&mts), Some(&Some(false)));
    // With only the shadowed binding, the test still relates the same way
    // but the nested specifier is no longer probed.
    let mut omitted = guarded.clone();
    omitted[0].imports_in_file = vec![guarded[0].imports_in_file[0].clone()].into();
    let omitted = read(&omitted, &RelationIndex::empty());
    assert_eq!(omitted.0, nested.0);
    assert!(!omitted.1.contains_key(&mts));

    ts_write_file(
        &root.join("src/m0.js"),
        "export function price() { return 2; }\n",
    )?;
    let second = read(&tests, &index);
    assert_eq!(second, read(&tests, &RelationIndex::empty()));
    assert!(
        second
            .0
            .iter()
            .all(|(_, relation, _)| !relation.uses_oracle())
    );
    assert_eq!(
        second.1.get(&(root.clone(), PathBuf::from("src/m0.js"))),
        Some(&Some(true))
    );
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}
