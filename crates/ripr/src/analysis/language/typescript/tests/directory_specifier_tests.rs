//! Directory module specifiers (#4546): `require('..')`, `require('.')`,
//! `import x from '..'` are relative, and a specifier naming an in-root
//! directory resolves through its `package.json` `main`, else its `index`
//! file — only when no sibling file module wins and only on real files.

use super::*;

fn resolve(root: &Path, test_file: &str, specifier: &str) -> Option<String> {
    normalized_relative_import_module(Path::new(test_file), specifier, None, Some(root))
}

fn with_tree(label: &str, files: &[(&str, &str)]) -> Result<PathBuf, String> {
    let root = ts_unique_tempdir(label)?;
    for (path, contents) in files {
        ts_write_file(&root.join(path), contents)?;
    }
    Ok(root)
}

#[test]
fn bare_dot_and_dot_dot_specifiers_are_relative_without_a_root() {
    let at = |specifier: &str| {
        normalized_relative_import_module(Path::new("test/unit/a.test.js"), specifier, None, None)
    };
    assert_eq!(at("..").as_deref(), Some("test"));
    assert_eq!(at(".").as_deref(), Some("test/unit"));
    // Near-misses stay non-relative (no alias map → unresolved).
    assert_eq!(at("..foo"), None);
    assert_eq!(at(".foo"), None);
    assert_eq!(at("..."), None);
}

#[test]
fn parent_directory_resolves_to_root_index_file() -> Result<(), String> {
    let root = with_tree(
        "dir-index",
        &[
            ("index.js", "exports.charset = function charset() {};\n"),
            ("test/test.js", ""),
            ("lib/index.ts", "export const x = 1;\n"),
        ],
    )?;
    let parent = resolve(&root, "test/test.js", "..");
    let lib = resolve(&root, "test/test.js", "../lib");
    let lib_slash = resolve(&root, "test/test.js", "../lib/");
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(parent.as_deref(), Some("index"));
    assert_eq!(lib.as_deref(), Some("lib/index"));
    assert_eq!(lib_slash.as_deref(), Some("lib/index"));
    Ok(())
}

