#![cfg(not(ripr_lib_test_skip = "analysis::workspace"))]
use super::*;
use crate::analysis::workspace::discover_rust_files;
use std::fs;
use std::path::Path;

fn files(paths: &[&str]) -> Vec<PathBuf> {
    paths.iter().map(PathBuf::from).collect()
}

#[test]
fn nfc_diff_path_matches_nfd_walked_file_when_normalization_is_injected() {
    let nfc = PathBuf::from("caf\u{e9}.rs");
    let walked = [PathBuf::from("cafe\u{301}.rs"), PathBuf::from("src/lib.rs")];
    let fold =
        |path: &Path| crate::analysis::diff::diff_path_identity_key_with(path, false, true, true);
    let exact =
        |path: &Path| crate::analysis::diff::diff_path_identity_key_with(path, false, true, false);
    assert_eq!(
        changed_existing_files_with(&walked, std::slice::from_ref(&nfc), fold),
        std::slice::from_ref(&nfc),
        "NFC git path must match the NFD walked file when normalization is injected (#8419)"
    );
    assert!(
        changed_existing_files_with(&walked, std::slice::from_ref(&nfc), exact).is_empty(),
        "NFC and NFD café.rs must stay unmatched when the fold is off"
    );
    assert_eq!(
        changed_existing_files_with(
            std::slice::from_ref(&nfc),
            std::slice::from_ref(&nfc),
            exact
        ),
        std::slice::from_ref(&nfc)
    );
}

#[cfg(not(target_os = "macos"))]
#[test]
fn host_walk_membership_keeps_nfc_and_nfd_distinct_off_macos() {
    let nfc = PathBuf::from("caf\u{e9}.rs");
    let nfd = PathBuf::from("cafe\u{301}.rs");
    assert!(
        changed_existing_files(&[nfd], &[nfc]).is_empty(),
        "Linux/Windows host walk membership must not fold NFC/NFD (#8419)"
    );
}

/// #8419: Draft/Fast keeps one entry per file when the git path and the
/// walked name differ only by NFC/NFD. The changed file keeps git's
/// spelling; with the fold off both stay, and unrelated package files stay.
#[test]
fn draft_union_keeps_one_spelling_per_normalized_file() {
    let nfc = PathBuf::from("src/caf\u{e9}.rs");
    let nfd = PathBuf::from("src/cafe\u{301}.rs");
    let package = files(&["src/lib.rs"])
        .into_iter()
        .chain([nfd.clone()])
        .collect::<Vec<_>>();
    let fold =
        |path: &Path| crate::analysis::diff::diff_path_identity_key_with(path, false, true, true);
    let exact =
        |path: &Path| crate::analysis::diff::diff_path_identity_key_with(path, false, true, false);
    assert_eq!(
        union_with_changed_spelling(package.clone(), vec![nfc.clone()], fold),
        vec![nfc.clone(), PathBuf::from("src/lib.rs")],
        "the NFD walked name collapses into the NFC changed path"
    );
    let mut both = vec![nfc.clone(), nfd.clone(), PathBuf::from("src/lib.rs")];
    both.sort();
    assert_eq!(
        union_with_changed_spelling(package, vec![nfc], exact),
        both,
        "byte-distinct names stay distinct without the fold"
    );
}

/// #8419 host rule through the real Draft/Fast selection: macOS folds the
/// NFC git path and the NFD walked name into one entry with git's spelling;
/// other hosts never match them, so the walked name stays alone.
#[test]
fn draft_and_fast_select_one_spelling_for_a_normalized_changed_file() {
    let nfc = PathBuf::from("crates/pricing/src/caf\u{e9}.rs");
    let nfd = PathBuf::from("crates/pricing/src/cafe\u{301}.rs");
    let lib = PathBuf::from("crates/pricing/src/lib.rs");
    let all = vec![lib.clone(), nfd.clone()];
    for mode in [AnalysisMode::Draft, AnalysisMode::Fast] {
        let selected = select_rust_files_for_mode(&all, std::slice::from_ref(&nfc), mode, true);
        let expected = if cfg!(target_os = "macos") {
            vec![nfc.clone(), lib.clone()]
        } else {
            vec![nfd.clone(), lib.clone()]
        };
        assert_eq!(selected, expected, "{mode:?}");
    }
}

