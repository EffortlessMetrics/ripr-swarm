#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
//! Build output is tied to a source file only where the project's own
//! configuration and scripts leave one candidate (#21707).

use super::*;
use crate::analysis::language::typescript::tests::{ts_unique_tempdir, ts_write_file};

const EXPLICIT: &str = r#"{"compilerOptions":{"outDir":"dist","rootDir":"src"}}"#;
const INFERRED: &str = r#"{"include":["src"],"compilerOptions":{"outDir":"dist"}}"#;
const BASE: &str = r#"{"include":["src"],"compilerOptions":{"strict":true,"rootDir":"src"}}"#;
const BUILD: &str = r#"{"extends":"./tsconfig.json","compilerOptions":{"outDir":"dist"},"exclude":["**/*.test.ts"]}"#;
const BASE_OUT: &str = r#"{"include":["src"],"compilerOptions":{"outDir":"dist"}}"#;
const BUILD_INHERIT: &str = r#"{"extends":"./tsconfig.json","exclude":["**/*.test.ts"]}"#;

/// Check a table with one case per line: `import | answer | file ; file`. The
/// answer is the source module, the candidates, or the cause's name with the
/// script it blames. A file is `path` or `path = text`, where `EXPLICIT` and
/// `INFERRED` stand for the configs above. A tsconfig.json with no
/// package.json beside it gets one that runs `tsc`.
fn check(table: &str) -> Result<(), String> {
    for row in table.lines().map(str::trim).filter(|row| !row.is_empty()) {
        let mut columns = row.split(" | ");
        let mut column = || columns.next().ok_or_else(|| format!("bad row: {row}"));
        let (joined, expected, files) = (column()?, column()?, column()?);
        let root = ts_unique_tempdir("build-output")?;
        for file in files.split(" ; ") {
            let (path, text) = file.split_once(" = ").unwrap_or((file, ""));
            let text = match text {
                "EXPLICIT" => EXPLICIT,
                "INFERRED" => INFERRED,
                "BASE" => BASE,
                "BUILD" => BUILD,
                "BASE_OUT" => BASE_OUT,
                "BUILD_INHERIT" => BUILD_INHERIT,
                text => text,
            };
            ts_write_file(&root.join(path), text)?;
            let package = path.replace("tsconfig.json", "package.json");
            if package != path && !files.contains(&format!("{package} = ")) {
                ts_write_file(&root.join(package), r#"{"scripts":{"build":"tsc"}}"#)?;
            }
        }
        let (_, located) = locate_in_workspace(&root, joined, |project| {
            std::sync::Arc::new(BuildOutputLayouts::load(&root, project))
        });
        let _ = std::fs::remove_dir_all(&root);
        let answer = match located {
            BuildOutput::Elsewhere => "Elsewhere".to_string(),
            BuildOutput::Source(module) => module,
            BuildOutput::Unmapped(cause) => match cause {
                UnmappedCause::Ambiguous { sources } => sources.join(" or "),
                UnmappedCause::OtherBuild { script, .. } => format!("OtherBuild {script}"),
                UnmappedCause::NoJavaScript { option } => format!("NoJavaScript {option}"),
                UnmappedCause::SharedName { sources } => sources.join(" and "),
                UnmappedCause::MaybeJavaScript { source } => format!("MaybeJavaScript {source}"),
                UnmappedCause::DialectOverride { source } => format!("DialectOverride {source}"),
                UnmappedCause::UnlistedDialect { directory } => {
                    format!("UnlistedDialect {directory}")
                }
                cause => format!("{cause:?}"),
            },
        };
        assert_eq!(answer, expected, "{row}");
    }
    Ok(())
}

/// [`check`] rows `config | answer | scripts` for `../dist/index.js` built
/// from `src/index.ts`.
fn check_scripts(table: &str) -> Result<(), String> {
    let mut rows = String::new();
    for row in table.lines().map(str::trim).filter(|row| !row.is_empty()) {
        let mut columns = row.splitn(3, " | ");
        let mut column = || columns.next().ok_or_else(|| format!("bad row: {row}"));
        let (config, expected, scripts) = (column()?, column()?, column()?);
        rows.push_str(&format!(
            "dist/index.js | {expected} | tsconfig.json = {config} ; src/index.ts \
             ; package.json = {{\"scripts\":{{{scripts}}}}} \
             ; types.json = {{\"compilerOptions\":{{\"outDir\":\"types\"}}}} \
             ; other.json = {{\"compilerOptions\":{{\"outDir\":\"dist\"}}}} \
             ; bundle.mjs = import {{ build }} from 'esbuild'; build({{ outfile: 'dist/index.js' }})\n"
        ));
    }
    check(&rows)
}

#[test]
fn unset_root_dir_ties_the_one_possible_source() -> Result<(), String> {
    // The inputs can sit deeper than `include` says (`src/lib`). An input that
    // imports a file above `src`, and TypeScript 6, keep the `src/` part. A
    // base inside a package cannot narrow this project's inputs. An input that
    // imports a file above the package moves `rootDir` there (the last rows).
    check(
        r#"
        dist/index.js | src/index | tsconfig.json = INFERRED ; src/index.ts
        dist | src/index | tsconfig.json = INFERRED ; src/index.ts
        dist/b/c.js | src/lib/b/c | tsconfig.json = INFERRED ; src/lib/a.ts ; src/lib/b/c.ts
        dist/src/index.js | src/index | tsconfig.json = INFERRED ; src/index.ts ; version.ts
        dist/types | src/types/index | tsconfig.json = INFERRED ; src/types/index.ts ; src/a.ts
        dist/types | src/types.ts or src/types/index.ts | tsconfig.json = INFERRED ; src/types/index.ts ; src/types.ts
        dist/core | lib/core | tsconfig.json = {"extends":"@org/config","include":["lib"],"compilerOptions":{"outDir":"dist","allowJs":true}} ; lib/core.ts ; lib/vocabularies/core/index.ts
        dist/index.js | src/index | tsconfig.json = {"include":["${configDir}/src"],"compilerOptions":{"outDir":"${configDir}/dist"}} ; src/index.ts
        dist/index.js | src/index | tsconfig.json = {"exclude":["**/*.test.ts","scripts"],"compilerOptions":{"outDir":"dist"}} ; src/index.ts ; scripts/run.ts ; test/index.test.ts
        packages/a/dist/index.js | packages/a/src/index | package.json = {} ; packages/a/tsconfig.json = {"extends":"../../tsconfig.base.json","include":["src"],"compilerOptions":{"outDir":"dist"}} ; tsconfig.base.json = {"compilerOptions":{"strict":true}} ; packages/a/src/index.ts
        dist/a.js | src/a | tsconfig.json = {"include":["src"],"compilerOptions":{"outDir":"dist","allowJs":true}} ; src/a.js ; src/index.ts
        packages/a/dist/shared/util.js | packages/a/shared/util.ts or shared/util.ts | packages/a/tsconfig.json = INFERRED ; packages/a/src/main.ts ; packages/a/shared/util.ts ; shared/util.ts
        packages/a/dist/packages/a/src/main.js | packages/a/src/main | packages/a/tsconfig.json = INFERRED ; packages/a/src/main.ts ; packages/a/shared/util.ts ; shared/util.ts
        "#,
    )
}

#[test]
fn a_layout_holds_while_every_build_step_is_known() -> Result<(), String> {
    // The seventh row is ajv: the copy adds `dist/refs`, and nothing runs the
    // bundle.
    check_scripts(
        r#"
        INFERRED | src/index | "build":"npm run compile && npm run copy","compile":"tsc","copy":"cp a.json b"
        INFERRED | src/index | "build":"run-s build:*","build:js":"tsc","build:docs":"typedoc"
        INFERRED | src/index | "prebuild":"rimraf dist","build":"NODE_ENV=x npx tsc -p ."
        INFERRED | src/index | "build":"tsc && prettier --write \"dist/**/*.{js,ts}\""
        INFERRED | src/index | "test":"tsc && node --test dist","dev":"vite"
        INFERRED | src/index | "test":"tsc && node --test","serve":"webpack serve"
        INFERRED | src/index | "build":"rm -rf dist && tsc && cp -r lib/refs dist","bundle":"rollup -c"
        INFERRED | src/index | "build":"tsc && esbuild src/sw.ts --bundle --outfile=public/sw.js"
        INFERRED | src/index | "build":"tsc && tsc -p types.json"
        INFERRED | src/index | "build":"tsc >/dev/null","prepare":"is-ci || lefthook install"
        INFERRED | src/index | "build":"if [ -d dist ]; then rm -rf dist; fi && tsc && copyfiles -u 1 src/**/*.json LICENSE dist"
        INFERRED | src/index | "build":"tsc","build:site":"vite build --outDir site"
        INFERRED | src/index | "build":"tsc","build:watch":"npm run build -- -w","build:dev":"yarn build -w"
        INFERRED | src/index | "build":"npm run compile -- --pretty","compile":"tsc"
        INFERRED | src/index | "build":"tsc","test":"node --import tsx/esm --test test/*.ts && eslint ."
        INFERRED | src/index | "build":"tsc","prepare":"husky install > /dev/null 2>&1 || true"
        EXPLICIT | src/index | "build":"tsc && vite build web"
        EXPLICIT | src/index | "lint":"eslint ."
        {"compilerOptions":{"outDir":"dist","rootDir":"src","noEmit":true}} | src/index | "build":"tsc --noEmit false"
        "#,
    )
}

/// One step that can write the file and is not `tsc` on this config is enough.
#[test]
fn a_layout_is_refused_when_another_step_can_write_the_file() -> Result<(), String> {
    // Nothing runs the `start` row's script, but its text says where it writes.
    check_scripts(
        r#"
        INFERRED | OtherBuild bundle | "build":"tsc && npm run bundle","bundle":"esbuild a.ts --outfile=dist/index.js"
        INFERRED | OtherBuild postbuild | "build":"tsc","postbuild":"esbuild a.ts --outfile=dist/index.js"
        INFERRED | OtherBuild prepare | "build":"tsc","prepare":"esbuild a.ts --outdir=dist"
        INFERRED | OtherBuild compile | "build":"tsc","compile":"rollup -c"
        INFERRED | OtherBuild build | "build":"tsc && node bundle.mjs"
        INFERRED | OtherBuild build | "build":"tsc && tsc -p other.json"
        INFERRED | OtherBuild build | "build":"tsc --allowJs"
        INFERRED | OtherBuild build | "build":"npm run compile -- --rootDir .","compile":"tsc"
        INFERRED | OtherBuild build | "build":"yarn compile --rootDir .","compile":"tsc"
        INFERRED | OtherBuild build | "build":"run-s 'compile -- --rootDir .'","compile":"tsc"
        INFERRED | OtherBuild build | "build":"tsc && mv dist/a.js dist/index.js"
        INFERRED | OtherBuild build | "build":"tsc && cat a.js > dist/index.js"
        INFERRED | OtherBuild build | "build":"tsc && cp hand/index.js dist"
        INFERRED | OtherBuild build | "build":"tsc && cp -r hand/. dist"
        INFERRED | OtherBuild build | "build":"tsc && cp -rt dist hand/."
        INFERRED | OtherBuild build | "build":"tsc && esbuild a.ts --outfile=\"dist/index.js\""
        INFERRED | OtherBuild build | "build":"tsc && npm run build --workspaces"
        INFERRED | OtherBuild build | "build":"tsc && npm run build -w=web"
        INFERRED | OtherBuild build | "build":"tsc && ./scripts/test"
        INFERRED | OtherBuild build | "build":"tsc && bun build a.ts --outfile=dist/index.js"
        INFERRED | OtherBuild build | "build":"tsc && node make.mjs --test"
        INFERRED | OtherBuild package | "build":"tsc","package":"node bundle.mjs"
        INFERRED | OtherBuild test | "build":"tsc","test":"node bundle.mjs && node --test"
        INFERRED | OtherBuild build | "build":"rollup -c","typecheck":"tsc"
        INFERRED | OtherBuild build | "build":"cd packages/a && tsc"
        INFERRED | OtherBuild tsc | "build":"npm run tsc","tsc":"tsc -p tsconfig.esm.json"
        INFERRED | OtherBuild build | "build":"tsc -b --verbose packages/a"
        INFERRED | OtherBuild start | "test":"tsc","start":"babel lib -d dist && node dist"
        EXPLICIT | OtherBuild build | "build":"babel lib -d dist && tsc -noEmit"
        INFERRED | NotBuilt | "lint":"eslint ."
        "#,
    )
}

/// Below the workspace root a stated `rootDir` was never followed before, so
/// it needs the same evidence. tshy output does too.
#[test]
fn a_package_or_tshy_layout_needs_known_steps() -> Result<(), String> {
    check(
        r#"
        a/dist/index.js | a/src/index | a/tsconfig.json = EXPLICIT ; a/src/index.ts
        a/dist/index.js | OtherBuild build | a/tsconfig.json = EXPLICIT ; a/src/index.ts ; a/package.json = {"scripts":{"build":"node bundle.mjs"}}
        a/dist/index.js | OtherBuild build | a/tsconfig.json = EXPLICIT ; a/src/index.ts ; a/package.json = {"scripts":{"build":"sh build.sh"}}
        lib/a/dist/index.js | lib/a/src/index | package.json = {} ; lib/a/tsconfig.json = EXPLICIT ; lib/a/src/index.ts
        dist/index | OtherBuild build | tsconfig.json = INFERRED ; src/index.ts ; package.json = {"scripts":{"build":"tsc && cp hand.js dist/index.js"}}
        dist/esm/index.js | src/index | src/index.ts ; package.json = {"tshy":{},"scripts":{"prepare":"tshy && esbuild a.ts --outfile=dist/esm/index.min.js"}}
        dist/esm/index.js | OtherBuild build | src/index.ts ; package.json = {"tshy":{},"scripts":{"build":"tshy && esbuild a.ts --outfile=dist/esm/index.js"}}
        "#,
    )
}

#[test]
fn unset_root_dir_with_two_candidates_or_unknown_inputs_is_not_tied() -> Result<(), String> {
    // `allowJs` lets a root-level script be the source, a base can set the
    // inputs, `rootDir` and what is written, and a last part with a dot names
    // no directory.
    check(
        r#"
        dist/index.js | NoJavaScript noEmit | src/index.ts ; tsconfig.json = {"include":["src"],"compilerOptions":{"outDir":"dist","noEmit":true}}
        dist/index.js | NoJavaScript emitDeclarationOnly | src/index.ts ; tsconfig.json = {"compilerOptions":{"outDir":"dist","rootDir":"src","emitDeclarationOnly":true}}
        dist/index.js | NoJavaScript emitDeclarationOnly | src/index.ts ; tsconfig.json = {"extends":"./base","include":["src"],"exclude":[],"compilerOptions":{"outDir":"dist"}} ; base.json = {"compilerOptions":{"emitDeclarationOnly":true}}
        dist/index.js | InputsUnknown | src/index.ts ; tsconfig.json = {"extends":"./base","include":["src"],"exclude":[],"compilerOptions":{"outDir":"dist"}} ; base.json = {"compilerOptions":{"rootDir":"."}}
        dist/index.js | InputsUnknown | src/index.ts ; tsconfig.json = {"extends":"./base","include":["src"],"exclude":[],"compilerOptions":{"outDir":"dist"}}
        dist/index.js | InputsUnknown | src/index.ts ; tsconfig.json = {"extends":"./base","include":["src"],"compilerOptions":{"outDir":"dist"}} ; base.json = {"exclude":["src/a.ts"]}
        dist/index.js | InputsUnknown | src/index.ts ; tsconfig.json = {"extends":"@org/config","compilerOptions":{"outDir":"dist"}}
        dist/index.js | InputsUnknown | src/index.ts ; tsconfig.json = {"include":["src/v1.0"],"compilerOptions":{"outDir":"dist"}} ; src/v1.0/index.ts
        dist/index.js | InputsUnknown | index.ts ; tsconfig.json = INFERRED
        dist/index.js | NoSource | src/index.ts ; tsconfig.json = {"include":["src"],"compilerOptions":{"outDir":"dist","composite":true}}
        dist/index.js | NoSource | src/main.ts ; tsconfig.json = INFERRED
        dist/index.js | src/index.ts and src/index.mjs | src/index.ts ; src/index.mjs ; tsconfig.json = INFERRED
        dist/index.js | src/index.ts or index.ts | src/index.ts ; index.ts ; tsconfig.json = INFERRED
        dist/index.js | src/index.ts or index.js | src/index.ts ; index.js ; tsconfig.json = {"include":["src"],"compilerOptions":{"outDir":"dist","allowJs":true}}
        dist/index.js | src/index.ts or src/index.tsx | src/index.ts ; src/index.tsx ; tsconfig.json = INFERRED
        dist/a.js | MaybeJavaScript src/a.js | src/index.ts ; src/a.js ; tsconfig.json = {"extends":"@org/config","include":["src"],"exclude":[],"compilerOptions":{"outDir":"dist"}}
        dist/index.js | NoLayout { directory: "dist" } | src/index.ts
        lib/index.js | OtherBuild build | src/index.ts ; package.json = {"scripts":{"build":"make"}}
        "#,
    )
}

/// tshy overrides the project's `outDir` and `rootDir`, except in directories
/// it does not write (the last row). The override of one dialect leaves the
/// other builds alone.
#[test]
fn tshy_output_ties_to_src() -> Result<(), String> {
    let files = r#"package.json = {"tshy":{"esmDialects":["node","browser"],"commonjsDialects":["node"]}} ; tsconfig.json = {"compilerOptions":{"outDir":"dist","rootDir":"."}} ; src/index.ts ; src/channel.ts ; src/channel-node.ts ; src/dir-cjs.cts ; src/dir.ts ; src/browser/only.ts ; src/browser/same.ts ; src/same.ts ; src/esm-only.mts"#;
    let rows = "dist/esm/index.js | src/index
        dist/commonjs/index | src/index
        dist/commonjs | src/index
        dist/esm/node/index.js | src/index
        dist/commonjs/node/index.js | src/index
        dist/node/index.js | src/index
        dist/esm/esm-only.mjs | src/esm-only
        dist/esm/node/channel.js | DialectOverride src/channel-node.ts
        dist/esm/browser/channel.js | src/channel
        dist/commonjs/dir.js | DialectOverride src/dir-cjs.cts
        dist/esm/dir.js | src/dir
        dist/esm/browser/only.js | src/browser/only
        dist/esm/browser/same.js | src/browser/same or src/same
        dist/commonjs/browser/index.js | NoSource
        dist/commonjs/deno/index.js | UnlistedDialect dist/commonjs/deno
        dist/esm/index.min.js | NoSource
        test/index.js | Elsewhere
        dist/src/index.js | src/index";
    let rows: Vec<String> = rows.lines().map(|row| format!("{row} | {files}")).collect();
    check(&rows.join("\n"))
}

#[test]
fn include_selects_only_what_tsc_surely_compiles() {
    // The last column: whether the entry can select a file below that path.
    for (entry, path, selects, leads) in [
        ("src", "src/a/b.ts", true, true),
        ("./", "src/a.ts", true, true),
        ("src/a.ts", "src/a.ts", true, true),
        // `tsc` takes a last part with a dot for a file, never a directory.
        ("src/v1.0", "src/v1.0/a.ts", false, true),
        // An entry that ends in `**` selects nothing.
        ("src/**", "src/a.ts", false, true),
        ("**", "a.ts", false, true),
        ("**/*", "target", true, true),
        ("packages/*/src", "packages/a/src/b/c.ts", true, true),
        ("packages/a/src", "packages", false, true),
        ("packages/a", "packages/b", false, false),
        ("src", "target", false, false),
        ("src/*", "src/a/b.ts", false, true),
        ("${configDir}/src", "src/a.ts", true, true),
        ("${other}/src", "src/a.ts", false, false),
        ("../src", "src/a.ts", false, true),
    ] {
        let read = (include_selects(entry, path), include_leads_to(entry, path));
        assert_eq!(read, (selects, leads), "{entry} {path}");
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
    for (text, expected) in [
        ("require(\"\" + \"..\")", Some(("..", true))),
        ("import('../di' + 'st/x')", Some(("../dist/x", true))),
        ("import A from \"../dist/a\"", Some(("../dist/a", false))),
        (
            "import { type A, b } from '../dist/a'",
            Some(("../dist/a", false)),
        ),
        ("import type A from \"../dist/a\"", None),
        ("import { type A, type B } from '../dist/a'", None),
        ("let a: typeof import('../dist/a')", None),
        ("require(\"\" + name)", None),
    ] {
        let loads = loaded_paths(text);
        let read: Vec<_> = loads.iter().map(|l| (l.path.as_str(), l.pieced)).collect();
        assert_eq!(read, Vec::from_iter(expected), "{text}");
    }
}

/// `tsc -p` / `tsc -b` / matching CLI `outDir` use that project file (#22095).
#[test]
fn alternate_project_files_tie_build_output() -> Result<(), String> {
    check(
        r#"
        dist/index.js | src/index | tsconfig.json = BASE ; tsconfig.build.json = BUILD ; src/index.ts ; test/app.test.ts ; package.json = {"scripts":{"build":"tsc -p tsconfig.build.json"}}
        dist/index.js | src/index | tsconfig.json = BASE ; tsconfig.build.json = BUILD ; src/index.ts ; package.json = {"scripts":{"build":"tsc -b tsconfig.build.json"}}
        dist/index.js | src/index | tsconfig.json = INFERRED ; src/index.ts ; package.json = {"scripts":{"build":"tsc --outDir dist"}}
        dist/index.js | src/index | tsconfig.json = EXPLICIT ; src/index.ts ; package.json = {"scripts":{"build":"tsc --outDir dist --rootDir src"}}
        dist/index.js | NotBuilt | tsconfig.json = INFERRED ; src/index.ts ; package.json = {"scripts":{"build":"tsc --outDir build"}}
        dist/index.js | OtherBuild build | tsconfig.json = INFERRED ; src/index.ts ; other.json = {"compilerOptions":{"outDir":"dist"}} ; package.json = {"scripts":{"build":"tsc && tsc -p other.json"}}
        dist/index.js | OtherBuild build | tsconfig.json = BASE ; tsconfig.build.json = BUILD ; tsconfig.release.json = {"extends":"./tsconfig.json","compilerOptions":{"outDir":"dist"}} ; src/index.ts ; package.json = {"scripts":{"build":"tsc -p tsconfig.build.json && tsc -p tsconfig.release.json"}}
        dist/index.js | OtherBuild build | tsconfig.json = BASE ; tsconfig.build.json = BUILD ; src/index.ts ; package.json = {"scripts":{"build":"tsc -p tsconfig.build.json && cp hand/index.js dist"}}
        dist/index.js | OtherBuild build | tsconfig.json = BASE ; src/index.ts ; package.json = {"scripts":{"build":"tsc -p missing.json"}}
        dist/index.js | OtherBuild build | tsconfig.json = {"extends":"@org/config","include":["src"],"compilerOptions":{"outDir":"dist"}} ; src/index.ts ; package.json = {"scripts":{"build":"tsc -p tsconfig.json"}}
        dist/index.js | src/index | tsconfig.json = BASE_OUT ; tsconfig.build.json = BUILD_INHERIT ; src/index.ts ; package.json = {"scripts":{"build":"tsc -p tsconfig.build.json"}}
        dist/index.js | src/index | tsconfig.json = BASE_OUT ; tsconfig.build.json = BUILD_INHERIT ; src/index.ts ; package.json = {"scripts":{"build":"tsc -p tsconfig.build.json","test":"tsc -p tsconfig.build.json"}}
        config/dist/index.js | src/index | config/tsconfig.build.json = {"compilerOptions":{"outDir":"dist","rootDir":"../src"}} ; src/index.ts ; package.json = {"scripts":{"build":"tsc -p config/tsconfig.build.json"}}
        dist/index.js | OtherBuild build | tsconfig.json = {"references":[{"path":"./other"}],"include":["src"],"compilerOptions":{"outDir":"dist","rootDir":"src"}} ; src/index.ts ; package.json = {"scripts":{"build":"tsc -b tsconfig.json"}}
        dist/index.js | OtherBuild build | tsconfig.json = INFERRED ; src/index.ts ; package.json = {"scripts":{"build":"tsc -p"}}
        dist/index.js | src/index | tsconfig.json = {"extends":["./a.json","./b.json"],"include":["src"]} ; a.json = {"compilerOptions":{"outDir":"build","rootDir":"src"}} ; b.json = {"compilerOptions":{"outDir":"dist","rootDir":"src"}} ; src/index.ts ; package.json = {"scripts":{"build":"tsc"}}
        config/dist/index.js | src/index | tsconfig.build.json = {"extends":"./config/base.json","include":["src"]} ; config/base.json = {"compilerOptions":{"outDir":"dist","rootDir":"../src"}} ; src/index.ts ; package.json = {"scripts":{"build":"tsc -p tsconfig.build.json"}}
        dist/index.js | OtherBuild build | tsconfig.json = BASE ; tsconfig.build.json = BUILD ; src/index.ts ; package.json = {"scripts":{"build":"tsc -p tsconfig.build.json && tsup src/index.ts"}}
        dist/esm/index.js | src/index | tsconfig.esm.json = {"compilerOptions":{"outDir":"dist/esm","rootDir":"src"}} ; tsconfig.cjs.json = {"compilerOptions":{"outDir":"dist/cjs","rootDir":"src"}} ; src/index.ts ; package.json = {"scripts":{"build":"tsc -p tsconfig.esm.json && tsc -p tsconfig.cjs.json"}}
        dist/cjs/index.js | src/index | tsconfig.esm.json = {"compilerOptions":{"outDir":"dist/esm","rootDir":"src"}} ; tsconfig.cjs.json = {"compilerOptions":{"outDir":"dist/cjs","rootDir":"src"}} ; src/index.ts ; package.json = {"scripts":{"build":"tsc -p tsconfig.esm.json && tsc -p tsconfig.cjs.json"}}
        dist/index.js | OtherBuild build | tsconfig.json = BASE ; tsconfig.build.json = BUILD ; src/index.ts ; package.json = {"scripts":{"build":"tsc -b . tsconfig.build.json"}}
        "#,
    )
}

/// jsdiff's tests load `libesm/`, which is build output only by the word of the
/// script that writes it (#23663).
#[test]
fn a_directory_that_a_script_names_is_build_output() -> Result<(), String> {
    check(
        r#"
        libesm/diff/line.js | OtherBuild generate-esm | tsconfig.json = {"compilerOptions":{"rootDir":"src/"}} ; src/diff/line.ts ; package.json = {"scripts":{"build":"yarn generate-esm","generate-esm":"yarn tsc --module nodenext --outDir libesm"}}
        libesm | OtherBuild build | tsconfig.json = BASE ; src/index.ts ; package.json = {"scripts":{"build":"tsc --outDir ./libesm/"}}
        es/index.js | OtherBuild build | src/index.js ; package.json = {"scripts":{"build":"babel src --out-dir es"}}
        bundle/app.js | OtherBuild build | src/index.js ; package.json = {"scripts":{"build":"esbuild src/index.js --bundle --outfile=bundle/app.js"}}
        dist/index.js | src/index | tsconfig.json = INFERRED ; src/index.ts ; package.json = {"scripts":{"build":"tsc && tsc --outDir dist-esm --module esnext"}}
        dist-esm/index.js | OtherBuild build | tsconfig.json = INFERRED ; src/index.ts ; package.json = {"scripts":{"build":"tsc && tsc --outDir dist-esm --module esnext"}}
        dist/esm/index.js | OtherBuild build | tsconfig.json = INFERRED ; src/index.ts ; package.json = {"scripts":{"build":"tsc && tsc --outDir dist/esm --module esnext"}}
        libesm2/index.js | Elsewhere | tsconfig.json = BASE ; src/index.ts ; package.json = {"scripts":{"build":"tsc --outDir libesm"}}
        helpers/gone.js | Elsewhere | tsconfig.json = BASE ; src/index.ts ; package.json = {"scripts":{"build":"tsc --outDir . && tsc --outDir $OUT"}}
        data/table.js | Elsewhere | src/index.js ; package.json = {"scripts":{"build":"node make.js > data/table.json"}}
        "#,
    )
}

#[test]
fn a_load_in_a_comment_or_string_is_not_reported() -> Result<(), String> {
    let root = ts_unique_tempdir("untied-load")?;
    ts_write_file(&root.join("src/x.ts"), "")?;
    let load = "require(\"../dist/x\")";
    let read = |text: &str| {
        build_loads_in(&root, Path::new("test/helper.ts"), text)
            .untied
            .map(|(path, _, _)| path)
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
