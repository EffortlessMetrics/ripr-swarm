//! A unit test reaches a changed return through dependent crates (#21975).
use super::{
    AnalysisMode, DIFF_INDEX_FILE_LIMIT_ENV, DIFF_NARROW_INDEX_FILES_ENV, ExposureClass, Finding,
    LanguageAdapter, OraclePolicy, Path, RustAdapter, StageState, StaticLimitKind, dependent_scope,
    diff, diff_options, slash_paths, with_forced_diff_limit_env, write,
};
use dependent_scope::DependentScopeMode::{self, Auto, Full, NameAdmitted};

const STEP: &str = "fn step(n: i32) -> i32 {\n    n + 2\n}\n";
const RUN: &str = "pub fn run(n: i32) -> i32 {\n    step(n)\n}\n";
const NEIGHBOR: &str = "pub fn other(n: i32) -> i32 { n * 3 }\n\n#[test]\nfn checks_neighbor() {\n    assert_eq!(other(2), 6);\n}\n";
const TOP: &str = "#[test]\nfn checks_value() {\n    assert_eq!(bridge2::forward_2(2), 4);\n}\n";
const DIFF: &str = "diff --git a/engine/src/lib.rs b/engine/src/lib.rs\n--- a/engine/src/lib.rs\n+++ b/engine/src/lib.rs\n@@ -2 +2 @@\n-    n + 1\n+    n + 2\n";

fn workspace(owner: &str, bridges: usize, top: &str) -> Result<tempfile::TempDir, String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let root = dir.path();
    let package = |name: &str, deps: &str, source: &str| {
        let manifest = format!("[package]\nname='{name}'\nversion='0.1.0'\nedition='2024'\n{deps}");
        write(&root.join(name).join("Cargo.toml"), &manifest)?;
        write(&root.join(name).join("src/lib.rs"), source)
    };
    let dependency = |name: &str| format!("[dependencies]\n{name}={{path='../{name}'}}\n");
    package("engine", "", owner)?;
    package("island", "", "pub fn separate() -> i32 { 7 }\n")?;
    let mut members = "'engine','island','top'".to_string();
    let mut previous = "engine".to_string();
    let mut entry = "run".to_string();
    for i in 1..=bridges {
        let name = format!("bridge{i}");
        let source =
            format!("pub fn forward_{i}(n: i32) -> i32 {{\n    {previous}::{entry}(n)\n}}\n");
        package(&name, &dependency(&previous), &source)?;
        members.push_str(&format!(",'{name}'"));
        previous = name;
        entry = format!("forward_{i}");
    }
    package("top", &dependency(&previous), top)?;
    write(
        &root.join("Cargo.toml"),
        &format!("[workspace]\nresolver='3'\nmembers=[{members}]\n"),
    )?;
    Ok(dir)
}

fn check(
    root: &Path,
    mode: AnalysisMode,
    scope: DependentScopeMode,
    limit: &str,
    patch: &str,
) -> Result<Finding, String> {
    let result = with_forced_diff_limit_env(
        &[
            (DIFF_INDEX_FILE_LIMIT_ENV, "100"),
            (DIFF_NARROW_INDEX_FILES_ENV, limit),
        ],
        || {
            dependent_scope::with_forced_mode(scope, || {
                RustAdapter.analyze_diff(
                    &diff_options(root.to_path_buf(), mode),
                    &OraclePolicy::default(),
                    &diff::parse_unified_diff(patch),
                )
            })
        },
    )?;
    let [finding] = result.findings.as_slice() else {
        return Err("expected one changed return".into());
    };
    assert_eq!(finding.probe.location.line, 2);
    Ok(finding.clone())
}

fn assert_unsearched(finding: &Finding) {
    assert_eq!(finding.class, ExposureClass::StaticUnknown, "{finding:?}");
    assert_eq!(finding.ripr.reach.state, StageState::Unknown);
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::RustTransitiveReachUnresolved)
    );
    assert!(finding.related_tests.is_empty());
    assert!(finding.canonical_gap.is_none());
    assert!(!format!("{finding:?}").contains("No static test path"));
}