fn temp_dir(name: &str) -> Result<PathBuf, String> {
    let stamp = crate::testing::unique_temp_suffix();
    let dir = std::env::temp_dir().join(format!("ripr-workspace-{name}-{stamp}"));
    fs::create_dir_all(&dir).map_err(|err| format!("create temp dir failed: {err}"))?;
    Ok(dir)
}

#[test]
fn instant_indexes_changed_rust_files_only() {
    let all = files(&["src/lib.rs", "tests/pricing.rs", "crates/other/src/lib.rs"]);
    let selected =
        select_rust_files_for_mode(&all, &files(&["src/lib.rs"]), AnalysisMode::Instant, true);
    assert_eq!(selected, files(&["src/lib.rs"]));
}

/// A narrowed selection must bring the unchanged default-layout parents
/// of changed module children (#3533): composition derives a child's
/// context from its parent declaration, so a changed-files-only index
/// would leave test-only helpers as production subjects.
#[test]
fn narrowed_selection_brings_out_of_line_module_parents() {
    let all = files(&["src/lib.rs", "src/foo.rs", "src/foo/tests.rs"]);
    let expected_identity = |mut expected: Vec<PathBuf>| {
        expected.sort();
        expected
    };
    let selected = select_rust_files_for_mode(
        &all,
        &files(&["src/foo/tests.rs"]),
        AnalysisMode::Instant,
        true,
    );
    assert_eq!(
        selected,
        expected_identity(files(&["src/foo.rs", "src/foo/tests.rs", "src/lib.rs"])),
        "the child's stem-directory parent and the workspace root arrive with it"
    );
    // include_unchanged_tests=false narrows Deep the same way.
    assert_eq!(
        select_rust_files_for_mode(
            &all,
            &files(&["src/foo/tests.rs"]),
            AnalysisMode::Deep,
            false
        ),
        expected_identity(files(&["src/foo.rs", "src/foo/tests.rs", "src/lib.rs"]))
    );
}

/// The common sibling include shape: a changed fragment's compilation
/// unit in the same directory is pulled in, so the include edge resolves
/// and the fragment inherits its context.
#[test]
fn narrowed_selection_brings_the_include_unit_for_sibling_fragments() {
    let all = files(&["src/lib.rs", "src/fragment.rs"]);
    let selected = select_rust_files_for_mode(
        &all,
        &files(&["src/fragment.rs"]),
        AnalysisMode::Instant,
        true,
    );
    let mut expected = files(&["src/fragment.rs", "src/lib.rs"]);
    expected.sort();
    assert_eq!(selected, expected);
}

/// A `mod.rs` child's declaring files live in the parent directory.
#[test]
fn narrowed_selection_brings_mod_rs_children_parents() {
    let all = files(&["src/foo.rs", "src/foo/tests/mod.rs"]);
    let selected = select_rust_files_for_mode(
        &all,
        &files(&["src/foo/tests/mod.rs"]),
        AnalysisMode::Instant,
        true,
    );
    let mut expected = files(&["src/foo.rs", "src/foo/tests/mod.rs"]);
    expected.sort();
    assert_eq!(selected, expected);
}

/// The closure adds only real candidates: a child whose default-layout
/// parents do not exist in the workspace pulls nothing extra in.
#[test]
fn narrowed_selection_closure_adds_only_existing_candidates() {
    let all = files(&["crates/alpha/src/lib.rs", "crates/alpha/src/foo/tests.rs"]);
    let selected = select_rust_files_for_mode(
        &all,
        &files(&["crates/alpha/src/foo/tests.rs"]),
        AnalysisMode::Instant,
        true,
    );
    assert_eq!(
        selected,
        files(&["crates/alpha/src/foo/tests.rs"]),
        "crates/alpha/src/foo.rs is absent from the workspace list, so nothing is added"
    );
}

