#![cfg(not(ripr_lib_test_skip = "cli"))]
use super::super::tests::{
    args, copy_sample_workspace_to_temp, repo_root, unique_command_test_dir,
    unique_repo_relative_test_dir,
};
use super::*;
use crate::config::config_discovered_for_root;

#[test]
fn check_refuses_two_output_selections_that_disagree() -> Result<(), String> {
    // #4535: before, the last selection silently won.
    for (argv, first, second) in [
        (
            ["--json", "--format", "human"],
            "`--json`",
            "`--format human`",
        ),
        (
            ["--format", "sarif", "--json"],
            "`--format sarif`",
            "`--json`",
        ),
    ] {
        let Err(error) = check(&args(&argv)) else {
            return Err(format!("{argv:?} must be refused"));
        };
        if !(error.contains(first)
            && error.contains(second)
            && error.ends_with("select different output formats; pass one"))
        {
            return Err(format!("{argv:?} must name both selections, got {error}"));
        }
    }
    Ok(())
}

#[test]
fn config_load_refusal_without_any_config_entry_falls_back() -> Result<(), String> {
    // #6952 review: no ripr.toml anywhere means automatic language
    // detection refused, not a broken file. The refusal must not
    // claim `config_invalid`.
    let dir = unique_command_test_dir("config-load-refusal");
    std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
    if config_discovered_for_root(&dir) {
        return Err(format!(
            "precondition: {} must have no config entry in scope",
            dir.display()
        ));
    }
    let refusal = config_load_refusal(&dir, "synthetic detection error".to_string());
    if refusal.check_refusal().identity != crate::core_error::ANALYSIS_FAILED_IDENTITY {
        return Err("undiscovered config must fall back to analysis_failed".to_string());
    }
    std::fs::write(dir.join("ripr.toml"), "[\n").map_err(|err| err.to_string())?;
    let refusal = config_load_refusal(&dir, "synthetic parse error".to_string());
    if refusal.check_refusal().identity != "config_invalid" {
        return Err("a present-but-broken entry must stay config_invalid".to_string());
    }
    Ok(())
}

#[test]
fn select_output_format_accepts_a_repeated_selection() -> Result<(), String> {
    let mut selection = None;
    let mut format = OutputFormat::Human;
    select_output_format(
        &mut selection,
        &mut format,
        "--json".into(),
        OutputFormat::Json,
    )?;
    select_output_format(
        &mut selection,
        &mut format,
        "--format json".into(),
        OutputFormat::Json,
    )?;
    if format != OutputFormat::Json {
        return Err(format!("expected json, got {format:?}"));
    }
    Ok(())
}

/// Run the real diff pipeline over the sample workspace's valid Rust diff
/// with the given effective language set, returning the producer outcome
/// the zero-findings hedge consumes.
fn sample_diff_outcome(
    label: &str,
    enabled: Vec<crate::domain::LanguageId>,
) -> Result<(usize, crate::analysis_outcome::AnalysisOutcome), String> {
    let root = copy_sample_workspace_to_temp(label)?;
    let mut config = RiprConfig::default();
    config.languages.enabled = enabled;
    let input = CheckInput {
        root: root.clone(),
        diff_file: Some(root.join("example.diff")),
        ..CheckInput::default()
    };
    let result = app::check_workspace_with_config(input, &config);
    if let Ok(()) = std::fs::remove_dir_all(&root) {}
    let output = result?;
    let outcome = output
        .analysis_outcome
        .ok_or_else(|| "diff pipeline must project an analysis outcome".to_string())?;
    Ok((output.findings.len(), outcome))
}

#[test]
fn default_base_equal_to_head_is_named_and_distinct_commits_stay_silent() {
    let hedge = default_base_is_head_hedge("origin/feat", Some("abc"), Some("abc"), Some("main"));
    assert!(
        hedge.as_deref().is_some_and(|text| {
            text.contains("`origin/feat`")
                && text.contains("each resolved to the same commit")
                && text.contains("--base main")
                && !text.contains("origin/main")
        }),
        "{hedge:?}"
    );
    assert_eq!(
        default_base_is_head_hedge("origin/main", Some("abc"), Some("def"), Some("main")),
        None
    );
    // An unresolved side is never asserted equal.
    assert_eq!(
        default_base_is_head_hedge("main", None, None, Some("other")),
        None
    );
    assert_eq!(
        default_base_is_head_hedge("main", Some("abc"), None, Some("other")),
        None
    );
}

#[test]
fn default_base_hedge_names_the_probed_candidate_never_the_current_base() {
    // HEAD == `origin/main` is the reported loop: the old hardcoded
    // `--base origin/main` example re-ran the same empty comparison.
    let hedge = default_base_is_head_hedge("origin/main", Some("abc"), Some("abc"), Some("main"));
    assert!(
        hedge.as_deref().is_some_and(
            |text| text.contains("--base main") && !text.contains("--base origin/main")
        ),
        "{hedge:?}"
    );
    // A candidate equal to the current base is no remediation at all.
    assert_eq!(
        default_base_is_head_hedge("origin/main", Some("abc"), Some("abc"), Some("origin/main")),
        None
    );
}

