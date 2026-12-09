#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::workspace"))]
use super::*;

fn role(path: &str) -> SourceRole {
    classify(Path::new(path))
}

#[test]
fn cargo_fuzz_harness_is_test_evidence_even_when_declared_as_a_bin() {
    // #11293: `fuzz/fuzz_targets/<name>.rs` is a declared `[[bin]]` of
    // the nested cargo-fuzz package, but it is harness surface and must
    // not seed production findings.
    for path in [
        "fuzz/fuzz_targets/fuzz_ryu.rs",
        "crates/core/fuzz/fuzz_targets/parse.rs",
        "fuzz\\fuzz_targets\\fuzz_ryu.rs",
        "./fuzz/fuzz_targets/fuzz_ryu.rs",
    ] {
        assert_eq!(role(path), SourceRole::TestEvidence, "{path}");
        let mut context = SourceRoleContext::empty();
        context
            .declared_production_sources
            .insert(PathBuf::from(path.replace('\\', "/")));
        assert!(!seeds_diff_probes(Path::new(path), &context), "{path}");
    }
    // Negative: lookalikes and ordinary production stay as they were.
    for path in [
        "src/fuzz/fuzz_targets_helper.rs",
        "fuzz_targets/standalone.rs",
        "src/fuzz_targets/lib.rs",
        "fuzz/src/lib.rs",
        // A library module that happens to live under `src/` is
        // production code even when declared and named like a harness.
        "src/fuzz/fuzz_targets/engine.rs",
        "prod/src/fuzz/fuzz_targets/engine.rs",
    ] {
        assert_ne!(role(path), SourceRole::TestEvidence, "{path}");
    }
    assert_eq!(
        role("prod/src/fuzz/fuzz_targets/engine.rs"),
        SourceRole::ProductionSubject
    );
    assert_eq!(
        role("src/fuzz/fuzz_targets/engine.rs"),
        SourceRole::ProductionSubject
    );
    assert_eq!(role("fuzz/src/lib.rs"), SourceRole::ProductionSubject);
}

#[test]
fn test_surface_recognition_is_bounded_and_fail_closed() {
    // The bounded edit-surface recognition reuses the analyzer's
    // test-file notions: `tests`/`test` layout components plus the
    // per-language file-name conventions. Lookalike names fail closed.
    for accepted in [
        "tests/pricing.rs",
        "tests/helpers/mod.rs",
        "test/smoke.py",
        "src/test_login.py",
        "src/login_test.py",
        "src/login_test.rs",
        "src/login_tests.rs",
        "src/login_tests.py",
    ] {
        assert!(
            is_test_surface_path(accepted),
            "test surface `{accepted}` was refused"
        );
    }
    #[cfg(feature = "lang-typescript")]
    for accepted in [
        "src/cart.test.ts",
        "src/cart.spec.tsx",
        "src/app.test.js",
        "src/Header.test.jsx",
        "src/__tests__/Header.tsx",
        "cypress/e2e/checkout.cy.ts",
        "src/cart_test.ts",
        "src/cart.test.mts",
        "spec/requestContractSpec.js",
    ] {
        assert!(
            is_test_surface_path(accepted),
            "test surface `{accepted}` was refused"
        );
    }
    for rejected in [
        "src/production.rs",
        "src/testing.py",
        "lib/testutil.py",
        "atest/helper.py",
        "src/mod.rs",
        "tests.rs",
        "src/cart.ts",
        "src/contest.ts",
        "test-utils/helper.ts",
        "src/latest/feature.ts",
        "spec/helpers/setup.js",
        "src/specification.ts",
    ] {
        assert!(
            !is_test_surface_path(rejected),
            "non-test path `{rejected}` was accepted"
        );
    }
}