#[test]
fn draft_and_fast_index_changed_package_files() {
    let all = files(&[
        "crates/pricing/src/lib.rs",
        "crates/pricing/tests/pricing.rs",
        "crates/risk/src/lib.rs",
        "crates/risk/tests/risk.rs",
    ]);
    let changed = files(&["crates/pricing/src/lib.rs"]);

    for mode in [AnalysisMode::Draft, AnalysisMode::Fast] {
        let selected = select_rust_files_for_mode(&all, &changed, mode, true);
        assert_eq!(
            selected,
            files(&[
                "crates/pricing/src/lib.rs",
                "crates/pricing/tests/pricing.rs"
            ])
        );
    }
}

#[test]
fn deep_and_ready_index_entire_workspace() {
    let all = files(&["src/lib.rs", "tests/pricing.rs", "crates/other/src/lib.rs"]);
    let changed = files(&["src/lib.rs"]);

    for mode in [AnalysisMode::Deep, AnalysisMode::Ready] {
        let selected = select_rust_files_for_mode(&all, &changed, mode, true);
        assert_eq!(
            selected,
            files(&["crates/other/src/lib.rs", "src/lib.rs", "tests/pricing.rs"])
        );
    }
}

/// #10353: Ready matches Instant/Draft/Fast when the diff names no Rust
/// file. Scanning the whole workspace for a docs-only diff would only
/// surface limitations about files the run never needed. Dependent
/// roots cannot revive a whole-workspace scan for an empty changed set.
#[test]
fn ready_without_changed_rust_indexes_nothing() {
    let all = files(&["src/lib.rs", "tests/pricing.rs", "crates/other/src/lib.rs"]);
    let selected = select_rust_files_for_mode(&all, &[], AnalysisMode::Ready, true);
    assert!(
        selected.is_empty(),
        "Ready with no changed Rust must not index the workspace: {selected:?}"
    );
    let dependents = ["crates/other/".to_string()]
        .into_iter()
        .collect::<std::collections::BTreeSet<_>>();
    let with_dependents = select_rust_files_for_mode_with_dependent_packages(
        &all,
        &[],
        AnalysisMode::Ready,
        true,
        &dependents,
        &["crates/other/".to_string()],
    );
    assert!(
        with_dependents.is_empty(),
        "Ready with no changed Rust must ignore dependent roots: {with_dependents:?}"
    );
}

/// Deep still indexes the whole workspace on an empty changed set. That
/// split is intentional: #10353 is Ready only.
#[test]
fn deep_without_changed_rust_still_indexes_workspace() {
    let all = files(&["src/lib.rs", "tests/pricing.rs", "crates/other/src/lib.rs"]);
    let selected = select_rust_files_for_mode(&all, &[], AnalysisMode::Deep, true);
    assert_eq!(
        selected,
        files(&["crates/other/src/lib.rs", "src/lib.rs", "tests/pricing.rs"])
    );
}

#[test]
fn operator_mode_tiers_are_pinned_for_defaults_first_adoption() {
    let all = files(&[
        "crates/pricing/src/lib.rs",
        "crates/pricing/tests/pricing.rs",
        "crates/risk/src/lib.rs",
        "crates/risk/tests/risk.rs",
    ]);
    let changed = files(&["crates/pricing/src/lib.rs"]);

    assert_eq!(
        select_rust_files_for_mode(&all, &changed, AnalysisMode::Instant, true),
        files(&["crates/pricing/src/lib.rs"])
    );
    assert_eq!(
        select_rust_files_for_mode(&all, &changed, AnalysisMode::Draft, true),
        files(&[
            "crates/pricing/src/lib.rs",
            "crates/pricing/tests/pricing.rs"
        ])
    );
    assert_eq!(
        select_rust_files_for_mode(&all, &changed, AnalysisMode::Fast, true),
        files(&[
            "crates/pricing/src/lib.rs",
            "crates/pricing/tests/pricing.rs"
        ])
    );
    assert_eq!(
        select_rust_files_for_mode(&all, &changed, AnalysisMode::Deep, true),
        files(&[
            "crates/pricing/src/lib.rs",
            "crates/pricing/tests/pricing.rs",
            "crates/risk/src/lib.rs",
            "crates/risk/tests/risk.rs"
        ])
    );
    assert_eq!(
        select_rust_files_for_mode(&all, &changed, AnalysisMode::Ready, true),
        files(&[
            "crates/pricing/src/lib.rs",
            "crates/pricing/tests/pricing.rs",
            "crates/risk/src/lib.rs",
            "crates/risk/tests/risk.rs"
        ])
    );
}

