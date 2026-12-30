//! Relative imports of `tsc` build output (#4551): a test importing
//! `../build/lib/x.js` relates to `lib/x.ts` through the root tsconfig.json
//! `outDir`/`rootDir`, independent of `resolve_tsconfig_paths`.

use super::*;

const OWNER: &str = "export function looksLikeNumber (x: null | undefined | number | string): boolean {\n  if (x === null || x === undefined) return false\n  return /^[-]?(?:\\d+(?:\\.\\d*)?|\\.\\d+)(e[-+]?\\d+)?$/.test(x as string)\n}\n";
const CHANGED: (usize, &str) = (2, "  if (x === null || x === undefined) return false");
const TEST: &str = "/* global describe, it */\n\nimport { strictEqual } from 'assert'\nimport { looksLikeNumber } from '../build/lib/string-utils.js'\n\ndescribe('string-utils', function () {\n  it('looksLikeNumber', function () {\n    strictEqual(looksLikeNumber('3293'), true)\n    strictEqual(looksLikeNumber(null), false)\n  })\n})\n";
const TSCONFIG: &str = "{\n  \"extends\": \"./node_modules/gts/tsconfig-google.json\",\n  \"compilerOptions\": {\n    \"outDir\": \"build\",\n    \"rootDir\": \".\",\n  },\n}\n";

fn looks_like_number_class(label: &str, tsconfig: Option<&str>) -> Result<ExposureClass, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("lib/string-utils.ts"), OWNER)?;
    ts_write_file(&root.join("test/string-utils.mjs"), TEST)?;
    if let Some(tsconfig) = tsconfig {
        ts_write_file(&root.join("tsconfig.json"), tsconfig)?;
    }
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines("lib/string-utils.ts", &[CHANGED])],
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
                .is_some_and(|owner| owner.0.ends_with("looksLikeNumber"))
        })
        .map(|finding| finding.class)
        .ok_or_else(|| format!("{label}: expected a finding for `looksLikeNumber`"))
}

#[test]
fn build_output_import_relates_to_typescript_source_owner() -> Result<(), String> {
    let class = looks_like_number_class("outdir-e2e", Some(TSCONFIG))?;
    // The test is related (the literal `strictEqual` oracle grips it); the
    // exact strength is the classifier's call, not this relation's.
    assert!(
        matches!(class, ExposureClass::Exposed | ExposureClass::WeaklyExposed),
        "expected a related exposure, got {class:?}"
    );
    Ok(())
}

#[test]
fn build_output_import_without_out_dir_stays_no_static_path() -> Result<(), String> {
    let class = looks_like_number_class("outdir-e2e-neg", None)?;
    assert_eq!(class, ExposureClass::NoStaticPath);
    Ok(())
}

/// Emitted-file state for the #17559 cases.
#[derive(Clone, Copy)]
enum Emit {
    /// `build/` is gitignored and the emitted file is untracked.
    Ignored,
    /// The emitted file is committed (hand-written JavaScript, #4800).
    Tracked,
    /// `build/` is gitignored, but the emitted file is force-added.
    ForceAddedInIgnoredDirectory,
    /// Present, untracked and not ignored.
    UntrackedUnignored,
    /// `build/` is gitignored, but the root is not a repository.
    IgnoredWithoutRepository,
}