#[test]
fn module_graph_orphans_seed_nothing_but_the_opt_in_still_wins() {
    // #4435: an unreached file never seeds, whatever its layout or
    // declared-root grant says; an explicit production-like opt-in is
    // the one authority above the module tree.
    let orphan = PathBuf::from("src/unused.rs");
    let declared = PathBuf::from("lib/stray.rs");
    let opted_in = PathBuf::from("src/opted_in.rs");
    let mut context = SourceRoleContext::empty();
    context.declared_production_sources.insert(declared.clone());
    context.production_like_targets.insert(opted_in.clone());
    assert!(seeds_diff_probes(&orphan, &context));
    assert!(seeds_diff_probes(&declared, &context));
    context.module_graph_orphans =
        BTreeSet::from([orphan.clone(), declared.clone(), opted_in.clone()]);
    assert!(!seeds_diff_probes(&orphan, &context));
    assert!(!seeds_diff_probes(&declared, &context));
    assert!(seeds_diff_probes(&opted_in, &context));
    assert!(seeds_diff_probes(Path::new("src/used.rs"), &context));
}

#[test]
fn cargo_autodiscovery_shapes_govern_benches_and_examples() {
    // Cargo only discovers <dir>/<name>.rs and <dir>/<name>/main.rs;
    // nested src layouts below examples/benches are ordinary
    // production subjects (pre-#3283 behavior for
    // crates/ripr/examples/sample/src/lib.rs).
    assert_eq!(role("benches/exposure.rs"), SourceRole::BenchEvidence);
    assert_eq!(role("benches/perf/main.rs"), SourceRole::BenchEvidence);
    assert_eq!(role("examples/demo.rs"), SourceRole::ExampleEvidence);
    assert_eq!(role("examples/demo/main.rs"), SourceRole::ExampleEvidence);
    assert_eq!(
        role("examples/sample/src/lib.rs"),
        SourceRole::ProductionSubject
    );
    assert_eq!(
        role("benches/suite/src/lib.rs"),
        SourceRole::ProductionSubject
    );
}

#[test]
fn repo_production_contract_carries_over_exactly() {
    // The retired path-predicate exclusions must all
    // carry into the role model: routing the repo production set
    // through the role cannot widen it (#3283 review finding).
    assert_eq!(
        role("xtask/src/main.rs"),
        SourceRole::FixtureOrReceiptEvidence
    );
    assert_eq!(role("src/tests.rs"), SourceRole::TestEvidence);
    assert_eq!(role("build.rs"), SourceRole::FixtureOrReceiptEvidence);
    assert_eq!(
        role("metrics/subjects/source.after.rs"),
        SourceRole::FixtureOrReceiptEvidence
    );
    // Production layouts stay production subjects and keep seeding —
    // pinned directly rather than against `classify` (which `role`
    // already calls), so a both-sides flip to evidence role fails
    // here — plus exactly one declared divergence: a nested src
    // layout under examples/ (e.g. ripr's own
    // `crates/ripr/examples/sample/src/lib.rs`) is not a
    // Cargo-discoverable example target, seeded production probes in
    // diff mode since the beginning, and stays a production subject.
    for path in ["src/lib.rs", "crates/x/src/lib.rs"] {
        assert_eq!(
            role(path),
            SourceRole::ProductionSubject,
            "production layout must retain its role for {path}"
        );
        assert!(
            role(path).seeds_production_findings(),
            "production role must seed findings for {path}"
        );
    }
    assert_eq!(
        role("examples/sample/src/lib.rs"),
        SourceRole::ProductionSubject,
        "declared divergence: nested-src demo crates stay production"
    );
}

