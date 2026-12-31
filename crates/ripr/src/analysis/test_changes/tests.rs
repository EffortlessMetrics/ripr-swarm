use super::*;
use crate::config::RiprConfig;
use crate::testing::fixture_git::{fixture_git_ok, fixture_git_stdout, remove_fixture_tree};
use std::sync::atomic::{AtomicU64, Ordering};

const WRAPPER: &str = "#[proc_macro_attribute]\npub fn wrapped_test(_attr: TokenStream, item: TokenStream) -> TokenStream {\n    quote! { #[::tokio::test] #item }\n}\n";
const ADDED_TEST: &str = "#[crate::test]\nfn aliased() {\n    assert_eq!(crate::value(), 1);\n}\n";
const LOOKALIKE: &str =
    "#[crate::tests]\nfn lookalike() {\n    assert_eq!(crate::value(), 1);\n}\n";
const BUILTIN: &str = "#[test]\nfn builtin() {\n    assert_eq!(crate::value(), 1);\n}\n";

struct AliasWorkspace {
    root: PathBuf,
}

impl AliasWorkspace {
    fn new(label: &str, alias: &str) -> Result<Self, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-review-crate-test-{}-{}-{}",
            label,
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("app/src")).map_err(|err| err.to_string())?;
        std::fs::create_dir_all(root.join("macros/src")).map_err(|err| err.to_string())?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[workspace]\nmembers = [\"app\", \"macros\"]\nresolver = \"2\"\n",
        )
        .map_err(|err| err.to_string())?;
        std::fs::write(
            root.join("app/Cargo.toml"),
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[dependencies]\nmy_macros = { path = \"../macros\" }\n",
        )
        .map_err(|err| err.to_string())?;
        std::fs::write(
            root.join("macros/Cargo.toml"),
            "[package]\nname = \"my_macros\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[lib]\nproc-macro = true\n",
        )
        .map_err(|err| err.to_string())?;
        std::fs::write(root.join("macros/src/lib.rs"), WRAPPER).map_err(|err| err.to_string())?;
        std::fs::write(
            root.join("app/src/lib.rs"),
            format!("{alias}pub fn value() -> u32 {{ 1 }}\n"),
        )
        .map_err(|err| err.to_string())?;
        std::fs::write(root.join("app/src/user.rs"), "// module\n")
            .map_err(|err| err.to_string())?;
        let fixture = Self { root };
        fixture_git_ok(&fixture.root, &["init", "-q"])?;
        fixture_git_ok(&fixture.root, &["config", "core.autocrlf", "false"])?;
        fixture.commit("before")?;
        Ok(fixture)
    }

    fn write_relative(&self, relative: &str, contents: &str) -> Result<(), String> {
        std::fs::write(self.root.join(relative), contents).map_err(|err| err.to_string())
    }

    fn commit_message(&self, message: &str) -> Result<(), String> {
        fixture_git_ok(
            &self.root,
            &[
                "-c",
                "user.name=RIPR fixture",
                "-c",
                "user.email=ripr@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-qm",
                message,
            ],
        )
    }

    fn commit(&self, message: &str) -> Result<(), String> {
        fixture_git_ok(&self.root, &["add", "."])?;
        self.commit_message(message)
    }

    fn commit_paths(&self, message: &str, paths: &[&str]) -> Result<(), String> {
        for path in paths {
            fixture_git_ok(&self.root, &["add", "--", path])?;
        }
        self.commit_message(message)
    }

    fn add_module_item(&self, item: &str) -> Result<String, String> {
        self.write_relative("app/src/user.rs", &format!("// module\n{item}"))?;
        self.commit("after")?;
        let diff = fixture_git_stdout(&self.root, &["diff", "--unified=0", "HEAD^", "HEAD"])?;
        if !diff.contains("diff --git a/app/src/user.rs b/app/src/user.rs") {
            return Err(format!(
                "expected a module-only diff, got {diff}; inspect the fixture diff, then re-run"
            ));
        }
        if diff.contains("diff --git a/app/src/lib.rs") || diff.contains("diff --git a/macros/") {
            return Err(format!(
                "crate root or wrapper must stay unchanged: {diff}; inspect the fixture diff, then re-run"
            ));
        }
        Ok(diff)
    }

    fn app_manifest(dep_path: &str) -> String {
        format!(
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[dependencies]\nmy_macros = {{ path = \"{dep_path}\" }}\n"
        )
    }
}

impl Drop for AliasWorkspace {
    fn drop(&mut self) {
        let _ = remove_fixture_tree(&self.root);
    }
}

fn changes_for(root: &Path, diff: &str) -> DiffTestChanges {
    diff_test_changes(
        root,
        "HEAD",
        diff,
        &RiprConfig::default(),
        usize::MAX,
        u64::MAX,
    )
}

#[cfg(unix)]
#[test]
fn companion_blobs_preserve_literal_backslash_names() -> Result<(), String> {
    let fixture = AliasWorkspace::new("literal-backslash", "")?;
    let source_path = r"app/src/literal\module.rs";
    let manifest_path = r"app/literal\Cargo.toml";
    let manifest = AliasWorkspace::app_manifest("../macros");
    fixture.write_relative(source_path, BUILTIN)?;
    fixture.write_relative(manifest_path, &manifest)?;
    fixture.commit("literal backslash companions")?;
    let mut budget = DisclosureBudget {
        files: usize::MAX,
        bytes: u64::MAX,
    };
    assert_eq!(
        head_blob(&fixture.root, "HEAD", Path::new(source_path), &mut budget),
        Some(Some(BUILTIN.to_string()))
    );
    assert_eq!(
        head_metadata_toml(&fixture.root, "HEAD", Path::new(manifest_path)),
        Some(Some(manifest))
    );
    assert_eq!(
        head_blob(
            &fixture.root,
            "HEAD",
            Path::new("app/src/literal/module.rs"),
            &mut budget,
        ),
        Some(None)
    );
    assert_eq!(
        head_metadata_toml(&fixture.root, "HEAD", Path::new("app/literal/Cargo.toml")),
        Some(None)
    );
    Ok(())
}

#[test]
fn added_module_crate_test_is_a_test_edit() -> Result<(), String> {
    let fixture = AliasWorkspace::new("credited", "use my_macros::wrapped_test as test;\n")?;
    let diff = fixture.add_module_item(ADDED_TEST)?;
    let changes = changes_for(&fixture.root, &diff);
    assert!(
        !changes.unresolved,
        "readable alias workspace must resolve: {changes:?}"
    );
    assert_eq!(
        changes.files,
        [PathBuf::from("app/src/user.rs")],
        "a new #[crate::test] function in a module must count as a test edit: {changes:?}"
    );
    Ok(())
}

#[test]
fn added_module_crate_test_without_alias_is_not_a_test_edit() -> Result<(), String> {
    let fixture = AliasWorkspace::new("no-alias", "")?;
    let diff = fixture.add_module_item(ADDED_TEST)?;
    let changes = changes_for(&fixture.root, &diff);
    assert!(
        !changes.unresolved,
        "missing alias must resolve closed: {changes:?}"
    );
    assert!(
        changes.files.is_empty(),
        "#[crate::test] without a crate-root alias must not become a test edit: {changes:?}"
    );
    Ok(())
}

#[test]
fn added_module_crate_tests_lookalike_is_not_a_test_edit() -> Result<(), String> {
    let fixture = AliasWorkspace::new("lookalike", "use my_macros::wrapped_test as test;\n")?;
    let diff = fixture.add_module_item(LOOKALIKE)?;
    let changes = changes_for(&fixture.root, &diff);
    assert!(
        !changes.unresolved,
        "lookalike must resolve closed: {changes:?}"
    );
    assert!(
        changes.files.is_empty(),
        "#[crate::tests] must not inherit crate::test credit: {changes:?}"
    );
    Ok(())
}

#[test]
fn added_module_crate_test_with_foreign_import_is_not_a_test_edit() -> Result<(), String> {
    let fixture = AliasWorkspace::new("foreign", "use external_macros::wrapped_test as test;\n")?;
    let diff = fixture.add_module_item(ADDED_TEST)?;
    let changes = changes_for(&fixture.root, &diff);
    assert!(
        !changes.unresolved,
        "foreign import must resolve closed: {changes:?}"
    );
    assert!(
        changes.files.is_empty(),
        "a namesake wrapper must not credit a foreign import: {changes:?}"
    );
    Ok(())
}

#[test]
fn added_module_builtin_test_stays_a_test_edit() -> Result<(), String> {
    let fixture = AliasWorkspace::new("builtin", "")?;
    let diff = fixture.add_module_item(BUILTIN)?;
    let changes = changes_for(&fixture.root, &diff);
    assert!(
        !changes.unresolved,
        "builtin #[test] must resolve: {changes:?}"
    );
    assert_eq!(
        changes.files,
        [PathBuf::from("app/src/user.rs")],
        "ordinary #[test] in a module must not require alias companions: {changes:?}"
    );
    assert!(
        changes.touches_function(Path::new("app/src/user.rs"), "builtin"),
        "the touched test function is attributed by name: {changes:?}"
    );
    Ok(())
}

/// #13893 (Devin on #13917): two modules in one test file both define
/// `checks`. Editing only the second marks the name ambiguous and records
/// only the second's head start line, so a related test at the first's
/// line cannot be matched by name alone.
#[test]
fn duplicate_test_names_record_ambiguity_and_head_start_line() -> Result<(), String> {
    let fixture = AliasWorkspace::new("duplicate-names", "")?;
    std::fs::create_dir_all(fixture.root.join("app/tests")).map_err(|err| err.to_string())?;
    let before = "mod boundary {\n    #[test]\n    fn checks() {\n        assert_eq!(1, 1);\n    }\n}\n\nmod unrelated {\n    #[test]\n    fn checks() {\n        assert_eq!(2, 2);\n    }\n}\n";
    fixture.write_relative("app/tests/dup.rs", before)?;
    fixture.commit("add duplicate-name tests")?;
    fixture.write_relative("app/tests/dup.rs", &before.replace("(2, 2)", "(2, 3)"))?;
    fixture.commit("change unrelated::checks")?;
    let diff = fixture_git_stdout(&fixture.root, &["diff", "--unified=0", "HEAD^", "HEAD"])?;
    assert!(
        diff.contains("diff --git a/app/tests/dup.rs b/app/tests/dup.rs"),
        "fixture must change only the duplicate-name test file: {diff}"
    );
    let changes = changes_for(&fixture.root, &diff);
    let file = PathBuf::from("app/tests/dup.rs");
    assert!(
        changes
            .ambiguous_names
            .contains(&(file.clone(), "checks".to_string())),
        "{changes:?}"
    );
    let lines = changes
        .head_functions
        .iter()
        .filter(|(path, name, _)| path == &file && name == "checks")
        .map(|(_, _, line)| *line)
        .collect::<Vec<_>>();
    // `unrelated::checks` spans head lines 9-12 (attribute through brace);
    // `boundary::checks` ends by line 5.
    assert!(
        matches!(lines.as_slice(), [line] if (9..=12).contains(line)),
        "only unrelated::checks changed: {changes:?}"
    );
    Ok(())
}

/// #13893: a whole test-evidence file is still disclosed by path, and the
/// functions the diff actually touched are attributed by name. An
/// untouched sibling test in the same file is not attributed.
#[test]
fn integration_test_file_attributes_only_touched_functions() -> Result<(), String> {
    let fixture = AliasWorkspace::new("integration", "")?;
    std::fs::create_dir_all(fixture.root.join("app/tests")).map_err(|err| err.to_string())?;
    let before = "#[test]\nfn first() {\n    assert_eq!(1, 1);\n}\n\n#[test]\nfn second() {\n    assert_eq!(2, 2);\n}\n";
    fixture.write_relative("app/tests/flow.rs", before)?;
    fixture.commit("add integration tests")?;
    fixture.write_relative("app/tests/flow.rs", &before.replace("(2, 2)", "(2, 3)"))?;
    fixture.commit("change second")?;
    let diff = fixture_git_stdout(&fixture.root, &["diff", "--unified=0", "HEAD^", "HEAD"])?;
    assert!(
        diff.contains("diff --git a/app/tests/flow.rs b/app/tests/flow.rs"),
        "fixture must change only the integration test file: {diff}"
    );
    let changes = changes_for(&fixture.root, &diff);
    assert_eq!(changes.files, [PathBuf::from("app/tests/flow.rs")]);
    assert!(
        changes.touches_function(Path::new("app/tests/flow.rs"), "second"),
        "{changes:?}"
    );
    assert!(
        !changes.touches_function(Path::new("app/tests/flow.rs"), "first"),
        "an untouched sibling test is not attributed: {changes:?}"
    );
    Ok(())
}

/// #21177: a comment in a reaching test, or a deleted assertion, turned a
/// blocked gap into an advisory one.
#[test]
fn an_edit_that_adds_no_code_to_a_test_does_not_name_it() -> Result<(), String> {
    let fixture = AliasWorkspace::new("no-new-code", "")?;
    std::fs::create_dir_all(fixture.root.join("app/tests")).map_err(|err| err.to_string())?;
    let path = "app/tests/flow.rs";
    let before = "#[test]\nfn only() {\n    assert_eq!(1, 1);\n    assert_eq!(2, 2);\n}\n";
    fixture.write_relative(path, before)?;
    fixture.commit("add a test")?;
    for (after, names_it) in [
        (
            before.replace("    assert_eq!(2", "    // two\n    assert_eq!(2"),
            false,
        ),
        (
            before.replace("    assert_eq!(2", "\n    /* two\n    */\n    assert_eq!(2"),
            false,
        ),
        (before.replace("    assert_eq!(2, 2);\n", ""), false),
        (before.replace("(2, 2)", "(3, 3)"), true),
        (before.replace("(2, 2);", "(2, 2); // two"), true),
        (
            before.replace(
                "    assert_eq!(2",
                "    let _ = \"\n// text\n\";\n    assert_eq!(2",
            ),
            true,
        ),
    ] {
        fixture.write_relative(path, &after)?;
        fixture.commit("edit the test")?;
        let diff = fixture_git_stdout(&fixture.root, &["diff", "--unified=0", "HEAD^", "HEAD"])?;
        let changes = changes_for(&fixture.root, &diff);
        assert_eq!(
            changes.touches_function(Path::new(path), "only"),
            names_it,
            "{after}"
        );
        assert_eq!(
            changes.head_functions.len(),
            usize::from(names_it),
            "{after}"
        );
        // The edit is disclosed as a changed test file either way.
        assert_eq!(changes.files, [PathBuf::from(path)], "{after}");
        fixture.write_relative(path, before)?;
        fixture.commit("restore the test")?;
    }
    Ok(())
}

#[test]
fn a_comment_marker_inside_a_string_is_code() {
    let source = "// a\nlet x = \"\n// b\n\"; /* c\n*/ d\n\n/* e */\n";
    assert_eq!(lines_with_code(source), BTreeSet::from([2, 3, 4, 5]));
}

#[test]
fn overlapping_companion_test_line_does_not_credit_production_edit() -> Result<(), String> {
    let fixture = AliasWorkspace::new("overlap", "use my_macros::wrapped_test as test;\n")?;
    let crate_root_test = format!(
        "use my_macros::wrapped_test as test;\npub fn value() -> u32 {{ 1 }}\n\n#[test]\nfn crate_root_test() {{\n{}\n}}\n",
        "    let _ = value();\n".repeat(12)
    );
    fixture.write_relative("app/src/lib.rs", &crate_root_test)?;
    fixture.write_relative("app/src/user.rs", &format!("// module\n{ADDED_TEST}"))?;
    fixture.commit("seed wrapper and crate-root test")?;
    let diff = fixture.add_module_item(&format!(
        "{ADDED_TEST}pub fn production() -> u32 {{\n    2\n}}\n"
    ))?;
    let changes = changes_for(&fixture.root, &diff);
    assert!(
        !changes.unresolved,
        "overlapping companion fixture must resolve: {changes:?}"
    );
    assert!(
        changes.files.is_empty(),
        "a production edit must not inherit a companion test at the same line: {changes:?}"
    );
    Ok(())
}

#[test]
fn dirty_worktree_missing_path_still_credits_head_wrapper() -> Result<(), String> {
    let fixture = AliasWorkspace::new("dirty-head-ok", "use my_macros::wrapped_test as test;\n")?;
    let diff = fixture.add_module_item(ADDED_TEST)?;
    fixture.write_relative(
        "app/Cargo.toml",
        &AliasWorkspace::app_manifest("../macros-missing"),
    )?;
    let changes = changes_for(&fixture.root, &diff);
    assert!(
        !changes.unresolved,
        "HEAD wrapper path must still resolve through a dirty missing worktree path: {changes:?}"
    );
    assert_eq!(
        changes.files,
        [PathBuf::from("app/src/user.rs")],
        "a dirty missing worktree path must not drop HEAD wrapper credit: {changes:?}"
    );
    Ok(())
}

#[test]
fn dirty_worktree_valid_path_does_not_credit_when_head_path_missing() -> Result<(), String> {
    let fixture = AliasWorkspace::new("dirty-head-miss", "use my_macros::wrapped_test as test;\n")?;
    fixture.write_relative(
        "app/Cargo.toml",
        &AliasWorkspace::app_manifest("../macros-missing"),
    )?;
    fixture.commit("head missing wrapper path")?;
    fixture.write_relative("app/Cargo.toml", &AliasWorkspace::app_manifest("../macros"))?;
    fixture.write_relative("app/src/user.rs", &format!("// module\n{ADDED_TEST}"))?;
    fixture.commit_paths("after", &["app/src/user.rs"])?;
    let diff = fixture_git_stdout(&fixture.root, &["diff", "--unified=0", "HEAD^", "HEAD"])?;
    if !diff.contains("diff --git a/app/src/user.rs b/app/src/user.rs") {
        return Err(format!(
            "expected a module-only diff, got {diff}; inspect the fixture diff, then re-run"
        ));
    }
    if diff.contains("diff --git a/app/Cargo.toml") {
        return Err(format!(
            "dirty manifest must stay uncommitted: {diff}; inspect the HEAD diff, then re-run"
        ));
    }
    let changes = changes_for(&fixture.root, &diff);
    assert!(
        !changes.unresolved,
        "missing HEAD wrapper path must resolve closed: {changes:?}"
    );
    assert!(
        changes.files.is_empty(),
        "a dirty worktree wrapper path must not credit a missing HEAD dependency: {changes:?}"
    );
    Ok(())
}
