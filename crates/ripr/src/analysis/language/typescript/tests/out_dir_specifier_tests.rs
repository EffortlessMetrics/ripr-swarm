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