#[test]
fn layout_classifies_evidence_and_production() {
    assert_eq!(role("tests/pricing.rs"), SourceRole::TestEvidence);
    assert_eq!(role("crates/x/tests/it.rs"), SourceRole::TestEvidence);
    assert_eq!(role("benches/exposure.rs"), SourceRole::BenchEvidence);
    assert_eq!(role("examples/demo.rs"), SourceRole::ExampleEvidence);
    assert_eq!(
        role("fixtures/sample/input.rs"),
        SourceRole::FixtureOrReceiptEvidence
    );
    assert_eq!(role("src/lib.rs"), SourceRole::ProductionSubject);
    // Filename conventions alone never classify (#3283 acceptance):
    // an unconfirmed *_test.rs stays a production subject.
    assert_eq!(role("src/pricing_test.rs"), SourceRole::ProductionSubject);
    assert_eq!(role("src/test_pricing.rs"), SourceRole::ProductionSubject);
}

#[test]
fn declared_targets_and_opt_in_override_layout() {
    let mut context = SourceRoleContext::empty();
    context
        .declared_test_targets
        .insert(PathBuf::from("src/contract_test.rs"));
    context
        .declared_bench_targets
        .insert(PathBuf::from("src/perf.rs"));
    context
        .production_like_targets
        .insert(PathBuf::from("tests/api_contract.rs"));

    assert_eq!(
        classify_with(Path::new("src/contract_test.rs"), &context),
        SourceRole::TestEvidence,
        "a declared [[test]] target confirms the convention"
    );
    assert_eq!(
        classify_with(Path::new("src/perf.rs"), &context),
        SourceRole::BenchEvidence
    );
    assert_eq!(
        classify_with(Path::new("tests/api_contract.rs"), &context),
        SourceRole::ProductionLikeTestInfrastructure,
        "the opt-in restores production analysis for the selected target only"
    );
    assert_eq!(
        classify_with(Path::new("tests/other.rs"), &context),
        SourceRole::TestEvidence,
        "the opt-in does not leak to sibling targets"
    );
    assert_eq!(
        classify_with(Path::new("src/unrelated_test.rs"), &context),
        SourceRole::ProductionSubject,
        "confirmation does not leak to undeclared filenames"
    );
}

#[test]
fn harness_registrations_confirm_evidence_role_but_opt_in_wins() {
    // #3532: an exact registered harness target is evidence role even
    // outside the default layouts; the explicit production-like opt-in
    // stays a separate, stronger control; nothing leaks to siblings.
    let mut context = SourceRoleContext::empty();
    context
        .harness_targets
        .insert(PathBuf::from("src/custom_mimic.rs"));
    context
        .production_like_targets
        .insert(PathBuf::from("tests/opted_in.rs"));
    context
        .declared_test_targets
        .insert(PathBuf::from("src/contract_test.rs"));

    assert_eq!(
        classify_with(Path::new("src/custom_mimic.rs"), &context),
        SourceRole::TestEvidence,
        "a registered harness target is evidence role in any layout"
    );
    assert!(
        !classify_with(Path::new("src/custom_mimic.rs"), &context).seeds_production_findings(),
        "a registered harness target never seeds production seams"
    );
    assert_eq!(
        classify_with(Path::new("tests/opted_in.rs"), &context),
        SourceRole::ProductionLikeTestInfrastructure,
        "the production-like opt-in wins over harness role"
    );
    assert_eq!(
        classify_with(Path::new("tests/other.rs"), &context),
        SourceRole::TestEvidence
    );
    assert_eq!(
        classify_with(Path::new("src/undeclared.rs"), &context),
        SourceRole::ProductionSubject,
        "registration must not leak to unregistered files"
    );
    // Declared-target confirmation and harness registration agree on
    // evidence role; priority between them is not observable.
    assert_eq!(
        classify_with(Path::new("src/contract_test.rs"), &context),
        SourceRole::TestEvidence
    );
}

#[test]
fn windows_paths_match_context_sets() {
    let mut context = SourceRoleContext::empty();
    context
        .declared_test_targets
        .insert(PathBuf::from("src/contract_test.rs"));
    assert_eq!(
        classify_with(Path::new("src\\contract_test.rs"), &context),
        SourceRole::TestEvidence,
        "normalized identity compares across separators"
    );
}