#[test]
fn source_role_excludes_xtask_automation() {
    assert!(
        !crate::analysis::workspace::classify_with(
            Path::new("xtask/src/main.rs"),
            &crate::analysis::workspace::SourceRoleContext::empty(),
        )
        .seeds_production_findings()
    );
    assert!(
        crate::analysis::workspace::classify_with(
            Path::new("crates/ripr/src/lib.rs"),
            &crate::analysis::workspace::SourceRoleContext::empty(),
        )
        .seeds_production_findings()
    );
}

#[test]
fn repo_discovery_skips_fixture_tree_but_fixture_roots_still_work() -> Result<(), String> {
    let root = temp_dir("fixtures")?;
    fs::create_dir_all(root.join("src")).map_err(|err| format!("create root src failed: {err}"))?;
    fs::create_dir_all(root.join("fixtures/boundary/input/src"))
        .map_err(|err| format!("create fixture src failed: {err}"))?;
    fs::write(root.join("src/lib.rs"), "")
        .map_err(|err| format!("write root src failed: {err}"))?;
    fs::write(root.join("fixtures/boundary/input/src/lib.rs"), "")
        .map_err(|err| format!("write fixture src failed: {err}"))?;

    assert_eq!(discover_rust_files(&root)?, files(&["src/lib.rs"]));
    assert_eq!(
        discover_rust_files(&root.join("fixtures/boundary/input"))?,
        files(&["src/lib.rs"])
    );
    Ok(())
}

#[test]
fn no_unchanged_tests_limits_any_mode_to_changed_files() {
    let all = files(&["src/lib.rs", "tests/pricing.rs"]);
    let selected =
        select_rust_files_for_mode(&all, &files(&["src/lib.rs"]), AnalysisMode::Deep, false);
    assert_eq!(selected, files(&["src/lib.rs"]));
}

#[test]
fn draft_and_fast_selection_is_stable_and_subset_of_workspace() {
    let corpus = [
        "src/lib.rs",
        "src/main.rs",
        "tests/root.rs",
        "examples/root.rs",
        "benches/root.rs",
        "crates/alpha/src/lib.rs",
        "crates/alpha/tests/alpha.rs",
        "crates/beta/src/lib.rs",
        "crates/beta/tests/beta.rs",
        "crates/gamma/src/lib.rs",
        "crates/gamma/tests/gamma.rs",
        "tools/helper/src/lib.rs",
        "tools/helper/tests/helper.rs",
    ];
    let all = files(&corpus);

    let mut seed = 0x5EED_u64;
    for _case in 0..256 {
        let mut changed = Vec::new();
        for path in &all {
            if next_u64(&mut seed) & 1 == 0 {
                changed.push(path.clone());
            }
        }

        for mode in [AnalysisMode::Draft, AnalysisMode::Fast] {
            let selected = select_rust_files_for_mode(&all, &changed, mode, true);

            assert!(selected.windows(2).all(|w| w[0] < w[1]));
            assert!(selected.iter().all(|path| all.contains(path)));
            assert!(
                changed
                    .iter()
                    .filter(|path| all.contains(path))
                    .all(|path| selected.contains(path))
            );
        }
    }
}

fn next_u64(seed: &mut u64) -> u64 {
    *seed = seed
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    *seed
}

