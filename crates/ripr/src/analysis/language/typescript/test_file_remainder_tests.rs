#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
//! A test file is blanked once per analysis run, not once per test (#20787), and the
//! remembered remainder answers as a fresh reading does.

use super::classifier::{
    TEST_FILES_BLANKED, test_file_names_owner_only_beside_inert_constants,
    test_file_names_owner_only_in_test_bodies,
};
use super::related_tests::DirectoryModuleCacheScope;
use super::*;

const OWNER: &str =
    "export function f0(x: number): number {\n    if (x >= 3) { return x; }\n    return 0;\n}\n";
const DIFF: &str = "--- a/src/m.ts\n+++ b/src/m.ts\n@@ -2 +2 @@\n-    if (x > 3) { return x; }\n+    if (x >= 3) { return x; }\n";

/// `count` one-line tests of `f0`, none passing the boundary input 3, after
/// `head`.
fn test_file(head: &str, count: usize) -> String {
    let mut source = format!("import {{ f0 }} from \"../src/m\";\n{head}");
    for index in 0..count {
        let input = index + 10;
        source.push_str(&format!(
            "test(\"t{index}\", () => {{ expect(f0({input})).toBe({input}); }});\n"
        ));
    }
    source
}

fn blanked_during<T>(run: impl FnOnce() -> T) -> (usize, T) {
    let before = TEST_FILES_BLANKED.with(std::cell::Cell::get);
    let result = run();
    (
        TEST_FILES_BLANKED.with(std::cell::Cell::get) - before,
        result,
    )
}

fn analyzed(count: usize) -> Result<(usize, Vec<ExposureClass>), String> {
    let root = super::tests::ts_unique_tempdir("test-file-remainder")?;
    let write =
        |path: &str, contents: &str| super::tests::ts_write_file(&root.join(path), contents);
    write(
        "package.json",
        r#"{"name":"p","devDependencies":{"jest":"1"}}"#,
    )?;
    write("src/m.ts", OWNER)?;
    write("tests/m.test.ts", &test_file("", count))?;
    let options = AnalysisOptions {
        root: root.clone(),
        base: None,
        diff_file: None,
        mode: crate::analysis::AnalysisMode::Draft,
        include_unchanged_tests: false,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        scip_index_path: None,
        scip_manifest_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
    };
    let changed_files = crate::analysis::diff::parse_unified_diff(DIFF);
    let (blanked, result) = blanked_during(|| {
        TypeScriptAdapter.analyze_diff(&options, &OraclePolicy::default(), &changed_files)
    });
    let classes = result?
        .findings
        .into_iter()
        .map(|finding| finding.class)
        .collect();
    Ok((blanked, classes))
}

#[test]
fn a_run_blanks_a_test_file_the_same_number_of_times_whatever_its_test_count() -> Result<(), String>
{
    let (few, few_classes) = analyzed(3)?;
    let (many, many_classes) = analyzed(120)?;
    assert!(few > 0, "the fixture never asks about the test file");
    assert_eq!(
        few, many,
        "test-file blankings grew with the number of tests"
    );
    assert_eq!(few_classes, many_classes);
    assert!(!few_classes.is_empty(), "the changed line has no finding");
    Ok(())
}

/// Every test's answer to both questions, for `f0` and for a name the file
/// never writes outside its tests.
fn answers(tests: &[TypeScriptTest], root: &Path) -> Vec<bool> {
    let mut answers = Vec::new();
    for test in tests {
        for names in [&["f0"][..], &["absent"][..], &["LIMIT"][..]] {
            answers.push(test_file_names_owner_only_in_test_bodies(
                test, tests, names, root,
            ));
            answers.push(test_file_names_owner_only_beside_inert_constants(
                test, tests, names, root,
            ));
        }
    }
    answers
}

#[test]
fn a_remembered_remainder_answers_as_a_fresh_reading_does() -> Result<(), String> {
    // A bare test file, one with an inert constant and one whose hook calls
    // the owner: each gives a different row of answers.
    let heads = ["", "const LIMIT = 3;\n", "beforeEach(() => { f0(1); });\n"];
    let mut rows = Vec::new();
    for head in heads {
        let root = super::tests::ts_unique_tempdir("test-file-remainder-answers")?;
        let source = test_file(head, 4);
        super::tests::ts_write_file(&root.join("tests/m.test.ts"), &source)?;
        let tests = extract_tests(Path::new("tests/m.test.ts"), &source);
        assert_eq!(tests.len(), 4);
        let (fresh_reads, fresh) = blanked_during(|| answers(&tests, &root));
        let scope = DirectoryModuleCacheScope::open();
        let (kept_reads, kept) = blanked_during(|| answers(&tests, &root));
        drop(scope);
        assert_eq!(fresh, kept, "head {head:?}");
        assert_eq!(fresh_reads, fresh.len());
        assert_eq!(kept_reads, 1, "head {head:?}");
        rows.push(fresh[..6].to_vec());
    }
    assert_eq!(
        rows,
        [
            vec![true; 6],
            vec![false, true, false, true, false, false],
            vec![false; 6],
        ]
    );
    Ok(())
}
