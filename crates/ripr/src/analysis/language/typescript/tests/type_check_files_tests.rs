//! RIPR-SPEC-0027: files that only a type checker reads (#21412). Each case
//! runs the adapter over a small workspace, so the import reading, the
//! suppressed finding and the withheld credit are the ones a user gets.

use super::type_check_files;
use super::*;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const SCORE: &str = "export function price(q: number): number {\n  if (q > 10) {\n    return 1;\n  }\n  return 0;\n}\n";
const THROWS: &str = "export function price(q: number): number {\n  if (q > 10) {\n    return 1;\n  }\n  return 0;\n}\n// THROWS RangeError when q is missing\n";

fn runtime_test(from: &str, input: u8) -> String {
    format!(
        "import {{ test, expect }} from \"vitest\";\nimport {{ price }} from \"{from}\";\ntest(\"a\", () => {{ expect(price({input})).toBe(1); }});\n"
    )
}

/// The classes of the findings on line 2 of `changed`, edited from `q >= 10`.
fn classes(changed: &str, files: &[(&str, &str)]) -> Result<Vec<ExposureClass>, String> {
    let root = ts_unique_tempdir("type-check-files")?;
    if !files.iter().any(|(path, _)| *path == "package.json") {
        ts_write_file(
            &root.join("package.json"),
            r#"{"name":"d","type":"module","devDependencies":{"vitest":"^2.0.0"}}"#,
        )?;
    }
    for (path, source) in files {
        ts_write_file(&root.join(path), source)?;
    }
    let line = |text: &str| crate::analysis::diff::ChangedLine {
        line: 2,
        text: text.to_string(),
        new_side_line: 2,
    };
    let mut options = ts_analysis_options(root.clone());
    options.resolve_tsconfig_paths = true;
    let result = TypeScriptAdapter.analyze_diff(
        &options,
        &OraclePolicy::default(),
        &[ChangedFile {
            path: PathBuf::from(changed),
            removed_lines: vec![line("  if (q >= 10) {")],
            added_lines: vec![line("  if (q > 10) {")],
        }],
    );
    let _ = std::fs::remove_dir_all(&root);
    Ok(result?
        .findings
        .into_iter()
        .map(|finding| finding.class)
        .collect())
}

/// Nothing runs these files, so a change in one asks for no test.
#[test]
fn a_file_no_other_file_imports_gives_no_finding() -> Result<(), String> {
    let unrelated = runtime_test("../src/m", 10);
    for path in [
        "test-d/score.ts",
        "test-dts/score.ts",
        "dts-test/score.ts",
        "packages/core/type-tests/score.ts",
        "src/typetests/score.ts",
        "__typetests__/score.ts",
        "map/errors.ts",
    ] {
        let source = if path == "map/errors.ts" {
            THROWS
        } else {
            SCORE
        };
        let files = [
            (path, source),
            ("src/m.ts", SCORE),
            ("tests/m.test.ts", unrelated.as_str()),
        ];
        assert_eq!(classes(path, &files)?, [], "{path}");
    }
    // One type test may import another; neither runs.
    let files = [
        ("test-d/score.ts", SCORE),
        (
            "test-d/use.ts",
            "import { price } from \"./score\";\nprice(1);\n",
        ),
    ];
    assert_eq!(classes("test-d/score.ts", &files)?, []);
    // The name or the comment alone decides nothing.
    for (path, source) in [
        ("src/test-data/score.ts", SCORE),
        ("src/typetests.ts", SCORE),
        ("src/errors.ts", SCORE),
        ("src/thrown.ts", THROWS),
    ] {
        assert!(!classes(path, &[(path, source)])?.is_empty(), "{path}");
    }
    Ok(())
}

/// A file that other code imports is product code, whatever its name.
#[test]
fn an_imported_file_keeps_its_finding() -> Result<(), String> {
    for (path, from) in [
        ("src/typetests/score.ts", "../src/typetests/score"),
        ("src/test-d/score.ts", "../src/test-d/score.js"),
        (
            "packages/type-tests/src/score.ts",
            "../packages/type-tests/src/score",
        ),
        ("src/errors.ts", "../src/errors"),
    ] {
        let source = if path == "src/errors.ts" {
            THROWS
        } else {
            SCORE
        };
        let test = runtime_test(from, 10);
        let files = [(path, source), ("tests/m.test.ts", test.as_str())];
        assert_eq!(classes(path, &files)?, [ExposureClass::Exposed], "{path}");
    }
    // Through a product file, and through a type test product code imports.
    for app in [
        "import { price } from \"./typetests/score\";\nexport const run = (q: number) => price(q);\n",
        "export * from \"./typetests/index\";\n",
        "export const load = (name: string) => import(name);\n",
        "export const all = import.meta.glob(\"./typetests/*.ts\");\n",
    ] {
        let files = [
            ("src/typetests/score.ts", SCORE),
            ("src/typetests/index.ts", "export * from \"./score\";\n"),
            ("src/app.ts", app),
        ];
        assert!(
            !classes("src/typetests/score.ts", &files)?.is_empty(),
            "{app}"
        );
    }
    Ok(())
}