#[test]
fn an_unindexed_caller_keeps_reach_undecided() -> Result<(), String> {
    let alias = "use bridge2::forward_2 as routed;\n#[test]\nfn checks_value() { assert_eq!(routed(2), 4); }\n";
    for top in [TOP, alias] {
        let root = workspace(&format!("{STEP}{RUN}{NEIGHBOR}"), 2, top)?;
        let finding = check(root.path(), AnalysisMode::Draft, Auto, "2", DIFF)?;
        let files = dependent_scope::observed_main_files().ok_or("expected narrowing")?;
        assert_eq!(
            slash_paths(&files),
            ["bridge1/src/lib.rs", "engine/src/lib.rs"]
        );
        assert_eq!(dependent_scope::observed_reach_parses(), 0);
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
        assert_eq!(finding.ripr.reach.state, StageState::Weak);
        assert_eq!(
            finding.static_limit_kind,
            Some(StaticLimitKind::RustTransitiveReachUnresolved)
        );
        let [neighbor] = finding.related_tests.as_slice() else {
            return Err("expected only the neighbor".into());
        };
        assert_eq!(neighbor.name, "checks_neighbor");
        assert_eq!(neighbor.oracle.as_deref(), Some("assert_eq!(other(2), 6);"));
        let text = format!("{finding:?}");
        assert!(text.contains("2-file narrowing threshold"));
        assert!(
            !text.contains("checks_value")
                && !text.contains("no test runs")
                && !text.contains("NoCallPath")
        );
        assert!(
            finding
                .recommended_next_step
                .as_deref()
                .is_some_and(|step| step.contains("RIPR_DIFF_NARROW_INDEX_FILES"))
        );
    }
    Ok(())
}

#[test]
fn an_omitted_caller_does_not_establish_reach_for_a_smoke_test() -> Result<(), String> {
    let smoke = NEIGHBOR.replace("assert_eq!(other(2), 6);", "let _observed = other(2);");
    for name in ["checks_neighbor", "step_smoke"] {
        let neighbor = smoke.replace("checks_neighbor", name);
        let dir = workspace(&format!("{STEP}{RUN}{neighbor}"), 2, TOP)?;
        for (mode, scope, limit) in [
            (AnalysisMode::Draft, Auto, "2"),
            (AnalysisMode::Fast, Auto, "2"),
            (AnalysisMode::Draft, NameAdmitted, "10"),
            (AnalysisMode::Instant, Auto, "10"),
        ] {
            let finding = check(dir.path(), mode, scope, limit, DIFF)?;
            assert_eq!(finding.class, ExposureClass::StaticUnknown, "{finding:?}");
            assert_eq!(finding.ripr.reach.state, StageState::Weak);
            assert_eq!(finding.related_tests.len(), 1);
            assert_eq!(finding.related_tests[0].name, name);
            assert_eq!(
                finding.related_tests[0].miss,
                Some(crate::domain::RelatedTestMiss::NoCallPath)
            );
            assert_eq!(finding.related_tests[0].observation_tier(), 0);
            if limit == "2" {
                assert!(
                    finding
                        .recommended_next_step
                        .as_deref()
                        .is_some_and(|step| step.contains("Reach is not established"))
                );
            }
            assert!(finding.canonical_gap.is_none());
            assert_eq!(
                finding.static_limit_kind,
                Some(StaticLimitKind::RustTransitiveReachUnresolved)
            );
        }
    }
    let dead = workspace(
        &format!("{STEP}{RUN}{smoke}"),
        2,
        "#[test]\nfn unrelated() { assert_eq!(1 + 1, 2); }\n",
    )?;
    let partial = check(dead.path(), AnalysisMode::Draft, Auto, "10", DIFF)?;
    assert_eq!(partial.class, ExposureClass::StaticUnknown);
    assert_eq!(partial.ripr.reach.state, StageState::Weak);
    let complete = check(dead.path(), AnalysisMode::Ready, Full, "10", DIFF)?;
    assert_eq!(complete.class, ExposureClass::NoStaticPath);

    let direct = smoke.replace("other(2)", "step(2)");
    let dir = workspace(&format!("{STEP}{RUN}{direct}"), 2, TOP)?;
    let finding = check(dir.path(), AnalysisMode::Draft, Auto, "2", DIFF)?;
    assert_eq!(finding.class, ExposureClass::ReachableUnrevealed);
    assert_eq!(finding.ripr.reach.state, StageState::Yes);
    assert_eq!(finding.static_limit_kind, None);
    Ok(())
}