#[test]
fn package_json_main_wins_over_index() -> Result<(), String> {
    let root = with_tree(
        "dir-main",
        &[
            (
                "package.json",
                r#"{ "name": "m", "main": "./lib/entry.js" }"#,
            ),
            ("index.js", ""),
            ("lib/entry.js", ""),
            ("pkg/package.json", r#"{ "main": "src" }"#),
            ("pkg/src/index.ts", ""),
            ("bare/package.json", r#"{ "main": "main" }"#),
            ("bare/main.cjs", ""),
        ],
    )?;
    let parent = resolve(&root, "test/test.js", "..");
    let dir_main = resolve(&root, "test/test.js", "../pkg");
    let bare_main = resolve(&root, "test/test.js", "../bare");
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(parent.as_deref(), Some("lib/entry"));
    assert_eq!(dir_main.as_deref(), Some("pkg/src/index"));
    assert_eq!(bare_main.as_deref(), Some("bare/main"));
    Ok(())
}

#[test]
fn directory_resolution_fails_closed_to_the_lexical_module() -> Result<(), String> {
    let root = with_tree(
        "dir-negative",
        &[
            // A file module beside the directory wins the lookup.
            ("src.ts", ""),
            ("src/index.ts", ""),
            // A main that escapes the root, is absolute, missing, not a
            // string, or unparseable does not fall back to a guess.
            ("escape/package.json", r#"{ "main": "../../outside.js" }"#),
            ("escape/index.js", ""),
            ("absolute/package.json", r#"{ "main": "/etc/index.js" }"#),
            ("absolute/index.js", ""),
            ("missing/package.json", r#"{ "main": "gone.js" }"#),
            ("missing/index.js", ""),
            ("numeric/package.json", r#"{ "main": 3 }"#),
            ("numeric/index.js", ""),
            ("broken/package.json", "{ not json"),
            ("broken/index.js", ""),
            // A directory without an index file stays unresolved.
            ("empty/readme.md", ""),
            // An explicit extension never becomes a directory lookup.
            ("ext.js/index.js", ""),
        ],
    )?;
    let cases = [
        ("../src", "src"),
        ("../escape", "escape"),
        ("../absolute", "absolute"),
        ("../missing", "missing"),
        ("../numeric", "numeric"),
        ("../broken", "broken"),
        ("../empty", "empty"),
        ("../ext.js", "ext"),
        ("../nowhere", "nowhere"),
    ];
    let resolved: Vec<(&str, Option<String>)> = cases
        .iter()
        .map(|(specifier, _)| (*specifier, resolve(&root, "test/test.js", specifier)))
        .collect();
    // A join that escapes the workspace root keeps its lexical module.
    let escaped = resolve(&root, "a.test.js", "..");
    let _ = std::fs::remove_dir_all(&root);
    for ((specifier, expected), (_, actual)) in cases.iter().zip(&resolved) {
        assert_eq!(actual.as_deref(), Some(*expected), "specifier {specifier}");
    }
    assert_eq!(escaped.as_deref(), Some(""));
    Ok(())
}

const OWNER: &str = "'use strict';\n\nexports.charset = charset;\n\nfunction charset(type) {\n  return type === 'text/html' ? 'UTF-8' : false;\n}\n";
const CHANGED: (usize, &str) = (6, "  return type === 'text/html' ? 'UTF-8' : false;");

/// The related tests of the `charset` finding. The relation is the subject:
/// `return type === 'text/html' ? ...` is a predicate boundary, and the
/// member call `mimeTypes.charset(...)` is not a boundary witness, so the
/// class alone cannot tell a related test from an unrelated one.
fn charset_related_tests(label: &str, test_source: &str) -> Result<Vec<RelatedTest>, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("index.js"), OWNER)?;
    ts_write_file(&root.join("test/test.js"), test_source)?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines("index.js", &[CHANGED])],
    );
    let _ = std::fs::remove_dir_all(&root);
    result?
        .findings
        .into_iter()
        .find(|finding| {
            finding
                .probe
                .owner
                .as_ref()
                .is_some_and(|owner| owner.0.ends_with("charset"))
        })
        .map(|finding| finding.related_tests)
        .ok_or_else(|| format!("{label}: expected a finding for `charset`"))
}

#[test]
fn require_parent_directory_relates_to_root_index_owner() -> Result<(), String> {
    let related = charset_related_tests(
        "dir-e2e",
        "var mimeTypes = require('..');\n\ntest('charset', function () {\n  expect(mimeTypes.charset('text/html')).toBe('UTF-8');\n});\n",
    )?;
    assert!(
        related
            .iter()
            .any(|test| test.file.ends_with("test/test.js")),
        "{related:?}"
    );
    Ok(())
}

#[test]
fn require_of_other_directory_does_not_relate_to_root_index_owner() -> Result<(), String> {
    let related = charset_related_tests(
        "dir-e2e-neg",
        "var mimeTypes = require('.');\n\ntest('charset', function () {\n  expect(mimeTypes.charset('text/html')).toBe('UTF-8');\n});\n",
    )?;
    assert!(related.is_empty(), "{related:?}");
    Ok(())
}

/// `..` is relative at every site (#4638 review): a destructured
/// `require('..')` that resolves to no file (no root `index`, no
/// `package.json`) gets the relative-import-unresolved disclosure, never the
/// "alias resolution is not enabled" advice meant for bare aliases.
#[test]
fn unresolved_parent_directory_require_is_disclosed_as_relative_not_alias() -> Result<(), String> {
    // The second join escapes the workspace and cannot be attributed to a
    // package or file obtained by clamping it to the workspace root.
    assert_relative_import_disclosed("..")?;
    assert_relative_import_disclosed("../..")
}

fn assert_relative_import_disclosed(specifier: &str) -> Result<(), String> {
    let root = ts_unique_tempdir("dir-unresolved-parent")?;
    ts_write_file(
        &root.join("src/calc.js"),
        "exports.isAdult = function (age) {\n  return age >= 18;\n};\n",
    )?;
    ts_write_file(
        &root.join("test/calc.test.js"),
        &format!(
            "const {{ isAdult }} = require('{specifier}');\n\ntest('adult', () => {{\n  expect(isAdult(18)).toBe(true);\n}});\n"
        ),
    )?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines(
            "src/calc.js",
            &[(2, "  return age >= 18;")],
        )],
    );
    let _ = std::fs::remove_dir_all(&root);
    let finding = result?
        .findings
        .into_iter()
        .next()
        .ok_or("expected a finding for `isAdult`")?;
    let rendered = format!("{finding:?}");
    assert!(
        finding
            .evidence
            .iter()
            .any(|line| line.contains("typescript_relative_import_unresolved")),
        "`require('{specifier}')` must be disclosed as an unresolved relative import: {:?}",
        finding.evidence
    );
    assert!(
        !rendered.contains("alias resolution is not enabled"),
        "a relative specifier must not get alias advice: {rendered}"
    );
    Ok(())
}