/// #2970 slice C: the a <- b <- c path-dep chain plus unrelated d. The
/// dependent roots enter the Draft/Fast package selection, `d` stays out,
/// and the direction is discriminated: expansion from `a` (nothing
/// depends on `a` in the forward direction) is what brings `b`/`c` in, so
/// a swapped forward/reverse adjacency — whose expansion of `a` is empty
/// — loses the dependent files.
#[test]
fn dependent_packages_enter_draft_and_fast_selection() {
    let all = files(&[
        "a/src/lib.rs",
        "b/src/lib.rs",
        "b/tests/behavior.rs",
        "c/src/lib.rs",
        "d/src/lib.rs",
        "d/tests/d.rs",
    ]);
    let changed = files(&["a/src/lib.rs"]);
    let dependents = ["b/".to_string(), "c/".to_string()]
        .into_iter()
        .collect::<std::collections::BTreeSet<_>>();
    let prefixes = ["", "a/", "b/", "c/", "d/"]
        .into_iter()
        .map(str::to_string)
        .collect::<Vec<_>>();

    for mode in [AnalysisMode::Draft, AnalysisMode::Fast] {
        let selected = select_rust_files_for_mode_with_dependent_packages(
            &all,
            &changed,
            mode,
            true,
            &dependents,
            &prefixes,
        );
        assert_eq!(
            selected,
            files(&[
                "a/src/lib.rs",
                "b/src/lib.rs",
                "b/tests/behavior.rs",
                "c/src/lib.rs"
            ]),
            "{mode:?}: dependent crates b and c enter scope, unrelated d stays out"
        );
    }
}

/// Empty dependent roots reproduce the unchanged package selection
/// exactly: expansion only ever adds, never narrows.
#[test]
fn empty_dependent_roots_reproduce_the_unchanged_selection() {
    let all = files(&["a/src/lib.rs", "b/src/lib.rs", "b/tests/b.rs"]);
    let changed = files(&["a/src/lib.rs"]);
    let selected = select_rust_files_for_mode_with_dependent_packages(
        &all,
        &changed,
        AnalysisMode::Draft,
        true,
        &std::collections::BTreeSet::new(),
        &[],
    );
    assert_eq!(selected, files(&["a/src/lib.rs"]));
}

/// #3616 review: a dependent crate's custom-target file carries no
/// heuristic package root (`b/lib/core.rs` matches no `src/`/`tests/`
/// pattern), so heuristic attribution alone would exclude it even
/// though `b` was attributed as a dependent. Prefix membership against
/// the graph-attributed dependent roots keeps such files indexed.
#[test]
fn dependent_custom_target_files_enter_selection_by_root_prefix() {
    let all = files(&[
        "a/src/lib.rs",
        "b/lib/core.rs",
        "b/src/lib.rs",
        "d/src/lib.rs",
    ]);
    let changed = files(&["a/src/lib.rs"]);
    let dependents = ["b/".to_string()]
        .into_iter()
        .collect::<std::collections::BTreeSet<_>>();
    let prefixes = ["", "a/", "b/", "d/"]
        .into_iter()
        .map(str::to_string)
        .collect::<Vec<_>>();

    let selected = select_rust_files_for_mode_with_dependent_packages(
        &all,
        &changed,
        AnalysisMode::Draft,
        true,
        &dependents,
        &prefixes,
    );
    assert_eq!(
        selected,
        files(&["a/src/lib.rs", "b/lib/core.rs", "b/src/lib.rs"]),
        "the dependent's custom-target file enters by root prefix; unrelated d stays out"
    );
}

/// #3616 review, second round: a nested crate inside a dependent must
/// not leak into scope through the bare prefix rule — ownership of an
/// unattributed file is its nearest manifest, so the nested crate's
/// custom-target files stay out unless the nested manifest is itself a
/// dependent.
#[test]
fn nested_crate_inside_dependent_stays_out_unless_itself_dependent() {
    let all = files(&[
        "a/src/lib.rs",
        "b/src/lib.rs",
        "b/lib/core.rs",
        "b/plugins/inner/lib.rs",
        "d/src/lib.rs",
    ]);
    let changed = files(&["a/src/lib.rs"]);
    let dependents = ["b/".to_string()]
        .into_iter()
        .collect::<std::collections::BTreeSet<_>>();
    let prefixes = ["", "a/", "b/", "b/plugins/inner/", "d/"]
        .into_iter()
        .map(str::to_string)
        .collect::<Vec<_>>();

    let selected = select_rust_files_for_mode_with_dependent_packages(
        &all,
        &changed,
        AnalysisMode::Draft,
        true,
        &dependents,
        &prefixes,
    );
    assert_eq!(
        selected,
        files(&["a/src/lib.rs", "b/lib/core.rs", "b/src/lib.rs"]),
        "b's own custom target enters; the nested crate's files stay out while              b/plugins/inner is not itself a dependent"
    );
}