#[test]
fn an_indexed_assertion_macro_takes_precedence_over_selection_uncertainty() -> Result<(), String> {
    let neighbor = r#"pub fn other(n: i32) -> i32 { n * 3 }
#[cfg(test)]
#[macro_use] mod helpers;
#[cfg(test)]
mod tests {
    #[test]
    fn checks_neighbor() {
        assert_result!(super::other(2), 6);
    }
}
"#;
    let dir = workspace(
        &format!("{STEP}{RUN}{neighbor}"),
        2,
        "#[test]\nfn unrelated() { assert_eq!(1 + 1, 2); }\n",
    )?;
    write(
        &dir.path().join("engine/src/helpers.rs"),
        "macro_rules! assert_result { ($a:expr, $b:expr) => { assert_eq!($a, $b) }; }\n",
    )?;
    for (mode, scope, limit) in [
        (AnalysisMode::Draft, Auto, "2"),
        (AnalysisMode::Draft, NameAdmitted, "10"),
        (AnalysisMode::Instant, Auto, "10"),
        (AnalysisMode::Ready, Full, "10"),
    ] {
        let finding = check(dir.path(), mode, scope, limit, DIFF)?;
        assert_eq!(
            finding.static_limit_kind,
            Some(StaticLimitKind::RustMacroWrappedAssertionUnresolved),
            "{finding:?}"
        );
        assert!(
            finding
                .evidence
                .iter()
                .any(|s| s.contains("assert_result!") && s.contains("lib.rs:14")),
            "{finding:?}"
        );
        assert!(finding.canonical_gap.is_none());
    }
    Ok(())
}

#[test]
fn a_stopped_search_without_a_neighbor_abstains() -> Result<(), String> {
    let owner = format!("{STEP}{RUN}");
    let root = workspace(&owner, 2, TOP)?;
    let finding = check(root.path(), AnalysisMode::Fast, Auto, "2", DIFF)?;
    assert_unsearched(&finding);
    assert!(
        finding
            .evidence
            .iter()
            .any(|s| s.contains("2-file narrowing threshold"))
    );
    let deep = workspace(
        &owner,
        7,
        &TOP.replace("bridge2::forward_2", "bridge7::forward_7"),
    )?;
    let partial = check(deep.path(), AnalysisMode::Draft, NameAdmitted, "100", DIFF)?;
    assert_unsearched(&partial);
    assert!(
        partial
            .evidence
            .iter()
            .any(|s| s.contains("bounded caller search"))
    );
    let complete = check(deep.path(), AnalysisMode::Ready, Full, "100", DIFF)?;
    assert!(complete.evidence.iter().any(|s| s.contains("checks_value")));
    Ok(())
}

#[test]
fn a_lexical_fixed_point_does_not_complete_an_over_budget_selection() -> Result<(), String> {
    for (file, source, limit) in [
        (
            "bridge1/src/lib.rs",
            "use engine::run as routed;\npub fn forward_1(n: i32) -> i32 { routed(n) }\n",
            "2",
        ),
        (
            "bridge1/src/lib.rs",
            "pub fn r#forward_1(n: i32) -> i32 { engine::run(n) }\n",
            "2",
        ),
        (
            "bridge2/src/lib.rs",
            "pub use bridge1::forward_1 as forward_2;\n",
            "3",
        ),
    ] {
        let dir = workspace(&format!("{STEP}{RUN}"), 2, TOP)?;
        write(&dir.path().join(file), source)?;
        let limited = check(dir.path(), AnalysisMode::Draft, Auto, limit, DIFF)?;
        assert_unsearched(&limited);
        let threshold = format!("{limit}-file narrowing threshold");
        assert!(limited.evidence.iter().any(|s| s.contains(&threshold)));
        for (mode, scope) in [
            (AnalysisMode::Draft, Auto),
            (AnalysisMode::Draft, NameAdmitted),
            (AnalysisMode::Ready, Full),
        ] {
            let roomy = check(dir.path(), mode, scope, "4", DIFF)?;
            assert!(
                !roomy
                    .evidence
                    .iter()
                    .any(|s| s.starts_with("partial_index_reach:"))
            );
        }
    }
    Ok(())
}

