//! Runner-config include patterns name test files (#17394). Each case pins
//! the patterns read, or the files added, from in-memory sources.

use super::runner_test_include::{expand_pattern, runner_included_test_files};
use super::*;
use std::collections::HashMap;

fn added(config: (&str, &str), files: &[(&str, &str)]) -> Vec<String> {
    let mut workspace: Vec<PathBuf> = vec![PathBuf::from(config.0)];
    let mut sources: HashMap<PathBuf, String> = HashMap::new();
    sources.insert(PathBuf::from(config.0), config.1.to_string());
    for (path, source) in files {
        workspace.push(PathBuf::from(path));
        sources.insert(PathBuf::from(path), (*source).to_string());
    }
    runner_included_test_files(&workspace, &sources, discovery::is_test_file)
        .into_iter()
        .collect()
}

const TEST_SOURCE: &str = "import { it } from 'vitest';\nit('t', () => {});\n";
const PRODUCT_SOURCE: &str = "export const x = 1;\n";

#[test]
fn patterns_expand_to_plain_globs() {
    for (raw, expected) in [
        ("src/**/tests.ts", vec!["src/**/tests.ts"]),
        ("./test/**/*.test.ts", vec!["test/**/*.test.ts"]),
        ("<rootDir>/src/**/tests.ts", vec!["src/**/tests.ts"]),
        ("**/*.{test,spec}.ts", vec!["**/*.test.ts", "**/*.spec.ts"]),
        ("**/tests.[jt]s", vec!["**/tests.js", "**/tests.ts"]),
        (
            "**/tests.?(c|m)ts",
            vec!["**/tests.ts", "**/tests.cts", "**/tests.mts"],
        ),
        ("**/tests.@(ts|js)", vec!["**/tests.ts", "**/tests.js"]),
    ] {
        assert_eq!(
            expand_pattern(raw),
            Some(expected.into_iter().map(str::to_string).collect()),
            "{raw}"
        );
    }
    // Syntax this reader does not expand is skipped, never guessed.
    for raw in [
        "!**/skip.ts",
        "/abs/**/tests.ts",
        "../other/**/tests.ts",
        "**/*.+(ts|js)",
        "**/*.*(ts)",
        "**/[!a]*.ts",
        "**/{a,{b,c}}.ts",
        "**/[a-z][a-z].ts",
        "",
    ] {
        assert_eq!(expand_pattern(raw), None, "{raw}");
    }
}

#[test]
fn a_vitest_include_adds_matching_test_files_only() {
    let config = (
        "pkgs/tz/vitest.config.ts",
        "export default { test: { include: ['src/**/tests.ts'] } };",
    );
    assert_eq!(
        added(
            config,
            &[
                ("pkgs/tz/src/tzOffset/tests.ts", TEST_SOURCE),
                // Outside the config's directory.
                ("pkgs/other/src/tzOffset/tests.ts", TEST_SOURCE),
                // Matches, but registers no test.
                ("pkgs/tz/src/fake/tests.ts", PRODUCT_SOURCE),
                // Production code the pattern does not name.
                ("pkgs/tz/src/tzOffset/index.ts", PRODUCT_SOURCE),
                // Already a test by convention: not added again.
                ("pkgs/tz/src/tzOffset/index.test.ts", TEST_SOURCE),
            ],
        ),
        vec!["pkgs/tz/src/tzOffset/tests.ts".to_string()]
    );
}

#[test]
fn a_project_dir_narrows_its_patterns_and_jest_test_match_is_read() {
    let projects = (
        "vitest.config.ts",
        "export default { test: { projects: [{ test: { dir: 'src', include: ['**/test.tp.ts'] } }] } };",
    );
    assert_eq!(
        added(
            projects,
            &[
                ("src/a/test.tp.ts", TEST_SOURCE),
                ("other/a/test.tp.ts", TEST_SOURCE),
            ],
        ),
        vec!["src/a/test.tp.ts".to_string()]
    );
    let jest = (
        "jest.config.js",
        "module.exports = { testMatch: ['<rootDir>/src/**/tests.[jt]s?(x)'] };",
    );
    assert_eq!(
        added(
            jest,
            &[
                ("src/a/tests.ts", TEST_SOURCE),
                ("src/a/tests.tsx", TEST_SOURCE),
            ],
        ),
        vec!["src/a/tests.ts".to_string(), "src/a/tests.tsx".to_string()]
    );
}

