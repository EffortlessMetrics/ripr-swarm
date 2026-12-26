//! #20821: a runner config that aliases a workspace module to a stub makes
//! every governed test load the stub, so the real module is not credited.
//! Every withheld case has a credited twin whose alias names the real source.

#![cfg(feature = "lang-typescript")]

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const OWNER: &str = "export function f(x: number): number {\n  if (x >= 10) {\n    return x * 2;\n  }\n  return x + 1;\n}\n";
const STUB: &str = "export const f = (x: number): number => (x > 10 ? 22 : 11);\n";
const SPEC: &str =
    "it('doubles', () => {\n  expect(f(11)).toBe(22);\n  expect(f(10)).toBe(11);\n});\n";
const ROOT_MANIFEST: &str = r#"{"name":"root","private":true,"workspaces":["packages/*"],"devDependencies":{"vitest":"^3","jest":"^30"}}"#;

struct Workspace(PathBuf);

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The class of the changed `if` in `owner_file` for a workspace of `files`.
fn class_of(owner_file: &str, files: &[(&str, &str)]) -> Result<String, String> {
    let finding = finding_of(owner_file, files)?;
    finding["classification"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("no classification: {finding}"))
}

fn finding_of(owner_file: &str, files: &[(&str, &str)]) -> Result<serde_json::Value, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-ts-alias-stub-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let workspace = Workspace(root);
    let root = &workspace.0;
    let diff = format!(
        "diff --git a/{owner_file} b/{owner_file}\n--- a/{owner_file}\n+++ b/{owner_file}\n@@ -1,3 +1,3 @@\n export function f(x: number): number {{\n-  if (x > 10) {{\n+  if (x >= 10) {{\n     return x * 2;\n"
    );
    let fixed = [
        ("ripr.toml", "[languages]\nenabled = ['typescript']\n"),
        ("change.diff", diff.as_str()),
        (owner_file, OWNER),
    ];
    for (name, body) in fixed.iter().chain(files) {
        let path = root.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(path, body).map_err(|error| error.to_string())?;
    }
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(root)
        .args(["check", "--quiet", "--format", "json", "--root", "."])
        .args(["--diff", "change.diff"])
        .output()
        .map_err(|error| error.to_string())?;
    let report: serde_json::Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("{error}: {}", String::from_utf8_lossy(&output.stderr)))?;
    match report["findings"].as_array().map(Vec::as_slice) {
        Some([finding]) => Ok(finding.clone()),
        other => Err(format!("expected one finding: {other:?}")),
    }
}

