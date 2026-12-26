#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
//! Build output is tied to a source file only where the project's own
//! configuration leaves one candidate (#21707).

use super::*;
use crate::analysis::language::typescript::{ts_unique_tempdir, ts_write_file};

const INFERRED: &str = r#"{"include":["src"],"compilerOptions":{"outDir":"dist"}}"#;

fn locate(label: &str, files: &[(&str, &str)], joined: &str) -> Result<BuildOutput, String> {
    let root = ts_unique_tempdir(label)?;
    for (path, text) in files {
        ts_write_file(&root.join(path), text)?;
    }
    let (_, located) = locate_in_workspace(&root, joined, |project| {
        std::sync::Arc::new(BuildOutputLayouts::load(&root, project))
    });
    let _ = std::fs::remove_dir_all(&root);
    Ok(located)
}

fn source(module: &str) -> BuildOutput {
    BuildOutput::Source(module.to_string())
}

fn ambiguous(sources: &[&str]) -> BuildOutput {
    BuildOutput::Unmapped(UnmappedCause::Ambiguous {
        sources: sources.iter().map(ToString::to_string).collect(),
    })
}

#[test]
fn unset_root_dir_ties_the_one_possible_source() -> Result<(), String> {
    let cases: [(&str, &[(&str, &str)], &str, &str); 8] = [
        (
            "file",
            &[("tsconfig.json", INFERRED), ("src/index.ts", "")],
            "dist/index.js",
            "src/index",
        ),
        // Every input sits deeper than `include` says.
        (
            "deeper",
            &[
                ("tsconfig.json", INFERRED),
                ("src/lib/a.ts", ""),
                ("src/lib/b/c.ts", ""),
            ],
            "dist/b/c.js",
            "src/lib/b/c",
        ),
        // An input imports a file above `src`, or TypeScript 6 is in use:
        // the output keeps the `src/` part.
        (
            "above",
            &[
                ("tsconfig.json", INFERRED),
                ("src/index.ts", ""),
                ("version.ts", ""),
            ],
            "dist/src/index.js",
            "src/index",
        ),
        // Node resolves an extensionless path to a file, then to an index.
        (
            "directory",
            &[
                ("tsconfig.json", INFERRED),
                ("src/types/index.ts", ""),
                ("src/a.ts", ""),
            ],
            "dist/types",
            "src/types/index",
        ),
        (
            "file-over-directory",
            &[
                ("tsconfig.json", INFERRED),
                ("src/types/index.ts", ""),
                ("src/types.ts", ""),
            ],
            "dist/types",
            "src/types",
        ),
        // A base inside a package cannot narrow this project's inputs.
        (
            "package-base",
            &[
                (
                    "tsconfig.json",
                    r#"{"extends":"@org/config","include":["lib"],"compilerOptions":{"outDir":"dist","allowJs":true}}"#,
                ),
                (
                    "package.json",
                    r#"{"scripts":{"bundle":"rollup -c","build":"rm -rf dist && tsc && cp a b"}}"#,
                ),
                ("lib/core.ts", ""),
                ("lib/vocabularies/core/index.ts", ""),
            ],
            "dist/core",
            "lib/core",
        ),
        // No `include`: every file, less what `exclude` names.
        (
            "exclude",
            &[
                (
                    "tsconfig.json",
                    r#"{"exclude":["**/*.test.ts","scripts"],"compilerOptions":{"outDir":"dist"}}"#,
                ),
                ("src/index.ts", ""),
                ("scripts/run.ts", ""),
                ("test/index.test.ts", ""),
            ],
            "dist/index.js",
            "src/index",
        ),
        // A package below the workspace root has its own layout.
        (
            "nested",
            &[
                ("package.json", "{}"),
                ("packages/a/package.json", "{}"),
                (
                    "packages/a/tsconfig.json",
                    r#"{"extends":"../../tsconfig.base.json","include":["src"],"compilerOptions":{"outDir":"dist"}}"#,
                ),
                (
                    "tsconfig.base.json",
                    r#"{"compilerOptions":{"strict":true}}"#,
                ),
                ("packages/a/src/index.ts", ""),
            ],
            "packages/a/dist/index.js",
            "packages/a/src/index",
        ),
    ];
    for (label, files, joined, expected) in cases {
        assert_eq!(locate(label, files, joined)?, source(expected), "{label}");
    }
    Ok(())
}