/// Directory resolution is memoized for one run (#4638 review): inside a
/// `DirectoryModuleCacheScope` a repeated question is answered from the
/// cache (the removed `index.js` is not re-probed), while outside any scope,
/// and in a later scope, the filesystem is consulted again — no answer leaks
/// across runs.
#[test]
fn directory_resolution_is_memoized_per_run_only() -> Result<(), String> {
    let root = with_tree(
        "dir-memo",
        &[
            ("index.js", "exports.f = () => 1;\n"),
            ("test/a.test.js", ""),
        ],
    )?;
    let (first, cached) = {
        let _run = DirectoryModuleCacheScope::open();
        let first = resolve(&root, "test/a.test.js", "..");
        std::fs::remove_file(root.join("index.js")).map_err(|error| error.to_string())?;
        (first, resolve(&root, "test/a.test.js", ".."))
    };
    let unscoped = resolve(&root, "test/a.test.js", "..");
    let next_run = {
        let _run = DirectoryModuleCacheScope::open();
        resolve(&root, "test/a.test.js", "..")
    };
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(first.as_deref(), Some("index"));
    assert_eq!(
        cached.as_deref(),
        Some("index"),
        "same-run answer is memoized"
    );
    assert_eq!(unscoped.as_deref(), Some(""), "no scope, no cache");
    assert_eq!(next_run.as_deref(), Some(""), "a new run re-probes");
    Ok(())
}

/// Exercise the test relation, independently of how the Chai observer grades.
#[test]
fn own_package_build_entry_credits_only_the_unique_tracked_source() -> Result<(), String> {
    use crate::testing::fixture_git::fixture_git_ok;

    let owner = "export default function emitter() {\n  return 42;\n}\n";
    let root = with_tree(
        "own-build-entry",
        &[
            ("src/index.ts", owner),
            ("src/other.ts", owner),
            ("src/ambiguous.ts", owner),
            ("src/ambiguous.tsx", owner),
            ("src/missing.ts.ts", owner),
            (
                "test/public.test.ts",
                "import emitter from '..';\nimport { expect } from 'chai';\nit('returns a value', () => { expect(emitter()).to.equal(42); });\n",
            ),
            (".gitignore", "dist/\n"),
            (
                "dist/emitter.js",
                "throw new Error('local build artifact');\n",
            ),
        ],
    )?;
    fixture_git_ok(&root, &["init", "-q"])?;
    fixture_git_ok(&root, &["add", ".gitignore", "src", "test"])?;
    let paths = [
        "src/index.ts",
        "src/other.ts",
        "src/ambiguous.ts",
        "src/ambiguous.tsx",
        "src/missing.ts.ts",
    ];
    let changes = paths.map(|file| changed_with_lines(file, &[(2, "  return 42;")]));
    let bundle = "dist/emitter.js";
    for (label, main, entries, tracked, credits) in [
        (
            "declared source",
            bundle,
            r#""source":"src/index.ts","module":"dist/emitter.mjs""#,
            true,
            true,
        ),
        (
            "two sources",
            bundle,
            r#""source":["src/index.ts","src/other.ts"]"#,
            true,
            false,
        ),
        (
            "divergent exports",
            bundle,
            r#""source":"src/index.ts","exports":{".":{"import":"./dist/emitter.mjs","require":"./dist/different.js"}}"#,
            true,
            false,
        ),
        (
            "ambiguous files",
            bundle,
            r#""source":"src/ambiguous""#,
            true,
            false,
        ),
        (
            "different module",
            bundle,
            r#""source":"src/index.ts","module":"src/other.ts""#,
            true,
            false,
        ),
        (
            "missing source",
            bundle,
            r#""source":"src/missing.ts""#,
            true,
            false,
        ),
        (
            "tracked source mirror",
            "dist/index.js",
            r#""version":"1.0.0""#,
            true,
            true,
        ),
        (
            "no counterpart",
            bundle,
            r#""version":"1.0.0""#,
            true,
            false,
        ),
        (
            "untracked source",
            bundle,
            r#""source":"src/index.ts""#,
            false,
            false,
        ),
    ] {
        let manifest = format!(
            r#"{{"name":"tiny-emitter","main":"{main}","devDependencies":{{"mocha":"*","chai":"*"}},{entries}}}"#
        );
        ts_write_file(&root.join("package.json"), &manifest)?;
        fixture_git_ok(&root, &["add", "package.json"])?;
        if !tracked {
            fixture_git_ok(&root, &["rm", "--cached", "src/index.ts"])?;
        }
        let result = TypeScriptAdapter.analyze_diff(
            &ts_analysis_options(root.clone()),
            &OraclePolicy::default(),
            &changes,
        )?;
        for file in paths {
            let finding = result
                .findings
                .iter()
                .find(|finding| {
                    finding.probe.location.file == Path::new(file)
                        && finding
                            .probe
                            .owner
                            .as_ref()
                            .is_some_and(|name| name.0.ends_with("emitter"))
                })
                .ok_or_else(|| format!("{label}: missing emitter finding in {file}"))?;
            assert_eq!(
                finding
                    .related_tests
                    .iter()
                    .any(|test| test.file == Path::new("test/public.test.ts")),
                credits && file == "src/index.ts",
                "{label}, {file}: {:?}",
                finding.related_tests,
            );
            if credits && file == "src/index.ts" {
                assert!(
                    !matches!(finding.class, ExposureClass::Exposed),
                    "{finding:?}"
                );
                assert!(
                    finding
                        .evidence
                        .iter()
                        .any(|line| line.contains("one tracked source candidate")
                            && line.contains("loaded bundle is unverified")),
                    "{:?}",
                    finding.evidence
                );
            }
            if !credits && file == "src/index.ts" {
                assert!(
                    finding
                        .evidence
                        .iter()
                        .any(|line| line.contains("dist/emitter.js")
                            && line.contains("tracked source")),
                    "{label}: {:?}",
                    finding.evidence,
                );
            }
        }
    }
    crate::testing::fixture_git::remove_fixture_tree(&root)
}

