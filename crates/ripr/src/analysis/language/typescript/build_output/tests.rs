#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
//! Build output is tied to a source file only where the project's own
//! configuration leaves one candidate (#21707).

use super::*;
use crate::analysis::language::typescript::tests::{ts_unique_tempdir, ts_write_file};

/// A fixture file's path and text.
type File<'a> = (&'a str, &'a str);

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
    let cases: [(&str, &[File<'_>], &str, &str); 9] = [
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
        (
            "config-dir",
            &[
                (
                    "tsconfig.json",
                    r#"{"include":["${configDir}/src"],"compilerOptions":{"outDir":"${configDir}/dist"}}"#,
                ),
                ("src/index.ts", ""),
            ],
            "dist/index.js",
            "src/index",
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
fn a_build_script_is_followed_to_tsc() -> Result<(), String> {
    for scripts in [
        r#""build":"npm run compile && npm run copy","compile":"tsc","copy":"cp a b""#,
        r#""build":"run-s build:*","build:js":"tsc","build:docs":"typedoc""#,
        r#""build":"node after.js","prebuild":"tsc -p .""#,
        r#""test":"tsc && node --test dist""#,
    ] {
        let package = format!(r#"{{"scripts":{{{scripts}}}}}"#);
        let files = [
            ("tsconfig.json", INFERRED),
            ("package.json", package.as_str()),
            ("src/index.ts", ""),
        ];
        assert_eq!(
            locate("followed", &files, "dist/index.js")?,
            source("src/index"),
            "{scripts}"
        );
    }
    Ok(())
}

#[test]
fn a_layout_holds_while_the_build_runs_tsc() -> Result<(), String> {
    let plain = r#"{"compilerOptions":{"outDir":"dist","rootDir":"src"}}"#;
    let no_emit = r#"{"compilerOptions":{"outDir":"dist","rootDir":"src","noEmit":true}}"#;
    for (config, scripts) in [
        (plain, r#""build":"tsc && vite build web""#),
        (plain, r#""test":"tsc && node --test","dev":"vite""#),
        (INFERRED, r#""test":"tsc && node --test","dev":"vite""#),
        (
            INFERRED,
            r#""test":"tsc && node --test","serve":"webpack serve""#,
        ),
        (no_emit, r#""build":"tsc --noEmit false""#),
    ] {
        let package = format!(r#"{{"scripts":{{{scripts}}}}}"#);
        let files = [
            ("tsconfig.json", config),
            ("package.json", package.as_str()),
            ("src/index.ts", ""),
        ];
        assert_eq!(
            locate("explicit", &files, "dist/index.js")?,
            source("src/index"),
            "{scripts}"
        );
    }
    Ok(())
}

/// An input that imports a file above the package moves `rootDir` there.
#[test]
fn a_source_above_the_package_is_a_candidate() -> Result<(), String> {
    let files = [
        ("packages/a/package.json", "{}"),
        ("packages/a/tsconfig.json", INFERRED),
        ("packages/a/src/main.ts", "import '../../../shared/util.js'"),
        ("packages/a/shared/util.ts", ""),
        ("shared/util.ts", ""),
    ];
    assert_eq!(
        locate("above", &files, "packages/a/dist/shared/util.js")?,
        ambiguous(&["packages/a/shared/util.ts", "shared/util.ts"])
    );
    assert_eq!(
        locate("above", &files, "packages/a/dist/packages/a/src/main.js")?,
        source("packages/a/src/main")
    );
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
    let scripts = |scripts: &str| format!(r#"{{"scripts":{{{scripts}}}}}"#);
    let nested_config = scripts(r#""build":"tsc -p config/tsconfig.json""#);
    let type_check = scripts(r#""build":"rollup -c","typecheck":"tsc""#);
    let types_only = scripts(r#""build":"rollup -c","build:types":"tsc""#);
    let same_script = scripts(r#""build":"tsc && rollup -c""#);
    let unknown_tool = scripts(r#""build":"node ./scripts/make.js""#);
    let elsewhere = scripts(r#""build":"cd packages/a && tsc""#);
    let by_name = scripts(r#""build":"npm run tsc","tsc":"tsc -p tsconfig.esm.json""#);
    let start = scripts(r#""start":"babel lib -d dist && node dist","test":"node --test""#);
    let bundle = scripts(r#""bundle":"webpack --env server","test":"tsc && node --test""#);
    let one_dash = scripts(r#""build":"babel lib -d dist && tsc -noEmit""#);
    let references = scripts(r#""build":"tsc -b --verbose packages/a""#);
    let lint = scripts(r#""build":"node build.mjs","tsc":"tsc","test":"tsc && node --test""#);
    let no_emit = r#"{"include":["src"],"compilerOptions":{"outDir":"dist","noEmit":true}}"#;
    let declarations =
        r#"{"compilerOptions":{"outDir":"dist","rootDir":"src","emitDeclarationOnly":true}}"#;
    let explicit = r#"{"compilerOptions":{"outDir":"dist","rootDir":"src"}}"#;
    let local_base = r#"{"extends":"./base","include":["src"],"exclude":[],"compilerOptions":{"outDir":"dist"}}"#;
    let cases: Vec<(&str, Vec<File<'_>>, BuildOutput)> = vec![
        (
            "nested-config",
            vec![
                ("tsconfig.json", INFERRED),
                ("package.json", &nested_config),
                index,
            ],
            other("build", "tsc -p config/tsconfig.json"),
        ),
        (
            "type-check",
            vec![
                ("tsconfig.json", INFERRED),
                ("package.json", &type_check),
                index,
            ],
            other("build", "rollup"),
        ),
        (
            "types-only",
            vec![
                ("tsconfig.json", INFERRED),
                ("package.json", &types_only),
                index,
            ],
            other("build", "rollup"),
        ),
        (
            "same-script",
            vec![
                ("tsconfig.json", INFERRED),
                ("package.json", &same_script),
                index,
            ],
            other("build", "rollup"),
        ),
        (
            "unknown-tool",
            vec![
                ("tsconfig.json", INFERRED),
                ("package.json", &unknown_tool),
                index,
            ],
            other("build", "node ./scripts/make.js"),
        ),
        (
            "elsewhere",
            vec![
                ("tsconfig.json", INFERRED),
                ("package.json", &elsewhere),
                index,
            ],
            other("build", "tsc in another directory"),
        ),
        (
            "by-name",
            vec![
                ("tsconfig.json", INFERRED),
                ("package.json", &by_name),
                index,
            ],
            other("tsc", "tsc -p tsconfig.esm.json"),
        ),
        (
            "references",
            vec![
                ("tsconfig.json", INFERRED),
                ("package.json", &references),
                index,
            ],
            other("build", "tsc -b packages/a"),
        ),
        (
            "tsc-outside-the-build",
            vec![("tsconfig.json", INFERRED), ("package.json", &lint), index],
            other("build", "node build.mjs"),
        ),
        (
            "start-script",
            vec![("tsconfig.json", INFERRED), ("package.json", &start), index],
            other("start", "babel"),
        ),
        // `server` is an option value here, not the command.
        (
            "webpack-build",
            vec![
                ("tsconfig.json", INFERRED),
                ("package.json", &bundle),
                index,
            ],
            other("bundle", "webpack"),
        ),
        (
            "one-dash",
            vec![
                ("tsconfig.json", explicit),
                ("package.json", &one_dash),
                index,
            ],
            other("build", "babel"),
        ),
        (
            "explicit-bundler",
            vec![
                ("tsconfig.json", explicit),
                ("package.json", &type_check),
                index,
            ],
            other("build", "rollup"),
        ),
        (
            "no-emit",
            vec![("tsconfig.json", no_emit), index],
            BuildOutput::Unmapped(UnmappedCause::NoJavaScript { option: "noEmit" }),
        ),
        (
            "declarations",
            vec![("tsconfig.json", declarations), index],
            BuildOutput::Unmapped(UnmappedCause::NoJavaScript {
                option: "emitDeclarationOnly",
            }),
        ),
        // The base decides where output goes.
        (
            "base-root-dir",
            vec![
                ("tsconfig.json", local_base),
                ("base.json", r#"{"compilerOptions":{"rootDir":"."}}"#),
                index,
            ],
            unknown(),
        ),
        (
            "base-missing",
            vec![("tsconfig.json", local_base), index],
            unknown(),
        ),
        (
            "composite",
            vec![
                (
                    "tsconfig.json",
                    r#"{"include":["src"],"compilerOptions":{"outDir":"dist","composite":true}}"#,
                ),
                index,
            ],
            BuildOutput::Unmapped(UnmappedCause::NoSource),
        ),
        (
            "directory-named-like-a-file",
            vec![
                (
                    "tsconfig.json",
                    r#"{"include":["src/v1.0"],"compilerOptions":{"outDir":"dist"}}"#,
                ),
                ("src/v1.0/index.ts", ""),
                index,
            ],
            unknown(),
        ),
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
            BuildOutput::Unmapped(UnmappedCause::NoSource),
        ),
        (
            "dist/commonjs/deno/index.js",
            BuildOutput::Unmapped(UnmappedCause::UnlistedDialect {
                directory: "dist/commonjs/deno".to_string(),
            }),
        ),
        (
            "dist/esm/index.min.js",
            BuildOutput::Unmapped(UnmappedCause::NoSource),
        ),
        ("test/index.js", BuildOutput::Elsewhere),
        // Not a directory tshy writes: the project's own `tsc` layout answers.
        ("dist/src/index.js", source("src/index")),
    ] {
        assert_eq!(locate("tshy", &files, joined)?, expected, "{joined}");
    }
    Ok(())
}

#[test]
fn include_selects_only_what_tsc_surely_compiles() {
    for (entry, path, expected) in [
        ("src", "src/a/b.ts", true),
        ("./", "src/a.ts", true),
        ("src/a.ts", "src/a.ts", true),
        // `tsc` takes a last part with a dot for a file, never a directory.
        ("src/v1.0", "src/v1.0/a.ts", false),
        // An entry that ends in `**` selects nothing.
        ("src/**", "src/a.ts", false),
        ("**", "a.ts", false),
        ("packages/*/src", "packages/a/src/b/c.ts", true),
        ("src/*", "src/a/b.ts", false),
        ("${configDir}/src", "src/a.ts", true),
        ("${other}/src", "src/a.ts", false),
        ("../src", "src/a.ts", false),
    ] {
        assert_eq!(include_selects(entry, path), expected, "{entry} {path}");
    }
}

#[test]
fn exclude_globs_match_as_tsc_reads_them() {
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
        ("a*b*c.ts", "axbybzc.ts", Some(true)),
        ("a*b*c.ts", "axcyb.ts", Some(false)),
        ("../src", "src/a.ts", None),
        ("${configDir}/src", "src/a.ts", Some(true)),
    ] {
        assert_eq!(glob_matches(pattern, path), expected, "{pattern} {path}");
    }
}

#[test]
fn loaded_paths_marks_pieced_paths_and_skips_types() {
    let read = |text: &str| -> Vec<(String, bool)> {
        loaded_paths(text)
            .into_iter()
            .map(|load| (load.path, load.pieced))
            .collect()
    };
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
    assert_eq!(read("import { type A, type B } from '../dist/a'"), []);
    assert_eq!(read("let a: typeof import('../dist/a')"), []);
    assert_eq!(
        read("import { type A, b } from '../dist/a'"),
        [("../dist/a".to_string(), false)]
    );
}

#[test]
fn a_load_in_a_comment_or_string_is_not_reported() -> Result<(), String> {
    let root = ts_unique_tempdir("untied-load")?;
    ts_write_file(&root.join("src/x.ts"), "")?;
    let load = "require(\"../dist/x\")";
    let read = |text: &str| {
        untied_load_in(&root, Path::new("test/helper.ts"), text).map(|(path, _, _)| path)
    };
    let found = [
        read(load),
        read(&format!("// {load}\n")),
        read(&format!("/* {load} */ const \u{e9} = `{load}`\n")),
        read(&format!("// {load}\nexport const x = {load}\n")),
    ];
    let _ = std::fs::remove_dir_all(&root);
    let path = Some("../dist/x".to_string());
    assert_eq!(found, [path.clone(), None, None, path]);
    Ok(())
}