#[test]
fn default_base_hedge_stays_silent_when_no_other_ref_could_be_a_base() {
    // #7644: a fresh single-branch repository has no ref the `--base`
    // advice could name, so the Start-here action owns the remediation.
    assert_eq!(
        default_base_is_head_hedge("master", Some("abc"), Some("abc"), None),
        None
    );
}

#[test]
fn zero_findings_hedge_names_config_excluded_rust_instead_of_diff_validity() -> Result<(), String> {
    // #4376(a): `[languages] enabled = ["typescript"]` over a valid Rust
    // diff. The hedge must name the configuration cause, never the
    // "may not be a valid unified diff" guess.
    use crate::domain::LanguageId;
    for (label, enabled) in [
        ("hedge-rust-excluded-ts", vec![LanguageId::TypeScript]),
        ("hedge-rust-excluded-empty", Vec::new()),
    ] {
        let root = copy_sample_workspace_to_temp(label)?;
        let mut config = RiprConfig::default();
        config.languages.enabled = enabled;
        let input = CheckInput {
            root: root.clone(),
            diff_file: Some(root.join("example.diff")),
            ..CheckInput::default()
        };
        let result = app::check_workspace_with_config(input, &config);
        if let Ok(()) = std::fs::remove_dir_all(&root) {}
        let output = result?;
        let findings = output.findings.len();
        let outcome = output
            .analysis_outcome
            .as_ref()
            .ok_or("diff pipeline must project an analysis outcome")?;
        assert_eq!(
            findings, 0,
            "fixture precondition: {label} must analyze nothing"
        );
        assert!(
            outcome.counts.changed_file_count > 0,
            "fixture precondition: the valid sample diff must parse"
        );
        assert_eq!(
            outcome.kind,
            crate::analysis_outcome::AnalysisOutcomeKind::PartialWithLimitations,
            "an excluded Rust adapter must not claim a complete analysis ({label})"
        );
        let hedge = zero_findings_diff_hedge(Some(outcome), false)
            .ok_or_else(|| format!("{label}: a typed exclusion must be named on stderr"))?;
        assert!(
            hedge.contains("rust is not in the effective [languages].enabled set"),
            "{label}: {hedge}"
        );
        assert!(
            !hedge.contains("not a valid unified diff"),
            "{label}: {hedge}"
        );
        // #13138: the real incomplete zero-finding check result must not
        // become done= when the compact Agent renderer projects it.
        assert!(!output.no_scope_provided);
        let text =
            output::render::render_check_with_config(&output, &OutputFormat::Agent, &config)?;
        assert!(
            text.contains("analysis=incomplete|outcome=partial_with_limitations\n"),
            "{text}"
        );
        assert!(
            text.contains("limitation=language_adapter_unavailable|"),
            "{text}"
        );
        assert!(text.contains("|recovery="), "{text}");
        assert!(
            text.contains("\nstop=analysis incomplete; zero findings is not a clean result\n"),
            "{text}"
        );
        assert!(!text.contains("\ndone="), "{text}");
    }
    Ok(())
}

#[test]
fn zero_findings_hedge_stays_silent_for_a_well_formed_non_text_only_diff() -> Result<(), String> {
    let root = copy_sample_workspace_to_temp("hedge-binary-only")?;
    std::fs::write(
        root.join("example.diff"),
        "diff --git a/logo.png b/logo.png\nBinary files a/logo.png and b/logo.png differ\n",
    )
    .map_err(|err| err.to_string())?;
    let input = CheckInput {
        root: root.clone(),
        diff_file: Some(root.join("example.diff")),
        ..CheckInput::default()
    };
    let result = app::check_workspace_with_config(input, &RiprConfig::default());
    if let Ok(()) = std::fs::remove_dir_all(&root) {}
    let outcome = result?
        .analysis_outcome
        .ok_or_else(|| "diff pipeline must project an analysis outcome".to_string())?;
    assert_eq!(zero_findings_diff_hedge(Some(&outcome), false), None);
    Ok(())
}

/// #17359: a well-formed diff that parses to an empty scope (a deletion, a
/// mode-only change, an empty input) already got its own stderr note from the
/// pipeline; "may not be a valid unified diff" would contradict it. Garbage
/// still carries `malformed_diff` and keeps the hint.
#[test]
fn zero_findings_hedge_stays_silent_for_a_well_formed_empty_scope_diff() -> Result<(), String> {
    for (name, text, expect_hedge) in [
        (
            "hedge-deletion-only",
            "diff --git a/src/pricing.rs b/src/pricing.rs\ndeleted file mode 100644\nindex 3333333..0000000\n--- a/src/pricing.rs\n+++ /dev/null\n@@ -1,3 +0,0 @@\n-pub fn price(qty: u32) -> u32 {\n-    qty * 9\n-}\n",
            false,
        ),
        (
            "hedge-mode-only",
            "diff --git a/src/lib.rs b/src/lib.rs\nold mode 100644\nnew mode 100755\n",
            false,
        ),
        ("hedge-empty-input", "", false),
        ("hedge-garbage-control", "not a diff at all\n", true),
    ] {
        let root = copy_sample_workspace_to_temp(name)?;
        std::fs::write(root.join("example.diff"), text).map_err(|err| err.to_string())?;
        let input = CheckInput {
            root: root.clone(),
            diff_file: Some(root.join("example.diff")),
            ..CheckInput::default()
        };
        let result = app::check_workspace_with_config(input, &RiprConfig::default());
        if let Ok(()) = std::fs::remove_dir_all(&root) {}
        let outcome = result?
            .analysis_outcome
            .ok_or_else(|| format!("{name}: diff pipeline must project an analysis outcome"))?;
        assert_eq!(
            zero_findings_diff_hedge(Some(&outcome), false).is_some(),
            expect_hedge,
            "{name}: {outcome:?}"
        );
    }
    Ok(())
}