/// A monorepo whose package `b` tests `@scope/a` under `config`.
fn cross_package(
    runner: &str,
    config: (&str, &str),
    manifest_extra: &str,
) -> Result<String, String> {
    let spec = format!("{runner}import {{ f }} from '@scope/a';\n{SPEC}");
    let manifest = format!(r#"{{"name":"@scope/b"{manifest_extra}}}"#);
    class_of(
        "packages/a/src/index.ts",
        &[
            ("package.json", ROOT_MANIFEST),
            (
                "packages/a/package.json",
                r#"{"name":"@scope/a","main":"src/index.ts"}"#,
            ),
            ("packages/b/package.json", &manifest),
            ("packages/b/test/stub-a.ts", STUB),
            ("packages/b/test/b.test.ts", &spec),
            config,
        ],
    )
}

const VITEST: &str = "import { expect, it } from 'vitest';\n";

fn expect_class(label: &str, credited: bool, class: &str) -> Result<(), String> {
    if (class == "exposed") == credited {
        return Ok(());
    }
    Err(format!(
        "{label}: credited should be {credited}, got {class}"
    ))
}

#[test]
fn a_vitest_alias_onto_a_stub_withholds_and_one_onto_the_source_does_not() -> Result<(), String> {
    let forms = [
        "resolve: { alias: { '@scope/a': '@TARGET@' } }",
        "test: { alias: { '@scope/a': new URL('@TARGET@', import.meta.url).pathname } }",
        "resolve: { alias: [{ find: '@scope/a', replacement: resolve(__dirname, '@TARGET@') }] }",
        "resolve: { alias: [{ find: /^@scope\\/a$/, replacement: fileURLToPath(new URL('@TARGET@', import.meta.url)) }] }",
        "resolve: { alias: { '@scope/a': `${__dirname}/@TARGET@` } }",
    ];
    for form in forms {
        for (target, credited) in [("./test/stub-a.ts", false), ("../a/src/index.ts", true)] {
            let config = format!(
                "import {{ defineConfig }} from 'vitest/config';\nexport default defineConfig({{ {} }});\n",
                form.replace("@TARGET@", target)
            );
            let class = cross_package(VITEST, ("packages/b/vitest.config.ts", &config), "")?;
            expect_class(&config, credited, &class)?;
        }
    }
    Ok(())
}

#[test]
fn a_jest_name_mapper_onto_a_stub_withholds_and_one_onto_the_source_does_not() -> Result<(), String>
{
    for (target, credited) in [
        ("<rootDir>/test/stub-a.ts", false),
        ("<rootDir>/../a/src", true),
    ] {
        let mapper = format!(r#""moduleNameMapper":{{"^@scope/a$":"{target}"}}"#);
        let manifest = format!(r#","jest":{{{mapper}}}"#);
        let class = cross_package("", ("packages/b/README.md", ""), &manifest)?;
        expect_class("package.json", credited, &class)?;
        let source = format!("module.exports = {{{mapper}}};\n");
        let class = cross_package("", ("packages/b/jest.config.js", &source), "")?;
        expect_class("jest.config.js", credited, &class)?;
    }
    Ok(())
}

#[test]
fn an_alias_that_proves_no_stub_keeps_the_credit() -> Result<(), String> {
    for config in [
        // Another module.
        "export default { resolve: { alias: { '@scope/other': './test/stub-a.ts' } } };\n",
        // A target that names no file, and one that is not readable.
        "export default { resolve: { alias: { '@scope/a': './test/missing.ts' } } };\n",
        "export default { resolve: { alias: { '@scope/a': target } } };\n",
    ] {
        let class = cross_package(VITEST, ("packages/b/vitest.config.ts", config), "")?;
        expect_class(config, true, &class)?;
    }
    // A config of another package does not govern this test.
    let sibling = "export default { resolve: { alias: { '@scope/a': '../b/test/stub-a.ts' } } };\n";
    let class = cross_package(VITEST, ("packages/c/vitest.config.ts", sibling), "")?;
    expect_class("sibling package", true, &class)
}

/// One package whose `@/*` maps to `src/*`, tested under `mapper`.
fn own_alias(mapper: &str, stub: &str) -> Result<String, String> {
    let config = format!("module.exports = {{ moduleNameMapper: {{ {mapper} }} }};\n");
    let spec = format!("import {{ f }} from '@/api';\n{SPEC}");
    class_of(
        "src/api.ts",
        &[
            (
                "package.json",
                r#"{"name":"app","devDependencies":{"jest":"^30"}}"#,
            ),
            (
                "tsconfig.json",
                r#"{"compilerOptions":{"baseUrl":".","paths":{"@/*":["src/*"]}}}"#,
            ),
            ("jest.config.js", &config),
            ("test/api-stub.ts", stub),
            ("test/api.test.ts", &spec),
        ],
    )
}

#[test]
fn the_first_matching_mapper_entry_decides_for_a_paths_alias() -> Result<(), String> {
    let catch_all = "'^@/(.*)$': '<rootDir>/src/$1'";
    let stubbed = "'^@/api$': '<rootDir>/test/api-stub.ts'";
    expect_class("catch-all", true, &own_alias(catch_all, STUB)?)?;
    let first = own_alias(&format!("{stubbed}, {catch_all}"), STUB)?;
    expect_class("stub first", false, &first)?;
    let last = own_alias(&format!("{catch_all}, {stubbed}"), STUB)?;
    expect_class("stub never reached", true, &last)?;
    // An entry that re-exports the real module still loads it.
    let entry = own_alias(stubbed, "export * from '../src/api';\n")?;
    expect_class("re-exporting entry", true, &entry)
}

#[test]
fn the_finding_names_the_alias_that_replaces_the_module() -> Result<(), String> {
    let spec = format!("{VITEST}import {{ f }} from '@scope/a';\n{SPEC}");
    let finding = finding_of(
        "packages/a/src/index.ts",
        &[
            ("package.json", ROOT_MANIFEST),
            (
                "packages/a/package.json",
                r#"{"name":"@scope/a","main":"src/index.ts"}"#,
            ),
            ("packages/b/package.json", r#"{"name":"@scope/b"}"#),
            ("packages/b/test/stub-a.ts", STUB),
            ("packages/b/test/b.test.ts", &spec),
            (
                "packages/b/vitest.config.ts",
                "export default {\n  resolve: { alias: { '@scope/a': './test/stub-a.ts' } },\n};\n",
            ),
        ],
    )?
    .to_string();
    if !finding.contains("`packages/b/vitest.config.ts:2` replaces that module for this test")
        || finding.contains("does not map it to exactly one source file")
    {
        return Err(format!("the finding must name the alias: {finding}"));
    }
    Ok(())
}

/// #20900: the manifest maps the package to one file, so the finding must not
/// send the reader to it. What is missing is a call ripr can follow.
#[test]
fn a_resolved_package_import_without_a_call_names_the_call_not_the_manifest() -> Result<(), String>
{
    let spec = format!(
        "{VITEST}import {{ f }} from '@scope/a';\nconst wrap = (g: any) => g;\nit('doubles', () => {{\n  expect(wrap(f)(10)).toBe(20);\n}});\n"
    );
    let finding_with = |main: &str| {
        let manifest = format!(r#"{{"name":"@scope/a","main":"{main}"}}"#);
        finding_of(
            "packages/a/src/index.ts",
            &[
                ("package.json", ROOT_MANIFEST),
                ("packages/a/package.json", &manifest),
                ("packages/b/package.json", r#"{"name":"@scope/b"}"#),
                ("packages/b/test/b.test.ts", &spec),
            ],
        )
        .map(|finding| finding.to_string())
    };
    let resolved = finding_with("src/index.ts")?;
    assert!(resolved.contains("static_unknown"), "{resolved}");
    assert!(
        resolved.contains(
            "ripr found no call of `f` from `packages/a/src/index` that it can follow in that test"
        ),
        "{resolved}"
    );
    assert!(!resolved.contains("exactly one source file"), "{resolved}");
    // Control: a manifest that names no source file is still the cause.
    let unresolved = finding_with("lib/missing.js")?;
    assert!(
        unresolved.contains("does not map it to exactly one source file"),
        "{unresolved}"
    );
    Ok(())
}

/// The finding for `f` in `packages/a/src/f.ts`, imported by a test of package
/// `b` through `@scope/a`, whose entry module is `index`.
fn through_index(index: &str, more: &[(&str, &str)], spec: &str) -> Result<String, String> {
    let spec = format!("{VITEST}{spec}");
    let mut files = vec![
        ("package.json", ROOT_MANIFEST),
        (
            "packages/a/package.json",
            r#"{"name":"@scope/a","main":"src/index.ts"}"#,
        ),
        ("packages/a/src/index.ts", index),
        ("packages/b/package.json", r#"{"name":"@scope/b"}"#),
        ("packages/b/test/b.test.ts", spec.as_str()),
    ];
    files.extend_from_slice(more);
    finding_of("packages/a/src/f.ts", &files).map(|finding| finding.to_string())
}

/// A test that already calls the function is never told that no call was found
/// or to call it. The reason ripr cannot follow the call is left open.
#[test]
fn a_resolved_package_import_that_is_called_is_not_told_to_call_it() -> Result<(), String> {
    let call = "it('f', () => {\n  expect(f(10)).toBe(1);\n});\n";
    let import = "import { f } from '@scope/a';\n";
    let reexport = "export { f } from './f';\n";
    let mocked = format!(
        "{import}import {{ vi }} from 'vitest';\nvi.mock('../../a/src/f', () => ({{ f: () => 1 }}));\n{call}"
    );
    let renamed = mocked
        .replace("{ f } from", "{ f as run } from")
        .replace("expect(f(", "expect(run(");
    let spied = format!(
        "{import}import * as m from '@scope/a';\nimport {{ vi }} from 'vitest';\nit('f', () => {{\n  vi.spyOn(m, 'f').mockReturnValue(1);\n  expect(f(10)).toBe(1);\n}});\n"
    );
    let plain = format!("{import}{call}");
    let hops: Vec<(String, String)> = (1..=12)
        .map(|at| {
            let next = if at == 12 {
                "./f".to_string()
            } else {
                format!("./h{}", at + 1)
            };
            (
                format!("packages/a/src/h{at}.ts"),
                format!("export {{ f }} from '{next}';\n"),
            )
        })
        .collect();
    let chain: Vec<(&str, &str)> = hops
        .iter()
        .map(|(name, body)| (name.as_str(), body.as_str()))
        .collect();
    let other = [("packages/a/src/g.ts", STUB)];
    for (label, local, index, more, spec) in [
        ("mocked source", "f", reexport, &[][..], &mocked),
        ("renamed import", "run", reexport, &[][..], &renamed),
        ("spied namespace", "f", reexport, &[][..], &spied),
        (
            "own unrelated function",
            "f",
            "export const f = (x: number): number => 1;\n",
            &[][..],
            &plain,
        ),
        (
            "wrapped export",
            "f",
            "import { f as real } from './f';\nconst wrap = (g: any) => g;\nexport const f = wrap(real);\n",
            &[][..],
            &plain,
        ),
        (
            "clashing stars",
            "f",
            "export * from './f';\nexport * from './g';\n",
            &other[..],
            &plain,
        ),
        (
            "long chain",
            "f",
            "export { f } from './h1';\n",
            &chain[..],
            &plain,
        ),
    ] {
        let finding = through_index(index, more, spec)?;
        let cause = format!(
            "ripr cannot tell whether the call of `{local}` in that test reaches the changed owner"
        );
        assert!(finding.contains("static_unknown"), "{label}: {finding}");
        assert!(finding.contains(&cause), "{label}: {finding}");
        for untrue in [
            "ripr found no call of",
            "a direct call there",
            "no resolved test references",
            "exactly one source file",
        ] {
            assert!(
                !finding.contains(untrue),
                "{label}: `{untrue}` in {finding}"
            );
        }
    }
    Ok(())
}

/// A default import is named as the test names it, not `default`.
#[test]
fn a_resolved_default_import_without_a_call_is_named_by_its_binding() -> Result<(), String> {
    let finding = through_index(
        "export { f as default } from './f';\n",
        &[],
        "import f from '@scope/a';\nconst wrap = (g: any) => g;\nit('f', () => {\n  expect(wrap(f)(10)).toBe(20);\n});\n",
    )?;
    assert!(
        finding.contains("ripr found no call of `f` from `packages/a/src/index`")
            && finding.contains("a direct call there, with the real module loaded"),
        "{finding}"
    );
    assert!(!finding.contains("no call of `default`"), "{finding}");
    Ok(())
}