fn emitted_build_output_class(label: &str, emit: Emit) -> Result<ExposureClass, String> {
    use crate::testing::fixture_git::{fixture_git_ok, remove_fixture_tree};

    let root = ts_unique_tempdir(label)?;
    let run = || -> Result<ExposureClass, String> {
        ts_write_file(&root.join("lib/string-utils.ts"), OWNER)?;
        ts_write_file(&root.join("test/string-utils.mjs"), TEST)?;
        ts_write_file(&root.join("tsconfig.json"), TSCONFIG)?;
        // What `tsc` would emit for the owner.
        ts_write_file(
            &root.join("build/lib/string-utils.js"),
            "export function looksLikeNumber(x) {\n    if (x === null || x === undefined)\n        return false;\n    return /^[-]?(?:\\d+(?:\\.\\d*)?|\\.\\d+)(e[-+]?\\d+)?$/.test(x);\n}\n",
        )?;
        if !matches!(emit, Emit::Tracked | Emit::UntrackedUnignored) {
            ts_write_file(&root.join(".gitignore"), "build/\n")?;
        }
        if !matches!(emit, Emit::IgnoredWithoutRepository) {
            fixture_git_ok(&root, &["init", "-q"])?;
            fixture_git_ok(&root, &["add", "lib", "test", "tsconfig.json"])?;
        }
        match emit {
            Emit::Tracked => fixture_git_ok(&root, &["add", "build"])?,
            Emit::ForceAddedInIgnoredDirectory => {
                fixture_git_ok(&root, &["add", "-f", "build/lib/string-utils.js"])?;
            }
            Emit::Ignored | Emit::UntrackedUnignored | Emit::IgnoredWithoutRepository => {}
        }
        TypeScriptAdapter
            .analyze_diff(
                &ts_analysis_options(root.clone()),
                &OraclePolicy::default(),
                &[changed_with_lines("lib/string-utils.ts", &[CHANGED])],
            )?
            .findings
            .into_iter()
            .find(|finding| {
                finding.probe.location.file == Path::new("lib/string-utils.ts")
                    && finding
                        .probe
                        .owner
                        .as_ref()
                        .is_some_and(|owner| owner.0.ends_with("looksLikeNumber"))
            })
            .map(|finding| finding.class)
            .ok_or_else(|| format!("{label}: expected a finding for `looksLikeNumber`"))
    };
    let result = run();
    remove_fixture_tree(&root)?;
    result
}

/// #17559: after `tsc` emitted the import target, a gitignored, untracked
/// emitted file reads as absent, so the build-output import still relates
/// to its TypeScript source.
#[test]
fn ignored_emitted_build_output_still_relates_to_source_owner() -> Result<(), String> {
    let class = emitted_build_output_class("outdir-emit-ignored", Emit::Ignored)?;
    assert!(
        matches!(class, ExposureClass::Exposed | ExposureClass::WeaklyExposed),
        "expected a related exposure, got {class:?}"
    );
    Ok(())
}

/// The #4800 rule holds for every emitted file the repository does not
/// both ignore and leave untracked, and when the repository cannot answer.
#[test]
fn tracked_unignored_or_unknown_emitted_file_keeps_the_lexical_module() -> Result<(), String> {
    for (label, emit) in [
        ("outdir-emit-tracked", Emit::Tracked),
        (
            "outdir-emit-force-added",
            Emit::ForceAddedInIgnoredDirectory,
        ),
        ("outdir-emit-unignored", Emit::UntrackedUnignored),
        ("outdir-emit-no-repo", Emit::IgnoredWithoutRepository),
    ] {
        let class = emitted_build_output_class(label, emit)?;
        assert_eq!(class, ExposureClass::NoStaticPath, "{label}");
    }
    Ok(())
}