#[test]
fn zero_findings_hedge_is_silent_when_a_located_parse_limitation_explains() -> Result<(), String> {
    // #15268: a series that edits one file in two sections parses as a
    // diff and names the refused file; "not a valid unified diff" would
    // contradict that. Garbage input keeps the generic hint.
    let series = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -3 +3 @@\n-old\n+new\ncommit 0123456789abcdef0123456789abcdef01234567\n\ndiff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -0,0 +1 @@\n+pub const A: u8 = 1;\n";
    for (name, text, expect_hedge) in [
        ("hedge-repeated-section", series, false),
        ("hedge-garbage", "not a diff at all\n", true),
    ] {
        let root = copy_sample_workspace_to_temp(name)?;
        std::fs::write(root.join("example.diff"), text).map_err(|err| err.to_string())?;
        let input = CheckInput {
            root: root.clone(),
            diff_file: Some(root.join("example.diff")),
            ..CheckInput::default()
        };
        let result = app::check_workspace_with_config(input, &RiprConfig::default());
        if let Ok(()) = std::fs::remove_dir_all(&root) {}
        let outcome = result?
            .analysis_outcome
            .ok_or_else(|| "diff pipeline must project an analysis outcome".to_string())?;
        assert_eq!(
            outcome
                .limitations
                .iter()
                .any(crate::analysis::names_parsed_file_limitation),
            !expect_hedge,
            "{name}: {outcome:?}"
        );
        assert_eq!(
            zero_findings_diff_hedge(Some(&outcome), false).is_some(),
            expect_hedge,
            "{name}"
        );
    }
    Ok(())
}

#[test]
fn zero_findings_hedge_names_unavailable_adapter_before_diff_validity() -> Result<(), String> {
    // #4395(c): a valid diff whose only changed file needs an adapter
    // that is not available (Perl in a default build) must lead with
    // the availability cause.
    use crate::analysis_outcome::{
        AnalysisIdentity, AnalysisLimitation, AnalysisLimitationKind, AnalysisOutcome,
        AnalysisOutcomeCounts, AnalysisOutcomeKind, AnalysisRecovery, AnalysisRecoveryKind,
        AnalysisStage,
    };
    let outcome = AnalysisOutcome::new(
        AnalysisOutcomeKind::PartialWithLimitations,
        AnalysisIdentity::default(),
        AnalysisOutcomeCounts {
            changed_file_count: 1,
            changed_line_count: 1,
            ..AnalysisOutcomeCounts::default()
        },
        vec![
            AnalysisLimitation::new(
                AnalysisLimitationKind::LanguageAdapterUnavailable,
                AnalysisStage::LanguageAdapter,
                AnalysisRecovery::new(
                    AnalysisRecoveryKind::EnableLanguage,
                    "Use a ripr binary built with Cargo feature `lang-perl`.",
                )?,
            )
            .with_detail(
                "perl changed 1 file(s), but the preview adapter was not enabled or available",
            )?,
        ],
    )?;
    let hedge = zero_findings_diff_hedge(Some(&outcome), false)
        .ok_or_else(|| "an unavailable adapter must be named on stderr".to_string())?;
    assert!(hedge.contains("perl changed 1 file(s)"), "{hedge}");
    assert!(!hedge.contains("not a valid unified diff"), "{hedge}");
    Ok(())
}

#[test]
fn zero_findings_hedge_is_silent_for_a_parsed_diff_and_generic_when_nothing_parsed()
-> Result<(), String> {
    // A parsed Rust diff with Rust enabled: the diff was valid, so no
    // diff-validity guess is printed (the outcome on stdout explains).
    let (_, outcome) =
        sample_diff_outcome("hedge-rust-enabled", vec![crate::domain::LanguageId::Rust])?;
    assert!(outcome.counts.changed_file_count > 0);
    assert!(
        zero_findings_diff_hedge(Some(&outcome), false).is_none(),
        "a parsed diff must not be blamed for diff validity"
    );
    // #17359: a complete empty scope with no limitation means the diff
    // parsed (garbage input carries `malformed_diff`; see
    // `zero_findings_hedge_stays_silent_for_a_well_formed_empty_scope_diff`
    // for the real-producer control), so no diff-validity guess is printed.
    let empty = crate::analysis_outcome::AnalysisOutcome::new(
        crate::analysis_outcome::AnalysisOutcomeKind::NoScope,
        crate::analysis_outcome::AnalysisIdentity::default(),
        crate::analysis_outcome::AnalysisOutcomeCounts::default(),
        Vec::new(),
    )?;
    assert!(
        zero_findings_diff_hedge(Some(&empty), false).is_none(),
        "a complete empty scope must not be blamed for diff validity"
    );
    // No outcome at all: the generic hint remains.
    let outcome = None;
    let hedge = zero_findings_diff_hedge(outcome, false)
        .ok_or_else(|| "an unparsed diff must keep the generic hint".to_string())?;
    assert!(
        hedge.contains("the diff file is not a valid unified diff"),
        "{hedge}"
    );
    let stdin_hedge = zero_findings_diff_hedge(outcome, true)
        .ok_or_else(|| "an unparsed stdin diff must keep the generic hint".to_string())?;
    assert!(
        stdin_hedge.contains("the diff piped on stdin is not a valid unified diff"),
        "{stdin_hedge}"
    );
    assert!(!stdin_hedge.contains("diff file"), "{stdin_hedge}");
    Ok(())
}