#[test]
fn a_roomy_search_keeps_the_source_witness_without_credit() -> Result<(), String> {
    let dir = workspace(&format!("{STEP}{RUN}{NEIGHBOR}"), 2, TOP)?;
    for (mode, scope) in [
        (AnalysisMode::Draft, NameAdmitted),
        (AnalysisMode::Ready, Full),
    ] {
        let finding = check(dir.path(), mode, scope, "5", DIFF)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed);
        assert!(
            finding
                .evidence
                .iter()
                .any(|s| s.contains("top/src/lib.rs:2"))
        );
        assert_eq!(finding.related_tests.len(), 1);
        assert_eq!(finding.related_tests[0].name, "checks_neighbor");
    }
    Ok(())
}

#[test]
fn complete_scope_can_still_rule_out_a_truly_uncalled_chain() -> Result<(), String> {
    let dir = workspace(
        &format!("{STEP}{RUN}{NEIGHBOR}"),
        2,
        "#[test]\nfn unrelated() { assert_eq!(1 + 1, 2); }\n",
    )?;
    let finding = check(dir.path(), AnalysisMode::Ready, Full, "2", DIFF)?;
    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    assert!(finding.ripr.reach.summary.contains("through forward_2"));
    Ok(())
}

#[test]
fn omitted_files_can_hold_the_first_caller_or_an_intermediate_one() -> Result<(), String> {
    let owner = format!("pub fn run(n: i32) -> i32 {{\n    n + 2\n}}\n{NEIGHBOR}");
    let dir = workspace(&owner, 2, TOP)?;
    let finding = check(dir.path(), AnalysisMode::Instant, Auto, "2", DIFF)?;
    assert_eq!(finding.ripr.reach.state, StageState::Weak);
    assert!(
        finding
            .evidence
            .iter()
            .any(|s| s.contains("instant mode indexes"))
    );
    let dir = workspace(&format!("{STEP}{RUN}"), 2, &format!("// Test\n{TOP}"))?;
    let patch = format!(
        "{DIFF}diff --git a/top/src/lib.rs b/top/src/lib.rs\n--- a/top/src/lib.rs\n+++ b/top/src/lib.rs\n@@ -0,0 +1 @@\n+// Test\n"
    );
    assert_unsearched(&check(
        dir.path(),
        AnalysisMode::Instant,
        Auto,
        "2",
        &patch,
    )?);
    Ok(())
}

#[test]
fn a_stopped_search_keeps_the_proc_macro_explanation() -> Result<(), String> {
    let owner = format!(
        "{STEP}#[proc_macro]\npub fn generate(_: proc_macro::TokenStream) -> proc_macro::TokenStream {{\n    proc_macro::TokenTree::Literal(proc_macro::Literal::i32_unsuffixed(step(2))).into()\n}}\n"
    );
    let dir = workspace(&owner, 2, TOP)?;
    write(
        &dir.path().join("engine/Cargo.toml"),
        "[package]\nname='engine'\nversion='0.1.0'\nedition='2024'\n[lib]\nproc-macro=true\n",
    )?;
    write(
        &dir.path().join("bridge1/src/lib.rs"),
        "pub fn forward_1(_: i32) -> i32 { engine::generate!() }\n",
    )?;
    let finding = check(dir.path(), AnalysisMode::Draft, Auto, "1", DIFF)?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    assert!(
        finding
            .evidence
            .iter()
            .any(|s| s.starts_with("proc_macro_expansion:"))
    );
    assert!(
        finding
            .evidence
            .iter()
            .any(|s| s.contains("1-file narrowing threshold"))
    );
    Ok(())
}