/// #17559, package build-entry route: an emitted `lib/index.js` main under a
/// non-excluded build directory is an indexed file, so the build entry used to
/// disappear once the package was built. An ignored, untracked emitted main
/// keeps the entry; a tracked one does not.
#[test]
fn ignored_emitted_package_main_keeps_the_build_entry_relation() -> Result<(), String> {
    use crate::testing::fixture_git::{fixture_git_ok, remove_fixture_tree};

    for (label, ignored, credits) in [
        ("build-entry-emit-ignored", true, true),
        ("build-entry-emit-tracked", false, false),
    ] {
        let root = ts_unique_tempdir(label)?;
        let run = || -> Result<bool, String> {
            ts_write_file(
                &root.join("src/index.ts"),
                "export default function emitter() {\n  return 42;\n}\n",
            )?;
            ts_write_file(
                &root.join("test/public.test.ts"),
                "import emitter from '..';\nimport { expect } from 'chai';\nit('returns a value', () => { expect(emitter()).to.equal(42); });\n",
            )?;
            ts_write_file(
                &root.join("package.json"),
                r#"{"name":"tiny-emitter","main":"lib/index.js","devDependencies":{"mocha":"*","chai":"*"}}"#,
            )?;
            ts_write_file(
                &root.join("lib/index.js"),
                "export default function emitter() {\n    return 42;\n}\n",
            )?;
            fixture_git_ok(&root, &["init", "-q"])?;
            if ignored {
                ts_write_file(&root.join(".gitignore"), "lib/\n")?;
                fixture_git_ok(&root, &["add", ".gitignore"])?;
            } else {
                fixture_git_ok(&root, &["add", "lib"])?;
            }
            fixture_git_ok(&root, &["add", "src", "test", "package.json"])?;
            let result = TypeScriptAdapter.analyze_diff(
                &ts_analysis_options(root.clone()),
                &OraclePolicy::default(),
                &[changed_with_lines("src/index.ts", &[(2, "  return 42;")])],
            )?;
            let finding = result
                .findings
                .iter()
                .find(|finding| finding.probe.location.file == Path::new("src/index.ts"))
                .ok_or_else(|| format!("{label}: missing src/index.ts finding"))?;
            if credits {
                // The relation, not a promotion: the loaded bundle stays unverified.
                assert!(
                    !matches!(finding.class, ExposureClass::Exposed),
                    "{label}: {finding:?}"
                );
            }
            Ok(finding
                .related_tests
                .iter()
                .any(|test| test.file == Path::new("test/public.test.ts")))
        };
        let related = run();
        remove_fixture_tree(&root)?;
        assert_eq!(related?, credits, "{label}");
    }
    Ok(())
}

/// The finding for `return a || 422` in `f` of `src/index.ts`, with `files`
/// beside it and a package.json that builds with `tsc` unless they have one.
fn build_import_finding(label: &str, files: &[(&str, &str)]) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(
        &root.join("src/index.ts"),
        "export function f(a: number): number {\n  return a || 422\n}\n",
    )?;
    let package = r#"{"type":"module","scripts":{"build":"tsc","test":"node --test"}}"#;
    ts_write_file(&root.join("package.json"), package)?;
    for (path, text) in files {
        ts_write_file(&root.join(path), text)?;
    }
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines(
            "src/index.ts",
            &[(2, "  return a || 422")],
        )],
    );
    let _ = std::fs::remove_dir_all(&root);
    result?
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.file == Path::new("src/index.ts"))
        .ok_or_else(|| format!("{label}: expected a finding"))
}

fn build_import_test(specifier: &str) -> String {
    format!(
        "import {{ test }} from 'node:test'\nimport assert from 'node:assert'\nimport {{ f }} from '{specifier}'\ntest('default', () => {{\n  assert.strictEqual(f(0), 400)\n}})\n"
    )
}

const NO_ROOT_DIR: &str = r#"{"compilerOptions":{"outDir":"./dist"},"include":["src"]}"#;

/// #21707: with no `rootDir` (ajv) and under tshy (node-lru-cache), a test of
/// the build output relates to its source like one with a `rootDir`.
#[test]
fn build_output_without_root_dir_and_under_tshy_relates_to_source() -> Result<(), String> {
    let test = build_import_test("../dist/index.js");
    let tshy_test = build_import_test("../dist/esm/node/index.js");
    for (label, config, test) in [
        ("build-inferred", ("tsconfig.json", NO_ROOT_DIR), &test),
        (
            "build-tshy",
            (
                "package.json",
                r#"{"type":"module","tshy":{"esmDialects":["node"]}}"#,
            ),
            &tshy_test,
        ),
    ] {
        let finding = build_import_finding(label, &[config, ("test/v.test.js", test)])?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{label}");
        // The import is followed, so without a call it is not called stale.
        let uncalled = test.replace("f(0)", "400");
        let finding = build_import_finding(label, &[config, ("test/v.test.js", &uncalled)])?;
        let text = format!("{:?}", finding.evidence);
        assert!(!text.contains("relative_import_unresolved"), "{text}");
    }
    Ok(())
}