#[test]
fn competing_package_index_withholds_build_source() -> Result<(), String> {
    use crate::testing::fixture_git::fixture_git_ok;

    let root = with_tree(
        "build-entry-index-fallback",
        &[
            (
                "package.json",
                r#"{"name":"emitter","main":"dist/emitter.js","source":"src/emitter.ts"}"#,
            ),
            (
                "src/emitter.ts",
                "export default function emitter() {\n  return 42;\n}\n",
            ),
            (
                "test/public.test.ts",
                "import emitter from '..';\nit('calls the entry', () => { emitter(); });\n",
            ),
        ],
    )?;
    fixture_git_ok(&root, &["init", "-q"])?;
    fixture_git_ok(&root, &["add", "."])?;
    for extension in ["js", "json", "node"] {
        let index = root.join(format!("index.{extension}"));
        ts_write_file(&index, "")?;
        if extension == "json" {
            // The committed subject can contain a fallback removed on disk.
            fixture_git_ok(&root, &["add", "index.json"])?;
            std::fs::remove_file(&index).map_err(|error| error.to_string())?;
        }
        let result = TypeScriptAdapter.analyze_diff(
            &ts_analysis_options(root.clone()),
            &OraclePolicy::default(),
            &[changed_with_lines("src/emitter.ts", &[(2, "  return 42;")])],
        )?;
        let finding = result.findings.first().ok_or("missing source finding")?;
        assert!(
            finding.related_tests.is_empty(),
            "index.{extension}: {finding:?}"
        );
        if extension == "json" {
            fixture_git_ok(&root, &["rm", "--cached", "index.json"])?;
        } else {
            std::fs::remove_file(index).map_err(|error| error.to_string())?;
        }
    }
    crate::testing::fixture_git::remove_fixture_tree(&root)
}

#[test]
fn sibling_module_withholds_package_source_and_uncredited_call_names_the_entry()
-> Result<(), String> {
    use crate::testing::fixture_git::fixture_git_ok;

    let root = with_tree(
        "package-sibling-or-uncredited-call",
        &[
            (
                "packages/p/package.json",
                r#"{"name":"p","main":"dist/emitter.js","source":"src/index.ts"}"#,
            ),
            (
                "packages/p/src/index.ts",
                "export function emitter() {\n  return 42;\n}\n",
            ),
            ("packages/p/test/public.test.js", ""),
        ],
    )?;
    fixture_git_ok(&root, &["init", "-q"])?;
    fixture_git_ok(&root, &["add", "."])?;
    for (binding, sibling, credited, known_source_gap) in [
        ("{ emitter }", Some("p.json"), false, false),
        ("{ emitter }", Some("p.node"), false, false),
        ("{ emitter }", None, true, false),
        ("emitter", None, false, true),
    ] {
        let sibling = sibling.map(|name| root.join("packages").join(name));
        if let Some(path) = &sibling {
            ts_write_file(path, "")?;
        }
        ts_write_file(
            &root.join("packages/p/test/public.test.js"),
            &format!(
                "const {binding} = require('../../p');\nit('calls the export', () => {{ emitter(); }});\n"
            ),
        )?;
        let findings = TypeScriptAdapter
            .analyze_diff(
                &ts_analysis_options(root.clone()),
                &OraclePolicy::default(),
                &[changed_with_lines(
                    "packages/p/src/index.ts",
                    &[(2, "  return 42;")],
                )],
            )?
            .findings;
        let finding = findings.first().ok_or("missing source finding")?;
        assert_eq!(!finding.related_tests.is_empty(), credited, "{finding:?}");
        assert_eq!(
            finding
                .evidence
                .iter()
                .any(|line| line.contains("dist/emitter.js")
                    && line.contains("packages/p/src/index.ts")
                    && line.contains("could not attribute this test")),
            known_source_gap,
            "{finding:?}",
        );
        if let Some(path) = sibling {
            std::fs::remove_file(path).map_err(|error| error.to_string())?;
        }
    }
    crate::testing::fixture_git::remove_fixture_tree(&root)
}