#[test]
fn repo_automation_subjects_are_root_xtask_sources_only() {
    let subject = |path: &str| super::is_repo_automation_subject(Path::new(path), role(path));
    assert!(subject("xtask/src/windows_advisory.rs"));
    assert!(subject("xtask\\src\\main.rs"));
    // Evidence roles inside xtask keep their role.
    assert!(!subject("xtask/tests/help_hierarchy.rs"));
    assert!(!subject("xtask/src/tests.rs"));
    assert!(!subject("xtask/benches/scan.rs"));
    assert!(!subject("xtask/build.rs"));
    // A nested `xtask` segment is not repository automation.
    assert!(!subject("fixtures/case/input/xtask/src/main.rs"));
    assert!(!subject("crates/ripr/src/lib.rs"));
}

#[test]
fn changed_automation_and_loose_files_seed_diff_probes() {
    // Build scripts seed only when a manifest declares them; the
    // `fixtures/` entry proves the non-source guard still wins.
    let mut context = SourceRoleContext::empty();
    for script in [
        "build.rs",
        "crates/ripr/build.rs",
        "examples/sample/build.rs",
        "xtask/build.rs",
        "tools/codegen.rs",
        "fixtures/entropy/input/build.rs",
    ] {
        context.build_scripts.insert(PathBuf::from(script));
    }
    for (path, seeds) in [
        ("crates/ripr/src/lib.rs", true),
        ("xtask/src/windows_advisory.rs", true),
        ("build.rs", true),
        ("crates/ripr/build.rs", true),
        ("crates\\ripr\\build.rs", true),
        ("examples/sample/build.rs", true),
        ("xtask/build.rs", true),
        ("tools/codegen.rs", true),
        // Undeclared: `build = false`, or no owning package.
        ("crates/other/build.rs", false),
        ("scripts/build.rs", false),
        ("tests/cli.rs", false),
        ("xtask/tests/cli.rs", false),
        ("xtask/tests/support/helpers.rs", false),
        ("fixtures/case/input/xtask/src/main.rs", false),
        ("xtask/fixtures/sample/src/lib.rs", false),
        ("metrics/panel/subjects/case/source.after.rs", false),
        ("scripts/tool.rs", false),
        ("crates/ripr/tests/cli.rs", false),
        ("benches/throughput.rs", false),
        ("benches/common/mod.rs", false),
        ("examples/demo.rs", false),
        ("examples/support/helpers.rs", false),
        ("fixtures/entropy/input/src/lib.rs", false),
        ("fixtures/entropy/input/build.rs", false),
        ("target/debug/build/out/generated.rs", false),
        ("editors/vscode/probe.rs", false),
    ] {
        assert_eq!(
            super::seeds_diff_probes(Path::new(path), &context),
            seeds,
            "{path}"
        );
    }
    assert!(
        !super::seeds_diff_probes(Path::new("build.rs"), &SourceRoleContext::empty()),
        "a build.rs no manifest declares must not seed"
    );
    // #6944: the seeded files outside the inventory name their shape;
    // production files (in the inventory) and unseeded files name none.
    for (path, shape) in [
        ("build.rs", Some(super::DiffOnlySource::BuildScript)),
        (
            "crates/ripr/build.rs",
            Some(super::DiffOnlySource::BuildScript),
        ),
        ("tools/codegen.rs", Some(super::DiffOnlySource::BuildScript)),
        (
            "xtask/src/windows_advisory.rs",
            Some(super::DiffOnlySource::RepoAutomation),
        ),
        ("crates/ripr/src/lib.rs", None),
        ("crates/other/build.rs", None),
        ("fixtures/entropy/input/build.rs", None),
        ("tests/cli.rs", None),
    ] {
        assert_eq!(
            super::diff_only_source(Path::new(path), &context),
            shape,
            "{path}"
        );
    }
    // Repo mode keeps loose files out of the production set; only the
    // changed-file surfaces widen.
    assert_eq!(
        classify(Path::new("build.rs")),
        SourceRole::FixtureOrReceiptEvidence
    );
}