/// #21707: `vitest run test/v.test.ts` alone checks the last build, so the
/// finding says to rebuild and offers no command. The same test of the source
/// gets one.
#[test]
fn a_test_of_build_output_gets_no_verify_command() -> Result<(), String> {
    for (label, specifier, offered) in [
        ("verify-source", "../src/index", true),
        ("verify-build", "../dist/index.js", false),
        ("verify-helper", "../support/helper", false),
    ] {
        let root = ts_unique_tempdir(label)?;
        let package = r#"{"scripts":{"build":"tsc"},"devDependencies":{"vitest":"1"}}"#;
        let source = "export function f(a: number) {\n  if (a >= 10) {\n    return 'big'\n  }\n  return 'small'\n}\n";
        let test = format!(
            "import {{ test, expect }} from 'vitest'\nimport {{ f }} from '{specifier}'\ntest('d', () => {{\n  expect(f(20)).toBe('big')\n}})\n"
        );
        ts_write_file(&root.join("package.json"), package)?;
        ts_write_file(&root.join("tsconfig.json"), NO_ROOT_DIR)?;
        ts_write_file(&root.join("src/index.ts"), source)?;
        ts_write_file(&root.join("test/v.test.ts"), &test)?;
        let helper = "export { f } from '../../dist/index.js'\n";
        ts_write_file(&root.join("support/helper/index.ts"), helper)?;
        let result = TypeScriptAdapter.analyze_diff(
            &ts_analysis_options(root.clone()),
            &OraclePolicy::default(),
            &[replaced_line(
                "src/index.ts",
                "  if (a > 10) {",
                (2, "  if (a >= 10) {"),
            )],
        );
        let _ = std::fs::remove_dir_all(&root);
        let findings = result?.findings;
        let says = |text: &str| {
            let mut evidence = findings.iter().flat_map(|finding| &finding.evidence);
            evidence.any(|line| line.starts_with(text))
        };
        assert_eq!(
            [
                says("typescript_verify_command: "),
                says(
                    "why_not_actionable: no verify command is printed for `test/v.test.ts`: it loads build output"
                ),
            ],
            [offered, !offered],
            "{label}: {findings:?}"
        );
    }
    Ok(())
}