#[test]
fn unset_root_dir_with_two_candidates_or_unknown_inputs_is_not_tied() -> Result<(), String> {
    let unknown = || BuildOutput::Unmapped(UnmappedCause::InputsUnknown);
    let other = |script: &str, tool: &str| {
        BuildOutput::Unmapped(UnmappedCause::OtherBuild {
            script: script.to_string(),
            tool: tool.to_string(),
        })
    };
    let index = ("src/index.ts", "");
    let cases: [(&str, Vec<(&str, &str)>, BuildOutput); 11] = [
        (
            "shared-name",
            vec![("tsconfig.json", INFERRED), index, ("src/index.mjs", "")],
            BuildOutput::Unmapped(UnmappedCause::SharedName {
                sources: vec!["src/index.ts".to_string(), "src/index.mjs".to_string()],
            }),
        ),
        (
            "two",
            vec![("tsconfig.json", INFERRED), index, ("index.ts", "")],
            ambiguous(&["src/index.ts", "index.ts"]),
        ),
        // `allowJs` lets a root-level script be the source.
        (
            "javascript",
            vec![
                (
                    "tsconfig.json",
                    r#"{"include":["src"],"compilerOptions":{"outDir":"dist","allowJs":true}}"#,
                ),
                index,
                ("index.js", ""),
            ],
            ambiguous(&["src/index.ts", "index.js"]),
        ),
        (
            "ts-and-tsx",
            vec![("tsconfig.json", INFERRED), index, ("src/index.tsx", "")],
            ambiguous(&["src/index.ts", "src/index.tsx"]),
        ),
        // The base can set `include`.
        (
            "inherited-include",
            vec![
                (
                    "tsconfig.json",
                    r#"{"extends":"@org/config","compilerOptions":{"outDir":"dist"}}"#,
                ),
                index,
            ],
            unknown(),
        ),
        (
            "inherited-exclude",
            vec![
                (
                    "tsconfig.json",
                    r#"{"extends":"./base","include":["src"],"compilerOptions":{"outDir":"dist"}}"#,
                ),
                ("base.json", r#"{"exclude":["src/a.ts"]}"#),
                index,
            ],
            unknown(),
        ),
        (
            "no-input",
            vec![("tsconfig.json", INFERRED), ("index.ts", "")],
            unknown(),
        ),
        (
            "bundler",
            vec![
                ("tsconfig.json", INFERRED),
                (
                    "package.json",
                    r#"{"scripts":{"build":"tsup src/main.ts","types":"tsc --noEmit"}}"#,
                ),
                index,
            ],
            other("build", "tsup"),
        ),
        (
            "other-project",
            vec![
                ("tsconfig.json", INFERRED),
                (
                    "package.json",
                    r#"{"scripts":{"build":"tsc -p tsconfig.build.json"}}"#,
                ),
                index,
            ],
            other("build", "tsc -p tsconfig.build.json"),
        ),
        (
            "missing",
            vec![("tsconfig.json", INFERRED), ("src/main.ts", "")],
            BuildOutput::Unmapped(UnmappedCause::NoSource),
        ),
        (
            "no-config",
            vec![index],
            BuildOutput::Unmapped(UnmappedCause::NoLayout {
                directory: "dist".to_string(),
            }),
        ),
    ];
    for (label, files, expected) in cases {
        assert_eq!(locate(label, &files, "dist/index.js")?, expected, "{label}");
    }
    Ok(())
}

const TSHY: &str = r#"{"tshy":{"esmDialects":["node","browser"],"commonjsDialects":["node"]}}"#;

#[test]
fn tshy_output_ties_to_src() -> Result<(), String> {
    let files = [
        ("package.json", TSHY),
        // tshy overrides these.
        (
            "tsconfig.json",
            r#"{"compilerOptions":{"outDir":"dist","rootDir":"."}}"#,
        ),
        ("src/index.ts", ""),
        ("src/channel.ts", ""),
        ("src/channel-node.ts", ""),
        ("src/dir-cjs.cts", ""),
        ("src/dir.ts", ""),
        ("src/browser/only.ts", ""),
        ("src/browser/same.ts", ""),
        ("src/same.ts", ""),
        ("src/esm-only.mts", ""),
    ];
    let overridden = |source: &str| {
        BuildOutput::Unmapped(UnmappedCause::DialectOverride {
            source: source.to_string(),
        })
    };
    for (joined, expected) in [
        ("dist/esm/index.js", source("src/index")),
        ("dist/commonjs/index", source("src/index")),
        (
            "dist/commonjs",
            BuildOutput::Unmapped(UnmappedCause::NoSource),
        ),
        ("dist/esm/node/index.js", source("src/index")),
        ("dist/commonjs/node/index.js", source("src/index")),
        ("dist/node/index.js", source("src/index")),
        ("dist/esm/esm-only.mjs", source("src/esm-only")),
        // The override of one dialect leaves the other builds alone.
        (
            "dist/esm/node/channel.js",
            overridden("src/channel-node.ts"),
        ),
        ("dist/esm/browser/channel.js", source("src/channel")),
        ("dist/commonjs/dir.js", overridden("src/dir-cjs.cts")),
        ("dist/esm/dir.js", source("src/dir")),
        // `src/browser/` and the `browser` dialect share a directory.
        ("dist/esm/browser/only.js", source("src/browser/only")),
        (
            "dist/esm/browser/same.js",
            ambiguous(&["src/browser/same", "src/same"]),
        ),
        (
            "dist/commonjs/browser/index.js",
            BuildOutput::Unmapped(UnmappedCause::UnlistedDialect {
                directory: "dist/commonjs/browser".to_string(),
            }),
        ),
        (
            "dist/esm/index.min.js",
            BuildOutput::Unmapped(UnmappedCause::NoSource),
        ),
        ("test/index.js", BuildOutput::NotBuildOutput),
    ] {
        assert_eq!(locate("tshy", &files, joined)?, expected, "{joined}");
    }
    Ok(())
}

#[test]
fn config_globs_match_as_tsc_reads_them() {
    for (pattern, path, expected) in [
        ("src", "src/a/b.ts", Some(true)),
        ("./src/", "src/a.ts", Some(true)),
        ("src", "srcs/a.ts", Some(false)),
        ("src/**/*", "src/a.ts", Some(true)),
        ("src/*", "src/a/b.ts", Some(false)),
        ("**/*.test.ts", "a.test.ts", Some(true)),
        ("**/*.test.ts", "x/y/a.test.ts", Some(true)),
        ("**/*.test.ts", "x/a.ts", Some(false)),
        ("src/a?.ts", "src/ab.ts", Some(true)),
        ("../src", "src/a.ts", None),
        ("${configDir}/src", "src/a.ts", None),
    ] {
        assert_eq!(glob_matches(pattern, path), expected, "{pattern} {path}");
    }
}

#[test]
fn loaded_paths_marks_pieced_paths_and_skips_types() {
    let read = |text: &str| loaded_paths(text);
    assert_eq!(read("require(\"\" + \"..\")"), [("..".to_string(), true)]);
    assert_eq!(
        read("import('../di' + 'st/x')"),
        [("../dist/x".to_string(), true)]
    );
    assert_eq!(
        read("import A from \"../dist/a\""),
        [("../dist/a".to_string(), false)]
    );
    assert_eq!(read("import type A from \"../dist/a\""), []);
    assert_eq!(read("require(\"\" + name)"), []);
}