#[test]
fn declared_crate_roots_outside_src_seed_diff_probes() {
    // `[lib] path = "lib/odd.rs"` and `[[bin]] path = "tools/cli.rs"`:
    // Cargo compiles these roots, and Rust resolves the lib root's
    // out-of-line modules under `lib/`. A crate root beside its
    // manifest (`lib.rs`) contributes the file only, never the whole
    // package directory.
    let mut context = SourceRoleContext::empty();
    for source in [
        "lib/odd.rs",
        "lib/odd/helper.rs",
        "lib/helper.rs",
        "tools/cli.rs",
        "pkg/lib.rs",
        "lib/tests/odd.rs",
        "lib/fixtures/sample.rs",
    ] {
        context
            .declared_production_sources
            .insert(PathBuf::from(source));
    }
    for (path, seeds) in [
        ("lib/odd.rs", true),
        ("lib\\odd.rs", true),
        ("lib/odd/helper.rs", true),
        ("lib/helper.rs", true),
        ("tools/cli.rs", true),
        ("pkg/lib.rs", true),
        // Not declared: membership is exact, never a directory prefix.
        ("lib/other.rs", false),
        ("pkg/other.rs", false),
        ("library/odd.rs", false),
        ("scripts/tool.rs", false),
        // Evidence layouts and non-source directories still win, even
        // if a caller declared them.
        ("lib/tests/odd.rs", false),
        ("lib/fixtures/sample.rs", false),
    ] {
        assert_eq!(
            super::seeds_diff_probes(Path::new(path), &context),
            seeds,
            "{path}"
        );
    }
    assert!(
        !super::seeds_diff_probes(Path::new("lib/odd.rs"), &SourceRoleContext::empty()),
        "without the manifest declaration a loose file stays non-production"
    );
    // A declared root is in the repo inventory, so it is no diff-only
    // shape pilot would name as left out (#16045).
    assert_eq!(
        super::diff_only_source(Path::new("lib/odd.rs"), &context),
        None
    );
    assert_eq!(
        super::diff_only_source(Path::new("lib/fixtures/sample.rs"), &context),
        None
    );
    // The layout role is unchanged; the repo seam inventory lists the
    // declared root through `seeds_repo_seams` (#16045); a non-source
    // directory below it stays out.
    assert_eq!(
        classify(Path::new("lib/odd.rs")),
        SourceRole::FixtureOrReceiptEvidence
    );
    assert!(super::seeds_repo_seams(Path::new("lib/odd.rs"), &context));
    assert!(!super::seeds_repo_seams(
        Path::new("lib/fixtures/sample.rs"),
        &context
    ));
}

#[test]
fn seeding_and_evidence_partitions_are_disjoint() {
    for value in [
        SourceRole::ProductionSubject,
        SourceRole::TestEvidence,
        SourceRole::BenchEvidence,
        SourceRole::ExampleEvidence,
        SourceRole::FixtureOrReceiptEvidence,
        SourceRole::ProductionLikeTestInfrastructure,
        SourceRole::UnknownRole,
    ] {
        // Production-like and plain production seed findings; every
        // evidence role and the reserved unknown do not.
        assert_eq!(
            value.seeds_production_findings(),
            matches!(
                value,
                SourceRole::ProductionSubject | SourceRole::ProductionLikeTestInfrastructure
            ),
            "{value:?}"
        );
        assert_eq!(
            value.is_evidence(),
            matches!(
                value,
                SourceRole::TestEvidence
                    | SourceRole::BenchEvidence
                    | SourceRole::ExampleEvidence
                    | SourceRole::FixtureOrReceiptEvidence
            ),
            "{value:?}"
        );
    }
}