/// #21707: a barrel is read once per process, and the build it re-exports is
/// tied anew in every run, so an editor sees an edited build script.
#[test]
fn a_barrel_of_build_output_follows_the_current_build_script() -> Result<(), String> {
    let root = ts_unique_tempdir("build-barrel")?;
    let test = build_import_test("../barrel");
    let source = "export function f(a: number): number {\n  return a || 422\n}\n";
    for (path, text) in [
        ("tsconfig.json", NO_ROOT_DIR),
        ("src/index.ts", source),
        ("test/v.test.js", &test),
    ] {
        ts_write_file(&root.join(path), text)?;
    }
    let mut classes = Vec::new();
    let bundle = "esbuild a.ts --outfile=dist/index.js";
    // `tsc` writes `dist/index.mjs` from `index.mts`, never `dist/index.js`.
    let (js, mjs, out) = ("./dist/index.js", "./dist/index.mjs", "../dist/index.js");
    for (build, from) in [
        ("tsc", js),
        (bundle, js),
        ("tsc", mjs),
        ("tsc", js),
        ("tsc", out),
    ] {
        let barrel = format!("export * from '{from}'\n");
        ts_write_file(&root.join("barrel.ts"), &barrel)?;
        let package = format!(r#"{{"type":"module","scripts":{{"build":"{build}"}}}}"#);
        ts_write_file(&root.join("package.json"), &package)?;
        let changed = changed_with_lines("src/index.ts", &[(2, "  return a || 422")]);
        let options = ts_analysis_options(root.clone());
        let result =
            TypeScriptAdapter.analyze_diff(&options, &OraclePolicy::default(), &[changed])?;
        classes.extend(result.findings.into_iter().map(|finding| finding.class));
    }
    let _ = std::fs::remove_dir_all(&root);
    let (tied, not) = (ExposureClass::Exposed, ExposureClass::NoStaticPath);
    assert_eq!(classes, [tied.clone(), not.clone(), not.clone(), tied, not]);
    Ok(())
}

/// #21707: where the source is not established the finding earns no credit and
/// names the import, the cause and the fix.
#[test]
fn untied_build_output_names_its_cause() -> Result<(), String> {
    let test = build_import_test("../dist/index.js");
    let finding = build_import_finding(
        "build-untied",
        &[
            ("tsconfig.json", NO_ROOT_DIR),
            ("index.ts", "export const other = 1\n"),
            ("test/v.test.js", &test),
        ],
    )?;
    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    assert_eq!(
        finding.missing.first().map(String::as_str),
        Some(
            "1 test file loads build output ripr could not tie to a source file, so a test may reach `f` unseen: `test/v.test.js` loads `../dist/index.js`, and it could have been built from `src/index.ts` or `index.ts`."
        )
    );
    assert!(
        finding
            .recommended_next_step
            .as_deref()
            .is_some_and(|step| step.contains("set `compilerOptions.rootDir` in tsconfig.json")),
        "{finding:?}"
    );
    assert!(
        finding.evidence.iter().any(|line| line
            .starts_with("typescript_limitation_why: typescript_relative_import_unresolved")
            && line.contains("could have been built from")),
        "{finding:?}"
    );
    Ok(())
}

/// #21707, ajv's `spec/ajv.ts`: a shared helper loads the package root by a
/// path put together from pieces. One such file among many adds the cause and
/// keeps the ordinary next step.
#[test]
fn helper_that_pieces_the_build_path_together_is_named() -> Result<(), String> {
    let helper = "const F = typeof window == 'object' ? (window as any).f : require(\"\" + \"..\")\nexport default F\n";
    let through =
        "import F from './f'\nimport { it } from 'mocha'\nit('works', () => { new F() })\n";
    let plain = "import { it } from 'mocha'\nit('works', () => { run() })\n";
    let package =
        r#"{"main":"dist/index.js","scripts":{"build":"tsc"},"devDependencies":{"mocha":"*"}}"#;
    let mut files = vec![
        ("package.json", package),
        ("tsconfig.json", NO_ROOT_DIR),
        ("spec/f.ts", helper),
        ("spec/a.spec.ts", through),
    ];
    let sentence = "`spec/a.spec.ts` loads `..` through `spec/f.ts`, and `spec/f.ts` builds the path from string pieces, which ripr does not follow.";
    let finding = build_import_finding("build-helper", &files)?;
    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    assert!(
        finding.missing[0].starts_with("1 test file loads"),
        "{finding:?}"
    );
    assert!(finding.missing[0].ends_with(sentence), "{finding:?}");

    files.extend([("spec/b.spec.ts", plain), ("spec/c.spec.ts", plain)]);
    let finding = build_import_finding("build-helper-minority", &files)?;
    assert!(
        finding.missing[0].starts_with("No statically linked test call to `f(`")
            && finding.missing[0].ends_with(sentence),
        "{finding:?}"
    );
    assert!(
        finding
            .recommended_next_step
            .as_deref()
            .is_some_and(|step| step.contains("no statically linked test calls `f(`")),
        "{finding:?}"
    );
    Ok(())
}