/// #17404: date-fns `test.tp.ts` registers no test itself; it mocks the
/// implementation and re-runs `test.ts`. A matched file that imports a test
/// file is a test; one that imports only production code, a package, or a
/// file that merely matches the pattern is not.
#[test]
fn a_matched_file_that_re_runs_a_test_file_is_a_test() {
    let config = (
        "vitest.config.ts",
        "export default { test: { projects: [{ test: { dir: 'src', include: ['**/test.tp.ts'] } }] } };",
    );
    let rerun = "import { vi } from 'vitest';\n\
                 import { tpyIsWeekend } from './index.tp.ts';\n\
                 vi.mock(import('./index.ts'), () => ({ isWeekend: tpyIsWeekend }));\n\
                 await import('./test.ts');\n";
    assert_eq!(
        added(
            config,
            &[
                ("src/isWeekend/test.tp.ts", rerun),
                ("src/isWeekend/test.ts", TEST_SOURCE),
                ("src/isWeekend/index.ts", PRODUCT_SOURCE),
                ("src/isWeekend/index.tp.ts", PRODUCT_SOURCE),
                // Static import without an extension, of a convention test.
                ("src/b/test.tp.ts", "import './test';\n"),
                ("src/b/test.ts", TEST_SOURCE),
                // Imports production code only (dynamic and static).
                (
                    "src/c/test.tp.ts",
                    "import { x } from './index';\nawait import('./index.ts');\n",
                ),
                ("src/c/index.ts", PRODUCT_SOURCE),
                // A package specifier that happens to end in `test`.
                (
                    "src/d/test.tp.ts",
                    "import 'node:test';\nimport './nope/test';\n"
                ),
                // Imports a file that matches the pattern but registers
                // nothing, so neither is a test.
                ("src/e/test.tp.ts", "await import('../f/test.tp.ts');\n"),
                ("src/f/test.tp.ts", PRODUCT_SOURCE),
                // Imports a test, but the pattern does not name it.
                ("other/test.tp.ts", "await import('./test.ts');\n"),
                ("other/test.ts", TEST_SOURCE),
                // Re-exports only, with no `import` keyword.
                ("src/g/test.tp.ts", "export * from './test.ts';\n"),
                ("src/g/test.ts", TEST_SOURCE),
                ("src/h/test.tp.ts", "export { default } from './test';\n"),
                ("src/h/test.ts", TEST_SOURCE),
                // ESM TypeScript names the emitted `.js` of `test.ts`.
                ("src/i/test.tp.ts", "await import('./test.js');\n"),
                ("src/i/test.ts", TEST_SOURCE),
                // Type-only imports and re-exports are erased: not tests.
                (
                    "src/j/test.tp.ts",
                    "import type { Case } from './test';\nexport type * from './test.ts';\n\
                     import { type Row } from './test.ts';\nexport type { T } from './test';\n",
                ),
                ("src/j/test.ts", TEST_SOURCE),
            ],
        ),
        vec![
            "src/b/test.tp.ts".to_string(),
            "src/g/test.tp.ts".to_string(),
            "src/h/test.tp.ts".to_string(),
            "src/i/test.tp.ts".to_string(),
            "src/isWeekend/test.tp.ts".to_string(),
        ]
    );
}

/// #17404 review: the convention predicate the caller passes is the seed
/// for re-run imports. Diff mode passes one that honours Jest exclusions
/// (#17556), so a name-only `scripts/test.js` that Jest does not run cannot
/// make its importer a test.
#[test]
fn a_re_run_import_seeds_only_from_the_callers_test_predicate() {
    let config = "jest.config.js";
    let workspace = vec![
        PathBuf::from(config),
        PathBuf::from("src/a/runner.js"),
        PathBuf::from("scripts/test.js"),
    ];
    let mut sources: HashMap<PathBuf, String> = HashMap::new();
    sources.insert(
        PathBuf::from(config),
        "module.exports = { testMatch: ['<rootDir>/src/**/runner.js'] };".to_string(),
    );
    sources.insert(
        PathBuf::from("src/a/runner.js"),
        "import '../../scripts/test.js';\n".to_string(),
    );
    sources.insert(PathBuf::from("scripts/test.js"), PRODUCT_SOURCE.to_string());
    let excluded =
        |path: &Path| discovery::is_test_file(path) && path != Path::new("scripts/test.js");
    assert!(runner_included_test_files(&workspace, &sources, excluded).is_empty());
    // The same files with the raw convention predicate do seed it.
    assert_eq!(
        runner_included_test_files(&workspace, &sources, discovery::is_test_file)
            .into_iter()
            .collect::<Vec<_>>(),
        vec!["src/a/runner.js".to_string()]
    );
}

