use super::{calls_name, owner_name};

#[test]
fn owner_names_are_the_bare_function_or_method() {
    assert_eq!(owner_name("python:src/price.py::fee"), Some("fee"));
    assert_eq!(owner_name("python:src/price.py::Cart.total"), Some("total"));
    assert_eq!(owner_name("javascript:src/price.js::fee"), Some("fee"));
    assert_eq!(owner_name("python:src/price.py::<module>"), None);
    assert_eq!(owner_name("fee"), None);
}

#[test]
fn a_call_is_a_whole_name_followed_by_a_parenthesis() {
    for source in [
        "assert fee(3) == 4",
        "assert cart.fee (3) == 4",
        "x = [fee(n) for n in r]",
        "expect(fee(3)).toBe(4);",
    ] {
        assert!(calls_name(source, "fee"), "{source}");
    }
    for source in [
        "assert coffee(3) == 4",
        "assert fees(3) == 4",
        "def fee(n):",
        "export function fee(n) {",
        "from src.price import fee",
        "import { fee } from './price';",
        "fee = 3",
    ] {
        assert!(!calls_name(source, "fee"), "{source}");
    }
}

#[cfg(any(feature = "lang-python", feature = "lang-typescript"))]
mod runs {
    use crate::analysis::AnalysisOptions;
    use crate::analysis::diff::parse_unified_diff;
    use crate::analysis::language::LanguageAdapter;
    use crate::config::OraclePolicy;

    pub(super) struct Run {
        pub(super) findings: usize,
        pub(super) details: Vec<String>,
        pub(super) paths: Vec<Option<String>>,
    }

    /// Writes `files`, runs `adapter` over `patch` and keeps this module's
    /// limitations.
    pub(super) fn run(
        adapter: &dyn LanguageAdapter,
        files: &[(&str, &str)],
        patch: &str,
    ) -> Result<Run, String> {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|err| err.to_string())?
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "ripr-unparsed-tests-{}-{stamp}",
            std::process::id()
        ));
        for (path, contents) in files {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().ok_or("fixture parent")?)
                .map_err(|e| e.to_string())?;
            std::fs::write(path, contents).map_err(|e| e.to_string())?;
        }
        let options = AnalysisOptions {
            root: root.clone(),
            base: None,
            diff_file: None,
            mode: crate::analysis::AnalysisMode::Draft,
            include_unchanged_tests: false,
            resolve_tsconfig_paths: false,
            perl_facts_path: None,
            perl_producer_failure: None,
            git_timeout: None,
            git_candidate: None,
            production_like_targets: Default::default(),
            test_harnesses: Vec::new(),
            resolved_subject_identity: None,
            open_rust_index_paths: Default::default(),
            scip_index_path: None,
            scip_manifest_path: None,
        };
        let changed = parse_unified_diff(patch);
        let result = adapter.analyze_diff(&options, &OraclePolicy::default(), &changed);
        let _ = std::fs::remove_dir_all(&root);
        let result = result?;
        let ours: Vec<_> = result
            .limitations
            .iter()
            .filter(|limitation| {
                limitation
                    .bounded_detail
                    .as_deref()
                    .is_some_and(|detail| detail.starts_with(super::super::LIMITATION_NAME))
            })
            .collect();
        Ok(Run {
            findings: result.findings.len(),
            details: ours
                .iter()
                .filter_map(|limitation| limitation.bounded_detail.clone())
                .collect(),
            paths: ours
                .iter()
                .map(|limitation| limitation.path.clone())
                .collect(),
        })
    }
}

/// End-to-end runs through the Python adapter.
#[cfg(feature = "lang-python")]
mod python_runs {
    use super::super::super::python::PythonAdapter;
    use super::runs::{Run, run};

    const PATCH: &str = "--- a/src/price.py\n+++ b/src/price.py\n@@ -1,2 +1,2 @@\n def fee(n):\n-    return n + 1\n+    return n + 7\n";

    fn python(files: &[(&str, &str)]) -> Result<Run, String> {
        let mut all = vec![
            ("src/price.py", "def fee(n):\n    return n + 7\n"),
            (
                "pyproject.toml",
                "[tool.pytest.ini_options]\npythonpath = ['src']\n",
            ),
        ];
        all.extend_from_slice(files);
        run(&PythonAdapter, &all, PATCH)
    }