/// #3616 review: custom-target changed files carry no heuristic package
/// root, yet the expansion can still attribute dependent packages. The
/// dependent roots alone must keep the package narrowing alive — the
/// changed custom-target file enters through the changed-file set and
/// the dependents' files through their package roots.
#[test]
fn dependent_packages_narrow_selection_without_heuristic_changed_roots() {
    let all = files(&["t/lib/core.rs", "u/src/lib.rs", "u/tests/u.rs"]);
    let changed = files(&["t/lib/core.rs"]);
    let dependents = ["u/".to_string()]
        .into_iter()
        .collect::<std::collections::BTreeSet<_>>();

    let prefixes = ["", "t/", "u/"]
        .into_iter()
        .map(str::to_string)
        .collect::<Vec<_>>();
    assert_eq!(
        select_rust_files_for_mode_with_dependent_packages(
            &all,
            &changed,
            AnalysisMode::Draft,
            true,
            &dependents,
            &prefixes
        ),
        files(&["t/lib/core.rs", "u/src/lib.rs", "u/tests/u.rs"]),
        "the attributed dependents enter scope although no changed file has a heuristic root"
    );
    assert_eq!(
        select_rust_files_for_mode_with_dependent_packages(
            &all,
            &changed,
            AnalysisMode::Draft,
            true,
            &std::collections::BTreeSet::new(),
            &prefixes
        ),
        files(&["t/lib/core.rs"]),
        "without dependents only the changed file's own package t enters"
    );
}

/// Modes and toggles without package narrowing ignore the dependent
/// roots: Instant stays changed-files-only, Deep stays whole-workspace,
/// Ready stays whole-workspace when the diff names Rust, and
/// `include_unchanged_tests = false` stays changed-files-only in every
/// mode.
#[test]
fn dependent_roots_do_not_change_non_narrowing_selections() {
    let all = files(&["a/src/lib.rs", "b/src/lib.rs", "b/tests/b.rs"]);
    let changed = files(&["a/src/lib.rs"]);
    let dependents = ["b/".to_string()]
        .into_iter()
        .collect::<std::collections::BTreeSet<_>>();
    let prefixes = ["", "a/", "b/"]
        .into_iter()
        .map(str::to_string)
        .collect::<Vec<_>>();

    assert_eq!(
        select_rust_files_for_mode_with_dependent_packages(
            &all,
            &changed,
            AnalysisMode::Instant,
            true,
            &dependents,
            &prefixes
        ),
        files(&["a/src/lib.rs"]),
        "Instant must stay changed-files-only"
    );
    for mode in [AnalysisMode::Deep, AnalysisMode::Ready] {
        assert_eq!(
            select_rust_files_for_mode_with_dependent_packages(
                &all,
                &changed,
                mode,
                true,
                &dependents,
                &prefixes
            ),
            files(&["a/src/lib.rs", "b/src/lib.rs", "b/tests/b.rs"]),
            "{mode:?} already spans the workspace"
        );
    }
    for mode in [
        AnalysisMode::Instant,
        AnalysisMode::Draft,
        AnalysisMode::Fast,
        AnalysisMode::Deep,
        AnalysisMode::Ready,
    ] {
        assert_eq!(
            select_rust_files_for_mode_with_dependent_packages(
                &all,
                &changed,
                mode,
                false,
                &dependents,
                &prefixes
            ),
            files(&["a/src/lib.rs"]),
            "{mode:?} with include_unchanged_tests=false must stay changed-files-only"
        );
    }
}