#[test]
fn configs_whose_matching_cannot_be_bounded_add_nothing() {
    for config in [
        // Not a test-file pattern.
        "export default { test: { coverage: { include: ['src/**/tests.ts'] } } };",
        "export default { test: { typecheck: { include: ['src/**/tests.ts'] } } };",
        "export default { optimizeDeps: { include: ['src/**/tests.ts'] } };",
        // A narrowing or a moved base.
        "export default { test: { include: ['src/**/tests.ts'], exclude: ['src/a/**'] } };",
        "export default { root: './pkg', test: { include: ['src/**/tests.ts'] } };",
        "export default { test: { dir: base, include: ['src/**/tests.ts'] } };",
        // A pattern list that is not literal.
        "export default { test: { include: patterns } };",
        "export default { test: { include: [`src/${dir}/tests.ts`] } };",
    ] {
        assert_eq!(
            added(
                ("vitest.config.ts", config),
                &[("src/a/tests.ts", TEST_SOURCE)]
            ),
            Vec::<String>::new(),
            "{config}"
        );
    }
    for config in [
        "module.exports = { testMatch: ['**/tests.ts'], testPathIgnorePatterns: ['/a/'] };",
        "module.exports = { testMatch: ['**/tests.ts'], rootDir: 'src' };",
    ] {
        assert_eq!(
            added(
                ("jest.config.js", config),
                &[("src/a/tests.ts", TEST_SOURCE)]
            ),
            Vec::<String>::new(),
            "{config}"
        );
    }
}

#[test]
fn a_broad_include_does_not_turn_production_code_into_tests() {
    let config = (
        "vitest.config.ts",
        "export default { test: { include: ['src/**/*.ts'] } };",
    );
    assert_eq!(
        added(
            config,
            &[
                // Letters of `it(`/`test(` inside other calls and names.
                (
                    "src/split.ts",
                    "export const parts = (s: string) => s.split(',');\n"
                ),
                (
                    "src/init.ts",
                    "export function init() { emit(); wait(); submit(); }\n"
                ),
                ("src/latest.ts", "export const v = latest(attest(1));\n"),
                // A member named like a registration, and a declaration.
                ("src/member.ts", "export const r = runner.it('x');\n"),
                (
                    "src/decl.ts",
                    "export function test(x: number) { return x; }\n"
                ),
                // A registration spelled only in a string or a comment.
                ("src/usage.ts", "export const usage = \"test(example)\";\n"),
                (
                    "src/template.ts",
                    "export const usage = `describe('x', () => {})`;\n"
                ),
                (
                    "src/comment.ts",
                    "// it('documents', () => {});\nexport const x = 1;\n"
                ),
                (
                    "src/block.ts",
                    "/* test('a', () => {}) */\nexport const y = 2;\n"
                ),
                // Real registrations in several spellings.
                ("src/a.ts", "it('a', () => {});\n"),
                ("src/b.ts", "test.each([1])('b %d', () => {});\n"),
                ("src/c.ts", "describe.only('c', () => {});\n"),
                ("src/d.ts", "test.each`\n  a\n  ${1}\n`('d', () => {});\n"),
            ],
        ),
        vec![
            "src/a.ts".to_string(),
            "src/b.ts".to_string(),
            "src/c.ts".to_string(),
            "src/d.ts".to_string(),
        ]
    );
}

#[test]
fn a_composed_config_adds_nothing() {
    // #17866: another config may narrow what runs, so a composed config does
    // not name test files.
    for config in [
        "import base from './vitest.shared';\nexport default mergeConfig(base, defineConfig({ test: { include: ['src/**/tests.ts'] } }));",
        "import base from './vitest.shared';\nconst own = defineConfig({ test: { include: ['src/**/tests.ts'] } });\nexport default mergeConfig(base, own);",
        "import shared from './vitest.shared';\nexport default defineConfig({ test: { ...shared, include: ['src/**/tests.ts'] } });",
        "import base from './vitest.shared';\nexport default defineConfig({ ...base, test: { include: ['src/**/tests.ts'] } });",
        "import merge from 'lodash/merge';\nexport default merge(base, { test: { include: ['src/**/tests.ts'] } });",
        "export default defineConfig({ test: { include: ['src/**/tests.ts'], testNamePattern: 'fast' } });",
        "export default defineProject({ extends: './vitest.shared.ts', test: { include: ['src/**/tests.ts'] } });",
    ] {
        assert_eq!(
            added(
                ("vitest.config.ts", config),
                &[("src/a/tests.ts", TEST_SOURCE)]
            ),
            Vec::<String>::new(),
            "{config}"
        );
    }
    for config in [
        "module.exports = { ...require('./jest.base'), testMatch: ['**/tests.ts'] };",
        "module.exports = { testMatch: ['**/tests.ts'], modulePathIgnorePatterns: ['/a/'] };",
    ] {
        assert_eq!(
            added(
                ("jest.config.js", config),
                &[("src/a/tests.ts", TEST_SOURCE)]
            ),
            Vec::<String>::new(),
            "{config}"
        );
    }
    // The wrappers that only hold the config keep reading it.
    for config in [
        "export default defineConfig({ test: { include: ['src/**/tests.ts'] } });",
        "export default defineProject({ plugins: [react()], test: { include: ['src/**/tests.ts'] } });",
    ] {
        assert_eq!(
            added(
                ("vitest.config.ts", config),
                &[("src/a/tests.ts", TEST_SOURCE)]
            ),
            vec!["src/a/tests.ts".to_string()],
            "{config}"
        );
    }
}

