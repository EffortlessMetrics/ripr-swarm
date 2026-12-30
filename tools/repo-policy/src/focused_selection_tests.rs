use super::{Selection, is_ripr_target, render, safe_target, select};

fn paths(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| item.to_string()).collect()
}

fn known(stem: &str) -> bool {
    matches!(stem, "cli_smoke" | "check_repair_agree")
}

#[test]
fn a_library_source_change_selects_every_library_test_and_goldens() {
    let selection = select(
        &paths(&["crates/ripr/src/analysis/classify/flow.rs"]),
        &known,
    );
    assert_eq!(
        selection,
        Selection {
            lib: vec!["--package ripr --lib".into()],
            other: vec![],
            goldens: true,
            unmapped: vec![],
        }
    );
}

#[test]
fn edited_integration_tests_select_only_their_own_binaries() {
    let selection = select(
        &paths(&[
            "crates/ripr/tests/cli_smoke/check_work_budget.rs",
            "crates/ripr/tests/check_repair_agree.rs",
            "crates/ripr/tests/cli_smoke.rs",
        ]),
        &known,
    );
    assert_eq!(selection.lib, Vec::<String>::new());
    assert_eq!(
        selection.other,
        vec!["--package ripr --test check_repair_agree --test cli_smoke".to_string()]
    );
    assert!(!selection.goldens);
}

#[test]
fn shared_test_support_is_reported_instead_of_guessed() {
    let selection = select(
        &paths(&[
            "crates/ripr/tests/common/mod.rs",
            "crates/ripr/tests/fixtures/proptest_singleton/input/Cargo.toml",
        ]),
        &known,
    );
    // The library tests embed files under `fixtures` and `data`, so those run
    // the library leg; `common` is integration-only support.
    assert_eq!(selection.lib, vec!["--package ripr --lib".to_string()]);
    assert!(selection.other.is_empty());
    let common = select(&paths(&["crates/ripr/tests/common/mod.rs"]), &known);
    assert!(common.lib.is_empty() && common.other.is_empty());
    assert_eq!(
        selection.unmapped,
        paths(&[
            "crates/ripr/tests/common/mod.rs",
            "crates/ripr/tests/fixtures/proptest_singleton/input/Cargo.toml",
        ])
    );
}

#[test]
fn automation_and_workflow_changes_select_the_packages_that_pin_them() {
    let xtask = select(&paths(&["xtask/src/main.rs"]), &known);
    assert_eq!(xtask.other, vec!["--package xtask".to_string()]);
    let policy = select(&paths(&["tools/repo-policy/src/lib.rs"]), &known);
    assert_eq!(policy.other, vec!["--package repo-policy".to_string()]);
    for path in [
        ".github/workflows/focused-tests.yml",
        "policy/workflow_allowlist.txt",
        ".config/nextest.toml",
        "tools/ci/dependency-seed.py",
        "tools/provision-dev.cjs",
    ] {
        let both = select(&paths(&[path]), &known);
        assert_eq!(
            both.other,
            vec![
                "--package xtask".to_string(),
                "--package repo-policy".to_string()
            ],
            "{path}"
        );
        assert!(both.lib.is_empty() && !both.goldens, "{path}");
    }
    // repo-policy compiles the shared matchers that live under xtask.
    let shared = select(&paths(&["xtask/src/policy/user_text.rs"]), &known);
    assert_eq!(
        shared.other,
        vec![
            "--package xtask".to_string(),
            "--package repo-policy".to_string()
        ]
    );
}

#[test]
fn files_the_library_tests_embed_select_the_library_tests() {
    for path in [
        ".github/actions/ripr-check/action.yml",
        "schemas/config/ripr-toml.schema.json",
        "ripr.toml.example",
        "fixtures/boundary_gap/input/src/lib.rs",
        "tests/fixtures/verification/doctor.valid.json",
        "crates/ripr/tests/data/source-role-corpus/cases/a.toml",
        "crates/ripr/tests/lsp_lifecycle/gap_corpus_currentness.rs",
        "xtask/src/tests/rust_corpus_projection.rs",
    ] {
        let selection = select(&paths(&[path]), &known);
        assert_eq!(
            selection.lib,
            vec!["--package ripr --lib".to_string()],
            "{path}"
        );
    }
    assert!(select(&paths(&["schemas/x.json"]), &known).other.is_empty());
}

#[test]
fn the_checkout_predicate_knows_file_and_directory_targets() -> Result<(), String> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let tests = root.join(super::RIPR_TESTS);
    let exists = |stem: &str| is_ripr_target(&tests, stem);
    // One target of each layout, and the shared directories that are neither.
    for target in ["cli_smoke", "pypi_consumer"] {
        if !exists(target) {
            return Err(format!("expected ripr integration target {target}"));
        }
    }
    for shared in ["common", "support", "fixtures", "data"] {
        if exists(shared) {
            return Err(format!(
                "{shared} became a test target; revisit the selection"
            ));
        }
    }
    Ok(())
}

#[test]
fn contract_crate_and_workspace_inputs_widen_the_selection() {
    let contract = select(&paths(&["crates/ripr-contract/src/lib.rs"]), &known);
    assert_eq!(
        contract.lib,
        vec!["--package ripr --package ripr-contract --lib".to_string()]
    );
    let lock = select(&paths(&["Cargo.lock"]), &known);
    assert_eq!(
        lock.lib,
        vec!["--package ripr --package ripr-contract --lib".to_string()]
    );
    assert_eq!(
        lock.other,
        vec![
            "--package xtask".to_string(),
            "--package repo-policy".to_string()
        ]
    );
    assert!(lock.goldens);
}

#[test]
fn prose_changes_select_no_test_and_fixture_changes_select_goldens() {
    let docs = select(
        &paths(&["docs/CI.md", "changelog.d/19956.md", "README.md", ""]),
        &known,
    );
    assert_eq!(docs, Selection::default());
    let fixture = select(
        &paths(&["fixtures/boundary_gap/expected/human.txt"]),
        &known,
    );
    assert!(fixture.goldens && fixture.other.is_empty());
}

#[test]
fn rendered_output_is_one_line_per_key_and_refuses_unsafe_target_names() {
    let selection = select(
        &paths(&[
            "crates/ripr/src/lib.rs",
            "crates/ripr/tests/cli_smoke.rs",
            "xtask/src/main.rs",
            "crates/ripr/tests/common/mod.rs",
        ]),
        &known,
    );
    assert_eq!(
        render(&selection),
        "lib=--package ripr --lib\nother=--package ripr --test cli_smoke;--package xtask\ngoldens=yes\nunmapped=crates/ripr/tests/common/mod.rs\n"
    );
    assert_eq!(render(&Selection::default()), "lib=\nother=\ngoldens=no\n");
    assert!(safe_target("cli_smoke") && safe_target("a-b9"));
    for hostile in ["", "a;b", "a b", "$(x)", "a\nb", "../x"] {
        assert!(!safe_target(hostile), "{hostile:?}");
    }
}