/// #11034: a literal call cannot witness a changed return in a different
/// file. The spelling alone cannot distinguish adjacent owner.js and owner.ts.
#[test]
fn a_named_import_must_reach_the_edited_sibling() -> Result<(), String> {
    use crate::analysis::committed_source::{CommittedSourceOverlay, with_overlay};
    use crate::analysis::diff::ChangedLine;
    let mut wrong = Vec::new();
    for (label, specifier, edited, sibling, reaches, committed) in [
        ("explicit", "../src/owner.js", "ts", Some("js"), false, None),
        (
            "extensionless",
            "../src/owner",
            "ts",
            Some("js"),
            false,
            None,
        ),
        ("escape", "../../src/owner.ts", "ts", None, false, None),
        ("exact", "../src/owner.ts", "ts", Some("js"), true, None),
        ("only-ts", "../src/owner", "ts", None, true, None),
        ("emitted", "../src/owner.js", "ts", None, true, None),
        ("deleted", "../src/owner.js", "ts", None, false, Some(true)),
        (
            "untracked",
            "../src/owner",
            "ts",
            Some("js"),
            true,
            Some(false),
        ),
        ("tsx", "../src/owner.js", "tsx", Some("ts"), false, None),
        ("jsx", "../src/owner.jsx", "tsx", Some("ts"), false, None),
        ("mjs", "../src/owner.mjs", "ts", Some("mts"), false, None),
        ("cjs", "../src/owner.cjs", "ts", Some("cts"), false, None),
        ("mts", "../src/owner.mjs", "mts", Some("ts"), true, None),
        ("cts", "../src/owner.cjs", "cts", Some("ts"), true, None),
        ("only-tsx", "../src/owner.js", "tsx", None, true, None),
    ] {
        let root = ts_unique_tempdir(label)?;
        let file = format!("src/owner.{edited}");
        let old = "  return qty >= 10;";
        let new = "  return qty > 10;";
        ts_write_file(
            &root.join(&file),
            &format!("export function price(qty: number): boolean {{\n{new}\n}}\n"),
        )?;
        if let Some(ext) = sibling {
            ts_write_file(
                &root.join(format!("src/owner.{ext}")),
                "export function price() { return true; }\n",
            )?;
        }
        ts_write_file(
            &root.join("tests/owner.test.ts"),
            &format!(
                "import {{ expect, it }} from 'vitest';\nimport {{ price }} from '{specifier}';\nit('checks', () => {{\n  expect(price(10)).toBe(true);\n}});\n"
            ),
        )?;
        let changed = |text: &str| ChangedLine {
            line: 2,
            new_side_line: 2,
            text: text.to_owned(),
        };
        let overlay = committed.map(|at_head| {
            let bytes: &'static [u8] = b"export function price() { return true; }";
            std::sync::Arc::new(CommittedSourceOverlay::from_entries(
                &root,
                [("src/owner.js", at_head.then_some(bytes))],
            ))
        });
        let result = with_overlay(overlay, || {
            TypeScriptAdapter.analyze_diff(
                &ts_analysis_options(root.clone()),
                &OraclePolicy::default(),
                &[ChangedFile {
                    path: PathBuf::from(file),
                    removed_lines: vec![changed(old)],
                    added_lines: vec![changed(new)],
                }],
            )
        });
        let _ = std::fs::remove_dir_all(&root);
        let report = result?;
        let [finding] = report.findings.as_slice() else {
            return Err(format!("{label}: expected one finding"));
        };
        if (finding.class == ExposureClass::Exposed) != reaches {
            wrong.push((label, finding.class.clone()));
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
    Ok(())
}