#[test]
fn a_vite_config_beside_a_vitest_config_is_not_read() {
    let vite = "export default defineConfig({ test: { include: ['src/**/tests.ts'] } });";
    let files = [("src/a/tests.ts", TEST_SOURCE)];
    assert_eq!(
        added(("vite.config.ts", vite), &files),
        vec!["src/a/tests.ts".to_string()]
    );
    let with_vitest = [
        (
            "vitest.config.ts",
            "export default defineConfig({ test: {} });",
        ),
        ("src/a/tests.ts", TEST_SOURCE),
    ];
    assert_eq!(
        added(("vite.config.ts", vite), &with_vitest),
        Vec::<String>::new()
    );
}

#[test]
fn jest_patterns_must_match_absolute_test_paths() {
    let files = [
        ("pkg/src/a/tests.ts", TEST_SOURCE),
        ("pkg/lib/b/tests.ts", TEST_SOURCE),
    ];
    let jest = |patterns: &str| {
        let source = format!("module.exports = {{ testMatch: [{patterns}] }};");
        added(("pkg/jest.config.js", &source), &files)
    };
    for patterns in [
        "'src/**/tests.ts'",
        "'./src/**/tests.ts'",
        "`src/**/tests.ts`",
        "'**/tests.ts', '!**/src/**'",
        "'**/tests.ts', other",
        "'*/src/**/tests.ts'",
        "'{./**,x}/tests.ts'",
        "'**/./src/**/tests.ts'",
        "'**//src/**/tests.ts'",
        // Review of #19300: seven leading `*/` need seven directories above
        // the file, which Jest 30.5.2 did not find in a checkout three deep.
        "'*/*/*/*/*/*/*/**/src/**/tests.ts'",
        "'*/*/*/**/src/**/tests.ts'",
    ] {
        assert!(jest(patterns).is_empty(), "{patterns}");
    }
    for patterns in [
        "'<rootDir>/src/**/tests.ts'",
        "`**/src/**/tests.ts`",
        "'lib/**/tests.ts', '**/src/**/tests.ts'",
        // Each of these runs the file under Jest 30.5.2 `--listTests`.
        "'./**/src/**/tests.ts'",
        "'*/**/src/**/tests.ts'",
        "'*/*/**/src/**/tests.ts'",
        "'{**/src,src}/**/tests.ts'",
        "'?(**/)src/**/tests.ts'",
        "'./{**,x}/src/**/tests.ts'",
    ] {
        assert_eq!(jest(patterns), ["pkg/src/a/tests.ts"], "{patterns}");
    }
    assert_eq!(jest("'**'"), ["pkg/lib/b/tests.ts", "pkg/src/a/tests.ts"]);
    let vitest = (
        "pkg/vitest.config.ts",
        "export default { test: { include: ['src/**/tests.ts'] } };",
    );
    assert_eq!(added(vitest, &files), ["pkg/src/a/tests.ts"]);
}

#[test]
fn jest_literal_segment_patterns_do_not_false_credit() {
    let jest = |pattern: &str, files: &[(&str, &str)]| {
        let source = format!("module.exports = {{ testMatch: ['{pattern}'] }};");
        added(("jest.config.js", &source), files)
    };
    assert!(jest("*/src/**/tests.ts", &[("x/src/a/tests.ts", TEST_SOURCE)]).is_empty());
    assert!(jest("{*/,a/}src/checks.ts", &[("x/src/checks.ts", TEST_SOURCE)]).is_empty());
    assert!(jest("**//**/checks.ts", &[("src/tz/checks.ts", TEST_SOURCE)]).is_empty());
}