/// #3705 / RIPR-SPEC-0174: the package-together baseline. A binary-only
/// change in a multi-target package keeps lib, integration tests,
/// examples, and benches together under Draft/Fast. A future narrowing
/// may omit one of these only with closure evidence; the binary label
/// alone is not such evidence, so removing package narrowing here must
/// fail this test (the Instant control below shows the edge is
/// load-bearing).
#[test]
fn draft_and_fast_keep_workspace_root_multi_target_package_together() {
    let all = files(&[
        "src/lib.rs",
        "src/main.rs",
        "tests/it.rs",
        "examples/ex.rs",
        "benches/b.rs",
        "crates/other/src/lib.rs",
    ]);
    let changed = files(&["src/main.rs"]);

    for mode in [AnalysisMode::Draft, AnalysisMode::Fast] {
        assert_eq!(
            select_rust_files_for_mode(&all, &changed, mode, true),
            files(&[
                "benches/b.rs",
                "examples/ex.rs",
                "src/lib.rs",
                "src/main.rs",
                "tests/it.rs",
            ]),
            "{mode:?}: binary-only change keeps the whole multi-target package"
        );
    }
}

/// #3705 / RIPR-SPEC-0174: per-crate separation for nested multi-target
/// crates. A binary-only change in `crates/app` keeps app's lib and
/// integration tests but excludes `crates/other`.
#[test]
fn draft_and_fast_keep_nested_multi_target_crate_together() {
    let all = files(&[
        "crates/app/src/lib.rs",
        "crates/app/src/main.rs",
        "crates/app/tests/app.rs",
        "crates/other/src/lib.rs",
        "crates/other/src/main.rs",
        "crates/other/tests/other.rs",
    ]);
    let changed = files(&["crates/app/src/main.rs"]);

    for mode in [AnalysisMode::Draft, AnalysisMode::Fast] {
        assert_eq!(
            select_rust_files_for_mode(&all, &changed, mode, true),
            files(&[
                "crates/app/src/lib.rs",
                "crates/app/src/main.rs",
                "crates/app/tests/app.rs",
            ]),
            "{mode:?}: app stays together, other stays out"
        );
    }
}

/// #3705 / RIPR-SPEC-0174: the load-bearing control. The
/// changed-files-plus-parents path (Instant) omits `tests/it.rs` for
/// the same binary-only change, proving the Draft/Fast package edge —
/// not proximity or the binary label — carries the integration test.
#[test]
fn instant_selection_leaves_integration_tests_behind_for_bin_only_change() {
    let all = files(&[
        "src/lib.rs",
        "src/main.rs",
        "tests/it.rs",
        "examples/ex.rs",
        "benches/b.rs",
    ]);
    let selected =
        select_rust_files_for_mode(&all, &files(&["src/main.rs"]), AnalysisMode::Instant, true);
    assert_eq!(selected, files(&["src/lib.rs", "src/main.rs"]));
    assert!(
        !selected.contains(&PathBuf::from("tests/it.rs")),
        "without the package edge the integration test is lost"
    );
}

/// #3705 / RIPR-SPEC-0174: the module-parent edge for the binary shape,
/// pinned directly. `src/lib.rs` is the declaring sibling of
/// `src/main.rs`; removing the closure from the pipeline must fail the
/// Instant pipeline tests and this direct pin.
#[test]
fn module_closure_brings_lib_sibling_for_bin_only_change() {
    let all = files(&["src/lib.rs", "src/main.rs", "tests/it.rs"]);
    assert_eq!(
        with_module_context_files(&all, files(&["src/main.rs"])),
        files(&["src/lib.rs", "src/main.rs"]),
        "the closure — not package narrowing — brings the lib sibling"
    );
}