/// A name without a path says nothing about the file it loads, so unless it
/// is a declared package it may be any of them.
#[test]
fn an_aliased_import_keeps_the_finding() -> Result<(), String> {
    let manifest = r##"{"name":"d","type":"module","imports":{"#errors":"./src/errors.ts"},"exports":{".":"./src/errors.ts"},"devDependencies":{"vitest":"^2.0.0"}}"##;
    let paths = r#"{"compilerOptions":{"baseUrl":"src","paths":{"@err":["errors.ts"]}}}"#;
    for (from, extra) in [
        ("#errors", ("package.json", manifest)),
        ("d", ("package.json", manifest)),
        ("@err", ("tsconfig.json", paths)),
    ] {
        let test = runtime_test(from, 10);
        let files = [
            ("src/errors.ts", THROWS),
            extra,
            ("tests/m.test.ts", test.as_str()),
        ];
        assert_eq!(
            classes("src/errors.ts", &files)?,
            [ExposureClass::Exposed],
            "{from}"
        );
    }
    // An alias only a bundler config knows.
    for from in ["@err", "#errors", "@/errors", "errors"] {
        let test = runtime_test(from, 10);
        let files = [
            ("src/errors.ts", THROWS),
            ("tests/m.test.ts", test.as_str()),
        ];
        assert!(!classes("src/errors.ts", &files)?.is_empty(), "{from}");
    }
    let files = [
        ("src/errors.ts", THROWS),
        (
            "tests/m.test.ts",
            "import { vi } from \"vitest\";\nconst m = await vi.importActual(\"@err\");\n",
        ),
    ];
    assert!(!classes("src/errors.ts", &files)?.is_empty());
    // Packages, built-in modules and an example in a comment name no
    // workspace file.
    let files = [
        ("src/errors.ts", THROWS),
        (
            "src/app.ts",
            "import { test } from \"vitest\";\nimport fs from \"fs\";\nimport { join } from \"node:path\";\nimport { a } from \"@/other\";\n/** @example\n * import x from 'd';\n * import(name);\n */\nexport const d = Buffer.from('d');\n",
        ),
    ];
    assert_eq!(classes("src/errors.ts", &files)?, []);
    Ok(())
}

/// No runner is known to collect these files, so a call in one earns no
/// credit; the same call in a collected test does.
#[test]
fn a_call_in_a_type_check_file_earns_no_credit() -> Result<(), String> {
    let near = runtime_test("../src/m", 10);
    let far = runtime_test("../src/m", 20);
    let marked = format!("{near}// THROWS Expected 1 arguments, but got 0\nprice();\n");
    for (path, source) in [
        ("test-d/m.ts", &near),
        ("test-dts/m.ts", &near),
        ("dts-test/m.ts", &near),
        ("type-tests/m.ts", &near),
        ("typetests/m.ts", &near),
        ("__typetests__/m.ts", &near),
        ("map/errors.ts", &marked),
    ] {
        let files = [
            ("src/m.ts", SCORE),
            (path, source.as_str()),
            ("tests/m.test.ts", far.as_str()),
        ];
        assert_eq!(
            classes("src/m.ts", &files)?,
            [ExposureClass::WeaklyExposed],
            "{path}"
        );
    }
    let files = [
        ("src/m.ts", SCORE),
        ("tests/near.test.ts", near.as_str()),
        ("tests/m.test.ts", far.as_str()),
    ];
    assert_eq!(classes("src/m.ts", &files)?, [ExposureClass::Exposed]);
    Ok(())
}

/// An intentionally unread Yarn bundle must not make `type_check_only_files`
/// fail-open and drop every type-check-only exclusion (#21585).
#[test]
fn intentionally_skipped_yarn_bundle_does_not_fail_open_type_check_only() -> Result<(), String> {
    const SKIPPED_BUNDLE: &str = ".yarn/releases/yarn-4.0.0.cjs";
    let workspace = vec![
        PathBuf::from("test-d/score.ts"),
        PathBuf::from(SKIPPED_BUNDLE),
    ];
    let mut sources = HashMap::new();
    sources.insert(PathBuf::from("test-d/score.ts"), SCORE.to_string());
    let changed = [Path::new("test-d/score.ts")];
    let only = type_check_files::type_check_only_files(
        changed.into_iter(),
        &workspace,
        &sources,
        |_| false,
        None,
        Path::new("."),
        |path| path == Path::new(SKIPPED_BUNDLE),
    );
    if only.is_empty() {
        return Err(
            "skipped yarn bundle importer must not fail-open type_check_only classification"
                .to_string(),
        );
    }
    Ok(())
}