#[test]
fn jest_rare_testmatch_false_credit_patterns_select_no_tests() {
    let checks = ("src/tz/checks.ts", TEST_SOURCE);
    let jest = |pattern: &str| {
        let source = format!("module.exports = {{ testMatch: ['{pattern}'] }};");
        added(("jest.config.js", &source), &[checks])
    };
    for pattern in [
        "{*/,*/*/}**/src/*/checks.ts",
        "*/@(**|x)/src/*/checks.ts",
        "[*]/**/src/*/checks.ts",
    ] {
        assert!(jest(pattern).is_empty(), "{pattern}");
    }
}

#[test]
fn jest_rare_testmatch_patterns_jest_runs_still_select_tests() {
    let jest = |pattern: &str, files: &[(&str, &str)]| {
        let source = format!("module.exports = {{ testMatch: ['{pattern}'] }};");
        added(("jest.config.js", &source), files)
    };
    assert_eq!(
        jest("*/*/*/**/checks.ts", &[("a/b/c/checks.ts", TEST_SOURCE)]),
        vec!["a/b/c/checks.ts".to_string()]
    );
    assert_eq!(
        jest(
            "**/{src/,}/**/checks.ts",
            &[("src/tz/checks.ts", TEST_SOURCE)]
        ),
        vec!["src/tz/checks.ts".to_string()]
    );
    assert_eq!(
        jest("*/?*/**/checks.ts", &[("a/b/c/checks.ts", TEST_SOURCE)]),
        vec!["a/b/c/checks.ts".to_string()]
    );
}

#[test]
fn a_vitest_workspace_file_adds_nothing_and_its_project_configs_still_read() {
    // #17705: a workspace entry's `include` is relative to that project's
    // root, not the workspace file's directory, so the workspace file itself
    // names no test files. Before the fix the inline project below added
    // `src/a/tests.ts`, read against the workspace file's directory.
    for workspace in [
        "export default defineWorkspace([{ test: { include: ['src/**/tests.ts'] } }]);",
        "export default ['packages/*', { test: { name: 'unit', include: ['src/**/tests.ts'] } }];",
    ] {
        assert_eq!(
            added(
                ("vitest.workspace.ts", workspace),
                &[("src/a/tests.ts", TEST_SOURCE)]
            ),
            Vec::<String>::new(),
            "{workspace}"
        );
    }
    // A project config the workspace points at is read in its own right,
    // against its own directory.
    assert_eq!(
        added(
            (
                "vitest.workspace.ts",
                "export default defineWorkspace(['packages/*']);"
            ),
            &[
                (
                    "packages/tz/vitest.config.ts",
                    "export default defineProject({ test: { include: ['src/**/tests.ts'] } });",
                ),
                ("packages/tz/src/a/tests.ts", TEST_SOURCE),
                ("src/a/tests.ts", TEST_SOURCE),
            ],
        ),
        vec!["packages/tz/src/a/tests.ts".to_string()]
    );
}

#[test]
fn a_root_include_beside_listed_projects_adds_nothing() {
    // #17705: with projects listed, the root config's own `include` may not
    // run, so it names no test files; an inline project's `include` still
    // does.
    for config in [
        "export default defineConfig({ test: { include: ['src/**/tests.ts'], projects: ['packages/*'] } });",
        "export default defineConfig({ test: { workspace: ['packages/*'], include: ['src/**/tests.ts'] } });",
    ] {
        assert_eq!(
            added(
                ("vitest.config.ts", config),
                &[("src/a/tests.ts", TEST_SOURCE)]
            ),
            Vec::<String>::new(),
            "{config}"
        );
    }
    assert_eq!(
        added(
            (
                "vitest.config.ts",
                "export default defineConfig({ test: { projects: [{ test: { include: ['src/**/tests.ts'] } }] } });",
            ),
            &[("src/a/tests.ts", TEST_SOURCE)]
        ),
        vec!["src/a/tests.ts".to_string()]
    );
    // The root `include` is skipped, not a refusal: the inline project
    // beside it still names its own files.
    assert_eq!(
        added(
            (
                "vitest.config.ts",
                "export default defineConfig({ test: { include: ['other/**/x.ts'], projects: [{ test: { include: ['src/**/tests.ts'] } }] } });",
            ),
            &[
                ("src/a/tests.ts", TEST_SOURCE),
                ("other/a/x.ts", TEST_SOURCE)
            ]
        ),
        vec!["src/a/tests.ts".to_string()]
    );
}