/// The closure as it was before directories were asked once: every file asks,
/// and every level inserts into one ordered set.
fn module_context_file_by_file(all_files: &[PathBuf], selected: Vec<PathBuf>) -> Vec<PathBuf> {
    if selected.len() >= all_files.len() {
        return selected;
    }
    let known: BTreeSet<&PathBuf> = all_files.iter().collect();
    let mut result: BTreeSet<PathBuf> = selected.into_iter().collect();
    let mut frontier: Vec<PathBuf> = result.iter().cloned().collect();
    while !frontier.is_empty() {
        let mut next = Vec::new();
        for candidate in frontier
            .iter()
            .flat_map(|file| module_parent_candidates(file))
        {
            if known.contains(&candidate) && result.insert(candidate.clone()) {
                next.push(candidate);
            }
        }
        frontier = next;
    }
    result.into_iter().collect()
}

#[test]
fn the_files_of_one_directory_ask_for_its_module_files_once() {
    let mut all = files(&[
        "a/src/lib.rs",
        "a/src/deep.rs",
        "a/src/deep/mod.rs",
        "b/main.rs",
    ]);
    all.extend((0..40).map(|n| PathBuf::from(format!("a/src/deep/er/m{n}.rs"))));
    all.extend(files(&[
        "a/src/deep/er.rs",
        "b/x/mod.rs",
        "b/x/y.rs",
        "top.rs",
        "mod.rs",
    ]));
    for step in 1..all.len() {
        for start in 0..3 {
            let mut selected: Vec<PathBuf> =
                all.iter().skip(start).step_by(step).cloned().collect();
            // Unsorted, with a file twice and one the workspace does not list.
            selected.reverse();
            selected.extend(files(&["b/x/y.rs", "a/src/deep/er/unlisted.rs"]));
            assert_eq!(
                with_module_context_files(&all, selected.clone()),
                module_context_file_by_file(&all, selected),
                "every {step} from {start}"
            );
        }
    }
    let selected = all
        .iter()
        .filter(|file| file.starts_with("a/src/deep/er"))
        .cloned();
    let before = DIRECTORIES_ASKED.with(std::cell::Cell::get);
    let found = with_module_context_files(&all, selected.collect());
    // `er` for all forty files, then the directories of `deep/er.rs` and
    // `deep/mod.rs`, and of `deep.rs` and `lib.rs`.
    assert_eq!(DIRECTORIES_ASKED.with(std::cell::Cell::get) - before, 3);
    assert_eq!(found.len(), 44);
}

/// #3705 / RIPR-SPEC-0174: custom-path ownership. A changed
/// custom-target file with no heuristic root (`[lib] path =
/// "lib/core.rs"`) belongs to its nearest manifest, so Draft narrowing
/// keeps that package together. The earlier changed-files-only fallback
/// left every sibling integration test unindexed, turning a tested
/// change into `no_static_path`. A nested package still owns its own
/// custom targets, and the root package's tests stay out of its scope.
#[test]
fn custom_target_change_keeps_its_manifest_package_together() {
    let all = files(&[
        "lib/odd.rs",
        "lib/odd/helper.rs",
        "pkg/lib/core.rs",
        "pkg/tests/core.rs",
        "tests/t.rs",
    ]);
    let prefixes = ["".to_string(), "pkg/".to_string()];
    let select = |changed: &[&str], dependents: &[&str]| {
        select_rust_files_for_mode_with_dependent_packages(
            &all,
            &files(changed),
            AnalysisMode::Draft,
            true,
            &dependents.iter().map(|root| root.to_string()).collect(),
            &prefixes,
        )
    };

    assert_eq!(
        select(&["pkg/lib/core.rs"], &[]),
        files(&["pkg/lib/core.rs", "pkg/tests/core.rs"]),
        "the nested manifest owns its custom target and brings its tests; root tests stay out"
    );
    assert_eq!(
        select(&["lib/odd.rs"], &[]),
        files(&["lib/odd/helper.rs", "lib/odd.rs", "tests/t.rs"]),
        "the root package's custom lib root brings its module and tests; pkg stays out"
    );
    assert_eq!(
        select(&["lib/odd.rs"], &["pkg/"]),
        files(&[
            "lib/odd/helper.rs",
            "lib/odd.rs",
            "pkg/lib/core.rs",
            "pkg/tests/core.rs",
            "tests/t.rs",
        ]),
        "attributed dependents still add their packages"
    );
}
