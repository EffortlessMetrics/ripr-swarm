#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
use super::*;
use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

struct TempWorkspace(PathBuf);

impl TempWorkspace {
    fn new(label: &str) -> Self {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-ts-discovery-{label}-{}-{stamp}",
            std::process::id()
        ));
        let created = fs::create_dir_all(&root);
        assert!(
            created.is_ok(),
            "create temp workspace {}: {:?}",
            root.display(),
            created.err()
        );
        Self(root)
    }

    fn write(&self, relative: &str, source: &str) {
        let absolute = self.0.join(relative);
        let parent = absolute.parent().unwrap_or(Path::new("."));
        let created = fs::create_dir_all(parent);
        assert!(
            created.is_ok(),
            "create fixture dir {}: {:?}",
            parent.display(),
            created.err()
        );
        let written = fs::write(&absolute, source);
        assert!(
            written.is_ok(),
            "write fixture file {}: {:?}",
            absolute.display(),
            written.err()
        );
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn test_file_names_cover_supported_runner_conventions() {
    for path in [
        "src/cart.test.ts",
        "src/cart.spec.tsx",
        "src/cart-test.js",
        "src/cart_test.jsx",
        "src/test-cart.ts",
        "src/test.tsx",
        "cypress/e2e/checkout.cy.ts",
        "src/Button.cy.tsx",
        // Modern ESM/CJS extensions ride the same conventions now that
        // the router accepts them.
        "src/cart.test.mts",
        "src/cart.spec.cts",
        "src/cart-test.mjs",
        "src/cart_test.cjs",
        "src/Button.cy.mts",
    ] {
        assert!(is_test_file(Path::new(path)), "expected test path: {path}");
    }
}

/// tsd/vitest type-test files use `*.test-d.*` / `*.spec-d.*` stems.
/// Exact suffix only: a plain `*.d.ts` declaration and a production name
/// like `foo.test-data.ts` stay non-test (#8536). `index.test-d.ts` does
/// not end with `.d.ts`, so the declaration skip cannot cover it.
#[test]
fn type_test_stem_suffixes_match_exact_test_d_and_spec_d_only() {
    for path in [
        "index.test-d.ts",
        "src/index.spec-d.ts",
        "src/cart.test-d.tsx",
        "src/cart.spec-d.mts",
        "src/cart.test-d.js",
        "src/cart.spec-d.cts",
        "src/cart.test-d.mjs",
        "src/cart.spec-d.cjs",
    ] {
        assert!(
            is_test_file(Path::new(path)),
            "expected type-test path: {path}"
        );
        assert!(
            !is_typescript_declaration_file(Path::new(path)),
            "type-test `{path}` ends with -d.ts, not .d.ts, so it is not a declaration skip"
        );
    }
    for path in [
        "index.d.ts",
        "src/types.d.ts",
        "src/types.d.mts",
        "src/types.d.cts",
        "src/foo.test-data.ts",
        "src/foo.test-d-extra.ts",
        "src/foo.spec-data.ts",
        "src/request.spec.d.ts",
    ] {
        assert!(
            !is_test_file(Path::new(path)),
            "unexpected type-test path: {path}"
        );
    }
    assert!(is_typescript_declaration_file(Path::new("index.d.ts")));
    assert!(is_typescript_declaration_file(Path::new(
        "src/request.spec.d.ts"
    )));
}

#[test]
fn test_directories_cover_feature_named_and_jasmine_test_files() {
    for path in [
        "test/body-size.ts",
        "tests/utils.ts",
        "src/__tests__/Header.tsx",
        "packages/core/test/index.js",
        "spec/requestContractSpec.js",
        "spec/request_contractspec.js",
    ] {
        assert!(is_test_file(Path::new(path)), "expected test path: {path}");
    }
}

#[test]
fn test_layout_matching_stays_component_route_and_extension_bounded() {
    for path in [
        "src/latest/feature.ts",
        "test-utils/helper.ts",
        "src/contest.ts",
        "src/cart_test.txt",
        // Routed extensions stay NON-test when no test marker is present;
        // the ESM/CJS variants below were previously unrouted entirely
        // and pinned here as "not test files" — they are still not test
        // files by name, they are simply analyzed as production sources.
        "src/cart.mts",
        "src/cart.cts",
        "src/cart.mjs",
        "src/cart.cjs",
        "spec/request_contract.md",
        "spec/request_contract.js",
        "spec/helpers/setup.js",
        "src/requestContractSpec.js",
        "src/cypress.ts",
        "src/specification.ts",
    ] {
        assert!(
            !is_test_file(Path::new(path)),
            "unexpected test path: {path}"
        );
    }
}

/// Regression pins for the previously unrouted ESM/CJS extension family:
/// with `.mts`/`.cts`/`.mjs`/`.cjs` now routed to this adapter, the
/// ordinary test conventions apply to them (these paths used to be pinned
/// as NOT-test files when the router dropped the extensions).
#[test]
fn esm_cjs_extensions_follow_test_conventions() {
    for path in [
        "src/cart.test.mts",
        "src/cart.spec.mjs",
        "test/cart.mjs",
        "tests/cart.cts",
        "src/__tests__/cart.cjs",
        "src/cart.cy.mjs",
    ] {
        assert!(is_test_file(Path::new(path)), "expected test path: {path}");
    }
    for path in [
        "src/cart.mts",
        "src/cart.cts",
        "src/cart.mjs",
        "src/cart.cjs",
    ] {
        assert!(
            !is_test_file(Path::new(path)),
            "unexpected test path: {path}"
        );
    }
}

#[test]
fn newly_recognized_layouts_reach_supported_test_call_shapes() {
    let cases = [
        (
            "src/cart_test.ts",
            r#"test("node layout", () => { expect(cart()).toBe(1); });"#,
        ),
        (
            "cypress/e2e/cart.cy.ts",
            r#"describe("cart", () => { it("checks out", () => { expect(cart()).toBe(1); }); });"#,
        ),
        (
            "spec/cartContractSpec.js",
            r#"describe("cart", () => { it("keeps its contract", () => { expect(cart()).toBe(1); }); });"#,
        ),
    ];

    for (path, source) in cases {
        let path = Path::new(path);
        let display = path.display();
        assert!(is_test_file(path), "expected test path: {display}");
        assert_eq!(
            extract_tests(path, source).len(),
            1,
            "expected one extracted test for {display}"
        );
    }
}

#[test]
fn nested_source_files_are_still_discovered() {
    let workspace = TempWorkspace::new("nested");
    workspace.write("src/main.ts", "export const a = 1;\n");
    workspace.write("packages/core/src/index.tsx", "export const b = 2;\n");
    workspace.write("packages/core/README.md", "not source\n");
    let scan = visit_workspace_with_handwritten(&workspace.0, 10_000, &[], &[]);
    assert!(!scan.truncated, "scan must not trip the cap");
    assert_eq!(
        scan.files,
        vec![
            PathBuf::from("packages/core/src/index.tsx"),
            PathBuf::from("src/main.ts"),
        ]
    );
}

#[test]
fn generated_output_directories_are_not_discovered() {
    let workspace = TempWorkspace::new("generated-dirs");
    workspace.write("src/keep.ts", "export const kept = 1;\n");
    for generated in [
        "dist/bundle.ts",
        "build/output.ts",
        "out/tsc.ts",
        "coverage/lcov.ts",
        ".next/server.ts",
        ".cache/sw.ts",
        "vendor/lib.ts",
        "node_modules/pkg/index.ts",
        "target/debug/build.ts",
        "src/__snapshots__/keep.ts",
        "tests/baselines/reference/case.js",
        "tests/baselines/local/case.js",
    ] {
        workspace.write(generated, "export const generated = 1;\n");
    }
    let scan = visit_workspace_with_handwritten(&workspace.0, 10_000, &[], &[]);
    assert!(!scan.truncated, "scan must not trip the cap");
    assert_eq!(
        scan.files,
        vec![PathBuf::from("src/keep.ts")],
        "generated/vendor dirs must be excluded; got {:?}",
        scan.files
    );
}

#[test]
fn bounded_diff_walk_visits_changed_directories_first_in_stable_order() {
    let workspace = TempWorkspace::new("changed-order");
    let first = Path::new("a/package/owner.ts");
    let second = Path::new("b/changed.ts");
    for name in [
        "a/package/owner.ts",
        "a/package/__tests__/owner.test.ts",
        "a/package/__tests__/fixtures/unrelated.ts",
        "a/unrelated/other.ts",
        "b/changed.ts",
        "z/1.ts",
        "z/2.ts",
        "z/3.ts",
        "z/4.ts",
    ] {
        workspace.write(name, "");
    }
    let ordinary = visit_workspace_with_handwritten(&workspace.0, 3, &[], &[]);
    assert!(ordinary.truncated);
    assert!(ordinary.files.iter().all(|path| path.starts_with("z")));

    // Both changed ancestors take precedence over the unrelated directories.
    // A nearby test shares the changed directory without appearing in the diff.
    for changes in [[first, second], [second, first]] {
        let partial = visit_workspace_with_changed_paths(&workspace.0, 3, &[], &[], &changes);
        assert!(partial.truncated);
        assert_eq!(
            partial.files,
            [
                Path::new("a/package/__tests__/owner.test.ts"),
                first,
                second
            ]
        );
        assert!(LAST_WALK_TOTAL_ENTRIES.get() <= ts_workspace_entry_backstop(3) + 1);
    }
    // Once the local directories have been read, z precedes unrelated
    // descendants of either changed ancestor, as it did in the ordinary walk.
    let partial = visit_workspace_with_changed_paths(&workspace.0, 4, &[], &[], &[first, second]);
    assert!(partial.files.contains(&PathBuf::from("z/1.ts")));
    let full = visit_workspace_with_handwritten(&workspace.0, 100, &[], &[]);
    let entries = LAST_WALK_TOTAL_ENTRIES.get();
    let prioritized = visit_workspace_with_changed_paths(&workspace.0, 100, &[], &[], &[first]);
    assert!(!prioritized.truncated);
    assert_eq!(prioritized.files, full.files);
    assert_eq!(LAST_WALK_TOTAL_ENTRIES.get(), entries);
}

#[cfg(unix)]
#[test]
fn changed_directory_priority_respects_pruning_and_links() -> std::io::Result<()> {
    let workspace = TempWorkspace::new("changed-pruned");
    let outside = TempWorkspace::new("outside");
    outside.write("hidden.ts", "");
    std::os::unix::fs::symlink(&outside.0, workspace.0.join("link"))?;
    workspace.write("node_modules/pkg/ignored.ts", "");
    workspace.write("src/keep.ts", "");
    let changes = [
        Path::new("link/hidden.ts"),
        Path::new("node_modules/pkg/ignored.ts"),
    ];
    let scan = visit_workspace_with_changed_paths(&workspace.0, 100, &[], &[], &changes);
    assert_eq!(scan.files, [Path::new("src/keep.ts")]);
    assert_eq!(scan.skipped_links, 1);
    assert!(!scan.truncated);
    Ok(())
}

/// #11984 item 2: compiler `tests/baselines/reference` (and `local`)
/// trees are candidate `.js` sources. Without a path-shaped prune they
/// consume `RIPR_TS_MAX_WORKSPACE_FILES` before `src/` is indexed.
#[test]
fn workspace_walk_prunes_baselines_reference_before_the_source_cap() {
    let workspace = TempWorkspace::new("baselines-prune");
    workspace.write("src/a.ts", "export const a = 1;\n");
    workspace.write(
        "src/a.test.ts",
        "import { a } from './a';\ntest('a', () => { expect(a).toBe(1); });\n",
    );
    let baseline_count = 40usize;
    for i in 0..baseline_count {
        workspace.write(
            &format!("tests/baselines/reference/case{i}.js"),
            "export const baseline = 1;\n",
        );
        workspace.write(
            &format!("tests/baselines/local/case{i}.js"),
            "export const local = 1;\n",
        );
    }
    let cap = 5usize;
    assert!(
        baseline_count + 2 > cap,
        "premise: baseline .js files would exceed the candidate cap without the prune"
    );
    let scan = visit_workspace_with_handwritten(&workspace.0, cap, &[], &[]);
    assert!(
        !scan.truncated,
        "pruned baselines/reference and baselines/local must not consume the source cap; files={:?} entries={}",
        scan.files,
        LAST_WALK_TOTAL_ENTRIES.get()
    );
    assert_eq!(
        scan.files,
        vec![PathBuf::from("src/a.test.ts"), PathBuf::from("src/a.ts")],
        "the walk must index src and skip reference output; got {:?}",
        scan.files
    );
    assert!(
        LAST_WALK_TOTAL_ENTRIES.get() < baseline_count,
        "the walk must not visit pruned reference-output children; entries={}",
        LAST_WALK_TOTAL_ENTRIES.get()
    );
}

/// A declared hand-written file under a pruned reference-output tree
/// keeps that ancestor reachable (#7386); siblings stay skipped.
#[test]
fn declared_handwritten_file_under_pruned_reference_output_stays_reachable() {
    let workspace = TempWorkspace::new("handwritten-baseline");
    workspace.write("src/a.ts", "export const a = 1;\n");
    workspace.write(
        "tests/baselines/reference/keep.ts",
        "export const keep = 1;\n",
    );
    workspace.write(
        "tests/baselines/reference/skip.ts",
        "export const skip = 1;\n",
    );
    let declared = vec!["tests/baselines/reference/keep.ts".to_string()];
    let scan = visit_workspace_with_handwritten(&workspace.0, 10_000, &declared, &[]);
    assert!(!scan.truncated, "scan must not trip the cap");
    assert_eq!(
        scan.files,
        vec![
            PathBuf::from("src/a.ts"),
            PathBuf::from("tests/baselines/reference/keep.ts"),
        ],
        "declared file under a pruned tree must stay reachable; got {:?}",
        scan.files
    );
}

/// A plain `src/baselines/foo.ts` (no `reference`/`local` child) is
/// ordinary source. A bare `baselines` name is too broad to prune.
#[test]
fn workspace_walk_indexes_plain_baselines_source_without_reference_or_local_child() {
    let workspace = TempWorkspace::new("baselines-source");
    workspace.write("src/a.ts", "export const a = 1;\n");
    workspace.write("src/baselines/foo.ts", "export const foo = 1;\n");
    let scan = visit_workspace_with_handwritten(&workspace.0, 10_000, &[], &[]);
    assert!(!scan.truncated, "scan must not trip the cap");
    assert_eq!(
        scan.files,
        vec![
            PathBuf::from("src/a.ts"),
            PathBuf::from("src/baselines/foo.ts"),
        ],
        "plain baselines source must stay indexed; got {:?}",
        scan.files
    );
}

/// Jest `__snapshots__` directories never hold TS/JS sources. Their
/// entries must not consume the candidate cap or the total-entry
/// backstop.
#[test]
fn workspace_walk_prunes_snapshots_so_they_do_not_count_toward_the_cap() {
    let workspace = TempWorkspace::new("snapshots-prune");
    workspace.write("src/a.ts", "export const a = 1;\n");
    let cap = 2usize;
    let backstop = cap.saturating_mul(TS_WORKSPACE_TOTAL_ENTRY_BACKSTOP_MULTIPLIER);
    for i in 0..(backstop + 5) {
        workspace.write(
            &format!("src/__snapshots__/case{i}.ts"),
            "export const snap = 1;\n",
        );
    }
    let scan = visit_workspace_with_handwritten(&workspace.0, cap, &[], &[]);
    assert!(
        !scan.truncated,
        "__snapshots__ must not consume the candidate cap or the entry backstop; files={:?} entries={}",
        scan.files,
        LAST_WALK_TOTAL_ENTRIES.get()
    );
    assert_eq!(
        scan.files,
        vec![PathBuf::from("src/a.ts")],
        "__snapshots__ content must not be indexed; got {:?}",
        scan.files
    );
    assert!(
        LAST_WALK_TOTAL_ENTRIES.get() < backstop,
        "the walk must prune __snapshots__ before reading its children; entries={}",
        LAST_WALK_TOTAL_ENTRIES.get()
    );
}

#[test]
fn declared_handwritten_file_under_excluded_dir_is_discovered() {
    // #7386: `[languages.typescript] handwritten_files` admits an exact
    // repository-relative path past the excluded-directory conventions.
    // The declared file is indexed; sibling files under the same
    // excluded directory stay skipped.
    let workspace = TempWorkspace::new("handwritten-ts-walk");
    workspace.write("src/keep.ts", "export const kept = 1;\n");
    workspace.write("dist/pricing.ts", "export const price = 1;\n");
    workspace.write("dist/bundle.ts", "export const bundled = 1;\n");
    let declared = vec!["dist/pricing.ts".to_string()];
    let scan = visit_workspace_with_handwritten(&workspace.0, 10_000, &declared, &[]);
    assert!(!scan.truncated, "scan must not trip the cap");
    assert_eq!(
        scan.files,
        vec![
            PathBuf::from("dist/pricing.ts"),
            PathBuf::from("src/keep.ts"),
        ],
        "declared hand-written file must be discovered; got {:?}",
        scan.files
    );
}

#[test]
fn configured_excluded_file_patterns_prune_fixture_paths() {
    let workspace = TempWorkspace::new("excluded-ts-walk");
    workspace.write("src/keep.ts", "export const kept = 1;\n");
    workspace.write("tests/syntax-tests/case.ts", "export const x = 1;\n");
    let excluded = vec!["tests/syntax-tests/**".to_string()];
    let scan = visit_workspace_with_handwritten(&workspace.0, 10_000, &[], &excluded);
    assert!(!scan.truncated, "scan must not trip the cap");
    assert_eq!(
        scan.files,
        vec![PathBuf::from("src/keep.ts")],
        "configured exclusion must drop fixture paths; got {:?}",
        scan.files
    );
}

#[test]
fn workspace_file_limit_trips_truncation_disclosure() {
    let workspace = TempWorkspace::new("file-limit");
    workspace.write("a/one.ts", "export const a = 1;\n");
    workspace.write("b/two.ts", "export const b = 2;\n");
    workspace.write("c/three.ts", "export const c = 3;\n");
    // Cap below the number of admitted source files. Directories no
    // longer consume the budget, so a limit of 2 (not 4) is what
    // truncates three sibling sources.
    let scan = visit_workspace_with_handwritten(&workspace.0, 2, &[], &[]);
    assert!(scan.truncated, "cap must trip the truncated flag");
    assert!(
        scan.files.len() < 3,
        "partial scan must not report the full set; got {:?}",
        scan.files
    );
    // Without a cap the same workspace scans clean.
    let full = visit_workspace_with_handwritten(&workspace.0, 10_000, &[], &[]);
    assert!(!full.truncated);
    assert_eq!(full.files.len(), 3);
}

/// #11984 item 1: a large non-source tree must not consume the source
/// cap. `RIPR_TS_MAX_WORKSPACE_FILES` counts candidate TS/JS files
/// (routed extensions minus `*.generated.*`), so a limit below
/// `N + sources` still finds every real source and does not report
/// truncation.
#[test]
fn workspace_file_limit_counts_source_candidates_not_assets() {
    let workspace = TempWorkspace::new("candidate-count");
    workspace.write("src/keep.ts", "export const keep = 1;\n");
    workspace.write("src/also.ts", "export const also = 2;\n");
    workspace.write("src/extra.js", "export const extra = 3;\n");
    for i in 0..12 {
        workspace.write(&format!("assets/blob-{i}.png"), "not source\n");
    }
    for i in 0..6 {
        workspace.write(
            &format!("src/cart-{i}.generated.ts"),
            "export const generated = 1;\n",
        );
    }
    // 12 pngs + 6 generated + 3 sources + dirs is well above 8; counting
    // every directory entry therefore truncates before this change.
    let scan = visit_workspace_with_handwritten(&workspace.0, 8, &[], &[]);
    assert!(
        !scan.truncated,
        "non-source and generated entries must not trip the source cap; files={:?}",
        scan.files
    );
    assert_eq!(
        scan.files,
        vec![
            PathBuf::from("src/also.ts"),
            PathBuf::from("src/extra.js"),
            PathBuf::from("src/keep.ts"),
        ],
        "every admitted source must be discovered; got {:?}",
        scan.files
    );
}

/// More candidate source files than the candidate limit still truncates.
#[test]
fn workspace_file_limit_truncates_when_sources_exceed_the_cap() {
    let workspace = TempWorkspace::new("source-cap");
    for i in 0..5 {
        workspace.write(&format!("src/f{i}.ts"), "export const v = 1;\n");
    }
    let scan = visit_workspace_with_handwritten(&workspace.0, 2, &[], &[]);
    assert!(scan.truncated, "more sources than the cap must truncate");
    assert_eq!(
        scan.files.len(),
        2,
        "the walk must stop at the candidate cap; got {:?}",
        scan.files
    );
    let full = visit_workspace_with_handwritten(&workspace.0, 10_000, &[], &[]);
    assert!(!full.truncated);
    assert_eq!(full.files.len(), 5);
}

/// A huge asset tree still terminates through the total-entry backstop
/// (5× the candidate limit) and reports the existing `truncated` flag.
#[test]
fn workspace_walk_total_entry_backstop_trips_on_huge_nonsource_tree() {
    let workspace = TempWorkspace::new("entry-backstop");
    let limit = 2usize;
    let backstop = limit.saturating_mul(TS_WORKSPACE_TOTAL_ENTRY_BACKSTOP_MULTIPLIER);
    for i in 0..(backstop + 5) {
        workspace.write(&format!("assets/blob-{i}.png"), "not source\n");
    }
    let scan = visit_workspace_with_handwritten(&workspace.0, limit, &[], &[]);
    assert!(
        scan.truncated,
        "a huge non-source tree must trip the total-entry backstop"
    );
    assert!(
        scan.files.is_empty(),
        "no TS/JS sources exist to discover; got {:?}",
        scan.files
    );
    assert_eq!(
        LAST_WALK_TOTAL_ENTRIES.get(),
        backstop + 1,
        "the walk must stop at the 5× total-entry backstop, not after one entry"
    );
}

/// #11767 producer fixture: one source, twelve docs files, cap 3.
/// Candidate counting would finish this tree; the 5× backstop plus
/// sorted-name DFS still truncates after indexing the `.ts` file so
/// `typescript_truncated_discovery` keeps withholding `no_static_path`.
#[test]
fn workspace_walk_tiny_cap_still_truncates_docs_tree_after_indexing_source() {
    let workspace = TempWorkspace::new("producer-docs");
    workspace.write("ripr.toml", "[languages]\nenabled = [\"typescript\"]\n");
    workspace.write("src/discount.ts", "export const n = 1;\n");
    for i in 0..12 {
        workspace.write(&format!("docs/page{i}.txt"), "unrelated\n");
    }
    workspace.write("diff.patch", "diff\n");
    let scan = visit_workspace_with_handwritten(&workspace.0, 3, &[], &[]);
    assert!(
        scan.truncated,
        "cap 3 plus a dozen docs files must still trip the 5× entry backstop; files={:?} entries={}",
        scan.files,
        LAST_WALK_TOTAL_ENTRIES.get()
    );
    assert!(
        scan.files.iter().any(|path| path.ends_with("discount.ts")),
        "sorted DFS must index the source before docs fill the backstop; files={:?}",
        scan.files
    );
}

#[test]
fn workspace_file_limit_env_parsing_matches_repo_conventions() {
    assert_eq!(
        ts_workspace_file_limit_from_env(Err(std::env::VarError::NotPresent)),
        Ok(DEFAULT_TS_MAX_WORKSPACE_FILES)
    );
    assert_eq!(
        ts_workspace_file_limit_from_env(Ok(" 42 ".to_string())),
        Ok(42)
    );
    assert!(
        ts_workspace_file_limit_from_env(Ok("0".to_string())).is_err(),
        "zero limit must be rejected"
    );
    assert!(
        ts_workspace_file_limit_from_env(Ok("nope".to_string())).is_err(),
        "non-numeric limit must be rejected"
    );
}

/// Symlink/junction entries are not followed (#4104-D) but are COUNTED so
/// the adapter can disclose the skip instead of leaving link-hidden tests
/// silently invisible. On Windows, `symlink_dir` requires developer-mode
/// or admin privileges; when the platform refuses, the assertion is
/// skipped (Linux CI covers the deterministic path).
#[test]
fn discovery_counts_skipped_links_without_following() {
    let workspace = TempWorkspace::new("link-skip");
    workspace.write(
        "src/sum.ts",
        "export function sum(a: number, b: number): number {\n  return a + b;\n}\n",
    );
    workspace.write(
        "tests/sum.test.ts",
        "import { sum } from '../src/sum';\n\ntest('adds', () => {\n  expect(sum(2, 3)).toBe(5);\n});\n",
    );
    // A real directory outside the root holding a linked test file...
    let outside = TempWorkspace::new("link-skip-outside");
    outside.write(
        "real_tests/linked.test.ts",
        "import { sum } from '../src/sum';\n\ntest('linked adds', () => {\n  expect(sum(4, 1)).toBe(5);\n});\n",
    );
    // ...and a link pointing at it.
    #[cfg(unix)]
    let linked = {
        use std::os::unix::fs::symlink;
        let target = outside.0.join("real_tests");
        let link = workspace.0.join("tests_linked");
        if symlink(&target, &link).is_err() {
            return; // platform refused; nothing to assert here
        }
        link
    };
    #[cfg(windows)]
    let linked = {
        use std::os::windows::fs::symlink_dir;
        let target = outside.0.join("real_tests");
        let link = workspace.0.join("tests_linked");
        if symlink_dir(&target, &link).is_err() {
            return; // privilege missing; nothing to assert here
        }
        link
    };
    #[cfg(not(any(unix, windows)))]
    let linked: std::path::PathBuf = match () {
        _ => return,
    };

    let scan =
        visit_workspace_with_handwritten(&workspace.0, DEFAULT_TS_MAX_WORKSPACE_FILES, &[], &[]);
    assert_eq!(scan.skipped_links, 1, "the one link must be counted");
    assert!(
        !scan
            .files
            .iter()
            .any(|file| file.starts_with("tests_linked")),
        "linked files must not be followed into the index: {:?}",
        scan.files
    );
    assert!(
        scan.files
            .iter()
            .any(|file| file.ends_with("tests/sum.test.ts")),
        "the real test file must still be indexed: {:?}",
        scan.files
    );
    let _ = linked;
}

/// A file symlink under a non-source name (a docs link such as h3's
/// `docs/5.migration/0.index.md`) hides nothing the walk would index, so it
/// is not disclosed; a source-named file link, a directory link and a
/// dangling link all still are.
#[cfg(unix)]
#[test]
fn discovery_does_not_count_non_source_file_links_but_counts_every_other_link()
-> std::io::Result<()> {
    use std::os::unix::fs::symlink;
    let workspace = TempWorkspace::new("link-nonsource");
    workspace.write("src/sum.ts", "export const sum = 1;\n");
    workspace.write("README.md", "# docs\n");
    workspace.write("real/linked.test.ts", "test('x', () => {});\n");
    let root = &workspace.0;
    workspace.write("docs/guide.md", "# guide\n");
    symlink(root.join("README.md"), root.join("docs/index.md"))?;
    let scan = visit_workspace_with_handwritten(root, DEFAULT_TS_MAX_WORKSPACE_FILES, &[], &[]);
    assert_eq!(
        scan.skipped_links, 0,
        "a markdown file link hides no source and must not be disclosed"
    );

    symlink(
        root.join("README.md"),
        root.join("docs/bundle.generated.ts"),
    )?;
    let scan = visit_workspace_with_handwritten(root, DEFAULT_TS_MAX_WORKSPACE_FILES, &[], &[]);
    assert_eq!(
        scan.skipped_links, 0,
        "a generated-named file link is a name the walk never indexes"
    );

    symlink(
        root.join("real/linked.test.ts"),
        root.join("linked.test.ts"),
    )?;
    let scan = visit_workspace_with_handwritten(root, DEFAULT_TS_MAX_WORKSPACE_FILES, &[], &[]);
    assert_eq!(scan.skipped_links, 1, "a source-named file link is counted");

    symlink(root.join("real"), root.join("docs/real.md"))?;
    let scan = visit_workspace_with_handwritten(root, DEFAULT_TS_MAX_WORKSPACE_FILES, &[], &[]);
    assert_eq!(
        scan.skipped_links, 1,
        "a link to a walked in-root directory is an alias and adds no file"
    );

    let outside = TempWorkspace::new("link-nonsource-outside");
    outside.write("pkg/other.test.ts", "test('y', () => {});\n");
    symlink(outside.0.join("pkg"), root.join("docs/outside.md"))?;
    let scan = visit_workspace_with_handwritten(root, DEFAULT_TS_MAX_WORKSPACE_FILES, &[], &[]);
    assert_eq!(
        scan.skipped_links, 2,
        "a directory link leaving the root is counted even under a non-source name"
    );

    workspace.write("node_modules/pkg/index.test.ts", "test('z', () => {});\n");
    symlink(root.join("node_modules/pkg"), root.join("docs/vendored.md"))?;
    let scan = visit_workspace_with_handwritten(root, DEFAULT_TS_MAX_WORKSPACE_FILES, &[], &[]);
    assert_eq!(
        scan.skipped_links, 3,
        "a link into an excluded directory is not a walked alias and is counted"
    );

    symlink(root.join("missing.md"), root.join("docs/dangling.md"))?;
    let scan = visit_workspace_with_handwritten(root, DEFAULT_TS_MAX_WORKSPACE_FILES, &[], &[]);
    assert_eq!(
        scan.skipped_links, 4,
        "a dangling link cannot be shown harmless and is counted"
    );
    Ok(())
}

/// zod's agent-tooling alias `.tools/skills -> ../.agent/skills`
/// (relative target, hidden directories) is a walked directory under a
/// second name, so it is not a skipped link (#10829).
#[cfg(unix)]
#[test]
fn discovery_does_not_count_a_relative_alias_of_a_walked_directory() -> std::io::Result<()> {
    use std::os::unix::fs::symlink;
    let workspace = TempWorkspace::new("link-alias");
    workspace.write("src/sum.ts", "export const sum = 1;\n");
    workspace.write(".agent/skills/triage/helper.mjs", "export const t = 1;\n");
    workspace.write(".tools/README.md", "# codex\n");
    symlink("../.agent/skills", workspace.0.join(".tools/skills"))?;
    let scan =
        visit_workspace_with_handwritten(&workspace.0, DEFAULT_TS_MAX_WORKSPACE_FILES, &[], &[]);
    assert_eq!(scan.skipped_links, 0, "{:?}", scan.files);
    assert!(
        scan.files.iter().any(|file| file.ends_with("src/sum.ts")),
        "the real source is still indexed: {:?}",
        scan.files
    );
    assert!(
        !scan
            .files
            .iter()
            .any(|file| file.starts_with(".tools/skills")),
        "the alias is not followed into the index: {:?}",
        scan.files
    );
    Ok(())
}

/// An alias an indexed file imports through (`../alias/sum`) names a path
/// the walk never indexes, so it is counted; the same alias that nothing
/// imports through is not (#10829 review).
#[cfg(unix)]
#[test]
fn discovery_counts_an_alias_that_an_indexed_file_imports_through() -> std::io::Result<()> {
    use std::os::unix::fs::symlink;
    let workspace = TempWorkspace::new("link-alias-import");
    workspace.write("src/sum.ts", "export const sum = 1;\n");
    workspace.write(
        "tests/sum.test.ts",
        "import { sum } from '../alias/sum';\ntest('s', () => { expect(sum).toBe(1); });\n",
    );
    symlink("src", workspace.0.join("alias"))?;
    assert_eq!(
        std::fs::canonicalize(workspace.0.join("alias"))?,
        std::fs::canonicalize(workspace.0.join("src"))?,
        "the alias must resolve to the real indexed directory, not dangle"
    );
    let scan =
        visit_workspace_with_handwritten(&workspace.0, DEFAULT_TS_MAX_WORKSPACE_FILES, &[], &[]);
    assert!(scan.files.iter().any(|file| file.ends_with("src/sum.ts")));
    assert_eq!(scan.skipped_links, 1, "{:?}", scan.files);

    // Control: the same real alias that nothing imports through is not
    // counted, so the count above comes from the import scan alone.
    workspace.write(
        "tests/sum.test.ts",
        "import { sum } from '../src/sum';\ntest('s', () => { expect(sum).toBe(1); });\n",
    );
    let scan =
        visit_workspace_with_handwritten(&workspace.0, DEFAULT_TS_MAX_WORKSPACE_FILES, &[], &[]);
    assert_eq!(scan.skipped_links, 0, "{:?}", scan.files);

    // A comment quote before the real import must not hide it.
    workspace.write(
        "tests/sum.test.ts",
        "/* \" */ import { sum } from \"../alias/sum\";\ntest('s', () => {});\n",
    );
    let scan =
        visit_workspace_with_handwritten(&workspace.0, DEFAULT_TS_MAX_WORKSPACE_FILES, &[], &[]);
    assert_eq!(scan.skipped_links, 1, "{:?}", scan.files);
    Ok(())
}

/// A file that spells the alias's real path (`real/skills`) is not an
/// import through `link/skills`; an import through the link still counts
/// (a real repository's triage script mentions its own tooling path, #10899).
#[cfg(unix)]
#[test]
fn discovery_ignores_the_real_spelling_of_an_alias_target() -> std::io::Result<()> {
    use std::os::unix::fs::symlink;
    let workspace = TempWorkspace::new("link-alias-real-spelling");
    workspace.write(
        "real/skills/run.ts",
        "// usage: run real/skills/run.ts\nexport const real = 'real/skills/run';\n",
    );
    std::fs::create_dir_all(workspace.0.join("link"))?;
    symlink("../real/skills", workspace.0.join("link/skills"))?;
    assert_eq!(
        std::fs::canonicalize(workspace.0.join("link/skills"))?,
        std::fs::canonicalize(workspace.0.join("real/skills"))?,
        "the alias must resolve to the real indexed directory, not dangle"
    );
    let scan =
        visit_workspace_with_handwritten(&workspace.0, DEFAULT_TS_MAX_WORKSPACE_FILES, &[], &[]);
    assert!(
        scan.files
            .iter()
            .any(|file| file.ends_with("real/skills/run.ts"))
    );
    assert_eq!(scan.skipped_links, 0, "{:?}", scan.files);

    // The same file also importing through the link is still counted.
    workspace.write(
        "real/skills/run.ts",
        "// real/skills/run.ts\nimport { x } from '../../link/skills/x';\n",
    );
    let scan =
        visit_workspace_with_handwritten(&workspace.0, DEFAULT_TS_MAX_WORKSPACE_FILES, &[], &[]);
    assert_eq!(scan.skipped_links, 1, "{:?}", scan.files);
    Ok(())
}

/// The real-spelling exemption matches whole path components: a link
/// under `unreal/` is not mistaken for a spelling under `real/`, in raw
/// text or in a decoded literal (#10901 review).
#[cfg(unix)]
#[test]
fn discovery_does_not_exempt_a_parent_that_only_ends_with_the_target_parent() -> std::io::Result<()>
{
    use std::os::unix::fs::symlink;
    let workspace = TempWorkspace::new("link-alias-suffix-parent");
    workspace.write("real/skills/x.ts", "export const x = 1;\n");
    std::fs::create_dir_all(workspace.0.join("unreal"))?;
    symlink("../real/skills", workspace.0.join("unreal/skills"))?;
    assert_eq!(
        std::fs::canonicalize(workspace.0.join("unreal/skills"))?,
        std::fs::canonicalize(workspace.0.join("real/skills"))?,
        "the alias must resolve to the real indexed directory, not dangle"
    );
    for import in [
        "import { x } from '../unreal/skills/x';\n",
        "import { x } from '../unreal\\u002fskills/x';\n",
    ] {
        workspace.write("tests/x.test.ts", import);
        let scan = visit_workspace_with_handwritten(
            &workspace.0,
            DEFAULT_TS_MAX_WORKSPACE_FILES,
            &[],
            &[],
        );
        assert_eq!(scan.skipped_links, 1, "{import}: {:?}", scan.files);
    }

    // Control: a spelling through the real parent is still the real path.
    workspace.write("tests/x.test.ts", "import { x } from '../real/skills/x';\n");
    let scan =
        visit_workspace_with_handwritten(&workspace.0, DEFAULT_TS_MAX_WORKSPACE_FILES, &[], &[]);
    assert_eq!(scan.skipped_links, 0, "{:?}", scan.files);
    Ok(())
}

/// Which directory a relative specifier names is decided by resolving it,
/// not by characters around the target's name: a link under `my.real`,
/// `my:real`, `my real`, `my[real` or `a+real` is reached by its own
/// spelling in raw text and in a decoded literal, while the real spelling
/// and a bare or prose mention are not imports through the link
/// (#10901 review).
#[cfg(unix)]
#[test]
fn discovery_resolves_specifiers_instead_of_guessing_component_boundaries() -> std::io::Result<()> {
    use std::os::unix::fs::symlink;
    for (index, parent) in ["my.real", "my:real", "my real", "my[real", "a+real"]
        .into_iter()
        .enumerate()
    {
        let workspace = TempWorkspace::new(&format!("link-alias-resolve-{index}"));
        workspace.write("real/skills/x.ts", "export const x = 1;\n");
        std::fs::create_dir_all(workspace.0.join(parent))?;
        symlink("../real/skills", workspace.0.join(parent).join("skills"))?;
        assert_eq!(
            std::fs::canonicalize(workspace.0.join(parent).join("skills"))?,
            std::fs::canonicalize(workspace.0.join("real/skills"))?,
            "the alias must resolve to the real indexed directory, not dangle"
        );
        let escaped = parent.replace('/', "");
        for (import, expected) in [
            (format!("import {{ x }} from '../{parent}/skills/x';\n"), 1),
            (
                format!("import {{ x }} from '../{escaped}\\u002fskills/x';\n"),
                1,
            ),
            ("import { x } from '../real/skills/x';\n".to_string(), 0),
            (
                "import { x } from '..\\u002freal/skills/x';\n".to_string(),
                0,
            ),
            (
                format!(
                    "// {parent}/skills is a tooling path\nexport const note = 'see {parent}/skills';\n"
                ),
                0,
            ),
        ] {
            workspace.write("tests/x.test.ts", &import);
            let scan = visit_workspace_with_handwritten(
                &workspace.0,
                DEFAULT_TS_MAX_WORKSPACE_FILES,
                &[],
                &[],
            );
            assert_eq!(
                scan.skipped_links, expected,
                "{parent}: {import}: {:?}",
                scan.files
            );
        }
    }
    Ok(())
}

/// The alias name is not limited to a restricted character set: `a$b`
/// imported as `../a$b/sum` is still matched (#10829 review).
#[cfg(unix)]
#[test]
fn discovery_counts_an_alias_whose_name_has_shell_characters() -> std::io::Result<()> {
    use std::os::unix::fs::symlink;
    let workspace = TempWorkspace::new("link-alias-dollar");
    workspace.write("src/sum.ts", "export const sum = 1;\n");
    workspace.write(
        "tests/sum.test.ts",
        "import { sum } from '../a$b/sum';\ntest('s', () => { expect(sum).toBe(1); });\n",
    );
    symlink("src", workspace.0.join("a$b"))?;
    let scan =
        visit_workspace_with_handwritten(&workspace.0, DEFAULT_TS_MAX_WORKSPACE_FILES, &[], &[]);
    assert_eq!(scan.skipped_links, 1, "{:?}", scan.files);
    Ok(())
}

/// A space in the alias name is ordinary import spelling: `'../my lib/sum'`
/// is matched, and the same alias with no importer is not counted.
#[cfg(unix)]
#[test]
fn discovery_counts_an_alias_whose_name_has_a_space_only_when_imported() -> std::io::Result<()> {
    use std::os::unix::fs::symlink;
    let workspace = TempWorkspace::new("link-alias-space");
    workspace.write("src/sum.ts", "export const sum = 1;\n");
    workspace.write(
        "tests/sum.test.ts",
        "import { sum } from '../src/sum';\ntest('s', () => { expect(sum).toBe(1); });\n",
    );
    symlink("src", workspace.0.join("my lib"))?;
    let scan =
        visit_workspace_with_handwritten(&workspace.0, DEFAULT_TS_MAX_WORKSPACE_FILES, &[], &[]);
    assert_eq!(scan.skipped_links, 0, "{:?}", scan.files);
    workspace.write(
        "tests/sum.test.ts",
        "import { sum } from '../my lib/sum';\ntest('s', () => { expect(sum).toBe(1); });\n",
    );
    let scan =
        visit_workspace_with_handwritten(&workspace.0, DEFAULT_TS_MAX_WORKSPACE_FILES, &[], &[]);
    assert_eq!(scan.skipped_links, 1, "{:?}", scan.files);
    Ok(())
}

/// An escaped spelling (`'../al\u0069as/lib'`) decodes to the alias name
/// without the raw text containing it, so it is counted; an unrelated
/// escape (`\n`) beside a direct import is not.
#[cfg(unix)]
#[test]
fn discovery_counts_an_alias_named_through_a_character_escape() -> std::io::Result<()> {
    use std::os::unix::fs::symlink;
    let workspace = TempWorkspace::new("link-alias-escape");
    workspace.write("src/sum.ts", "export const sum = 1;\n");
    symlink("src", workspace.0.join("alias"))?;
    workspace.write(
        "tests/sum.test.ts",
        "import { sum } from '../src/sum';\nconst note = 'a\\nb';\ntest('s', () => { expect(sum).toBe(1); });\n",
    );
    let scan =
        visit_workspace_with_handwritten(&workspace.0, DEFAULT_TS_MAX_WORKSPACE_FILES, &[], &[]);
    assert_eq!(scan.skipped_links, 0, "{:?}", scan.files);
    workspace.write(
        "tests/sum.test.ts",
        "import { sum } from '../al\\u0069as/sum';\ntest('s', () => { expect(sum).toBe(1); });\n",
    );
    let scan =
        visit_workspace_with_handwritten(&workspace.0, DEFAULT_TS_MAX_WORKSPACE_FILES, &[], &[]);
    assert_eq!(scan.skipped_links, 1, "{:?}", scan.files);

    // An escaped separator leaves neither `./` nor `/alias` in the raw
    // text; the decoded literal still names the link.
    workspace.write(
        "tests/sum.test.ts",
        "import { sum } from '..\\u002falias/sum';\ntest('s', () => { expect(sum).toBe(1); });\n",
    );
    let scan =
        visit_workspace_with_handwritten(&workspace.0, DEFAULT_TS_MAX_WORKSPACE_FILES, &[], &[]);
    assert_eq!(scan.skipped_links, 1, "{:?}", scan.files);

    // Escapes beside an unrelated, cleanly parsed import do not count
    // (zod's unicode-heavy tests must keep the tooling alias exempt).
    workspace.write(
        "tests/sum.test.ts",
        "import { sum } from '../src/sum';\nconst snow = '\\u2603';\ntest('s', () => { expect(sum).toBe(1); });\n",
    );
    let scan =
        visit_workspace_with_handwritten(&workspace.0, DEFAULT_TS_MAX_WORKSPACE_FILES, &[], &[]);
    assert_eq!(scan.skipped_links, 0, "{:?}", scan.files);
    Ok(())
}

/// A directory the walk cannot list hides its sources, so a link aliasing
/// it stays counted (#10829). Skipped when the process can read it anyway
/// (running as root).
#[cfg(unix)]
#[test]
fn discovery_counts_an_alias_of_a_directory_it_cannot_list() -> std::io::Result<()> {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let workspace = TempWorkspace::new("link-unlistable");
    workspace.write("src/keep.ts", "export const keep = 1;\n");
    workspace.write("private/lost.test.ts", "test('x', () => {});\n");
    let private = workspace.0.join("private");
    fs::set_permissions(&private, fs::Permissions::from_mode(0o300))?;
    symlink(&private, workspace.0.join("alias.md"))?;
    let unlistable = fs::read_dir(&private).is_err();
    let scan =
        visit_workspace_with_handwritten(&workspace.0, DEFAULT_TS_MAX_WORKSPACE_FILES, &[], &[]);
    fs::set_permissions(&private, fs::Permissions::from_mode(0o700))?;
    // #18940: the directory the walk could not list is counted, and a
    // directory it could list is not.
    assert_eq!(scan.unlisted_entries, usize::from(unlistable));
    if unlistable {
        assert_eq!(scan.skipped_links, 1, "{:?}", scan.files);
    }
    Ok(())
}

/// A Unix socket is neither dir, file, nor link, so before the
/// special-file exclusion it incremented `skipped_links` — a workspace
/// with no link at all would have disclosed a link limitation
/// (review #4138). The socket must be excluded without counting, and
/// real sources stay indexed.
#[cfg(unix)]
#[test]
fn discovery_does_not_count_sockets_as_skipped_links() {
    let workspace = TempWorkspace::new("socket-skip");
    workspace.write(
        "src/sum.ts",
        "export function sum(a: number, b: number): number {\n  return a + b;\n}\n",
    );
    let socket_path = workspace.0.join("agent.sock");
    let listener = match std::os::unix::net::UnixListener::bind(&socket_path) {
        Ok(listener) => listener,
        Err(_) => return, // platform refused; nothing to assert here
    };

    let scan =
        visit_workspace_with_handwritten(&workspace.0, DEFAULT_TS_MAX_WORKSPACE_FILES, &[], &[]);
    assert_eq!(
        scan.skipped_links, 0,
        "a socket is not a link and must not disclose a link limitation"
    );
    assert!(
        scan.files.iter().any(|file| file.ends_with("src/sum.ts")),
        "the real source must still be indexed: {:?}",
        scan.files
    );
    drop(listener);
}

#[test]
fn workspace_walk_skips_excluded_and_generated_files_but_keeps_near_misses() {
    let workspace = TempWorkspace::new("excluded-near-miss");
    for rel in [
        "src/ok.ts",
        "src/generated.ts",
        "src/regenerated.js",
        "src/build.ts",
        "node_modules/left-pad/index.js",
        "dist/bundle.js",
        "build/out.ts",
        "out/tsc.ts",
        "coverage/lcov.js",
        ".next/server.ts",
        ".cache/sw.js",
        "vendor/lib.ts",
        "src/__generated__/types.ts",
        "src/cart.generated.ts",
        "src/types.generated.d.ts",
    ] {
        workspace.write(rel, "export const value = 1;\n");
    }
    let scan = visit_workspace_with_handwritten(&workspace.0, 10_000, &[], &[]);
    assert!(!scan.truncated, "scan must not trip the cap");
    for expected in [
        "src/ok.ts",
        "src/generated.ts",
        "src/regenerated.js",
        "src/build.ts",
    ] {
        assert!(
            scan.files.iter().any(|path| path == Path::new(expected)),
            "expected near-miss {expected} in {:?}",
            scan.files
        );
    }
    for excluded in [
        "node_modules/left-pad/index.js",
        "dist/bundle.js",
        "build/out.ts",
        "out/tsc.ts",
        "coverage/lcov.js",
        ".next/server.ts",
        ".cache/sw.js",
        "vendor/lib.ts",
        "src/__generated__/types.ts",
        "src/cart.generated.ts",
        "src/types.generated.d.ts",
    ] {
        assert!(
            !scan.files.iter().any(|path| path == Path::new(excluded)),
            "did not expect {excluded} in {:?}",
            scan.files
        );
    }
}

/// #20592: a text is ruled out without a parse only when the parse would rule
/// it out too, so every spelling a decoded literal can give the link's name
/// must be kept.
#[test]
fn a_text_ruled_out_without_a_parse_reaches_no_alias() {
    let file = Path::new("tests/sum.test.tsx");
    let parts = ["alias".to_string()];
    let reaching = [
        "import { sum } from '../alias/sum';\n",
        "import { sum } from '../al\\u0069as/sum';\n",
        "import { sum } from '../al\\x69as/sum';\n",
        "import { sum } from '../\\alias/sum';\n",
        "import { sum } from '../al\\ias/sum';\n",
        "import { sum } from '../al\\\nias/sum';\n",
        "import { sum } from '../al\\\u{2028}ias/sum';\n",
        "const sum = `../al\\ias/sum`;\n",
        "const raw = tag`\\8`;\n",
        "const raw = tag`\\9`;\n",
        "const broken = ; // /alias\n",
        "const broken = '\\u0041' = ;\n",
    ];
    for text in reaching {
        assert!(
            literal_reaches_alias(text, file, "/alias", &parts),
            "the parse finds the link in {text:?}"
        );
        assert!(may_spell_alias(text, "alias"), "{text:?} must be parsed");
    }
    let entity = "const sum = <A from=\"../al&#105;as/sum\" />;\n";
    assert!(may_spell_alias(entity, "alias"), "an entity is parsed");
    let ruled_out = [
        "",
        "import { sum } from '../src/sum';\n",
        "const row = /\\d+\\s/.test('a\\nb') && flag;\n",
        "const broken = ;\n",
        "import { sum } from '../ali/as';\n",
    ];
    for text in ruled_out {
        assert!(!may_spell_alias(text, "alias"), "{text:?} needs no parse");
        assert!(!literal_reaches_alias(text, file, "/alias", &parts));
    }
}

/// One pass over the files answers for every link: only the links a file
/// imports through count, and an oversized file counts for all of them.
#[cfg(unix)]
#[test]
fn discovery_counts_only_the_aliases_imported_through() -> std::io::Result<()> {
    use std::os::unix::fs::symlink;
    let workspace = TempWorkspace::new("link-alias-many");
    workspace.write("src/sum.ts", "export const sum = 1;\n");
    for index in 0..40 {
        workspace.write(
            &format!("lib/file{index}.ts"),
            "export const other = 'src/sum';\n",
        );
    }
    workspace.write("tests/a.test.ts", "import { sum } from '../first/sum';\n");
    for alias in ["first", "second", "third"] {
        symlink("src", workspace.0.join(alias))?;
    }
    let scan =
        visit_workspace_with_handwritten(&workspace.0, DEFAULT_TS_MAX_WORKSPACE_FILES, &[], &[]);
    assert_eq!(scan.skipped_links, 1, "{:?}", scan.files);

    let oversized = usize::try_from(ALIAS_IMPORT_SCAN_MAX_BYTES).map_err(std::io::Error::other)?;
    workspace.write("lib/large.ts", &" ".repeat(oversized + 1));
    let scan =
        visit_workspace_with_handwritten(&workspace.0, DEFAULT_TS_MAX_WORKSPACE_FILES, &[], &[]);
    assert_eq!(scan.skipped_links, 3, "{:?}", scan.files);
    Ok(())
}