    const BROKEN: &str = "from price import fee\n\ndef test_fee():\n    assert fee(3) == 10\n\ndef test_b(:\n    pass\n";

    /// #21360: the issue's reproduction. A test file that calls `fee` and
    /// ends in `def test_b(:` is disclosed by name with the parser's reason.
    #[test]
    fn an_unparsed_test_file_that_calls_the_owner_is_disclosed() -> Result<(), String> {
        let run = python(&[("tests/test_price.py", BROKEN)])?;
        assert_eq!(run.findings, 1);
        assert_eq!(run.details.len(), 1, "{:?}", run.details);
        assert!(
            run.details[0].contains("tests/test_price.py"),
            "{:?}",
            run.details
        );
        assert_eq!(run.paths, vec![Some("tests/test_price.py".to_string())]);
        Ok(())
    }

    /// An unrelated broken test file, a parsing test file, and a broken file
    /// outside the test conventions do not make the run partial.
    #[test]
    fn unrelated_or_parsing_files_are_not_disclosed() -> Result<(), String> {
        for files in [
            vec![(
                "tests/test_other.py",
                "def test_other(:\n    assert other(1) == 2\n",
            )],
            vec![(
                "tests/test_price.py",
                "from price import fee\n\ndef test_fee():\n    assert fee(3) == 10\n",
            )],
            vec![("src/broken.py", "def helper(:\n    return fee(1)\n")],
        ] {
            let run = python(&files)?;
            assert!(run.details.is_empty(), "{files:?}: {:?}", run.details);
        }
        Ok(())
    }

    /// Several broken callers give one limitation that counts them.
    #[test]
    fn several_unparsed_callers_are_counted_in_one_limitation() -> Result<(), String> {
        let run = python(&[("tests/test_a.py", BROKEN), ("tests/test_b.py", BROKEN)])?;
        assert_eq!(run.details.len(), 1, "{:?}", run.details);
        assert!(
            run.details[0].contains("2 unchanged test files"),
            "{:?}",
            run.details
        );
        assert_eq!(run.paths, vec![None]);
        Ok(())
    }
}

/// End-to-end runs through the TypeScript/JavaScript adapter.
#[cfg(feature = "lang-typescript")]
mod typescript_runs {
    use super::super::super::typescript::TypeScriptAdapter;
    use super::runs::{Run, run};

    const PATCH: &str = "--- a/src/price.js\n+++ b/src/price.js\n@@ -1,3 +1,3 @@\n export function fee(n) {\n-  return n + 1;\n+  return n + 7;\n }\n";

    fn javascript(files: &[(&str, &str)]) -> Result<Run, String> {
        let mut all = vec![
            (
                "src/price.js",
                "export function fee(n) {\n  return n + 7;\n}\n",
            ),
            (
                "package.json",
                "{\"name\": \"price\", \"type\": \"module\", \"devDependencies\": {\"vitest\": \"1.0.0\"}}\n",
            ),
        ];
        all.extend_from_slice(files);
        run(&TypeScriptAdapter, &all, PATCH)
    }

    /// #21360: the issue's JavaScript reproduction, a test file missing its
    /// closing `});`.
    #[test]
    fn an_unparsed_javascript_test_file_that_calls_the_owner_is_disclosed() -> Result<(), String> {
        let run = javascript(&[(
            "src/price.test.js",
            "import { expect, test } from \"vitest\";\nimport { fee } from \"./price\";\ntest(\"fee\", () => {\n  expect(fee(3)).toBe(10);\n",
        )])?;
        assert_eq!(run.findings, 1);
        assert_eq!(run.details.len(), 1, "{:?}", run.details);
        assert!(
            run.details[0].contains("src/price.test.js"),
            "{:?}",
            run.details
        );
        Ok(())
    }

    #[test]
    fn an_unrelated_unparsed_javascript_test_file_is_not_disclosed() -> Result<(), String> {
        let run = javascript(&[(
            "src/other.test.js",
            "import { test } from \"vitest\";\ntest(\"other\", () => {\n  other(1);\n",
        )])?;
        assert!(run.details.is_empty(), "{:?}", run.details);
        Ok(())
    }
}