#[test]
fn repo_scope_format_with_base_emits_scope_warning() -> Result<(), String> {
    let warning = repo_scope_diff_bound_warning(OutputFormat::RepoExposureJson, true, None)
        .ok_or_else(|| "repo-scoped format plus --base should warn".to_string())?;

    assert!(warning.contains("format repo-exposure-json is repo-scoped"));
    assert!(warning.contains("--base/--diff does not bound it"));
    assert!(warning.contains("--format json"));
    assert!(warning.contains("--format repo-exposure-summary-json"));
    Ok(())
}

#[test]
fn repo_scope_format_with_diff_emits_scope_warning() -> Result<(), String> {
    let warning = repo_scope_diff_bound_warning(
        OutputFormat::RepoSarif,
        false,
        Some(Path::new("changes.diff")),
    )
    .ok_or_else(|| "repo-scoped format plus --diff should warn".to_string())?;

    assert!(warning.contains("format repo-sarif is repo-scoped"));
    assert!(warning.contains("--base/--diff does not bound it"));
    Ok(())
}

#[test]
fn diff_json_with_base_does_not_emit_repo_scope_warning() {
    let warning = repo_scope_diff_bound_warning(OutputFormat::Json, true, None);

    assert!(warning.is_none());
}

#[test]
fn implicit_workspace_root_walks_up_to_a_workspace_manifest() -> Result<(), String> {
    let root = unique_repo_relative_test_dir("workspace-root-walk");
    let nested = root.join("crates/member/src");
    std::fs::create_dir_all(&nested).map_err(|error| error.to_string())?;
    std::fs::write(root.join("Cargo.toml"), "[workspace]\nmembers = []\n")
        .map_err(|error| error.to_string())?;

    let resolved = resolve_workspace_root(&nested)?
        .ok_or_else(|| "expected a workspace root from the nested path".to_string())?;
    let expected = std::fs::canonicalize(&root).map_err(|error| error.to_string())?;
    let mismatch = (resolved != expected).then(|| {
        format!(
            "resolved workspace root {} differs from expected {}",
            resolved.display(),
            expected.display()
        )
    });
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    if let Some(error) = mismatch {
        return Err(error);
    }
    Ok(())
}

#[test]
fn workspace_root_walk_ignores_a_package_only_manifest() -> Result<(), String> {
    let workspace = std::fs::canonicalize(repo_root()).map_err(|error| error.to_string())?;
    let candidate = unique_command_test_dir("workspace-root-package");
    let parent = workspace
        .parent()
        .ok_or_else(|| "workspace root has no parent".to_string())?;
    let name = candidate
        .file_name()
        .ok_or_else(|| "temporary fixture has no file name".to_string())?;
    let root = parent.join(name);
    let nested = root.join("src");
    std::fs::create_dir_all(&nested).map_err(|error| error.to_string())?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"package-only\"\nversion = \"0.1.0\"\n",
    )
    .map_err(|error| error.to_string())?;

    let resolved = resolve_workspace_root(&nested)?;
    let found_workspace = resolved.is_some();
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    if found_workspace {
        return Err("package-only manifest must not be treated as a workspace".to_string());
    }
    Ok(())
}

fn outside_workspace_fixture(label: &str) -> Result<PathBuf, String> {
    let workspace = std::fs::canonicalize(repo_root()).map_err(|error| error.to_string())?;
    let candidate = unique_command_test_dir(label);
    let parent = workspace
        .parent()
        .ok_or_else(|| "workspace root has no parent".to_string())?;
    let name = candidate
        .file_name()
        .ok_or_else(|| "temporary fixture has no file name".to_string())?;
    Ok(parent.join(name))
}

#[test]
fn project_root_walk_reaches_a_js_or_python_workspace_from_a_package() -> Result<(), String> {
    let cases: [(&str, &str, &str, ImplicitRootReason); 3] = [
        (
            "pnpm-workspace.yaml",
            "packages:\n  - 'packages/*'\n",
            "packages/utils/src",
            ImplicitRootReason::PnpmWorkspace,
        ),
        (
            "package.json",
            r#"{"name":"root","private":true,"workspaces":["packages/*"]}"#,
            "packages/utils/src",
            ImplicitRootReason::PackageJsonWorkspaces,
        ),
        (
            "pyproject.toml",
            "[tool.uv.workspace]\nmembers = [\"packages/*\"]\n",
            "packages/core/src/core",
            ImplicitRootReason::UvWorkspace,
        ),
    ];
    for (index, (manifest, contents, nested, marker)) in cases.into_iter().enumerate() {
        let root = outside_workspace_fixture(&format!("non-cargo-walk-{index}"))?;
        let repo = root.join("repo");
        let nested = repo.join(nested);
        std::fs::create_dir_all(&nested).map_err(|error| error.to_string())?;
        crate::testing::fixture_git::fixture_git_ok(&repo, &["init", "-b", "main"])?;
        std::fs::write(repo.join(manifest), contents).map_err(|error| error.to_string())?;
        // A package-level manifest between the start and the workspace
        // root must not stop the walk.
        let package = nested
            .ancestors()
            .find(|dir| {
                dir.parent()
                    .is_some_and(|parent| parent.ends_with("packages"))
            })
            .map(Path::to_path_buf)
            .ok_or_else(|| "fixture has no package directory".to_string())?;
        std::fs::write(package.join("package.json"), r#"{"name":"member"}"#)
            .map_err(|error| error.to_string())?;
        std::fs::write(
            package.join("pyproject.toml"),
            "[project]\nname = \"member\"\n",
        )
        .map_err(|error| error.to_string())?;

        let resolved = resolve_project_root(&nested);
        let expected = std::fs::canonicalize(&repo).map_err(|error| error.to_string());
        std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
        assert_eq!(resolved?, Some((expected?, marker)), "{manifest}");
    }
    Ok(())
}

#[test]
fn project_root_walk_reaches_a_package_manifest_from_its_source_dir() -> Result<(), String> {
    let root = outside_workspace_fixture("project-root-package")?;
    let nested = root.join("src/inner");
    std::fs::create_dir_all(&nested).map_err(|error| error.to_string())?;
    crate::testing::fixture_git::fixture_git_ok(&root, &["init", "-b", "main"])?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"package-only\"\nversion = \"0.1.0\"\n",
    )
    .map_err(|error| error.to_string())?;

    let resolved = resolve_project_root(&nested);
    let expected = std::fs::canonicalize(&root).map_err(|error| error.to_string());
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    assert_eq!(
        resolved?,
        Some((expected?, ImplicitRootReason::Package)),
        "a package-only crate run from src/ must analyze the crate root"
    );
    Ok(())
}

#[test]
fn project_root_walk_ignores_markers_above_the_git_top_level() -> Result<(), String> {
    let root = outside_workspace_fixture("non-cargo-walk-bounded")?;
    let repo = root.join("repo");
    let nested = repo.join("packages/utils");
    std::fs::create_dir_all(&nested).map_err(|error| error.to_string())?;
    crate::testing::fixture_git::fixture_git_ok(&repo, &["init", "-b", "main"])?;
    // A workspace marker above the work tree belongs to something else.
    std::fs::write(root.join("pnpm-workspace.yaml"), "packages: []\n")
        .map_err(|error| error.to_string())?;
    // A package.json without a workspaces field is not a marker.
    std::fs::write(repo.join("package.json"), r#"{"name":"root"}"#)
        .map_err(|error| error.to_string())?;

    let resolved = resolve_project_root(&nested);
    let expected = std::fs::canonicalize(&repo).map_err(|error| error.to_string());
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    assert_eq!(
        resolved?,
        Some((expected?, ImplicitRootReason::GitTopLevel))
    );
    Ok(())
}

#[test]
fn project_root_walk_stops_at_the_git_top_level() -> Result<(), String> {
    let outer = outside_workspace_fixture("project-root-git-stop")?;
    let repo = outer.join("repo");
    let nested = repo.join("web/src");
    std::fs::create_dir_all(&nested).map_err(|error| error.to_string())?;
    crate::testing::fixture_git::fixture_git_ok(&repo, &["init", "-b", "main"])?;
    // A manifest outside the repository must never be adopted.
    std::fs::write(
        outer.join("Cargo.toml"),
        "[package]\nname = \"outside\"\nversion = \"0.1.0\"\n",
    )
    .map_err(|error| error.to_string())?;

    let resolved = resolve_project_root(&nested);
    let expected = std::fs::canonicalize(&repo).map_err(|error| error.to_string());
    std::fs::remove_dir_all(&outer).map_err(|error| error.to_string())?;
    assert_eq!(
        resolved?,
        Some((expected?, ImplicitRootReason::GitTopLevel)),
        "the walk must stop at the git top level"
    );
    Ok(())
}

#[test]
fn enclosing_workspace_does_not_claim_a_nested_repository() -> Result<(), String> {
    let outer = outside_workspace_fixture("project-root-nested-repo")?;
    let inner = outer.join("vendor/tool");
    let nested = inner.join("src");
    std::fs::create_dir_all(&nested).map_err(|error| error.to_string())?;
    crate::testing::fixture_git::fixture_git_ok(&inner, &["init", "-b", "main"])?;
    std::fs::write(outer.join("Cargo.toml"), "[workspace]\nmembers = []\n")
        .map_err(|error| error.to_string())?;
    std::fs::write(
        inner.join("Cargo.toml"),
        "[package]\nname = \"tool\"\nversion = \"0.1.0\"\n",
    )
    .map_err(|error| error.to_string())?;

    let resolved = resolve_project_root(&nested);
    let expected = std::fs::canonicalize(&inner).map_err(|error| error.to_string());
    std::fs::remove_dir_all(&outer).map_err(|error| error.to_string())?;
    assert_eq!(
        resolved?,
        Some((expected?, ImplicitRootReason::Package)),
        "an enclosing workspace must not cross the nested repository's git boundary"
    );
    Ok(())
}

#[test]
fn project_root_does_not_promote_an_invalid_git_marker() -> Result<(), String> {
    for is_file in [false, true] {
        let root = outside_workspace_fixture("project-root-inert-git")?;
        let project = root.join("project");
        std::fs::create_dir_all(&project).map_err(|error| error.to_string())?;
        if is_file {
            std::fs::write(root.join(".git"), "gitdir: missing\n")
                .map_err(|error| error.to_string())?;
        } else {
            std::fs::create_dir(root.join(".git")).map_err(|error| error.to_string())?;
        }
        let resolved = resolve_project_root(&project);
        std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
        assert_eq!(resolved?, None, "an invalid marker is not a Git top level");
    }
    Ok(())
}

#[test]
fn project_root_does_not_cross_an_unverified_git_boundary() -> Result<(), String> {
    let outer = outside_workspace_fixture("project-root-unverified-boundary")?;
    let marker = outer.join("unverified");
    let project = marker.join("project");
    std::fs::create_dir_all(&project).map_err(|error| error.to_string())?;
    std::fs::write(outer.join("Cargo.toml"), "[workspace]\nmembers = []\n")
        .map_err(|error| error.to_string())?;
    std::fs::write(marker.join(".git"), "gitdir: missing\n").map_err(|error| error.to_string())?;
    let resolved = resolve_project_root(&project);
    std::fs::remove_dir_all(&outer).map_err(|error| error.to_string())?;
    assert_eq!(resolved?, None, "a refused marker must not widen discovery");
    Ok(())
}

#[test]
fn project_root_passes_an_inert_marker_inside_a_real_repository() -> Result<(), String> {
    let root = outside_workspace_fixture("project-root-inert-inside-git")?;
    let nested = root.join("inert/src");
    std::fs::create_dir_all(&nested).map_err(|error| error.to_string())?;
    crate::testing::fixture_git::fixture_git_ok(&root, &["init", "-b", "main"])?;
    std::fs::create_dir(root.join("inert/.git")).map_err(|error| error.to_string())?;
    let resolved = resolve_project_root(&nested);
    let expected = std::fs::canonicalize(&root).map_err(|error| error.to_string());
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    assert_eq!(
        resolved?,
        Some((expected?, ImplicitRootReason::GitTopLevel))
    );
    Ok(())
}

#[test]
fn project_root_recognizes_a_linked_worktree_git_file() -> Result<(), String> {
    let outer = outside_workspace_fixture("project-root-linked-worktree")?;
    let repo = outer.join("repo");
    let linked = outer.join("linked");
    std::fs::create_dir_all(&repo).map_err(|error| error.to_string())?;
    crate::testing::fixture_git::fixture_git_ok(&repo, &["init", "-b", "main"])?;
    crate::testing::fixture_git::fixture_git_ok(
        &repo,
        &[
            "-c",
            "user.name=RIPR test",
            "-c",
            "user.email=ripr@example.invalid",
            "commit",
            "--allow-empty",
            "-m",
            "seed linked worktree",
        ],
    )?;
    // Relative on purpose: the fixture root is a canonicalized verbatim
    // path on Windows, and Git for Windows rejects a verbatim worktree
    // path argument ("could not create leading directories", #6855).
    // `repo` and `linked` are siblings under the same fixture root, so
    // `../linked` names the same directory on every host.
    crate::testing::fixture_git::fixture_git_ok(
        &repo,
        &["worktree", "add", "--detach", "../linked", "HEAD"],
    )?;
    assert!(linked.join(".git").is_file(), "fixture must use a Git file");
    let nested = linked.join("src");
    std::fs::create_dir(&nested).map_err(|error| error.to_string())?;
    std::fs::write(outer.join("Cargo.toml"), "[workspace]\nmembers = []\n")
        .map_err(|error| error.to_string())?;
    let resolved = resolve_project_root(&nested);
    let expected = std::fs::canonicalize(&linked).map_err(|error| error.to_string());
    std::fs::remove_dir_all(&outer).map_err(|error| error.to_string())?;
    assert_eq!(
        resolved?,
        Some((expected?, ImplicitRootReason::GitTopLevel))
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn project_root_keeps_exact_git_path_bytes() -> Result<(), String> {
    use std::os::unix::ffi::OsStringExt;
    let mut names = vec![b" whitespace \n".to_vec()];
    // APFS and HFS+ refuse a file name that is not valid UTF-8 (EILSEQ,
    // #16104), so that stimulus cannot exist on an Apple host.
    if !cfg!(target_vendor = "apple") {
        names.push(b"non-utf8-\xff".to_vec());
    }
    for name in names {
        let outer = outside_workspace_fixture("project-root-exact-bytes")?;
        let repo = outer.join(std::ffi::OsString::from_vec(name));
        let nested = repo.join("src");
        std::fs::create_dir_all(&nested).map_err(|error| error.to_string())?;
        crate::testing::fixture_git::fixture_git_ok(&repo, &["init", "-b", "main"])?;
        let resolved = resolve_project_root(&nested);
        let expected = std::fs::canonicalize(&repo).map_err(|error| error.to_string());
        std::fs::remove_dir_all(&outer).map_err(|error| error.to_string())?;
        assert_eq!(
            resolved?,
            Some((expected?, ImplicitRootReason::GitTopLevel))
        );
    }
    Ok(())
}

/// A flag documented with a value placeholder (`--root PATH`, or the
/// placeholder on the next line) takes a value; `CHECK_VALUE_OPTIONS` must
/// list exactly those, or `--newflag --all --help` would misread the value.
#[test]
fn check_value_options_match_the_documented_value_taking_flags() -> Result<(), String> {
    let help = help::help_text_for("check").ok_or("check help must exist")?;
    let is_placeholder =
        |token: &str| token.len() >= 3 && token.chars().all(|c| c.is_ascii_uppercase() || c == '_');
    let mut documented = std::collections::BTreeSet::new();
    let lines: Vec<&str> = help
        .lines()
        .skip_while(|line| *line != "Options:")
        .take_while(|line| !line.is_empty() || *line == "Options:")
        .collect();
    let mut index = 0;
    while index < lines.len() {
        if let Some(rest) = lines[index].strip_prefix("  --") {
            let mut words = rest.split_whitespace();
            let flag = format!("--{}", words.next().unwrap_or_default());
            let placeholder = match words.next() {
                Some(token) => Some(token),
                None => lines
                    .get(index + 1)
                    .and_then(|next| next.split_whitespace().next()),
            };
            if placeholder.is_some_and(is_placeholder) {
                documented.insert(flag);
            }
        }
        index += 1;
    }
    let declared: std::collections::BTreeSet<String> = CHECK_VALUE_OPTIONS
        .iter()
        .map(|flag| (*flag).to_string())
        .collect();
    assert_eq!(documented, declared);
    Ok(())
}

/// The value-taking flags the parser actually consumes, read from the
/// option `match` arms of this file. Unlike the documentation-derived test
/// above, this fails when a flag is dropped from BOTH `CHECK_VALUE_OPTIONS`
/// and the help while its parser arm still takes a value.
#[test]
fn check_value_options_match_the_parser_arms() -> Result<(), String> {
    let source = include_str!("check.rs");
    let start = source
        .find("            \"--root\" => {")
        .ok_or("option match start not found")?;
    let end = source[start..]
        .find("other => return Err(unknown_argument(\"check\", other))")
        .map(|offset| start + offset)
        .ok_or("option match end not found")?;
    let mut parsed = std::collections::BTreeSet::new();
    let mut arms = 0usize;
    let mut current: Option<&str> = None;
    for line in source[start..end].lines() {
        let trimmed = line.trim_start();
        let is_arm_head = line.starts_with("            \"") && trimmed.contains("=>");
        if is_arm_head {
            arms += 1;
            current = trimmed
                .strip_prefix('"')
                .and_then(|rest| rest.split('"').next())
                .filter(|flag| flag.starts_with("--"));
        }
        if let Some(flag) = current
            && (line.contains("expect_value(") || line.contains("expect_path_value("))
        {
            parsed.insert(flag.to_string());
        }
    }
    assert!(arms >= 15, "parser arm scan found only {arms} arms");
    let declared: std::collections::BTreeSet<String> = CHECK_VALUE_OPTIONS
        .iter()
        .map(|flag| (*flag).to_string())
        .collect();
    assert_eq!(parsed, declared);
    Ok(())
}

#[test]
fn git_timeout_cli_values_are_parsed_before_dispatch() -> Result<(), String> {
    assert_eq!(check(&args(&["--git-timeout", "0", "--help"])), Ok(()));
    assert_eq!(check(&args(&["--git-timeout", "12", "--help"])), Ok(()));

    let error = check(&args(&["--git-timeout", "not-a-number"]))
        .err()
        .ok_or("invalid git timeout should fail closed")?;
    assert!(error.contains("--git-timeout requires a non-negative integer"));
    Ok(())
}

#[test]
fn quiet_is_accepted_without_running_analysis() {
    assert_eq!(check(&args(&["--quiet", "--help"])), Ok(()));
}

#[test]
fn git_timeout_environment_is_a_fallback_and_zero_disables() -> Result<(), String> {
    assert_eq!(
        git_timeout_from_env(false, Ok("12".to_string())),
        Ok(Some(Some(std::time::Duration::from_secs(12))))
    );
    assert_eq!(
        git_timeout_from_env(false, Ok("0".to_string())),
        Ok(Some(None))
    );
    assert_eq!(
        git_timeout_from_env(false, Err(std::env::VarError::NotPresent)),
        Ok(None)
    );
    assert_eq!(git_timeout_from_env(true, Ok("12".to_string())), Ok(None));
    // An explicit --git-timeout wins, so a bad env value is not read.
    assert_eq!(
        git_timeout_from_env(true, Ok("invalid".to_string())),
        Ok(None)
    );
    let error = git_timeout_from_env(false, Ok("18446744073709551615".to_string()))
        .err()
        .ok_or("an overflowing timeout should fail closed")?;
    assert!(error.contains("RIPR_GIT_TIMEOUT is too large"), "{error}");
    // #4374: non-numeric and beyond-u64 values fail closed naming the
    // variable instead of silently keeping the default deadline.
    for value in ["invalid", "99999999999999999999", "-1", ""] {
        let error = git_timeout_from_env(false, Ok(value.to_string()))
            .err()
            .ok_or(format!("RIPR_GIT_TIMEOUT={value:?} should fail closed"))?;
        assert_eq!(
            error,
            format!("RIPR_GIT_TIMEOUT requires a non-negative integer (seconds); got {value:?}")
        );
    }
    assert_eq!(
        git_timeout_from_env(
            false,
            Err(std::env::VarError::NotUnicode(std::ffi::OsString::from(
                "x"
            )))
        ),
        Err("RIPR_GIT_TIMEOUT must be valid UTF-8; set it to a whole number of seconds (0 disables the deadline), or unset it to use the default".to_string())
    );
    Ok(())
}

#[test]
fn check_requires_values_for_value_flags() {
    assert_eq!(
        check(&args(&["--diff"])),
        Err("missing value for --diff; pass a value right after it".to_string())
    );
    assert_eq!(
        check(&args(&["--mode"])),
        Err("missing value for --mode; pass a value right after it".to_string())
    );
}

#[test]
fn check_repo_exposure_json_streams_output() -> Result<(), String> {
    let root = copy_sample_workspace_to_temp("repo-exposure-json")?;
    let root_arg = root.to_string_lossy().into_owned();
    assert_eq!(
        check(&[
            "--root".to_string(),
            root_arg,
            "--format".to_string(),
            "repo-exposure-json".to_string()
        ]),
        Ok(())
    );
    std::fs::remove_dir_all(root)
        .map_err(|err| format!("failed to remove temp sample workspace: {err}"))?;
    Ok(())
}

#[test]
fn check_json_returns_limited_artifact_error_for_oversized_diff() -> Result<(), String> {
    let root = unique_repo_relative_test_dir("oversized-diff");
    let diff = root.join("oversized.diff");
    std::fs::create_dir_all(&root)
        .map_err(|err| format!("failed to create oversized diff root: {err}"))?;
    std::fs::write(&diff, oversized_rust_diff(2001))
        .map_err(|err| format!("failed to write oversized diff: {err}"))?;
    let root_arg = root.to_string_lossy().into_owned();
    let diff_arg = diff.to_string_lossy().into_owned();

    let result = check(&[
        "--root".to_string(),
        root_arg,
        "--diff".to_string(),
        diff_arg,
        "--json".to_string(),
    ]);

    let cleanup = std::fs::remove_dir_all(&root)
        .map_err(|err| format!("failed to remove oversized diff root: {err}"));
    assert!(
        matches!(result, Err(ref message) if message.contains("diff_scope_oversized")),
        "expected diff_scope_oversized error, got {result:?}"
    );
    cleanup
}

fn oversized_rust_diff(changed_lines: usize) -> String {
    let mut diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n\
             index 0000000..1111111 100644\n\
             --- a/src/lib.rs\n\
             +++ b/src/lib.rs\n\
             @@ -0,0 +1,{changed_lines} @@\n",
    );
    for index in 0..changed_lines {
        diff.push_str(&format!(
            "+pub fn generated_{index}() -> usize {{ {index} }}\n"
        ));
    }
    diff
}

#[test]
fn check_rejects_unknown_argument() {
    assert_eq!(
        check(&args(&["--wat"])),
        Err("unknown check argument \"--wat\". Run `ripr check --help --all`.".to_string())
    );
}

#[test]
fn check_rejects_diff_file_plus_worktree_mode() -> Result<(), String> {
    let result = check(&args(&["--diff", "change.patch", "--worktree"]));
    match result {
        Err(message) if message == "check --worktree cannot be combined with --diff" => Ok(()),
        other => Err(format!(
            "expected --diff plus --worktree rejection, got {other:?}"
        )),
    }
}

#[test]
fn check_requires_values_for_all_value_flags() {
    assert_eq!(
        check(&args(&["--root"])),
        Err("missing value for --root; pass a value right after it".to_string())
    );
    assert_eq!(
        check(&args(&["--base"])),
        Err("missing value for --base; pass a value right after it".to_string())
    );
    assert_eq!(
        check(&args(&["--format"])),
        Err("missing value for --format; pass a value right after it".to_string())
    );
}

#[test]
fn last_commit_fallback_notes_avoids_contradiction_when_nothing_was_analyzed() {
    let notes = last_commit_fallback_notes(vec![
        "ripr: diff contained 2 non-source file(s) (.md, .toml). Nothing was analyzed, so this says nothing about whether changed behavior is tested.".to_string(),
    ]);
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(
        notes[0]
            .contains("checked the last commit (--base HEAD~1) because the working tree is clean"),
        "{notes:?}"
    );
    assert!(notes[0].contains("2 non-source file(s)"), "{notes:?}");
    assert!(notes[0].contains("Nothing was analyzed"), "{notes:?}");
    assert!(
        !notes[0].contains("analyzed the last commit"),
        "must not claim the last commit was analyzed when nothing was analyzed: {notes:?}"
    );

    // Positive control: when source files were analyzed, keep the existing
    // order and "analyzed the last commit" note.
    let analyzed = last_commit_fallback_notes(vec![
        "ripr: detected 1 pure rename(s) with no changed lines; rename-only changes produce no probes.".to_string(),
    ]);
    assert_eq!(analyzed.len(), 2, "{analyzed:?}");
    assert!(analyzed[0].contains("1 pure rename(s)"), "{analyzed:?}");
    assert!(
        analyzed[1].contains("analyzed the last commit (--base HEAD~1)"),
        "{analyzed:?}"
    );
}
