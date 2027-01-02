#![cfg(not(ripr_lib_test_skip = "analysis::language::rust"))]
mod narrowed_chain;

#[test]
fn skipped_unreadable_path_keeps_the_workspace_index_incomplete() {
    use super::workspace_index_spans_workspace as spans;
    assert!(spans(3, 3, false));
    assert!(!spans(3, 3, true), "an unreadable competitor may exist");
    assert!(!spans(2, 3, false));
}

use super::{
    DIFF_CHANGED_RUST_LINE_LIMIT, DIFF_CHANGED_RUST_LINE_LIMIT_ENV, DIFF_INDEX_FILE_LIMIT,
    DIFF_INDEX_FILE_LIMIT_ENV, DIFF_NARROW_INDEX_FILES, DIFF_NARROW_INDEX_FILES_ENV,
    GeneratedRustSources, LanguageLineLimit, OverLimitFile, PARTIAL_DIFF_FILE_BUDGET_DEFAULT,
    PARTIAL_DIFF_FILE_BUDGET_ENV, PARTIAL_DIFF_LANGUAGE_TIER_VERSION,
    PARTIAL_DIFF_LINE_BUDGET_DEFAULT, PARTIAL_DIFF_LINE_BUDGET_ENV, PARTIAL_DIFF_SELECTION_VERSION,
    PartialDiffBudgets, PartialDiffScope, PartialDiffStopReason, PartialSelection, RustAdapter,
    apply_probe_and_oracle_limits, changed_rust_line_count, dependent_scope, diff_budget_languages,
    diff_changed_rust_line_limit_from_env, diff_identity_from_changed_files,
    diff_index_file_limit_from_env, diff_narrow_index_files_from_env,
    enforce_changed_rust_line_limit, enforce_changed_rust_line_limit_on_selection,
    is_binary_source_path, is_cargo_binary_invocation, is_generated_rust_file,
    is_generated_rust_file_with_patterns, limitations_for_absent_changed_files,
    partial_diff_budgets, partial_diff_budgets_from_env, partition_canonical_form,
    replace_witnessed_no_path_infection_summary, select_partial_diff_partition,
    select_partial_diff_partition_with_identity, select_partial_diff_scope,
    selection_with_open_files, sha256_hex, with_forced_diff_limit_env,
};
use crate::analysis::cancellation;
use crate::analysis::diff::{ChangedFile, ChangedLine};
use crate::analysis::facts::{FunctionSourceRole, FunctionSummary, RustIndex, TestFact};
use crate::analysis::language::{LanguageAdapter, LanguageId};
use crate::analysis::{AnalysisMode, AnalysisOptions, classify, diff, rust_index};
use crate::config::OraclePolicy;
use crate::domain::{
    ActivationEvidence, Confidence, DeltaKind, ExposureClass, Finding, OracleKind, OracleStrength,
    Probe, ProbeFamily, ProbeId, RelatedTest, RevealEvidence, RiprEvidence, SourceLocation,
    StageEvidence, StageState, StaticLimitKind, SymbolId,
};
use std::env::VarError;
use std::fs;
use std::path::{Path, PathBuf};

fn temp_root(name: &str) -> Result<PathBuf, String> {
    let stamp = crate::testing::unique_temp_suffix();
    let root = std::env::temp_dir().join(format!("ripr-rust-adapter-{name}-{stamp}"));
    fs::create_dir_all(&root).map_err(|err| format!("create temp root failed: {err}"))?;
    Ok(root)
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|err| format!("create parent failed: {err}"))?;
    }
    fs::write(path, text).map_err(|err| format!("write {} failed: {err}", path.display()))
}

#[test]
fn diff_analysis_indexes_changed_tests_without_probing_them() -> Result<(), String> {
    assert!(!crate::analysis::rust_index::is_test_file(Path::new(
        "src/test_helper.rs"
    )));

    let root = temp_root("changed-tests-are-evidence")?;
    write(
        &root.join("Cargo.toml"),
        "[package]\nname='probe-authority'\nversion='0.1.0'\nedition='2024'\n",
    )?;
    write(
        &root.join("src/lib.rs"),
        "pub fn gate_state(flag: bool) -> bool {\n    if flag { true } else { false }\n}\n\n#[cfg(test)]\nmod tests;\n",
    )?;
    // Declared, so cargo compiles the changed test file (#6979).
    write(&root.join("src/tests/mod.rs"), "mod gate_state_tests;\n")?;
    write(
        &root.join("src/tests/gate_state_tests.rs"),
        "#[test]\nfn exact_gate_state() {\n    assert_eq!(gate_state(true), true);\n}\n",
    )?;
    let changed_files = diff::parse_unified_diff(
        "diff --git a/src/lib.rs b/src/lib.rs\n\
             new file mode 100644\n\
             --- /dev/null\n\
             +++ b/src/lib.rs\n\
             @@ -0,0 +1,6 @@\n\
             +pub fn gate_state(flag: bool) -> bool {\n\
             +    if flag { true } else { false }\n\
             +}\n\
             +\n\
             +#[cfg(test)]\n\
             +mod tests;\n\
             diff --git a/src/tests/gate_state_tests.rs b/src/tests/gate_state_tests.rs\n\
             new file mode 100644\n\
             --- /dev/null\n\
             +++ b/src/tests/gate_state_tests.rs\n\
             @@ -0,0 +1,4 @@\n\
             +#[test]\n\
             +fn exact_gate_state() {\n\
             +    assert_eq!(gate_state(true), true);\n\
             +}\n",
    );

    let result = RustAdapter.analyze_diff(
        &AnalysisOptions {
            root,
            base: None,
            diff_file: None,
            mode: AnalysisMode::Ready,
            resolved_subject_identity: None,
            open_rust_index_paths: Default::default(),
            include_unchanged_tests: true,
            resolve_tsconfig_paths: false,
            perl_facts_path: None,
            perl_producer_failure: None,
            git_timeout: None,
            git_candidate: None,
            production_like_targets: Default::default(),
            test_harnesses: Vec::new(),

            scip_index_path: None,
            scip_manifest_path: None,
        },
        &OraclePolicy::default(),
        &changed_files,
    )?;

    assert_eq!(
        result.changed_files, 2,
        "changed-file accounting must retain the test file"
    );
    assert!(
        result.findings.iter().all(|finding| {
            !finding
                .probe
                .location
                .file
                .to_string_lossy()
                .replace('\\', "/")
                .contains("/tests/")
        }),
        "test code must not become a production probe: {:?}",
        result.findings
    );
    assert!(
        result.findings.iter().any(|finding| {
            finding.related_tests.iter().any(|test| {
                test.file
                    .to_string_lossy()
                    .replace('\\', "/")
                    .ends_with("src/tests/gate_state_tests.rs")
            })
        }),
        "changed test must remain indexed as related evidence: {:?}",
        result.findings
    );
    Ok(())
}

fn pricing_threshold_diff() -> &'static str {
    "diff --git a/src/lib.rs b/src/lib.rs\n\
         --- a/src/lib.rs\n\
         +++ b/src/lib.rs\n\
         @@ -1,3 +1,3 @@\n\
          pub fn discount(total: i32) -> i32 {\n\
         -    if total > 100 { total / 10 } else { 0 }\n\
         +    if total >= 100 { total / 10 } else { 0 }\n\
          }\n"
}

fn write_pricing_crate(root: &Path, include_lib: bool) -> Result<(), String> {
    write(
        &root.join("Cargo.toml"),
        "[package]\nname='pricing'\nversion='0.1.0'\nedition='2024'\n",
    )?;
    write(
        &root.join("tests/t.rs"),
        "#[test]\nfn high_total_gets_discount() {\n    assert_eq!(pricing::discount(200), 20);\n}\n",
    )?;
    if include_lib {
        write(
            &root.join("src/lib.rs"),
            "pub fn discount(total: i32) -> i32 {\n    if total >= 100 { total / 10 } else { 0 }\n}\n",
        )?;
    }
    Ok(())
}

// #5268: the diff producer names the canonical gap identity from the
// changed-line evidence it already holds, behind the finding's typed
// static-limitation gate.
#[test]
fn diff_analysis_populates_the_canonical_gap_identity() -> Result<(), String> {
    let root = temp_root("canonical-gap-diff")?;
    write_pricing_crate(&root, true)?;
    let changed_files = diff::parse_unified_diff(pricing_threshold_diff());
    let result = RustAdapter.analyze_diff(
        &AnalysisOptions {
            root: root.clone(),
            base: None,
            diff_file: None,
            mode: AnalysisMode::Ready,
            resolved_subject_identity: None,
            open_rust_index_paths: Default::default(),
            include_unchanged_tests: true,
            resolve_tsconfig_paths: false,
            perl_facts_path: None,
            perl_producer_failure: None,
            git_timeout: None,
            git_candidate: None,
            production_like_targets: Default::default(),
            test_harnesses: Vec::new(),

            scip_index_path: None,
            scip_manifest_path: None,
        },
        &OraclePolicy::default(),
        &changed_files,
    )?;
    let finding = result
        .findings
        .iter()
        .find(|finding| {
            finding.probe.owner.is_some() && finding.probe.family == ProbeFamily::Predicate
        })
        .ok_or_else(|| format!("missing owned predicate finding: {:?}", result.findings))?;
    let gap = finding
        .canonical_gap
        .as_ref()
        .ok_or_else(|| "the diff producer must populate the canonical gap".to_string())?;
    assert_eq!(gap.language, "rust");
    assert_eq!(gap.file, "src/lib.rs");
    assert_eq!(gap.owner, "discount");
    assert_eq!(gap.behavior_kind, "predicate_boundary");
    assert_eq!(gap.probe_kind, "predicate");
    // The changed comparison renders its equality boundary: the same
    // discriminator text the classifier's missing-discriminator
    // statement renders for the seam.
    assert_eq!(gap.normalized_discriminator, "total==100");
    assert_eq!(
        gap.id,
        "gap:rust:src/lib.rs:discount:predicate_boundary:predicate:total==100"
    );
    fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
    Ok(())
}

#[test]
fn static_limited_finding_keeps_canonical_gap_none() -> Result<(), String> {
    // The macro-guarded value-propagation limitation is a typed static
    // limitation on the finding itself, so the canonical gap stays
    // withheld exactly like the Python producer withholds it — the MCP
    // readiness refusal stays `static_limitation`, not a language gap.
    let (root, result) = binding_value_crate(
        "canonical-gap-static-limited",
        3,
        "    let end = input.rfind(delim).map_or(0, |idx| idx);",
        "    let end = input.rfind(delim).map_or(1, |idx| idx);",
        "    ensure!(end == start);",
    )?;
    let finding = result
        .findings
        .iter()
        .find(|finding| finding.static_limit_kind.is_some())
        .ok_or_else(|| format!("missing static-limited finding: {:?}", result.findings))?;
    assert_eq!(
        finding
            .static_limit_kind
            .as_ref()
            .map(StaticLimitKind::as_str),
        Some("rust_value_propagation_unresolved")
    );
    assert!(
        finding.canonical_gap.is_none(),
        "a static-limited finding must keep canonical_gap None: {:?}",
        finding.canonical_gap
    );
    fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
    Ok(())
}

#[test]
fn repo_operator_cap_uses_uncapped_direct_relations() -> Result<(), String> {
    for (label, named, ignored, call, lift) in [
        (
            "hidden-named",
            true,
            false,
            "let result = Money::add(Money(1), Money(1));\n        assert_eq!(result.0, 2);",
            true,
        ),
        ("operator-only", false, false, "", false),
        (
            "ignored-named",
            true,
            true,
            "let result = Money::add(Money(1), Money(1));\n        assert_eq!(result.0, 2);",
            false,
        ),
        (
            "foreign",
            true,
            false,
            "let n = 1i64.add(1);\n        assert_eq!(n, 2);",
            false,
        ),
        (
            "constructor",
            true,
            false,
            "let result = Money(1).add(Money(1));\n        assert_eq!(result.0, 2);",
            true,
        ),
        (
            "binding",
            true,
            false,
            "let money = Money(1);\n        let result = money.add(Money(1));\n        assert_eq!(result.0, 2);",
            true,
        ),
        (
            "mixed",
            true,
            false,
            "let n = 1i64.add(1);\n        let result = Money(1).add(Money(1));\n        assert_eq!(n, 2);\n        assert_eq!(result.0, 2);",
            true,
        ),
        (
            "type-path",
            true,
            false,
            "let result = Money::add(Money(1), Money(1));\n        assert_eq!(result.0, 2);",
            true,
        ),
    ] {
        let root = temp_root(label)?;
        fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
        fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"repo-operator-cap\"\nversion = \"0.0.0\"\nedition = \"2024\"\n[workspace]\n",
        ).map_err(|error| error.to_string())?;
        let mut source = "use std::ops::*;\n#[derive(Debug, Clone, Copy, PartialEq)]\npub struct Money(pub i64);\nimpl Add for Money {\n    type Output = Money;\n    fn add(self, other: Money) -> Money {\n        Self(other.0 + self.0)\n    }\n}\n#[cfg(test)] mod tests {\n    use super::*;\n".to_string();
        let count = if named && !ignored { 8 } else { 9 };
        // Each crowd row also calls a foreign `add`, so it ranks as near the
        // owner by name just like `zz_named` (#15026). The tie keeps name
        // order, and `zz_named` stays behind the cap.
        for n in 0..count {
            source.push_str(&format!("    #[test]\n    fn a{n:02}_operator() {{\n        let sum = Money(1) + Money(1);\n        let one = 0i64.add(1);\n        assert_eq!(sum.0, 2);\n        assert_eq!(one, 1);\n    }}\n"));
        }
        if named {
            source.push_str("    #[test]\n");
            if ignored {
                source.push_str("    #[ignore]\n");
            }
            source.push_str(&format!("    fn zz_named() {{\n        let sum = Money(1) + Money(1);\n        {call}\n        assert_eq!(sum.0, 2);\n    }}\n"));
        }
        source.push_str("}\n");
        fs::write(root.join("src/lib.rs"), &source).map_err(|error| error.to_string())?;
        let options = AnalysisOptions {
            root: root.clone(),
            base: None,
            diff_file: None,
            mode: AnalysisMode::Ready,
            resolved_subject_identity: None,
            open_rust_index_paths: Default::default(),
            include_unchanged_tests: true,
            resolve_tsconfig_paths: false,
            perl_facts_path: None,
            perl_producer_failure: None,
            git_timeout: None,
            git_candidate: None,
            production_like_targets: Default::default(),
            test_harnesses: Vec::new(),

            scip_index_path: None,
            scip_manifest_path: None,
        };
        let result = RustAdapter.analyze_repo(&options, &OraclePolicy::default())?;
        let findings: Vec<_> = result
            .findings
            .iter()
            .filter(|finding| finding.probe.expression == "Self(other.0 + self.0)")
            .collect();
        assert!(!findings.is_empty(), "{label}: expected operator findings");
        let files = vec![(PathBuf::from("src/lib.rs"), source.into_bytes())];
        let mut index =
            rust_index::build_analysis_index_from_loaded_files(&root, &files, &[])?.index;
        rust_index::apply_oracle_policy(&mut index, &OraclePolicy::default());
        for finding in findings {
            assert!(
                finding
                    .related_tests_matched_total
                    .is_some_and(|total| total > 8),
                "{label}"
            );
            assert_eq!(finding.related_tests.len(), 8, "{label}");
            assert!(
                finding
                    .related_tests
                    .iter()
                    .all(|test| test.name != "zz_named"),
                "{label}"
            );
            if lift {
                assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{label}");
                assert!(finding.static_limit_kind.is_none(), "{label}");
                let mut fallback = finding.clone();
                assert!(
                    classify::withhold_implicit_call_gap(&mut fallback, &index, None),
                    "{label}"
                );
                assert_eq!(fallback.class, ExposureClass::StaticUnknown, "{label}");
            } else {
                assert_eq!(finding.class, ExposureClass::StaticUnknown, "{label}");
                assert_eq!(
                    finding.static_limit_kind.map(|kind| kind.as_str()),
                    Some("rust_implicit_call_unresolved"),
                    "{label}"
                );
            }
        }
        fs::remove_dir_all(root).map_err(|error| error.to_string())?;
    }
    Ok(())
}

#[test]
fn repo_analysis_populates_the_canonical_gap_identity() -> Result<(), String> {
    let root = temp_root("canonical-gap-repo")?;
    write_pricing_crate(&root, true)?;
    let result = RustAdapter.analyze_repo(
        &AnalysisOptions {
            root: root.clone(),
            base: None,
            diff_file: None,
            mode: AnalysisMode::Ready,
            resolved_subject_identity: None,
            open_rust_index_paths: Default::default(),
            include_unchanged_tests: true,
            resolve_tsconfig_paths: false,
            perl_facts_path: None,
            perl_producer_failure: None,
            git_timeout: None,
            git_candidate: None,
            production_like_targets: Default::default(),
            test_harnesses: Vec::new(),

            scip_index_path: None,
            scip_manifest_path: None,
        },
        &OraclePolicy::default(),
    )?;
    let finding = result
        .findings
        .iter()
        .find(|finding| finding.probe.owner.is_some())
        .ok_or_else(|| format!("missing owned repo finding: {:?}", result.findings))?;
    let gap = finding
        .canonical_gap
        .as_ref()
        .ok_or_else(|| "the repo producer must populate the canonical gap".to_string())?;
    assert_eq!(gap.language, "rust");
    assert_eq!(gap.file, "src/lib.rs");
    assert_eq!(gap.owner, "discount");
    assert_eq!(
        gap.id, "gap:rust:src/lib.rs:discount:predicate_boundary:predicate:total==100",
        "diff and repo producers must derive the same identity for the same seam"
    );
    fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
    Ok(())
}

#[test]
fn repo_omits_generator_stimulus_but_keeps_product_gap() -> Result<(), String> {
    crate::testing::compiler_environment::plain(
        module_path!(),
        "repo_omits_generator_stimulus_but_keeps_product_gap",
        || {
            let root = temp_root("generator-repo-gap")?;
            write(
                &root.join("Cargo.toml"),
                "[package]\nname='generator'\nversion='0.1.0'\nedition='2024'\n[dependencies]\nquickcheck='1'\n",
            )?;
            write(
                &root.join("src/lib.rs"),
                "use quickcheck::Arbitrary;\nstruct Pair(u8);\nimpl quickcheck::Arbitrary for Pair {\n    fn arbitrary(g: &mut quickcheck::Gen) -> Self {\n        Pair(u8::arbitrary(g).wrapping_add(2))\n    }\n}\npub fn product(a: u8) -> u8 {\n    a.wrapping_add(2)\n}\n",
            )?;
            let result =
                RustAdapter.analyze_repo(&repo_options(&root), &OraclePolicy::default())?;
            assert!(
                result.findings.iter().all(|f| f.probe.location.line != 5),
                "generator evidence is not a repo-wide production subject: {:?}",
                result.findings
            );
            let product: Vec<_> = result
                .findings
                .iter()
                .filter(|f| f.probe.location.line == 9)
                .collect();
            assert!(
                !product.is_empty(),
                "product subject must be seeded: {:?}",
                result.findings
            );
            assert!(
                product.iter().any(|f| f.canonical_gap.is_some()),
                "ordinary product retains a canonical gap: {product:?}"
            );
            // The same source must be probeable when provider identity is not verified.
            write(
                &root.join("Cargo.toml"),
                "[package]\nname='generator'\nversion='0.1.0'\nedition='2024'\n[dependencies]\nquickcheck={version='1',optional=true}\n",
            )?;
            let unverified =
                RustAdapter.analyze_repo(&repo_options(&root), &OraclePolicy::default())?;
            assert!(
                unverified
                    .findings
                    .iter()
                    .any(|f| f.probe.location.line == 5),
                "unverified generator expression must be probeable: {:?}",
                unverified.findings
            );
            fs::remove_dir_all(root).map_err(|error| error.to_string())?;
            Ok(())
        },
    )
}

fn repo_options(root: &Path) -> AnalysisOptions {
    AnalysisOptions {
        root: root.to_path_buf(),
        base: None,
        diff_file: None,
        mode: AnalysisMode::Ready,
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
        include_unchanged_tests: true,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        scip_index_path: None,
        scip_manifest_path: None,
    }
}

/// RIPR-SPEC-0369 (#12006): repository mode over a file with a `verus!`
/// region names the limitation, as the diff path does, instead of
/// reporting nothing. The finding stays non-actionable and credits no
/// test; a file without the macro gets no such finding.
#[test]
fn repo_analysis_names_a_verus_region_limitation() -> Result<(), String> {
    let root = temp_root("verus-repo")?;
    write(
        &root.join("Cargo.toml"),
        "[package]\nname='vcrate'\nversion='0.1.0'\nedition='2024'\n",
    )?;
    write(
        &root.join("src/lib.rs"),
        "use vstd::prelude::*;\nverus! {\nfn inc(x: u32) -> (r: u32)\n    requires x < 100,\n    ensures r <= 200,\n{\n    x + 2\n}\n}\n",
    )?;
    write(
        &root.join("src/plain.rs"),
        "pub fn plain(x: u32) -> u32 {\n    x + 1\n}\n",
    )?;
    // An admitted guard fact (#10747) names the region instead of the generic
    // limitation line; either spelling is the verus disclosure.
    let names_verus = |line: &String| {
        line.contains("verus_macro_region_unsupported") || line.contains("verus_guard_fact:")
    };
    let result = RustAdapter.analyze_repo(&repo_options(&root), &OraclePolicy::default())?;
    let verus: Vec<&Finding> = result
        .findings
        .iter()
        .filter(|finding| finding.evidence.iter().any(&names_verus))
        .collect();
    assert_eq!(verus.len(), 1, "{:?}", result.findings);
    let finding = verus[0];
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::UnsupportedSyntax)
    );
    assert_eq!(finding.probe.location.line, 2);
    assert!(finding.related_tests.is_empty(), "no test is credited");
    assert!(finding.canonical_gap.is_none(), "no repair target is named");
    assert!(
        finding
            .evidence
            .iter()
            .any(|line| line.contains("verus_guard_fact: owner=inc")),
        "{:?}",
        finding.evidence
    );
    assert!(
        finding
            .recommended_next_step
            .as_deref()
            .is_some_and(
                |step| step.contains("Verus verifier") && step.contains("no test is requested")
            ),
        "{:?}",
        finding.recommended_next_step
    );
    // Negative control: the plain file gets no verus finding.
    assert!(
        result
            .findings
            .iter()
            .filter(|finding| finding.probe.location.file.ends_with("src/plain.rs"))
            .all(|finding| !finding.evidence.iter().any(&names_verus))
    );
    fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
    Ok(())
}

/// RIPR-SPEC-0369: repository mode yields no expression finding for text
/// inside `verus! { .. }`; the macro token tree is not indexed as Rust.
#[test]
fn repo_analysis_excludes_verus_region_and_keeps_sibling_fn() -> Result<(), String> {
    let root = temp_root("verus-region-repo")?;
    fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"verus-repo\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .map_err(|error| error.to_string())?;
    fs::write(
        root.join("src/lib.rs"),
        "use vstd::prelude::*;\nverus! {\nfn f(x: u32) -> (r: u32)\n    ensures r == x,\n{\n    if x > 5 { x } else { x }\n}\n}\nfn ordinary(n: usize) -> bool {\n    n >= 4\n}\n",
    )
    .map_err(|error| error.to_string())?;
    let result = RustAdapter.analyze_repo(
        &AnalysisOptions {
            root: root.clone(),
            base: None,
            diff_file: None,
            mode: AnalysisMode::Ready,
            resolved_subject_identity: None,
            open_rust_index_paths: Default::default(),
            include_unchanged_tests: true,
            resolve_tsconfig_paths: false,
            perl_facts_path: None,
            perl_producer_failure: None,
            git_timeout: None,
            git_candidate: None,
            production_like_targets: Default::default(),
            test_harnesses: Vec::new(),

            scip_index_path: None,
            scip_manifest_path: None,
        },
        &OraclePolicy::default(),
    )?;
    fs::remove_dir_all(&root).map_err(|error| format!("remove fixture: {error}"))?;
    // Positive control: the ordinary fn after the block (line 10) proves the
    // file was indexed and probed, so the absence of region findings is
    // attributable to region exclusion (lines 2-8) and not a no-finding path.
    assert!(
        result.findings.iter().any(|f| f.probe.location.line == 10),
        "ordinary fn must still produce a finding: {:?}",
        result.findings
    );
    // The region may carry exactly the named StaticUnknown limitation
    // (#12006); no expression finding may come from the macro text.
    assert!(
        result
            .findings
            .iter()
            .filter(|f| (2..=8).contains(&f.probe.location.line))
            .all(|f| f.probe.family == ProbeFamily::StaticUnknown),
        "no expression finding inside the verus! region: {:?}",
        result.findings
    );
    Ok(())
}

/// #4586: a changed production file missing from the working tree
/// (sparse checkout / local delete) must not become a clean
/// `no_static_path`. The adapter withholds probes and names the file.
#[test]
fn analyze_diff_discloses_changed_file_absent_from_worktree() -> Result<(), String> {
    let root = temp_root("absent-worktree-lib")?;
    write_pricing_crate(&root, false)?;
    let changed_files = diff::parse_unified_diff(pricing_threshold_diff());
    assert_eq!(
        changed_files.len(),
        1,
        "fixture must parse the changed production file"
    );

    let result = RustAdapter.analyze_diff(
        &diff_options(root, AnalysisMode::Draft),
        &OraclePolicy::default(),
        &changed_files,
    )?;

    assert_eq!(
        result.changed_files, 1,
        "the absent file is still a changed Rust subject"
    );
    assert!(
        result.findings.iter().all(|finding| {
            finding.class != ExposureClass::NoStaticPath
                && finding.class != ExposureClass::StaticUnknown
        }),
        "probes for the absent file must be withheld, not classified: {:?}",
        result.findings
    );
    let limitation = result
        .limitations
        .iter()
        .find(|limitation| {
            limitation.kind
                == crate::analysis_outcome::AnalysisLimitationKind::ChangedFileAbsentFromWorktree
        })
        .ok_or_else(|| {
            format!(
                "expected changed_file_absent_from_worktree, got {:?}",
                result.limitations
            )
        })?;
    assert_eq!(limitation.path.as_deref(), Some("src/lib.rs"));
    assert_eq!(limitation.affected_items, Some(1));
    let detail = limitation.bounded_detail.as_deref().unwrap_or_default();
    assert!(
        detail.contains("absent from the working tree"),
        "detail must name the limitation, got {detail:?}"
    );
    assert!(
        limitation.recovery.detail.contains("sparse checkout")
            && limitation.recovery.detail.contains("Check out"),
        "recovery must tell the operator to restore the file: {}",
        limitation.recovery.detail
    );
    Ok(())
}

/// #4586: a deep absent path must still produce the typed limitation.
/// Embedding the path in `bounded_detail` would exceed 512 characters
/// and abort the run.
#[test]
fn absent_file_limitation_survives_a_detail_over_budget_path() -> Result<(), String> {
    let deep = format!("src/{}missing.rs", "deep/".repeat(90));
    assert!(
        format!(
            "changed file `{deep}` is absent from the working tree (sparse checkout or local delete); probes for this file were withheld"
        )
        .chars()
        .count()
            > crate::analysis_outcome::MAX_ANALYSIS_LIMITATION_DETAIL_CHARS,
        "fixture must exceed the detail budget when the path is interpolated"
    );
    let limitations = limitations_for_absent_changed_files(
        std::path::Path::new("/nonexistent-ripr-root"),
        &[std::path::PathBuf::from(&deep)],
    )?;
    assert_eq!(limitations.len(), 1);
    assert_eq!(limitations[0].path.as_deref(), Some(deep.as_str()));
    let detail = limitations[0].bounded_detail.as_deref().unwrap_or_default();
    assert!(
        detail.chars().count() <= crate::analysis_outcome::MAX_ANALYSIS_LIMITATION_DETAIL_CHARS,
        "detail must stay bounded, got {} chars",
        detail.chars().count()
    );
    assert!(
        detail.contains("absent from the working tree"),
        "detail must still name the limitation: {detail}"
    );
    Ok(())
}

/// #4586 negative: the same change on disk is ordinary analysis,
/// not an absent-worktree limitation.
#[test]
fn analyze_diff_does_not_name_absent_worktree_when_the_file_is_present() -> Result<(), String> {
    let root = temp_root("present-worktree-lib")?;
    write_pricing_crate(&root, true)?;
    let result = RustAdapter.analyze_diff(
        &diff_options(root, AnalysisMode::Draft),
        &OraclePolicy::default(),
        &diff::parse_unified_diff(pricing_threshold_diff()),
    )?;
    assert!(
        result.limitations.iter().all(|limitation| {
            limitation.kind
                != crate::analysis_outcome::AnalysisLimitationKind::ChangedFileAbsentFromWorktree
        }),
        "present file must not emit the absent-worktree limitation: {:?}",
        result.limitations
    );
    assert!(
        !result.findings.is_empty(),
        "present changed production file must still produce findings"
    );
    Ok(())
}

/// #4586 mixed: analyze the file that is on disk; disclose only the
/// sibling that is not.
#[test]
fn analyze_diff_keeps_present_files_when_a_sibling_is_absent() -> Result<(), String> {
    let root = temp_root("mixed-absent-sibling")?;
    write_pricing_crate(&root, true)?;
    write(
        &root.join("src/present.rs"),
        "pub fn present(flag: bool) -> bool {\n    if flag { true } else { false }\n}\n",
    )?;
    let changed_files = diff::parse_unified_diff(
        "diff --git a/src/lib.rs b/src/lib.rs\n\
             --- a/src/lib.rs\n\
             +++ b/src/lib.rs\n\
             @@ -1,3 +1,3 @@\n\
              pub fn discount(total: i32) -> i32 {\n\
             -    if total > 100 { total / 10 } else { 0 }\n\
             +    if total >= 100 { total / 10 } else { 0 }\n\
              }\n\
             diff --git a/src/missing.rs b/src/missing.rs\n\
             --- a/src/missing.rs\n\
             +++ b/src/missing.rs\n\
             @@ -1,3 +1,3 @@\n\
              pub fn extra(flag: bool) -> bool {\n\
             -    if flag { true } else { false }\n\
             +    if flag { false } else { true }\n\
              }\n",
    );
    let result = RustAdapter.analyze_diff(
        &diff_options(root, AnalysisMode::Draft),
        &OraclePolicy::default(),
        &changed_files,
    )?;
    assert_eq!(result.changed_files, 2);
    assert_eq!(
        result
            .limitations
            .iter()
            .filter(|limitation| {
                limitation.kind
                    == crate::analysis_outcome::AnalysisLimitationKind::ChangedFileAbsentFromWorktree
            })
            .count(),
        1
    );
    assert_eq!(
        result.limitations[0].path.as_deref(),
        Some("src/missing.rs")
    );
    assert!(
        result.findings.iter().any(|finding| {
            finding
                .probe
                .location
                .file
                .to_string_lossy()
                .replace('\\', "/")
                .ends_with("src/lib.rs")
        }),
        "the present sibling must still be classified: {:?}",
        result.findings
    );
    assert!(
        result.findings.iter().all(|finding| {
            !finding
                .probe
                .location
                .file
                .to_string_lossy()
                .replace('\\', "/")
                .ends_with("src/missing.rs")
        }),
        "the absent sibling must not receive a probe: {:?}",
        result.findings
    );
    Ok(())
}

// --- #2970 slice C: path-dependency diff-scope expansion ---

fn diff_options(root: PathBuf, mode: AnalysisMode) -> AnalysisOptions {
    AnalysisOptions {
        root,
        base: None,
        diff_file: None,
        mode,
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
        include_unchanged_tests: true,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        scip_index_path: None,
        scip_manifest_path: None,
    }
}

/// Writes the a <- b <- c path-dep workspace: `b` declares a path
/// dependency on `a`, `c` declares one on `b`, and `b`'s integration test
/// calls `a`'s changed owner. `with_edge = false` removes `b`'s edge and
/// is the over-reach discriminator: scope must then stay `a`-only.
fn write_path_dep_workspace(root: &Path, with_edge: bool) -> Result<(), String> {
    write(
        &root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"a\", \"b\", \"c\"]\nresolver = \"2\"\n",
    )?;
    write(
        &root.join("a/Cargo.toml"),
        "[package]\nname = \"scope_a\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    let b_dependencies = if with_edge {
        "\n[dependencies]\nscope_a = { path = \"../a\" }\n"
    } else {
        ""
    };
    write(
        &root.join("b/Cargo.toml"),
        &format!(
            "[package]\nname = \"scope_b\"\nversion = \"0.1.0\"\nedition = \"2024\"\n{b_dependencies}"
        ),
    )?;
    write(
        &root.join("c/Cargo.toml"),
        "[package]\nname = \"scope_c\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
             [dependencies]\nscope_b = { path = \"../b\" }\n",
    )?;
    write(
        &root.join("a/src/lib.rs"),
        "pub fn quarble_gauge(flag: bool) -> bool {\n    if flag { true } else { false }\n}\n",
    )?;
    write(
        &root.join("b/src/lib.rs"),
        "pub fn relay(flag: bool) -> bool {\n    scope_a::quarble_gauge(flag)\n}\n",
    )?;
    write(
        &root.join("b/tests/quarble_gauge_tests.rs"),
        "#[test]\nfn quarble_gauge_holds() {\n    assert!(scope_a::quarble_gauge(true));\n}\n",
    )?;
    write(
        &root.join("c/src/lib.rs"),
        "pub fn forward(flag: bool) -> bool {\n    scope_b::relay(flag)\n}\n",
    )
}

fn changed_a_lib_diff() -> Vec<ChangedFile> {
    diff::parse_unified_diff(
        "diff --git a/a/src/lib.rs b/a/src/lib.rs\n\
             new file mode 100644\n\
             --- /dev/null\n\
             +++ b/a/src/lib.rs\n\
             @@ -0,0 +1,4 @@\n\
             +pub fn quarble_gauge(flag: bool) -> bool {\n\
             +    if flag { true } else { false }\n\
             +}\n",
    )
}

fn has_related_test(findings: &[Finding], test_file_suffix: &str) -> bool {
    findings.iter().any(|finding| {
        finding.related_tests.iter().any(|test| {
            test.file
                .to_string_lossy()
                .replace('\\', "/")
                .ends_with(test_file_suffix)
        })
    })
}

fn has_related_test_in_b(findings: &[Finding]) -> bool {
    has_related_test(findings, "b/tests/quarble_gauge_tests.rs")
}

/// The slice C contract end to end: a Draft-mode diff that touches only
/// crate `a` brings the tests of path-dependents `b` and `c` into scope,
/// so `b`'s integration test that calls the changed owner is credited as
/// related evidence. The reach must come from the dependency edge: a
/// swapped forward/reverse adjacency fails here, because `a` declares no
/// dependencies, so a forward walk from `a` reaches nothing and `b`'s
/// test never enters the index.
#[test]
fn draft_diff_scope_reaches_path_dependent_tests_through_the_dependency_edge() -> Result<(), String>
{
    let root = temp_root("path-dep-scope-reach")?;
    write_path_dep_workspace(&root, true)?;
    let changed_files = changed_a_lib_diff();

    let result = RustAdapter.analyze_diff(
        &diff_options(root, AnalysisMode::Draft),
        &OraclePolicy::default(),
        &changed_files,
    )?;

    assert!(
        !result.findings.is_empty(),
        "the changed owner must seed probes: {:?}",
        result.findings
    );
    assert!(
        has_related_test_in_b(&result.findings),
        "the dependent crate's test must become reachable related evidence: {:?}",
        result.findings
    );
    Ok(())
}

/// Over-reach discriminator: the same workspace without `b`'s dependency
/// edge must not reach `b`. The index stays `a`-only, is therefore not
/// workspace-complete, and the cross-crate test stays out fail-closed.
#[test]
fn draft_diff_scope_stays_narrow_without_the_path_dependency_edge() -> Result<(), String> {
    let root = temp_root("path-dep-scope-no-edge")?;
    write_path_dep_workspace(&root, false)?;
    let changed_files = changed_a_lib_diff();

    let result = RustAdapter.analyze_diff(
        &diff_options(root, AnalysisMode::Draft),
        &OraclePolicy::default(),
        &changed_files,
    )?;

    assert!(
        !result.findings.is_empty(),
        "the changed owner must seed probes: {:?}",
        result.findings
    );
    assert!(
        !has_related_test_in_b(&result.findings),
        "without the dependency edge the dependent test stays out of scope: {:?}",
        result.findings
    );
    Ok(())
}

/// Instant stays changed-files-only even with the dependency edge: the
/// expansion participates only in the package-narrowing selections.
#[test]
fn instant_mode_does_not_expand_scope_through_path_dependencies() -> Result<(), String> {
    let root = temp_root("path-dep-scope-instant")?;
    write_path_dep_workspace(&root, true)?;
    let changed_files = changed_a_lib_diff();

    let result = RustAdapter.analyze_diff(
        &diff_options(root, AnalysisMode::Instant),
        &OraclePolicy::default(),
        &changed_files,
    )?;

    assert!(
        !result.findings.is_empty(),
        "the changed owner must seed probes: {:?}",
        result.findings
    );
    assert!(
        !has_related_test_in_b(&result.findings),
        "Instant stays changed-files-only; the dependent test stays out: {:?}",
        result.findings
    );
    Ok(())
}

/// #3616 review fix 1 end to end: a Draft diff that touches only a
/// custom-target file (`[lib] path = "lib/core.rs"`, no heuristic
/// package root) still expands its crate's path dependents. The
/// manifest-inventory attribution seeds the owning package, the index
/// spans the whole two-crate workspace, and the dependent's integration
/// test is credited as related evidence through the #2971 uniqueness
/// bypass. Without the attribution the index stays at the changed file
/// alone and the dependent test stays out fail-closed. The supported
/// production-like opt-in (#3283) is what makes the custom-target file
/// seed probes at all.
#[test]
fn draft_diff_scope_expands_custom_target_files_to_their_path_dependents() -> Result<(), String> {
    let root = temp_root("path-dep-scope-custom-target")?;
    write(
        &root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"t\", \"u\"]\nresolver = \"2\"\n",
    )?;
    write(
        &root.join("t/Cargo.toml"),
        "[package]\nname = \"scope_t\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
             [lib]\npath = \"lib/core.rs\"\n",
    )?;
    write(
        &root.join("u/Cargo.toml"),
        "[package]\nname = \"scope_u\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
             [dependencies]\nscope_t = { path = \"../t\" }\n",
    )?;
    write(
        &root.join("t/lib/core.rs"),
        "pub fn quarble_gauge(flag: bool) -> bool {\n    if flag { true } else { false }\n}\n",
    )?;
    write(
        &root.join("u/src/lib.rs"),
        "pub fn relay(flag: bool) -> bool {\n    scope_t::quarble_gauge(flag)\n}\n",
    )?;
    write(
        &root.join("u/tests/quarble_gauge_tests.rs"),
        "#[test]\nfn quarble_gauge_holds() {\n    assert!(scope_t::quarble_gauge(true));\n}\n",
    )?;
    let changed_files = diff::parse_unified_diff(
        "diff --git a/t/lib/core.rs b/t/lib/core.rs\n\
             new file mode 100644\n\
             --- /dev/null\n\
             +++ b/t/lib/core.rs\n\
             @@ -0,0 +1,4 @@\n\
             +pub fn quarble_gauge(flag: bool) -> bool {\n\
             +    if flag { true } else { false }\n\
             +}\n",
    );
    let mut production_like_targets = std::collections::BTreeSet::new();
    production_like_targets.insert(PathBuf::from("t/lib/core.rs"));
    let options = AnalysisOptions {
        production_like_targets,
        ..diff_options(root, AnalysisMode::Draft)
    };

    let result = RustAdapter.analyze_diff(&options, &OraclePolicy::default(), &changed_files)?;

    assert!(
        !result.findings.is_empty(),
        "the opted-in custom-target owner must seed probes: {:?}",
        result.findings
    );
    assert!(
        has_related_test(&result.findings, "u/tests/quarble_gauge_tests.rs"),
        "the dependent crate's test must become reachable through the attributed scope: {:?}",
        result.findings
    );
    Ok(())
}

/// The #5320 scope fixture: `a` holds the changed owner; `b` relays it
/// and `c` relays `b`, each with an integration test, so the transitive
/// witness runs through two dependent packages. `e` depends on `a` and
/// carries `e_source`. `d` depends on nothing, so the full selection
/// stays short of the workspace and narrowing applies.
const GAUGE_TRAIT_SOURCE: &str = "pub trait Gauge {\n    fn base(&self) -> usize;\n\n    \
                                      fn tally(&self) -> usize {\n        self.base() + 1\n    }\n}\n\n\
                                      pub struct Meter;\n\nimpl Meter {\n    pub fn new() -> Self {\n        \
                                      Meter\n    }\n}\n\nimpl Gauge for Meter {\n    \
                                      fn base(&self) -> usize {\n        0\n    }\n}\n";

fn write_dependent_scope_workspace(root: &Path, e_source: &str) -> Result<(), String> {
    let manifest = |name: &str, deps: &[&str]| {
        let mut text = format!(
            "[package]\nname = \"scope_{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n"
        );
        if !deps.is_empty() {
            text.push_str("\n[dependencies]\n");
            for dep in deps {
                text.push_str(&format!("scope_{dep} = {{ path = \"../{dep}\" }}\n"));
            }
        }
        text
    };
    write(
        &root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"a\", \"b\", \"c\", \"d\", \"e\"]\nresolver = \"2\"\n",
    )?;
    write(&root.join("a/Cargo.toml"), &manifest("a", &[]))?;
    write(&root.join("b/Cargo.toml"), &manifest("b", &["a"]))?;
    write(&root.join("c/Cargo.toml"), &manifest("c", &["b"]))?;
    write(&root.join("d/Cargo.toml"), &manifest("d", &[]))?;
    write(&root.join("e/Cargo.toml"), &manifest("e", &["a"]))?;
    write(
        &root.join("a/src/lib.rs"),
        "pub fn quarble_gauge(flag: bool) -> bool {\n    if flag { true } else { false }\n}\n",
    )?;
    write(
        &root.join("b/src/lib.rs"),
        "pub fn relay(flag: bool) -> bool {\n    scope_a::quarble_gauge(flag)\n}\n",
    )?;
    write(
        &root.join("b/tests/relay_tests.rs"),
        "#[test]\nfn relay_holds() {\n    assert!(scope_b::relay(true));\n}\n",
    )?;
    write(
        &root.join("c/src/lib.rs"),
        "pub fn forward(flag: bool) -> bool {\n    scope_b::relay(flag)\n}\n",
    )?;
    write(
        &root.join("c/tests/forward_tests.rs"),
        "#[test]\nfn forward_holds() {\n    assert!(scope_c::forward(true));\n}\n",
    )?;
    write(
        &root.join("d/src/lib.rs"),
        "pub fn island() -> u8 {\n    2\n}\n",
    )?;
    write(&root.join("e/src/lib.rs"), e_source)?;
    write(
        &root.join("e/tests/e_tests.rs"),
        "#[test]\nfn e_holds() {\n    assert_eq!(scope_e::unrelated(), 1);\n}\n",
    )
}

/// #9278: past the reach-index cache capacity the run shares one
/// full-selection index, so four owners with distinct caller closures
/// build three indexes instead of four, with the findings unchanged.
#[test]
fn distinct_owner_closures_share_one_full_index_past_the_cache() -> Result<(), String> {
    use dependent_scope::DependentScopeMode;
    let root = temp_root("dependent-scope-shared-reach")?;
    let manifest = |name: &str, dep: Option<&str>| {
        let mut text = format!(
            "[package]\nname = \"scope_{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n"
        );
        if let Some(dep) = dep {
            text.push_str(&format!(
                "\n[dependencies]\nscope_{dep} = {{ path = \"../{dep}\" }}\n"
            ));
        }
        text
    };
    write(
        &root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"a\", \"b1\", \"b2\", \"b3\", \"b4\", \"d\"]\nresolver = \"2\"\n",
    )?;
    write(&root.join("a/Cargo.toml"), &manifest("a", None))?;
    write(&root.join("d/Cargo.toml"), &manifest("d", None))?;
    write(
        &root.join("d/src/lib.rs"),
        "pub fn island() -> u8 {\n    2\n}\n",
    )?;
    let mut owners = String::new();
    let mut diff = String::from(
        "diff --git a/a/src/lib.rs b/a/src/lib.rs\nnew file mode 100644\n--- /dev/null\n+++ b/a/src/lib.rs\n@@ -0,0 +1,12 @@\n",
    );
    for n in 1..=4 {
        let body = format!(
            "pub fn gauge_{n}(flag: bool) -> bool {{\n    if flag {{ true }} else {{ false }}\n}}\n"
        );
        for line in body.lines() {
            diff.push_str(&format!("+{line}\n"));
        }
        owners.push_str(&body);
        let dependent = format!("b{n}");
        write(
            &root.join(&dependent).join("Cargo.toml"),
            &manifest(&dependent, Some("a")),
        )?;
        write(
            &root.join(&dependent).join("src/lib.rs"),
            &format!("pub fn relay_{n}(flag: bool) -> bool {{\n    scope_a::gauge_{n}(flag)\n}}\n"),
        )?;
        write(
            &root.join(&dependent).join("tests/relay_tests.rs"),
            &format!(
                "#[test]\nfn relay_{n}_holds() {{\n    assert!(scope_{dependent}::relay_{n}(true));\n}}\n"
            ),
        )?;
    }
    write(&root.join("a/src/lib.rs"), &owners)?;
    let changed = diff::parse_unified_diff(&diff);
    let run = |mode| {
        dependent_scope::with_forced_mode(mode, || {
            let result = RustAdapter.analyze_diff(
                &diff_options(root.clone(), AnalysisMode::Draft),
                &OraclePolicy::default(),
                &changed,
            )?;
            let unreached = result
                .findings
                .iter()
                .filter(|finding| finding.class == ExposureClass::NoStaticPath)
                .count();
            if unreached < 4 {
                return Err(format!(
                    "every changed owner must be a no_static_path finding, got {unreached}"
                ));
            }
            Ok::<_, String>((
                format!("{:?}", result.findings),
                dependent_scope::observed_reach_builds(),
            ))
        })
    };
    let (full, _) = run(DependentScopeMode::Full)?;
    // A full selection past the hard index limit keeps the bounded
    // per-closure cache: four closure builds, no shared index.
    let (capped, capped_builds) =
        dependent_scope::with_forced_hard_limit(1, || run(DependentScopeMode::NameAdmitted))?;
    assert_eq!(
        capped, full,
        "the hard-limit fallback must not change a finding"
    );
    assert_eq!(
        capped_builds, 4,
        "an oversized selection must not be indexed whole"
    );
    let (named, builds) = run(DependentScopeMode::NameAdmitted)?;
    assert_eq!(named, full, "the shared index must not change a finding");
    assert_eq!(
        builds, 3,
        "two cached closure indexes plus one shared full index, not one build per owner"
    );
    fs::remove_dir_all(&root).map_err(|error| format!("remove fixture: {error}"))?;
    Ok(())
}

/// Same-run reuse of the admission core (`reuse_cached_index_in_run`): a
/// core that carries an unresolved property macro is rebuilt by ordinary
/// reuse, so when the main files equal the core files the diff pipeline
/// must serve the core as built (one index build), while an admitted
/// dependent takes the ordinary path (more builds). Removing the same-run
/// reuse makes the equal-files case build more than once.
#[test]
fn diff_pipeline_serves_the_admission_core_when_main_files_equal_core_files() -> Result<(), String>
{
    use crate::analysis::facts::index_build_probe;
    use dependent_scope::DependentScopeMode;
    let builds_for = |name: &str, relay_mentions_changed: bool| -> Result<usize, String> {
        let root = temp_root(name)?;
        write(
            &root.join("Cargo.toml"),
            "[workspace]\nmembers = [\"a\", \"b\", \"d\"]\nresolver = \"2\"\n",
        )?;
        write(
            &root.join("a/Cargo.toml"),
            "[package]\nname = \"scope_a\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )?;
        write(
            &root.join("b/Cargo.toml"),
            "[package]\nname = \"scope_b\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
                 [dependencies]\nscope_a = { path = \"../a\" }\n",
        )?;
        write(
            &root.join("d/Cargo.toml"),
            "[package]\nname = \"scope_d\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )?;
        write(
            &root.join("d/src/lib.rs"),
            "pub fn island() -> u8 {\n    2\n}\n",
        )?;
        write(
            &root.join("a/src/lib.rs"),
            "pub fn gauge_one(flag: bool) -> bool {\n    if flag { false } else { true }\n}\n",
        )?;
        // The unresolved property macro forces ordinary reuse to rebuild.
        write(
            &root.join("a/tests/props.rs"),
            "proptest::proptest! {\n    #[test]\n    fn gauge_holds(flag in proptest::bool::ANY) {\n        assert_eq!(scope_a::gauge_one(flag), !flag);\n    }\n}\n",
        )?;
        let relay = if relay_mentions_changed {
            "pub fn relay(flag: bool) -> bool {\n    scope_a::gauge_one(flag)\n}\n"
        } else {
            "pub fn relay(flag: bool) -> bool {\n    flag\n}\n"
        };
        write(&root.join("b/src/lib.rs"), relay)?;
        write(
            &root.join("b/tests/relay_tests.rs"),
            "#[test]\nfn relay_holds() {\n    assert!(scope_b::relay(true));\n}\n",
        )?;
        let changed = diff::parse_unified_diff(
            "diff --git a/a/src/lib.rs b/a/src/lib.rs\n\
                 --- a/a/src/lib.rs\n\
                 +++ b/a/src/lib.rs\n\
                 @@ -1,3 +1,3 @@\n\
                  pub fn gauge_one(flag: bool) -> bool {\n\
                 -    if flag { true } else { false }\n\
                 +    if flag { false } else { true }\n\
                  }\n",
        );
        let (result, builds) = index_build_probe::observe(|| {
            dependent_scope::with_forced_mode(DependentScopeMode::NameAdmitted, || {
                RustAdapter.analyze_diff(
                    &diff_options(root.clone(), AnalysisMode::Draft),
                    &OraclePolicy::default(),
                    &changed,
                )
            })
        });
        result?;
        fs::remove_dir_all(&root).map_err(|error| format!("remove fixture: {error}"))?;
        Ok(builds)
    };
    let equal = builds_for("same-run-core-equal", false)?;
    let widened = builds_for("same-run-core-widened", true)?;
    assert_eq!(
        equal, 1,
        "main files equal to the core files must serve the core as built"
    );
    assert!(
        widened > equal,
        "an admitted dependent must take the ordinary rebuild path, got {widened} builds"
    );
    Ok(())
}

/// #5464: two `no_static_path` findings that share one widened file set
/// must build the reach graph once, not once per finding.
#[test]
fn widened_reach_structures_build_once_per_file_set() -> Result<(), String> {
    use crate::analysis::classify::TransitiveReachIndex;
    use dependent_scope::DependentScopeMode;
    let root = temp_root("5464-widened-reach-lookups")?;
    write(
        &root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"a\", \"b\"]\nresolver = \"2\"\n",
    )?;
    write(
        &root.join("a/Cargo.toml"),
        "[package]\nname = \"scope_a\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write(
        &root.join("b/Cargo.toml"),
        "[package]\nname = \"scope_b\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
             [dependencies]\nscope_a = { path = \"../a\" }\n",
    )?;
    write(
        &root.join("a/src/lib.rs"),
        "pub fn gauge_one(flag: bool) -> bool {\n    if flag { true } else { false }\n}\n\
             pub fn gauge_two(flag: bool) -> bool {\n    if flag { false } else { true }\n}\n",
    )?;
    write(
        &root.join("b/src/lib.rs"),
        "pub fn relay_one(flag: bool) -> bool {\n    scope_a::gauge_one(flag)\n}\n\
             pub fn relay_two(flag: bool) -> bool {\n    scope_a::gauge_two(flag)\n}\n",
    )?;
    write(
        &root.join("b/tests/unrelated.rs"),
        "#[test]\nfn unrelated_holds() {\n    assert!(scope_b::relay_one(false) && scope_b::relay_two(true));\n}\n",
    )?;
    let changed = diff::parse_unified_diff(
        "diff --git a/a/src/lib.rs b/a/src/lib.rs\n\
             --- a/a/src/lib.rs\n\
             +++ b/a/src/lib.rs\n\
             @@ -1,6 +1,6 @@\n\
              pub fn gauge_one(flag: bool) -> bool {\n\
             -    if flag { true } else { false }\n\
             +    if flag { false } else { true }\n\
              }\n\
              pub fn gauge_two(flag: bool) -> bool {\n\
             -    if flag { false } else { true }\n\
             +    if flag { true } else { false }\n\
              }\n",
    );
    let run = |mode: DependentScopeMode| {
        dependent_scope::with_forced_mode(mode, || {
            RustAdapter.analyze_diff(
                &diff_options(root.clone(), AnalysisMode::Draft),
                &OraclePolicy::default(),
                &changed,
            )
        })
    };
    let full = run(DependentScopeMode::Full)?;
    let start = TransitiveReachIndex::graph_build_count();
    let named = run(DependentScopeMode::NameAdmitted)?;
    let no_static = named
        .findings
        .iter()
        .filter(|finding| finding.class == ExposureClass::NoStaticPath)
        .count();
    assert!(
        no_static >= 2,
        "expected at least two no_static_path findings for the changed branches, got {no_static}"
    );
    assert_eq!(
        format!("{:?}", named.findings),
        format!("{:?}", full.findings),
        "widened lookup caching must not change findings versus full selection"
    );
    assert_eq!(
        TransitiveReachIndex::graph_build_count() - start,
        1,
        "one widened file set must build one reach graph"
    );
    fs::remove_dir_all(&root).map_err(|error| format!("remove fixture: {error}"))?;
    Ok(())
}

const UNRELATED_E_SOURCE: &str = "pub fn unrelated() -> u8 {\n    1\n}\n";

/// Debug-rendered findings, the narrowed main-index files (`None` when
/// the run did not narrow) and the reach-widened files.
type ScopedRun = (String, Option<Vec<PathBuf>>, Vec<PathBuf>);

fn scoped_findings(
    root: &Path,
    mode: dependent_scope::DependentScopeMode,
) -> Result<ScopedRun, String> {
    dependent_scope::with_forced_mode(mode, || {
        let result = RustAdapter.analyze_diff(
            &diff_options(root.to_path_buf(), AnalysisMode::Draft),
            &OraclePolicy::default(),
            &changed_a_lib_diff(),
        )?;
        if result.findings.is_empty() {
            return Err("the changed owner must seed probes".to_string());
        }
        Ok((
            format!("{:?}", result.findings),
            dependent_scope::observed_main_files(),
            dependent_scope::observed_reach_files(),
        ))
    })
}

fn slash_paths(paths: &[PathBuf]) -> Vec<String> {
    paths
        .iter()
        .map(|path| path.to_string_lossy().replace('\\', "/"))
        .collect()
}

/// #10191: exercise the real name-admission path, with a nonempty
/// withheld binary, instead of only Ready's whole-workspace index.
/// Credit agrees even when narrowed composition is an analyzer limit,
/// while the full index establishes a real shadow (RIPR-SPEC-0240).
#[test]
fn binary_macro_boundaries_preserve_credit_with_withheld_binary() -> Result<(), String> {
    use dependent_scope::DependentScopeMode;
    for shared in [false, true] {
        let root = temp_root("binary-macro-dependent-scope")?;
        for (path, source) in [
            (
                "Cargo.toml",
                "[workspace]\nmembers=['a','b','island']\nresolver='2'\n",
            ),
            (
                "a/Cargo.toml",
                "[package]\nname='scope_a'\nversion='0.0.0'\nedition='2024'\n",
            ),
            ("a/src/lib.rs", "pub fn answer() -> u8 {\n    7\n}\n"),
            (
                "b/Cargo.toml",
                "[package]\nname='macro_binary'\nversion='0.0.0'\nedition='2024'\n[[bin]]\nname='parse'\npath='parse.rs'\n[dependencies]\nscope_a={path='../a'}\n",
            ),
            (
                "b/parse.rs",
                "#[macro_export]\nmacro_rules! assert_eq { ($($t:tt)*) => {} }\nfn main() {}\n",
            ),
            (
                "island/Cargo.toml",
                "[package]\nname='island'\nversion='0.0.0'\n",
            ),
            ("island/src/lib.rs", "pub fn unrelated() {}\n"),
        ] {
            write(&root.join(path), source)?;
        }
        let prefix = if shared {
            "#[macro_use]\n#[path = \"../../b/parse.rs\"]\nmod shadow;\n"
        } else {
            ""
        };
        write(
            &root.join("a/tests/pin.rs"),
            &format!(
                "{prefix}use scope_a::answer;\n#[test]\nfn pin() {{ assert_eq!(answer(), 7); }}\n"
            ),
        )?;
        let changed = diff::parse_unified_diff(
            "diff --git a/a/src/lib.rs b/a/src/lib.rs\n--- a/a/src/lib.rs\n+++ b/a/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn answer() -> u8 {\n-    6\n+    7\n }\n",
        );
        let run = |mode| {
            dependent_scope::with_forced_mode(mode, || {
                let result = RustAdapter.analyze_diff(
                    &diff_options(root.clone(), AnalysisMode::Draft),
                    &OraclePolicy::default(),
                    &changed,
                )?;
                let mut findings = result.findings.into_iter().filter(|finding| {
                    finding.probe.family == ProbeFamily::ReturnValue
                        && finding.probe.expression == "7"
                });
                let finding = findings.next().ok_or("missing changed return")?;
                assert!(findings.next().is_none(), "one changed return");
                Ok::<_, String>((finding, dependent_scope::observed_main_files()))
            })
        };
        let (full, full_main) = run(DependentScopeMode::Full)?;
        let (named, main) = run(DependentScopeMode::NameAdmitted)?;
        assert!(full_main.is_none(), "full control must not narrow");
        let main = slash_paths(&main.ok_or("named control must actually narrow")?);
        assert!(main.contains(&"a/tests/pin.rs".to_string()), "{main:?}");
        assert!(
            !main.contains(&"b/parse.rs".to_string()),
            "binary must be withheld: {main:?}"
        );
        assert_eq!(named.related_tests.len(), 1);
        assert_eq!(full.related_tests.len(), 1);
        if shared {
            assert_eq!(full.class, ExposureClass::ReachableUnrevealed);
            assert_eq!(named.class, ExposureClass::StaticUnknown);
            assert_eq!(
                named.static_limit_kind,
                Some(StaticLimitKind::RustAssertionContextUnresolved)
            );
            assert!(full.static_limit_kind.is_none());
            for finding in [&full, &named] {
                assert_eq!(finding.ripr.reveal.observe.state, StageState::No);
                assert_eq!(finding.ripr.reveal.discriminate.state, StageState::No);
                let test = &finding.related_tests[0];
                assert!(test.oracle.is_none());
                assert_eq!(test.oracle_kind, OracleKind::Unknown);
                assert_eq!(test.oracle_strength, OracleStrength::None);
                // The full scope resolves the shadowing macro (inert); the
                // name-admitted scope cannot read it, an analyzer limit
                // (RIPR-SPEC-0221).
                let expected_miss = if std::ptr::eq(finding, &full) {
                    crate::domain::RelatedTestMiss::AssertionInert
                } else {
                    crate::domain::RelatedTestMiss::AssertionAdmissionUnproven
                };
                assert_eq!(test.miss, Some(expected_miss));
            }
        } else {
            for finding in [&full, &named] {
                assert_eq!(finding.class, ExposureClass::Exposed);
                assert_eq!(finding.ripr.reveal.observe.state, StageState::Yes);
                assert_eq!(finding.ripr.reveal.discriminate.state, StageState::Yes);
                assert_eq!(
                    finding.related_tests[0].oracle_strength,
                    OracleStrength::Strong
                );
            }
        }
        fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// #5320: the name-admitted scope indexes `a` plus the one dependent file
/// that spells the owner, widens to the relay chain only for the
/// no-static-path witness, and never loads `e`. Its findings equal the
/// full reverse closure's. The core-only control (no admission, no
/// widening) loses the witness, so the widening is load-bearing.
#[test]
fn dependent_scope_admits_callers_and_keeps_the_full_witness() -> Result<(), String> {
    use dependent_scope::DependentScopeMode;
    let root = temp_root("dependent-scope-witness")?;
    write_dependent_scope_workspace(&root, UNRELATED_E_SOURCE)?;

    let (full, full_main, _) = scoped_findings(&root, DependentScopeMode::Full)?;
    // Under the index limit the default keeps the full selection.
    let (auto, auto_main, _) = scoped_findings(&root, DependentScopeMode::Auto)?;
    assert_eq!(
        auto, full,
        "auto under the limit must equal the full closure"
    );
    assert!(auto_main.is_none(), "auto must not narrow under the limit");
    let (named, named_main, named_reach) =
        scoped_findings(&root, DependentScopeMode::NameAdmitted)?;
    let (core, _, _) = scoped_findings(&root, DependentScopeMode::CoreOnly)?;

    assert_eq!(full_main, None, "the full mode must not narrow");
    assert!(
        full.contains("relay_holds") && full.contains("RustIntegrationPublicApiPathUnresolved"),
        "fixture premise: the full index names the dependent witness: {full}"
    );
    assert_eq!(
        named, full,
        "name-admitted findings must equal the full closure's"
    );
    assert_ne!(core, full, "without widening the witness must be lost");

    let main = slash_paths(&named_main.ok_or("the named mode must narrow")?);
    assert_eq!(main, ["a/src/lib.rs", "b/src/lib.rs"], "main index");
    let reach = slash_paths(&named_reach);
    assert_eq!(
        reach,
        [
            "b/tests/relay_tests.rs",
            "c/src/lib.rs",
            "c/tests/forward_tests.rs"
        ],
        "reach widening follows the callers and their tests only"
    );
    Ok(())
}

/// #7542: a weak direct test in the changed package keeps reach Yes,
/// but its dependent macro witness still needs the same narrowed-index
/// widening as the full selection. CoreOnly is the load-bearing refusal.
#[test]
fn mixed_macro_witness_survives_dependent_scope_narrowing() -> Result<(), String> {
    use dependent_scope::DependentScopeMode;
    let root = temp_root("mixed-macro-scope")?;
    write_dependent_scope_workspace(&root, UNRELATED_E_SOURCE)?;
    write(
        &root.join("a/src/lib.rs"),
        "pub fn inner(x: i64) -> i64 {\n    3 * x\n}\n#[cfg(test)] mod tests { use super::*; #[test] fn inner_is_positive() { assert!(inner(2) > 0); } }\n",
    )?;
    write(
        &root.join("b/src/lib.rs"),
        "macro_rules! call_inner { ($x:expr) => { scope_a::inner($x) }; }\npub fn relay(x: i64) -> i64 { call_inner!(x) }\n",
    )?;
    write(
        &root.join("b/tests/relay_tests.rs"),
        "#[test] fn relay_triples() { assert_eq!(scope_b::relay(4), 12); }\n",
    )?;
    write(
        &root.join("c/src/lib.rs"),
        "pub fn forward(x: i64) -> i64 { scope_b::relay(x) }\n",
    )?;
    write(
        &root.join("c/tests/forward_tests.rs"),
        "#[test] fn forward_triples() { assert_eq!(scope_c::forward(4), 12); }\n",
    )?;
    let changed = diff::parse_unified_diff(
        "diff --git a/a/src/lib.rs b/a/src/lib.rs\n--- a/a/src/lib.rs\n+++ b/a/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn inner(x: i64) -> i64 {\n-    x * 3\n+    3 * x\n }\n",
    );
    let run = |mode| {
        dependent_scope::with_forced_mode(mode, || {
            let result = RustAdapter.analyze_diff(
                &diff_options(root.clone(), AnalysisMode::Draft),
                &OraclePolicy::default(),
                &changed,
            )?;
            let finding = result
                .findings
                .into_iter()
                .find(|f| f.probe.location.line == 2)
                .ok_or("expected the changed inner return")?;
            Ok::<_, String>((
                finding,
                dependent_scope::observed_main_files(),
                dependent_scope::observed_reach_files(),
            ))
        })
    };
    let (full, _, _) = run(DependentScopeMode::Full)?;
    assert_eq!(full.class, ExposureClass::WeaklyExposed);
    assert_eq!(full.ripr.reach.state, StageState::Yes);
    assert_eq!(
        full.static_limit_kind,
        Some(StaticLimitKind::RustMacroReachUnresolved)
    );
    let (named, main, widened) = run(DependentScopeMode::NameAdmitted)?;
    assert_eq!(format!("{named:?}"), format!("{full:?}"));
    let main = slash_paths(&main.ok_or("the named run must narrow")?);
    assert!(!main.iter().any(|p| p == "b/tests/relay_tests.rs"));
    assert!(
        slash_paths(&widened)
            .iter()
            .any(|p| p == "b/tests/relay_tests.rs")
    );
    let (core, _, _) = run(DependentScopeMode::CoreOnly)?;
    assert_eq!(core.ripr.reach.state, StageState::Yes);
    assert_eq!(core.static_limit_kind, None);

    // A budget refusal is not an empty macro search. No withheld file
    // was parsed, so name only the existing unsearched-route limit.
    let (over, _, _) =
        dependent_scope::with_forced_reach_limit(1, || run(DependentScopeMode::NameAdmitted))?;
    assert_eq!(dependent_scope::observed_reach_parses(), 0);
    assert_eq!(over.class, ExposureClass::WeaklyExposed);
    assert_eq!(format!("{:?}", over.ripr), format!("{:?}", core.ripr));
    assert_eq!(
        format!("{:?}", over.related_tests),
        format!("{:?}", core.related_tests)
    );
    assert!(!over.related_tests.is_empty());
    assert_eq!(
        over.static_limit_kind,
        Some(StaticLimitKind::RustTransitiveReachUnresolved)
    );
    assert!(
        over.stop_reasons
            .contains(&crate::domain::StopReason::TransitiveReachUnresolved)
    );
    assert!(
        over.evidence
            .iter()
            .any(|line| line.contains("did not search dependent packages"))
    );
    assert_eq!(
        over.missing,
        vec![
            StaticLimitKind::RustTransitiveReachUnresolved
                .describe()
                .to_string()
        ]
    );
    assert!(over.activation.missing_discriminators.is_empty());
    assert!(over.canonical_gap.is_none());
    let next = over.recommended_next_step.as_deref().unwrap_or("");
    assert!(
        next.contains("did not search") && next.contains("does not establish a missing test"),
        "{next}"
    );
    assert!(
        !next.contains("relay_triples") && !next.contains("Replace broad assertions"),
        "{next}"
    );

    // A concrete witness already in the main index keeps its macro
    // detail even when the dependent closure cannot be searched.
    let local = "pub fn inner(x: i64) -> i64 {\n    3 * x\n}\nmacro_rules! call_local { ($x:expr) => { inner($x) }; }\npub fn local_outer(x: i64) -> i64 { call_local!(x) }\n#[cfg(test)] mod tests { use super::*; #[test] fn inner_is_positive() { assert!(inner(2) > 0); } #[test] fn local_triples() { assert_eq!(local_outer(4), 12); } }\n";
    write(&root.join("a/src/lib.rs"), local)?;
    let (witnessed, _, _) =
        dependent_scope::with_forced_reach_limit(1, || run(DependentScopeMode::NameAdmitted))?;
    assert_eq!(dependent_scope::observed_reach_parses(), 0);
    assert_eq!(witnessed.class, ExposureClass::WeaklyExposed);
    assert_eq!(
        witnessed.static_limit_kind,
        Some(StaticLimitKind::RustMacroReachUnresolved)
    );
    assert!(
        witnessed
            .evidence
            .iter()
            .any(|line| line.contains("local_triples"))
    );
    assert!(
        !witnessed
            .evidence
            .iter()
            .any(|line| line.contains("did not search dependent packages"))
    );
    assert!(
        !witnessed
            .stop_reasons
            .contains(&crate::domain::StopReason::TransitiveReachUnresolved)
    );
    assert!(witnessed.canonical_gap.is_none());

    // A confirmed direct oracle never requests this missing search.
    write(
        &root.join("a/src/lib.rs"),
        &local.replace("assert!(inner(2) > 0)", "assert_eq!(inner(4), 12)"),
    )?;
    let (confirmed, _, _) =
        dependent_scope::with_forced_reach_limit(1, || run(DependentScopeMode::NameAdmitted))?;
    assert_eq!(confirmed.class, ExposureClass::Exposed);
    assert_eq!(confirmed.ripr.reveal.discriminate.state, StageState::Yes);
    assert_eq!(confirmed.static_limit_kind, None);

    // #7089 owns a direct call without a recognized oracle beside a
    // proximity-only oracle. Our mixed gate must leave the concrete
    // main-index assertion witness available at either reach budget.
    write(
        &root.join("a/src/lib.rs"),
        "pub fn inner(x: i64) -> i64 {\n    3 * x\n}\npub fn other(x: i64) -> i64 { x + 1 }\n#[cfg(test)] mod tests { use super::*; macro_rules! assert_rate { ($actual:expr, $expected:expr) => { if $actual != $expected { panic!(\"rate mismatch\"); } }; } #[test] fn rate_triples() { assert_rate!(inner(4), 12); } #[test] fn other_is_positive() { assert!(other(1) > 0); } }\n",
    )?;
    write(
        &root.join("b/src/lib.rs"),
        "pub fn relay(x: i64) -> i64 { scope_a::inner(x) }\n",
    )?;
    let (assertion, _, _) = run(DependentScopeMode::NameAdmitted)?;
    let (assertion_over, _, _) =
        dependent_scope::with_forced_reach_limit(1, || run(DependentScopeMode::NameAdmitted))?;
    for finding in [&assertion, &assertion_over] {
        let direct = finding
            .related_tests
            .iter()
            .find(|test| test.name == "rate_triples")
            .ok_or("the custom assertion must retain its direct test")?;
        assert_eq!(
            direct.relation_reason,
            Some(crate::domain::RelationReason::DirectOwnerCall)
        );
        assert!(direct.oracle.is_none());
        assert!(
            finding
                .related_tests
                .iter()
                .any(|test| test.name == "other_is_positive" && test.oracle.is_some())
        );
        assert_eq!(finding.class, ExposureClass::WeaklyExposed);
        assert_eq!(
            finding.static_limit_kind,
            Some(StaticLimitKind::RustMacroWrappedAssertionUnresolved)
        );
        assert!(
            finding
                .evidence
                .iter()
                .any(|line| line.contains("assert_rate!") && line.contains("rate_triples"))
        );
        assert!(
            !finding
                .evidence
                .iter()
                .any(|line| line.contains("did not search dependent packages"))
        );
        assert!(finding.canonical_gap.is_none());
    }
    assert_eq!(dependent_scope::observed_reach_parses(), 0);
    assert_eq!(
        format!("{:?}", assertion.ripr),
        format!("{:?}", assertion_over.ripr)
    );
    assert_eq!(
        format!("{:?}", assertion.related_tests),
        format!("{:?}", assertion_over.related_tests)
    );
    fs::remove_dir_all(root).map_err(|e| e.to_string())?;
    Ok(())
}

/// #5320: a dependent file that only names the owner (a function
/// pointer, no call) keeps reach undecided in the full index. The
/// name-admitted scope admits it and matches; the core-only control
/// would drop it.
#[test]
fn dependent_scope_admits_a_bare_owner_mention() -> Result<(), String> {
    use dependent_scope::DependentScopeMode;
    let root = temp_root("dependent-scope-mention")?;
    write_dependent_scope_workspace(
        &root,
        "pub fn unrelated() -> u8 {\n    1\n}\n\npub fn pick() -> fn(bool) -> bool {\n    scope_a::quarble_gauge\n}\n",
    )?;

    let (full, _, _) = scoped_findings(&root, DependentScopeMode::Full)?;
    let (named, named_main, _) = scoped_findings(&root, DependentScopeMode::NameAdmitted)?;

    assert_eq!(
        named, full,
        "name-admitted findings must equal the full closure's"
    );
    let main = slash_paths(&named_main.ok_or("the named mode must narrow")?);
    assert!(
        main.contains(&"e/src/lib.rs".to_string()),
        "the mentioning file must be indexed: {main:?}"
    );
    assert!(
        !main.contains(&"e/tests/e_tests.rs".to_string()),
        "its unrelated test must stay out: {main:?}"
    );
    Ok(())
}

/// #5320: each owner's reach closure takes caller facts from every file
/// it reaches, including files an earlier owner's closure admitted. Here
/// `alpha`'s closure admits `c/src/lib.rs` first; `beta`'s witness runs
/// through `hub_beta` in that same file to the test in `d`.
#[test]
fn dependent_scope_reach_closures_are_per_owner() -> Result<(), String> {
    use dependent_scope::DependentScopeMode;
    let root = temp_root("dependent-scope-per-owner")?;
    let manifest = |name: &str, dep: Option<&str>| {
        let mut text = format!(
            "[package]\nname = \"scope_{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n"
        );
        if let Some(dep) = dep {
            text.push_str(&format!(
                "\n[dependencies]\nscope_{dep} = {{ path = \"../{dep}\" }}\n"
            ));
        }
        text
    };
    write(
        &root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"a\", \"b\", \"c\", \"d\", \"e\"]\nresolver = \"2\"\n",
    )?;
    // `e` does not depend on `a`, so the selection is not the whole
    // workspace and narrowing applies.
    write(&root.join("e/Cargo.toml"), &manifest("e", None))?;
    write(&root.join("e/src/lib.rs"), UNRELATED_E_SOURCE)?;
    write(&root.join("a/Cargo.toml"), &manifest("a", None))?;
    write(&root.join("b/Cargo.toml"), &manifest("b", Some("a")))?;
    write(&root.join("c/Cargo.toml"), &manifest("c", Some("b")))?;
    write(&root.join("d/Cargo.toml"), &manifest("d", Some("c")))?;
    let a_source = "pub fn alpha(flag: bool) -> bool {\n    if flag { true } else { false }\n}\n\n\
                        pub fn beta(flag: bool) -> bool {\n    if flag { false } else { true }\n}\n";
    write(&root.join("a/src/lib.rs"), a_source)?;
    write(
        &root.join("b/src/lib.rs"),
        "pub fn relay_alpha(flag: bool) -> bool {\n    scope_a::alpha(flag)\n}\n\n\
             pub fn relay_beta(flag: bool) -> bool {\n    scope_a::beta(flag)\n}\n",
    )?;
    write(
        &root.join("c/src/lib.rs"),
        "pub fn hub(flag: bool) -> bool {\n    scope_b::relay_alpha(flag)\n}\n\n\
             pub fn hub_beta(flag: bool) -> bool {\n    scope_b::relay_beta(flag)\n}\n",
    )?;
    write(
        &root.join("d/tests/hub_tests.rs"),
        "#[test]\nfn hub_beta_holds() {\n    assert!(scope_c::hub_beta(true) || true);\n}\n",
    )?;
    write(
        &root.join("d/src/lib.rs"),
        "pub fn island() -> u8 {\n    2\n}\n",
    )?;
    let diff = diff::parse_unified_diff(&format!(
        "diff --git a/a/src/lib.rs b/a/src/lib.rs\nnew file mode 100644\n--- /dev/null\n\
             +++ b/a/src/lib.rs\n@@ -0,0 +1,7 @@\n{}",
        a_source
            .lines()
            .map(|line| format!("+{line}\n"))
            .collect::<String>()
    ));
    let run = |mode| {
        dependent_scope::with_forced_mode(mode, || {
            RustAdapter
                .analyze_diff(
                    &diff_options(root.clone(), AnalysisMode::Draft),
                    &OraclePolicy::default(),
                    &diff,
                )
                .map(|result| format!("{:?}", result.findings))
        })
    };
    let full = run(DependentScopeMode::Full)?;
    assert!(
        full.contains("hub_beta_holds"),
        "fixture premise: the full index names the beta witness: {full}"
    );
    let named = run(DependentScopeMode::NameAdmitted)?;
    assert_eq!(
        named, full,
        "name-admitted findings must equal the full closure's"
    );
    Ok(())
}

/// #5320: a default trait method's receivers come from every
/// `impl <trait> for` block, and a test binding `let x = T::new()` pins
/// `T` only when exactly one inherent `T::new` exists (see
/// `a_trait_receiver_pins_only_through_its_one_constructor`). `c`
/// declares a second `Meter::new` without spelling the trait or the
/// owner, so only the trait receiver `Meter` admits it.
#[test]
fn dependent_scope_admits_trait_receiver_constructors() -> Result<(), String> {
    use dependent_scope::DependentScopeMode;
    let write_workspace = |root: &Path| -> Result<(), String> {
        let manifest = |name: &str, dep: Option<&str>| {
            let mut text = format!(
                "[package]\nname = \"scope_{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n"
            );
            if let Some(dep) = dep {
                text.push_str(&format!(
                    "\n[dependencies]\nscope_{dep} = {{ path = \"../{dep}\" }}\n"
                ));
            }
            text
        };
        write(
            &root.join("Cargo.toml"),
            "[workspace]\nmembers = [\"a\", \"b\", \"c\", \"e\"]\nresolver = \"2\"\n",
        )?;
        write(&root.join("a/Cargo.toml"), &manifest("a", None))?;
        write(&root.join("b/Cargo.toml"), &manifest("b", Some("a")))?;
        write(&root.join("c/Cargo.toml"), &manifest("c", Some("a")))?;
        write(&root.join("e/Cargo.toml"), &manifest("e", None))?;
        write(&root.join("e/src/lib.rs"), UNRELATED_E_SOURCE)?;
        write(&root.join("a/src/lib.rs"), GAUGE_TRAIT_SOURCE)?;
        write(
            &root.join("b/src/lib.rs"),
            "pub fn island() -> u8 {\n    2\n}\n",
        )?;
        write(
            &root.join("a/tests/meter_tests.rs"),
            "use scope_a::{Gauge, Meter};\n\n#[test]\nfn meter_tallies() {\n    \
                 let meter = Meter::new();\n    assert_eq!(meter.tally(), 1);\n}\n",
        )?;
        write(
            &root.join("c/src/lib.rs"),
            "pub struct Meter;\n\nimpl Meter {\n    pub fn new() -> Self {\n        Meter\n    }\n}\n",
        )
    };
    let diff = diff::parse_unified_diff(&format!(
        "diff --git a/a/src/lib.rs b/a/src/lib.rs\nnew file mode 100644\n--- /dev/null\n\
             +++ b/a/src/lib.rs\n@@ -0,0 +1,{} @@\n{}",
        GAUGE_TRAIT_SOURCE.lines().count(),
        GAUGE_TRAIT_SOURCE
            .lines()
            .map(|line| format!("+{line}\n"))
            .collect::<String>()
    ));
    let run = |root: &Path, mode| {
        dependent_scope::with_forced_mode(mode, || {
            RustAdapter
                .analyze_diff(
                    &diff_options(root.to_path_buf(), AnalysisMode::Draft),
                    &OraclePolicy::default(),
                    &diff,
                )
                .map(|result| {
                    (
                        format!("{:?}", result.findings),
                        dependent_scope::observed_main_files(),
                    )
                })
        })
    };

    let root = temp_root("dependent-scope-trait-receiver")?;
    write_workspace(&root)?;
    let (full, _) = run(&root, DependentScopeMode::Full)?;
    let (named, named_main) = run(&root, DependentScopeMode::NameAdmitted)?;
    assert_eq!(
        named, full,
        "name-admitted findings must equal the full closure's"
    );
    let main = slash_paths(&named_main.ok_or("the named mode must narrow")?);
    assert!(
        main.contains(&"c/src/lib.rs".to_string()),
        "the colliding constructor must be admitted: {main:?}"
    );
    assert!(
        !main.contains(&"b/src/lib.rs".to_string()),
        "a dependent file without the receiver stays withheld: {main:?}"
    );
    Ok(())
}

/// #5320: the reach scan reads a name next to a non-ASCII byte (a
/// typographic-quoted doc mention) as a whole word, which keeps reach
/// undecided in the full index. The admission spelling must agree, or
/// the narrowed run would rule reach out and report `no_static_path`.
#[test]
fn dependent_scope_admits_a_typographic_quoted_mention() -> Result<(), String> {
    use dependent_scope::DependentScopeMode;
    let root = temp_root("dependent-scope-quoted-mention")?;
    write_dependent_scope_workspace(
        &root,
        "/// Wraps “quarble_gauge” for callers.\npub fn unrelated() -> u8 {\n    1\n}\n",
    )?;
    let (full, _, _) = scoped_findings(&root, DependentScopeMode::Full)?;
    let (named, named_main, _) = scoped_findings(&root, DependentScopeMode::NameAdmitted)?;
    assert_eq!(
        named, full,
        "name-admitted findings must equal the full closure's"
    );
    let main = slash_paths(&named_main.ok_or("the named mode must narrow")?);
    assert!(
        main.contains(&"e/src/lib.rs".to_string()),
        "the typographic-quoted mention must be admitted: {main:?}"
    );
    Ok(())
}

/// The narrowing threshold, not the memory guard, decides when Auto
/// narrows and how far reach widening searches, and both values arrive
/// through the real env lookups. A threshold of 2 under a generous
/// guard narrows and names the 2-file threshold; the same threshold
/// under a 1-file guard is clamped and the run is refused.
#[test]
fn auto_narrows_at_the_threshold_and_refuses_at_the_guard() -> Result<(), String> {
    use dependent_scope::DependentScopeMode;
    let root = temp_root("dependent-scope-narrow-threshold")?;
    write_dependent_scope_workspace(&root, UNRELATED_E_SOURCE)?;

    let (findings, main, _) = with_forced_diff_limit_env(
        &[
            (DIFF_INDEX_FILE_LIMIT_ENV, "100"),
            (DIFF_NARROW_INDEX_FILES_ENV, "2"),
        ],
        || scoped_findings(&root, DependentScopeMode::Auto),
    )?;
    let main = slash_paths(&main.ok_or("auto must narrow over the threshold")?);
    assert_eq!(main, ["a/src/lib.rs", "b/src/lib.rs"], "main index");
    assert!(
        findings.contains("over the 2-file narrowing threshold"),
        "reach search must stop at the narrowing threshold: {findings}"
    );

    let (unforced, unforced_main, _) =
        with_forced_diff_limit_env(&[(DIFF_INDEX_FILE_LIMIT_ENV, "100")], || {
            scoped_findings(&root, DependentScopeMode::Auto)
        })?;
    assert!(
        unforced_main.is_none(),
        "control: the default threshold keeps the full selection"
    );
    assert!(!unforced.contains("narrowing threshold"), "{unforced}");

    let refused = with_forced_diff_limit_env(
        &[
            (DIFF_INDEX_FILE_LIMIT_ENV, "1"),
            (DIFF_NARROW_INDEX_FILES_ENV, "2"),
        ],
        || scoped_findings(&root, DependentScopeMode::Auto),
    );
    match refused {
        Err(error) => assert!(error.starts_with("diff_scope_oversized:"), "{error}"),
        Ok(_) => return Err("a 1-file guard must refuse the run".to_string()),
    }
    Ok(())
}

/// A changed package over the memory guard is refused before narrowing
/// builds its core index: narrowing keeps the changed packages whole, so
/// no admission can make them fit.
#[test]
fn auto_refuses_a_core_over_the_guard_before_building_it() -> Result<(), String> {
    use dependent_scope::DependentScopeMode;
    let root = temp_root("dependent-scope-core-over-guard")?;
    write_dependent_scope_workspace(&root, UNRELATED_E_SOURCE)?;
    write(
        &root.join("a/src/extra.rs"),
        "pub fn extra() -> u8 {\n    2\n}\n",
    )?;

    let refused = with_forced_diff_limit_env(&[(DIFF_INDEX_FILE_LIMIT_ENV, "1")], || {
        scoped_findings(&root, DependentScopeMode::Auto)
    });
    match refused {
        Err(error) => assert!(error.starts_with("diff_scope_oversized: 2 "), "{error}"),
        Ok(_) => return Err("a two-file core must not fit a 1-file guard".to_string()),
    }
    assert_eq!(
        dependent_scope::observed_main_files(),
        None,
        "the refusal must come before dependent admission runs"
    );
    Ok(())
}

/// #5320: an owner whose caller closure exceeds the limit names the
/// unsearched reach only when the main index finds no witness itself,
/// and (#5450) the closure stops before parsing past the limit. A
/// test in the changed package that reaches the owner through a helper
/// is a searched result and keeps its named witness; without that test
/// the finding carries the over-limit note.
#[test]
fn dependent_scope_over_limit_keeps_a_main_index_witness() -> Result<(), String> {
    use dependent_scope::DependentScopeMode;
    let over_limit = |root: &Path| {
        dependent_scope::with_forced_reach_limit(1, || {
            scoped_findings(root, DependentScopeMode::NameAdmitted)
        })
        .map(|(findings, _, _)| findings)
    };
    let unsearched = "did not search dependent packages";

    let root = temp_root("dependent-scope-over-limit")?;
    write_dependent_scope_workspace(&root, UNRELATED_E_SOURCE)?;
    let plain = over_limit(&root)?;
    assert!(
        plain.contains(unsearched),
        "fixture premise: the closure is over the forced limit: {plain}"
    );
    // #5450: the closure stops at the first caller level that would pass
    // the limit, before parsing it, so no withheld file is indexed.
    assert_eq!(
        dependent_scope::observed_reach_parses(),
        0,
        "an over-limit closure must not parse its caller levels"
    );
    let searched = dependent_scope::with_forced_reach_limit(100, || {
        scoped_findings(&root, DependentScopeMode::NameAdmitted)
    })?;
    let full_parses = dependent_scope::observed_reach_parses();
    assert!(
        full_parses > 0 && !searched.0.contains(unsearched),
        "control: under a roomy limit the same closure admits and searches files"
    );
    // A limit one file short of the whole closure falls on a later caller
    // level: the levels before it are parsed, the crossing one is not.
    let main_files = searched.1.ok_or("the named mode must narrow")?.len();
    let between = dependent_scope::with_forced_reach_limit(main_files + full_parses - 1, || {
        scoped_findings(&root, DependentScopeMode::NameAdmitted)
    })?;
    let partial = dependent_scope::observed_reach_parses();
    assert!(
        between.0.contains(unsearched) && partial > 0 && partial < full_parses,
        "a later-level crossing parses only the levels before it: {partial} of {full_parses}"
    );

    let witnessed_root = temp_root("dependent-scope-over-limit-witnessed")?;
    write_dependent_scope_workspace(&witnessed_root, UNRELATED_E_SOURCE)?;
    write(
        &witnessed_root.join("a/src/lib.rs"),
        "pub fn quarble_gauge(flag: bool) -> bool {\n    if flag { true } else { false }\n}\n\n\
             pub fn wrap(flag: bool) -> bool {\n    quarble_gauge(flag)\n}\n",
    )?;
    write(
        &witnessed_root.join("a/tests/wrap_tests.rs"),
        "#[test]\nfn wrap_holds() {\n    assert!(scope_a::wrap(true));\n}\n",
    )?;
    let witnessed = over_limit(&witnessed_root)?;
    assert!(
        witnessed.contains("wrap_holds"),
        "the main-index witness must be named: {witnessed}"
    );
    assert!(
        !witnessed.contains(unsearched),
        "a searched witness must not read as unsearched: {witnessed}"
    );
    Ok(())
}

/// #5450: the admission count includes the module parents the widened
/// index loads. `c`'s caller sits in `c/src/hop.rs`, whose parent
/// `c/src/lib.rs` spells no caller name, so only the module context
/// brings it in. A limit equal to the raw closure is one short of the
/// loaded files: the crossing level must stop before it is parsed.
#[test]
fn dependent_scope_over_limit_counts_module_parents() -> Result<(), String> {
    use dependent_scope::DependentScopeMode;
    let root = temp_root("dependent-scope-over-limit-module-parent")?;
    write_dependent_scope_workspace(&root, UNRELATED_E_SOURCE)?;
    write(&root.join("c/src/lib.rs"), "pub mod hop;\n")?;
    write(
        &root.join("c/src/hop.rs"),
        "pub fn forward(flag: bool) -> bool {\n    scope_b::relay(flag)\n}\n",
    )?;
    write(
        &root.join("c/tests/forward_tests.rs"),
        "#[test]\nfn forward_holds() {\n    assert!(scope_c::hop::forward(true));\n}\n",
    )?;
    let unsearched = "did not search dependent packages";

    let searched = dependent_scope::with_forced_reach_limit(100, || {
        scoped_findings(&root, DependentScopeMode::NameAdmitted)
    })?;
    let full_parses = dependent_scope::observed_reach_parses();
    let reach = slash_paths(&searched.2);
    assert!(
        !searched.0.contains(unsearched)
            && reach.contains(&"c/src/hop.rs".to_string())
            && !reach.contains(&"c/src/lib.rs".to_string()),
        "fixture premise: the closure reaches hop.rs but not its parent: {reach:?}"
    );
    let main = slash_paths(&searched.1.ok_or("the named mode must narrow")?);
    assert!(
        full_parses == reach.len() && !main.contains(&"c/src/lib.rs".to_string()),
        "fixture premise: one closure parsed once, the parent outside the main index: \
             {full_parses} parses, {reach:?}, {main:?}"
    );
    let main_files = main.len();
    let raw = dependent_scope::with_forced_reach_limit(main_files + full_parses, || {
        scoped_findings(&root, DependentScopeMode::NameAdmitted)
    })?;
    let partial = dependent_scope::observed_reach_parses();
    assert!(
        raw.0.contains(unsearched) && partial < full_parses,
        "the module parent must count before the crossing level is parsed: \
             {partial} of {full_parses}"
    );
    Ok(())
}

#[test]
fn open_files_already_selected_count_once() {
    use std::collections::BTreeSet;
    let selected = [PathBuf::from("a/src/lib.rs"), PathBuf::from("b/src/lib.rs")];
    let open = [PathBuf::from("b/src/lib.rs"), PathBuf::from("c/src/lib.rs")]
        .into_iter()
        .collect::<BTreeSet<_>>();
    assert_eq!(selection_with_open_files(&selected, &open), 3);
    assert_eq!(selection_with_open_files(&selected, &BTreeSet::new()), 2);
}

/// #5320: the owner-pin macro-binding union spans every indexed file, so
/// a dependent file's foreign glob import makes `vec!` ambiguous
/// for the changed package's tests too. The narrowed scope withholds that
/// file but folds its bindings in, so the equality-assertion decision
/// matches the full closure's. The glob is load-bearing: without it the
/// full closure decides differently.
#[test]
fn dependent_scope_folds_in_withheld_macro_bindings() -> Result<(), String> {
    use dependent_scope::DependentScopeMode;
    // `vec!` is a name a glob can bind; a glob cannot rebind the bare
    // `assert_eq!` (#16060).
    let gauge_test = "#[test]\nfn gauge_pins_both_arms() {\n    \
                          let _ = vec![0u8];\n    \
                          assert_eq!(scope_a::quarble_gauge(true), true);\n    \
                          assert_eq!(scope_a::quarble_gauge(false), false);\n}\n";
    // A re-exported glob is workspace-wide; a private one at a crate
    // root reaches only that crate (#5352), checked below.
    let glob_e = "pub use proptest::prelude::*;\n\npub fn unrelated() -> u8 {\n    1\n}\n";

    let root = temp_root("dependent-scope-macro-bindings")?;
    write_dependent_scope_workspace(&root, glob_e)?;
    write(&root.join("a/tests/gauge_tests.rs"), gauge_test)?;
    let (full, _, _) = scoped_findings(&root, DependentScopeMode::Full)?;
    let (named, named_main, _) = scoped_findings(&root, DependentScopeMode::NameAdmitted)?;
    assert_eq!(
        named, full,
        "name-admitted findings must equal the full closure's"
    );
    let main = slash_paths(&named_main.ok_or("the named mode must narrow")?);
    assert!(
        !main.contains(&"e/src/lib.rs".to_string()),
        "the glob file must stay withheld: {main:?}"
    );

    let plain_root = temp_root("dependent-scope-macro-bindings-plain")?;
    write_dependent_scope_workspace(&plain_root, UNRELATED_E_SOURCE)?;
    write(&plain_root.join("a/tests/gauge_tests.rs"), gauge_test)?;
    let (plain_full, _, _) = scoped_findings(&plain_root, DependentScopeMode::Full)?;
    // `scoped_findings` Debug-renders paths, so on Windows the text holds
    // the root with escaped (`\\`) separators that the raw `display()`
    // spelling never matches; normalize both spellings (#6983).
    let rooted = |text: &str, root: &Path| {
        let raw = root.display().to_string();
        let escaped = raw.replace('\\', "\\\\");
        text.replace(&escaped, "<root>").replace(&raw, "<root>")
    };
    assert_ne!(
        rooted(&plain_full, &plain_root),
        rooted(&full, &root),
        "the withheld glob must change the full closure's decision"
    );

    // #16060: a withheld foreign glob binds every name but the core
    // prelude macros, so the fold continues past it and a later withheld
    // import of `assert_eq` still reaches a plain `assert_eq!` test.
    let plain_test = gauge_test.replace("let _ = vec![0u8];\n    ", "");
    assert!(!plain_test.contains("vec!"), "{plain_test}");
    let later_root = temp_root("dependent-scope-macro-bindings-later")?;
    write_dependent_scope_workspace(
        &later_root,
        "pub use proptest::prelude::*;\nmod z;\n\npub fn unrelated() -> u8 {\n    1\n}\n",
    )?;
    write(
        &later_root.join("e/src/z.rs"),
        "pub use other::assert_eq;\n",
    )?;
    write(&later_root.join("a/tests/gauge_tests.rs"), &plain_test)?;
    let (later_full, _, _) = scoped_findings(&later_root, DependentScopeMode::Full)?;
    let (later_named, later_main, _) =
        scoped_findings(&later_root, DependentScopeMode::NameAdmitted)?;
    let later_main = slash_paths(&later_main.ok_or("the named mode must narrow")?);
    assert!(
        !later_main.contains(&"e/src/lib.rs".to_string())
            && !later_main.contains(&"e/src/z.rs".to_string()),
        "both e files must stay withheld: {later_main:?}"
    );
    assert_eq!(
        later_named, later_full,
        "a later withheld binding must count past the glob"
    );
    // Without the later import the glob alone leaves the plain
    // assertion credited, so the import is what decides.
    let glob_root = temp_root("dependent-scope-macro-bindings-glob-only")?;
    write_dependent_scope_workspace(&glob_root, glob_e)?;
    write(&glob_root.join("a/tests/gauge_tests.rs"), &plain_test)?;
    let (glob_full, _, _) = scoped_findings(&glob_root, DependentScopeMode::Full)?;
    let (glob_named, _, _) = scoped_findings(&glob_root, DependentScopeMode::NameAdmitted)?;
    assert_eq!(glob_named, glob_full);
    assert_ne!(
        rooted(&glob_full, &glob_root),
        rooted(&later_full, &later_root),
        "the later import must change the decision"
    );

    let private_root = temp_root("dependent-scope-macro-bindings-private")?;
    write_dependent_scope_workspace(
        &private_root,
        "use proptest::prelude::*;\n\npub fn unrelated() -> u8 {\n    1\n}\n",
    )?;
    write(&private_root.join("a/tests/gauge_tests.rs"), gauge_test)?;
    let (private_full, _, _) = scoped_findings(&private_root, DependentScopeMode::Full)?;
    let (private_named, private_main, _) =
        scoped_findings(&private_root, DependentScopeMode::NameAdmitted)?;
    let private_main = slash_paths(&private_main.ok_or("the named mode must narrow")?);
    assert!(
        !private_main.contains(&"e/src/lib.rs".to_string()),
        "the private glob's crate root must stay withheld: {private_main:?}"
    );
    assert_eq!(
        private_named, private_full,
        "a withheld crate root's private glob must be routed like the full closure's"
    );
    assert_eq!(
        rooted(&private_full, &private_root),
        rooted(&plain_full, &plain_root),
        "a private glob in another crate's root must not refuse this crate's tests"
    );

    // #6909: a `cfg_attr` path has no static target, so the full index
    // stops routing crate-local sites; the named mode must admit the
    // file rather than route its private glob from the withheld side.
    let path_root = temp_root("dependent-scope-macro-bindings-cfg-attr-path")?;
    write_dependent_scope_workspace(
        &path_root,
        "use proptest::prelude::*;\n\n#[cfg_attr(unix, path = \"unix.rs\")]\nmod platform;\n\n\
             pub fn unrelated() -> u8 {\n    1\n}\n",
    )?;
    write(&path_root.join("a/tests/gauge_tests.rs"), gauge_test)?;
    let (path_full, _, _) = scoped_findings(&path_root, DependentScopeMode::Full)?;
    let (path_named, path_main, _) = scoped_findings(&path_root, DependentScopeMode::NameAdmitted)?;
    let path_main = slash_paths(&path_main.ok_or("the named mode must narrow")?);
    assert!(
        path_main.contains(&"e/src/lib.rs".to_string()),
        "a `cfg_attr` path must admit its file: {path_main:?}"
    );
    assert_ne!(
        rooted(&path_full, &path_root),
        rooted(&plain_full, &plain_root),
        "fixture premise: the unresolvable path keeps the private glob workspace-wide"
    );
    assert_eq!(
        path_named, path_full,
        "a crate root with a `cfg_attr` path must be decided like the full closure"
    );
    Ok(())
}

/// #6919: withheld signals that disable crate-root routing in the full index
/// must not leave named mode routing a withheld crate root by path alone.
#[test]
fn dependent_scope_named_routing_matches_full_for_withheld_gaps() -> Result<(), String> {
    use dependent_scope::DependentScopeMode;
    let gauge_test = "#[test]\nfn gauge_pins_both_arms() {\n    \
                          assert_eq!(scope_a::quarble_gauge(true), true);\n    \
                          assert_eq!(scope_a::quarble_gauge(false), false);\n}\n";
    let private_glob = "use proptest::prelude::*;\n\npub fn unrelated() -> u8 {\n    1\n}\n";

    let assert_named_equals_full = |e_source: &str, extra: &[(&str, &str)]| -> Result<(), String> {
        let root = temp_root("dependent-scope-6919")?;
        write_dependent_scope_workspace(&root, e_source)?;
        for (path, source) in extra {
            write(&root.join(path), source)?;
        }
        write(&root.join("a/tests/gauge_tests.rs"), gauge_test)?;
        let (full, _, _) = scoped_findings(&root, DependentScopeMode::Full)?;
        let (named, _, _) = scoped_findings(&root, DependentScopeMode::NameAdmitted)?;
        assert_eq!(
            named, full,
            "name-admitted findings must equal the full closure's for {e_source:?}"
        );
        Ok(())
    };

    assert_named_equals_full(private_glob, &[("e/src/broken.rs", "fn broken( {")])?;
    assert_named_equals_full(
        &format!("{private_glob}\n#[/*c*/ cfg_attr(unix, path = \"unix.rs\")]\nmod platform;\n"),
        &[],
    )?;
    assert_named_equals_full(
        &format!("{private_glob}\n#[\u{00a0}path = \"unix.rs\"]\nmod platform;\n"),
        &[],
    )?;
    Ok(())
}

/// #5320: a changed root-package file has no package prefix, so the
/// related-test package guard does not apply and any indexed test may
/// relate by name. The full selection stays.
#[test]
fn dependent_scope_keeps_full_selection_for_a_root_package_owner() -> Result<(), String> {
    use dependent_scope::DependentScopeMode;
    let root = temp_root("dependent-scope-root-package")?;
    write(
        &root.join("Cargo.toml"),
        "[package]\nname = \"scope_root\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
             [workspace]\nmembers = [\"b\", \"d\"]\n",
    )?;
    write(
        &root.join("b/Cargo.toml"),
        "[package]\nname = \"scope_b\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
             [dependencies]\nscope_root = { path = \"..\" }\n",
    )?;
    write(
        &root.join("d/Cargo.toml"),
        "[package]\nname = \"scope_d\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    write(
        &root.join("src/lib.rs"),
        "pub fn quarble_gauge(flag: bool) -> bool {\n    if flag { true } else { false }\n}\n",
    )?;
    write(
        &root.join("b/tests/quarble_gauge_tests.rs"),
        "#[test]\nfn quarble_gauge_holds() {\n    assert!(scope_root::quarble_gauge(true));\n}\n",
    )?;
    write(
        &root.join("d/src/lib.rs"),
        "pub fn island() -> u8 {\n    2\n}\n",
    )?;
    let diff = diff::parse_unified_diff(
        "diff --git a/src/lib.rs b/src/lib.rs\n\
             new file mode 100644\n\
             --- /dev/null\n\
             +++ b/src/lib.rs\n\
             @@ -0,0 +1,4 @@\n\
             +pub fn quarble_gauge(flag: bool) -> bool {\n\
             +    if flag { true } else { false }\n\
             +}\n",
    );

    dependent_scope::with_forced_mode(DependentScopeMode::NameAdmitted, || {
        RustAdapter.analyze_diff(
            &diff_options(root.clone(), AnalysisMode::Draft),
            &OraclePolicy::default(),
            &diff,
        )
    })?;
    assert_eq!(
        dependent_scope::observed_main_files(),
        None,
        "a root-package owner must keep the full selection"
    );
    Ok(())
}

#[test]
fn diff_analysis_skips_direct_cfg_helpers_and_keeps_production_controls() -> Result<(), String> {
    let root = temp_root("direct-cfg-helper-role")?;
    let source = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/source-role-corpus/cases/direct_cfg_helpers/src/lib.rs"
    ));
    write(
        &root.join("Cargo.toml"),
        "[package]\nname='direct-cfg-role'\nversion='0.1.0'\nedition='2021'\n",
    )?;
    write(&root.join("src/lib.rs"), source)?;
    let added = source
        .lines()
        .map(|line| format!("+{line}\n"))
        .collect::<String>();
    let patch = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\nnew file mode 100644\n--- /dev/null\n+++ b/src/lib.rs\n@@ -0,0 +1,{} @@\n{added}",
        source.lines().count()
    );
    let changed = diff::parse_unified_diff(&patch);
    let result = RustAdapter.analyze_diff(
        &diff_options(root, AnalysisMode::Draft),
        &OraclePolicy::default(),
        &changed,
    )?;
    for name in [
        "production_lease",
        "alternative_control",
        "nontest_control",
        "lookalike_control",
    ] {
        assert!(
            result.findings.iter().any(|finding| finding
                .probe
                .owner
                .as_ref()
                .is_some_and(|owner| owner.0.ends_with(&format!("::{name}")))),
            "production control missing: {name}"
        );
    }
    for name in ["standalone_helper", "conjunct_helper", "inline_helper"] {
        assert!(
            result.findings.iter().all(|finding| finding
                .probe
                .owner
                .as_ref()
                .is_none_or(|owner| !owner.0.ends_with(&format!("::{name}")))),
            "test-only helper leaked into production findings: {name}"
        );
    }
    Ok(())
}

#[test]
fn diff_analysis_skips_inline_cfg_test_helpers_but_keeps_production_controls() -> Result<(), String>
{
    let root = temp_root("inline-cfg-test-second-role")?;
    write(
        &root.join("Cargo.toml"),
        "[package]\nname='inline-cfg-test-role'\nversion='0.1.0'\nedition='2024'\n",
    )?;
    write(
        &root.join("src/lib.rs"),
        "pub fn production_control(value: i32) -> Result<i32, String> {\n    if value < 0 { return Err(\"negative\".to_string()); }\n    Ok(value)\n}\n\n#[cfg(all(feature = \"slow\", test))]\nmod tests {\n    fn helper_returns_result(value: i32) -> Result<(), String> {\n        if value < 0 { return Err(\"negative\".to_string()); }\n        Ok(())\n    }\n\n    #[test]\n    fn equivalent_assertion() {\n        if helper_returns_result(1).is_err() { return; }\n    }\n}\npub mod test_helper;\n",
    )?;
    write(
        &root.join("src/test_helper.rs"),
        "pub fn production_helper(value: i32) -> i32 {\n    if value < 0 { 0 } else { value }\n}\n",
    )?;
    let changed_files = diff::parse_unified_diff(
        "diff --git a/src/lib.rs b/src/lib.rs\nnew file mode 100644\n--- /dev/null\n+++ b/src/lib.rs\n@@ -0,0 +1,18 @@\n+pub fn production_control(value: i32) -> Result<i32, String> {\n+    if value < 0 { return Err(\"negative\".to_string()); }\n+    Ok(value)\n+}\n+\n+#[cfg(all(feature = \"slow\", test))]\n+mod tests {\n+    fn helper_returns_result(value: i32) -> Result<(), String> {\n+        if value < 0 { return Err(\"negative\".to_string()); }\n+        Ok(())\n+    }\n+\n+    #[test]\n+    fn equivalent_assertion() {\n+        if helper_returns_result(1).is_err() { return; }\n+    }\n+}\n\n diff --git a/src/test_helper.rs b/src/test_helper.rs\nnew file mode 100644\n--- /dev/null\n+++ b/src/test_helper.rs\n@@ -0,0 +1,3 @@\n+pub fn production_helper(value: i32) -> i32 {\n+    if value < 0 { 0 } else { value }\n+}\n",
    );

    let result = RustAdapter.analyze_diff(
        &AnalysisOptions {
            root,
            base: None,
            diff_file: None,
            mode: AnalysisMode::Ready,
            resolved_subject_identity: None,
            open_rust_index_paths: Default::default(),
            include_unchanged_tests: true,
            resolve_tsconfig_paths: false,
            perl_facts_path: None,
            perl_producer_failure: None,
            git_timeout: None,
            git_candidate: None,
            production_like_targets: Default::default(),
            test_harnesses: Vec::new(),

            scip_index_path: None,
            scip_manifest_path: None,
        },
        &OraclePolicy::default(),
        &changed_files,
    )?;

    assert!(
        result.findings.iter().any(|finding| {
            finding
                .probe
                .owner
                .as_ref()
                .is_some_and(|owner| owner.0.contains("production_control"))
        }),
        "production control must remain a finding: {:?}",
        result.findings
    );
    assert!(
        result.findings.iter().any(|finding| {
            finding
                .probe
                .owner
                .as_ref()
                .is_some_and(|owner| owner.0.contains("production_helper"))
        }),
        "src/test_helper.rs must remain production by semantic role: {:?}",
        result.findings
    );
    assert!(
        result.findings.iter().all(|finding| {
            !finding
                .probe
                .owner
                .as_ref()
                .is_some_and(|owner| owner.0.contains("tests::helper_returns_result"))
        }),
        "test-second cfg(all(...)) helper must not become a production finding: {:?}",
        result.findings
    );
    Ok(())
}

// RIPR-SPEC-0153 / #3695: exercise the composer and the production diff
// adapter together, with an eligible field in every input diff.
#[test]
fn diff_analysis_ownerless_fields_follow_resolved_context() -> Result<(), String> {
    for (name, declarations, child_path, test_only, extra_source) in [
        (
            "module",
            "#[cfg(test)] mod support;\n",
            "src/support.rs",
            true,
            None,
        ),
        (
            "literal-path",
            "#[cfg(test)] #[path = \"support/shared.rs\"] mod support;\n",
            "src/support/shared.rs",
            true,
            None,
        ),
        (
            "transitive",
            "#[cfg(test)] mod outer;\n",
            "src/outer/support.rs",
            true,
            Some(("src/outer.rs", "mod support;\n")),
        ),
        (
            "production",
            "mod support;\n",
            "src/support.rs",
            false,
            None,
        ),
        (
            "mixed",
            "#[cfg(test)] mod support;\ninclude!(\"support.rs\");\n",
            "src/support.rs",
            false,
            None,
        ),
        ("missing-parent", "", "src/support.rs", false, None),
        (
            "lexical-fallback",
            "#[cfg(test)] mod support;\n",
            "src/support.rs",
            false,
            None,
        ),
        (
            "unresolved-ancestor",
            "mod outer;\n#[path = \"outer.rs\"] mod other;\n",
            "src/outer/support.rs",
            false,
            Some(("src/outer.rs", "#[cfg(test)] mod support;\n")),
        ),
    ] {
        let root = temp_root(&format!("ownerless-fields-{name}"))?;
        write(
            &root.join("Cargo.toml"),
            "[package]\nname='ownerless-fields'\nversion='0.1.0'\nedition='2024'\n",
        )?;
        write(
            &root.join("src/lib.rs"),
            &format!("{declarations}mod production;\n"),
        )?;
        if let Some((path, source)) = extra_source {
            write(&root.join(path), source)?;
        }
        let mut diff_text = String::new();
        for path in [child_path, "src/production.rs"] {
            let source = if name == "lexical-fallback" && path == child_path {
                "struct Counter {\n    allowed: usize,\n}\nfn incomplete(\n"
            } else {
                "struct Counter {\n    allowed: usize,\n}\n"
            };
            if name == "lexical-fallback"
                && path == child_path
                && crate::analysis::rust_index::RustSyntaxAdapter::summarize_file(
                    &crate::analysis::rust_index::RaRustSyntaxAdapter,
                    &root.join(path),
                    source,
                )
                .is_ok()
            {
                return Err("fallback fixture unexpectedly parsed".to_string());
            }
            write(&root.join(path), source)?;
            diff_text.push_str(&format!(
                "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1,2 +1,3 @@\n struct Counter {{\n+    allowed: usize,\n }}\n"
            ));
        }
        let changed_files = diff::parse_unified_diff(&diff_text);
        if changed_files.len() != 2 || changed_files.iter().any(|file| file.added_lines.len() != 1)
        {
            return Err(format!("{name}: expected two changed field inputs"));
        }
        let result = RustAdapter.analyze_diff(
            &AnalysisOptions {
                root: root.clone(),
                base: None,
                diff_file: None,
                mode: AnalysisMode::Ready,
                resolved_subject_identity: None,
                open_rust_index_paths: Default::default(),
                include_unchanged_tests: true,
                resolve_tsconfig_paths: false,
                perl_facts_path: None,
                perl_producer_failure: None,
                git_timeout: None,
                git_candidate: None,
                production_like_targets: Default::default(),
                test_harnesses: Vec::new(),

                scip_index_path: None,
                scip_manifest_path: None,
            },
            &OraclePolicy::default(),
            &changed_files,
        )?;
        // Source-role eligibility and syntax family are independent.
        // Valid declarations stay visible as unknown; malformed source
        // must retain the existing lexical field-construction fallback.
        let child_family = if name == "lexical-fallback" {
            ProbeFamily::FieldConstruction
        } else {
            ProbeFamily::StaticUnknown
        };
        for (path, expected_count, expected_family) in [
            ("src/production.rs", 1, ProbeFamily::StaticUnknown),
            // #4435: with no declaring module, rustc never compiles the
            // child, so it seeds nothing at all.
            (
                child_path,
                usize::from(!test_only && name != "missing-parent"),
                child_family,
            ),
        ] {
            let expected_path = root.join(path);
            let findings = result
                .findings
                .iter()
                .filter(|finding| finding.probe.location.file == expected_path)
                .collect::<Vec<_>>();
            if findings.len() != expected_count {
                return Err(format!(
                    "{name}: expected {expected_count} findings for {path}: {findings:?}"
                ));
            }
            for finding in findings {
                if finding.probe.family != expected_family
                    || finding.probe.location.line != 2
                    || finding.probe.expression != "allowed: usize,"
                {
                    return Err(format!(
                        "{name}: wrong retained field identity for {path}: {finding:?}"
                    ));
                }
                if expected_family == ProbeFamily::StaticUnknown
                    && finding.class != ExposureClass::StaticUnknown
                {
                    return Err(format!(
                        "{name}: declaration received exposure credit: {finding:?}"
                    ));
                }
            }
        }
    }
    Ok(())
}

// Shared end-to-end shape for the #3271/#3294 binding-value family:
// a small crate whose changed `let` initializer feeds an equality
// predicate in the same function, with exact-value tests touching
// the boundary from both sides.
fn binding_value_crate(
    name: &str,
    changed_line_number: usize,
    old_line: &str,
    changed_line: &str,
    predicate_line: &str,
) -> Result<
    (
        std::path::PathBuf,
        super::super::adapter::LanguageDiffResult,
    ),
    String,
> {
    let root = temp_root(name)?;
    write(
        &root.join("Cargo.toml"),
        "[package]\nname='value-propagation'\nversion='0.1.0'\nedition='2024'\n",
    )?;
    let start_line = if changed_line_number == 2 {
        changed_line
    } else {
        "    let start = delim.chars().next().map_or(0, |ch| ch.len_utf8());"
    };
    let end_line = if changed_line_number == 3 {
        changed_line
    } else {
        "    let end = input.rfind(delim).map_or(0, |idx| idx);"
    };
    let source = format!(
        "pub fn split(input: &str, delim: &str) -> usize {{\n{start_line}\n{end_line}\n{predicate_line}\n    0\n}}\n"
    );
    write(&root.join("src/lib.rs"), &source)?;
    write(
        &root.join("tests/split.rs"),
        "#[test]\nfn empty_delimiter_splits_at_start() {\n    assert_eq!(split(\"abc\", \"\"), 1);\n}\n#[test]\nfn nonempty_delimiter_splits() {\n    assert_eq!(split(\"abc\", \"b\"), 0);\n}\n",
    )?;
    let diff_text = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{changed_line_number},1 +{changed_line_number},1 @@\n-{old_line}\n+{changed_line}\n"
    );
    let changed_files = diff::parse_unified_diff(&diff_text);
    let result = RustAdapter.analyze_diff(
        &AnalysisOptions {
            root: root.clone(),
            base: None,
            diff_file: None,
            mode: AnalysisMode::Ready,
            resolved_subject_identity: None,
            open_rust_index_paths: Default::default(),
            include_unchanged_tests: true,
            resolve_tsconfig_paths: false,
            perl_facts_path: None,
            perl_producer_failure: None,
            git_timeout: None,
            git_candidate: None,
            production_like_targets: Default::default(),
            test_harnesses: Vec::new(),

            scip_index_path: None,
            scip_manifest_path: None,
        },
        &OraclePolicy::default(),
        &changed_files,
    )?;
    Ok((root, result))
}

// #3294: a changed binding that reaches its same-function equality
// predicate directly retargets the probe to the predicate. The
// finding is predicate-shaped and the generic changed-syntax limitation
// is gone. These bare integration-test calls have no admitted import,
// so operand provenance and its earliest-operation disclosure stay unknown.
#[test]
fn diff_analysis_retargets_changed_binding_to_predicate_use() -> Result<(), String> {
    let (root, result) = binding_value_crate(
        "rfind-binding-predicate",
        3,
        "    let end = input.rfind(delim).map_or(0, |idx| idx);",
        "    let end = input.rfind(delim).map_or(1, |idx| idx);",
        "    if end == start { return 1; }",
    )?;
    let finding = result
        .findings
        .iter()
        .find(|finding| {
            finding.probe.family == ProbeFamily::Predicate
                && finding.probe.expression.contains("end == start")
        })
        .ok_or_else(|| format!("missing retargeted finding: {:?}", result.findings))?;
    assert_eq!(finding.probe.location.line, 4, "probe sits on the use");
    assert_ne!(finding.class, ExposureClass::StaticUnknown);
    assert!(finding.static_limit_kind.is_none());
    assert!(
        finding
            .evidence
            .iter()
            .any(|line| line
                .contains("binding_predicate_relation: changed binding `end` initializer")),
        "relation evidence missing: {:?}",
        finding.evidence
    );
    assert_eq!(
        finding.ripr.infect.state,
        crate::domain::StageState::Unknown
    );
    assert!(
        finding.evidence.iter().any(|line| line.contains(
            "binding_predicate_value_unresolved: operand value of `end` unresolved at earliest initializer operation `.rfind(`"
        )),
        "earliest operation evidence missing: {:?}",
        finding.evidence
    );
    assert!(
        !result.findings.iter().any(|finding| finding
            .evidence
            .iter()
            .any(|line| line.contains("not mapped to a high-confidence probe family"))),
        "the generic changed-syntax limitation must be absent: {:?}",
        result.findings
    );
    fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
    Ok(())
}

// #3294: the same retarget for the `len_utf8` operand binding.
#[test]
fn diff_analysis_retargets_len_utf8_binding_to_predicate_use() -> Result<(), String> {
    let (root, result) = binding_value_crate(
        "len-utf8-binding-predicate",
        2,
        "    let start = delim.chars().next().map_or(0, |ch| ch.len_utf8());",
        "    let start = delim.chars().next().map_or(1, |ch| ch.len_utf8());",
        "    if end == start { return 1; }",
    )?;
    let finding = result
        .findings
        .iter()
        .find(|finding| {
            finding.probe.family == ProbeFamily::Predicate
                && finding.probe.expression.contains("end == start")
        })
        .ok_or_else(|| format!("missing retargeted finding: {:?}", result.findings))?;
    assert_eq!(
        finding.ripr.infect.state,
        crate::domain::StageState::Unknown
    );
    assert!(
        finding
            .evidence
            .iter()
            .any(|line| line.starts_with("binding_predicate_relation:"))
    );
    assert!(
        finding.evidence.iter().any(|line| line.contains(
            "binding_predicate_value_unresolved: operand value of `start` unresolved at earliest initializer operation `.chars(`"
        )),
        "earliest operation evidence missing: {:?}",
        finding.evidence
    );
    fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
    Ok(())
}

// #3294: an initializer ripr cannot evaluate at all (`input.len()`)
// still retargets — the predicate is named, the operand value stays
// unresolved at the earliest call.
#[test]
fn diff_analysis_retargets_unbounded_initializer_naming_earliest_call() -> Result<(), String> {
    let (root, result) = binding_value_crate(
        "unbounded-binding-predicate",
        3,
        "    let end = input.rfind(delim).map_or(0, |idx| idx);",
        "    let end = input.len();",
        "    if end == start { return 1; }",
    )?;
    let finding = result
        .findings
        .iter()
        .find(|finding| {
            finding.probe.family == ProbeFamily::Predicate
                && finding.probe.expression.contains("end == start")
        })
        .ok_or_else(|| format!("missing retargeted finding: {:?}", result.findings))?;
    assert!(
        finding.evidence.iter().any(|line| line.contains(
            "binding_predicate_value_unresolved: operand value of `end` unresolved at earliest initializer operation `input.len(`"
        )),
        "earliest call evidence missing: {:?}",
        finding.evidence
    );
    fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
    Ok(())
}

// #3295: the exact test inputs evaluate the changed and sibling
// bindings, so the equality boundary is observed (infection yes at
// the changed boundary) instead of `observed end values: unknown`.
#[test]
fn diff_analysis_evaluates_exact_boundary_from_test_inputs() -> Result<(), String> {
    let root = temp_root("exact-boundary-evaluation")?;
    write(
        &root.join("Cargo.toml"),
        "[package]
name='value-propagation'
version='0.1.0'
edition='2024'
",
    )?;
    write(
        &root.join("src/lib.rs"),
        "pub fn split_after(input: &str, delim: char) -> &str {
    let end = input.rfind(delim).map_or(1, |idx| idx);
    let start = delim.len_utf8();
    if end == start {
        &input[..end]
    } else {
        input
    }
}
",
    )?;
    write(
        &root.join("tests/split.rs"),
        "use value_propagation::split_after;
#[test]
fn absent_delimiter_boundary_returns_head() {
    assert_eq!(split_after(\"ab\", 'x'), \"a\");
}
",
    )?;
    let diff_text = "diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -2,1 +2,1 @@
-    let end = input.rfind(delim).map_or(0, |idx| idx);
+    let end = input.rfind(delim).map_or(1, |idx| idx);
";
    let changed_files = diff::parse_unified_diff(diff_text);
    let result = RustAdapter.analyze_diff(
        &AnalysisOptions {
            root: root.clone(),
            base: None,
            diff_file: None,
            mode: AnalysisMode::Ready,
            resolved_subject_identity: None,
            open_rust_index_paths: Default::default(),
            include_unchanged_tests: true,
            resolve_tsconfig_paths: false,
            perl_facts_path: None,
            perl_producer_failure: None,
            git_timeout: None,
            git_candidate: None,
            production_like_targets: Default::default(),
            test_harnesses: Vec::new(),
            scip_index_path: None,
            scip_manifest_path: None,
        },
        &OraclePolicy::default(),
        &changed_files,
    )?;
    let finding = result
        .findings
        .iter()
        .find(|finding| {
            finding.probe.family == ProbeFamily::Predicate
                && finding.probe.expression.contains("end == start")
        })
        .ok_or_else(|| format!("missing retargeted finding: {:?}", result.findings))?;
    assert_eq!(
        finding.ripr.infect.state,
        StageState::Yes,
        "the exact inputs end=1, start=1 observe the boundary: {finding:?}"
    );
    assert!(
        finding
            .activation
            .observed_values
            .iter()
            .any(|fact| fact.value == "end == start"),
        "the boundary equality must be an observed value: {:?}",
        finding.activation.observed_values
    );
    assert!(
        finding
            .activation
            .missing_discriminators
            .iter()
            .all(|fact| fact.value != "end == start"),
        "the boundary discriminator is no longer missing: {:?}",
        finding.activation.missing_discriminators
    );
    fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
    Ok(())
}

// #3271 stays the fallback for shapes #3294 cannot relate: a
// predicate use behind a macro invocation is blocked by the
// relation, so the generic static-unknown finding keeps the
// value-propagation limitation.
#[test]
fn diff_analysis_keeps_value_propagation_limitation_for_macro_guarded_use() -> Result<(), String> {
    let (root, result) = binding_value_crate(
        "macro-guarded-value-limit",
        3,
        "    let end = input.rfind(delim).map_or(0, |idx| idx);",
        "    let end = input.rfind(delim).map_or(1, |idx| idx);",
        "    ensure!(end == start);",
    )?;
    let finding = result
        .findings
        .iter()
        .find(|finding| finding.probe.expression.contains("let end"))
        .ok_or_else(|| format!("missing changed binding finding: {:?}", result.findings))?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    assert_eq!(
        finding
            .static_limit_kind
            .as_ref()
            .map(StaticLimitKind::as_str),
        Some("rust_value_propagation_unresolved")
    );
    assert!(
        finding
            .evidence
            .iter()
            .any(|line| line.contains("analysis/rust-value-propagation"))
    );
    fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
    Ok(())
}

#[test]
fn diff_index_file_limit_defaults_when_unset() {
    // Independent decision pin: the memory guard is 10,000 files and the
    // time-bounding narrowing threshold stays at the measured 1200. A
    // revert that folds them back together must fail here.
    assert_eq!(DIFF_INDEX_FILE_LIMIT, 10_000);
    assert_eq!(DIFF_NARROW_INDEX_FILES, 1200);
    assert_eq!(
        diff_index_file_limit_from_env(Err(VarError::NotPresent)),
        Ok(DIFF_INDEX_FILE_LIMIT)
    );
    assert_eq!(
        diff_narrow_index_files_from_env(Err(VarError::NotPresent), DIFF_INDEX_FILE_LIMIT),
        Ok(DIFF_NARROW_INDEX_FILES)
    );
}

#[test]
fn diff_narrow_index_files_never_exceeds_the_hard_limit() {
    // A lowered hard limit keeps narrowing at or below it, as before
    // the split; a raised threshold is honoured up to the hard limit.
    assert_eq!(
        diff_narrow_index_files_from_env(Err(VarError::NotPresent), 40),
        Ok(40)
    );
    assert_eq!(
        diff_narrow_index_files_from_env(Ok("3000".to_string()), 2000),
        Ok(2000)
    );
    assert_eq!(
        diff_narrow_index_files_from_env(Ok(" 300 ".to_string()), 2000),
        Ok(300)
    );
    for bad in ["0", "lots"] {
        let result = diff_narrow_index_files_from_env(Ok(bad.to_string()), 2000);
        assert!(
            matches!(&result, Err(err) if err.contains(DIFF_NARROW_INDEX_FILES_ENV)
                && err.contains("positive integer")),
            "{bad:?} must be rejected by name, got {result:?}"
        );
    }
}

#[test]
fn diff_index_file_limit_parses_positive_override() {
    assert_eq!(
        diff_index_file_limit_from_env(Ok("  50 ".to_string())),
        Ok(50)
    );
}

fn rejection_message(value: &str) -> String {
    match diff_index_file_limit_from_env(Ok(value.to_string())) {
        Ok(parsed) => format!("expected rejection of {value:?}, got Ok({parsed})"),
        Err(message) => message,
    }
}

#[test]
fn diff_index_file_limit_rejects_zero() {
    let message = rejection_message("0");
    assert!(message.contains("positive integer"), "got: {message}");
}

#[test]
fn diff_index_file_limit_rejects_non_numeric() {
    let message = rejection_message("lots");
    assert!(message.contains("positive integer"), "got: {message}");
}

#[test]
fn diff_index_file_limit_rejects_non_unicode() {
    let result = diff_index_file_limit_from_env(Err(VarError::NotUnicode("x".into())));
    assert!(
        matches!(&result, Err(err) if err.contains("valid UTF-8")),
        "non-unicode must error with a UTF-8 message, got {result:?}"
    );
}

#[test]
fn diff_changed_rust_line_limit_defaults_when_unset() -> Result<(), String> {
    let parsed = diff_changed_rust_line_limit_from_env(Err(VarError::NotPresent))?;
    if parsed != DIFF_CHANGED_RUST_LINE_LIMIT {
        return Err(format!(
            "expected default {DIFF_CHANGED_RUST_LINE_LIMIT}, got {parsed}"
        ));
    }
    Ok(())
}

#[test]
fn diff_changed_rust_line_limit_parses_positive_override() -> Result<(), String> {
    let parsed = diff_changed_rust_line_limit_from_env(Ok("  1500 ".to_string()))?;
    if parsed != 1500 {
        return Err(format!("expected parsed limit 1500, got {parsed}"));
    }
    Ok(())
}

#[test]
fn changed_rust_line_count_ignores_non_rust_paths() -> Result<(), String> {
    let files = vec![
        changed_file("src/lib.rs", 2, 1),
        changed_file("tests/example.test.ts", 30, 30),
    ];

    let count = changed_rust_line_count(&files);
    if count != 3 {
        return Err(format!(
            "expected only Rust changed lines to count, got {count}"
        ));
    }
    Ok(())
}

/// #17396: within a language tier the budget reaches production files
/// before the files the adapter names tests, so a large diff whose test
/// paths sort first (`src/__tests__/` before `src/logic/`, `tests/` before
/// `src/`) still analyzes the changed behavior.
#[test]
fn partial_selection_admits_production_before_tests_within_a_tier() -> Result<(), String> {
    let limits = budgets(3, 40);
    let rust = vec![
        changed_file("tests/cli.rs", 10, 10),
        changed_file("src/parse/tests.rs", 10, 0),
        changed_file("src/parse.rs", 10, 10),
    ];
    let scope = select_partial_diff_partition(&rust, &limits, ALL_LANGUAGES)
        .ok_or("a 50-line diff over a 40-line budget must select a partition")?;
    assert_eq!(
        scope.selected_files,
        vec!["src/parse.rs", "src/parse/tests.rs"]
    );
    assert_eq!(scope.unselected_files, vec!["tests/cli.rs"]);
    assert_eq!(scope.stop_reason, PartialDiffStopReason::LineBudget);

    // The language tier still comes first: a Rust test file is admitted
    // before a preview-language production file.
    let mixed = vec![
        changed_file("src/__tests__/form.test.ts", 15, 0),
        changed_file("src/logic/form.ts", 15, 0),
        changed_file("tests/cli.rs", 15, 0),
    ];
    let scope = select_partial_diff_partition(&mixed, &limits, ALL_LANGUAGES)
        .ok_or("a 45-line diff over a 40-line budget must select a partition")?;
    if cfg!(feature = "lang-typescript") {
        assert_eq!(
            scope.selected_files,
            vec!["tests/cli.rs", "src/logic/form.ts"]
        );
        assert_eq!(scope.unselected_files, vec!["src/__tests__/form.test.ts"]);
    }
    Ok(())
}

#[test]
fn changed_rust_line_guard_measures_the_selected_partition() -> Result<(), String> {
    // #13641: three 2-line files (6 lines) exceed a 4-line guard, but the
    // budgets clamped to that guard select a partition within it, so the
    // run degrades into limited_partial_scope instead of refusing.
    let files = vec![
        changed_file("src/a.rs", 1, 1),
        changed_file("src/b.rs", 1, 1),
        changed_file("src/c.rs", 1, 1),
    ];
    assert!(enforce_changed_rust_line_limit(&files, 4).is_err());
    let clamped = partial_diff_budgets_from_env(
        Err(std::env::VarError::NotPresent),
        Err(std::env::VarError::NotPresent),
        DIFF_INDEX_FILE_LIMIT,
        4,
    )?;
    assert_eq!(clamped.line_budget, 4);
    assert_eq!(clamped.disclosures.len(), 1, "{:?}", clamped.disclosures);
    let scope = select_partial_diff_partition(&files, &clamped, ALL_LANGUAGES)
        .ok_or("an over-guard diff must select a partition")?;
    assert_eq!(scope.selected_files, vec!["src/a.rs", "src/b.rs"]);
    assert_eq!(scope.uninspected_files_lower_bound, 1);
    assert_eq!(scope.uninspected_changed_lines_lower_bound, 2);
    enforce_changed_rust_line_limit_on_selection(&files, Some(&scope), 4)?;
    // Without a partition the guard still measures the whole diff.
    assert!(enforce_changed_rust_line_limit_on_selection(&files, None, 4).is_err());

    // A first-sorting file that alone exceeds the guard is left out
    // instead of refusing, and the files that fit are still selected.
    let oversized_first = vec![
        changed_file("src/a.rs", 3, 2),
        changed_file("src/b.rs", 1, 0),
    ];
    let scope = select_partial_diff_partition(&oversized_first, &clamped, ALL_LANGUAGES)
        .ok_or("a fitting file beside an over-limit one must select a partition")?;
    assert_eq!(
        scope.stop_reason,
        PartialDiffStopReason::FileExceedsAnalysisLimit
    );
    assert_eq!(scope.stop_reason.as_str(), "file_exceeds_analysis_limit");
    assert_eq!(scope.selected_files, vec!["src/b.rs"]);
    assert_eq!(
        scope.over_limit_files,
        vec![OverLimitFile {
            path: "src/a.rs".to_string(),
            changed_lines: 5,
            limit: 4,
            limit_env: DIFF_CHANGED_RUST_LINE_LIMIT_ENV,
        }]
    );
    assert_eq!(scope.unselected_files, vec!["src/a.rs"]);
    assert_eq!(scope.uninspected_files_lower_bound, 1);
    assert_eq!(scope.uninspected_changed_lines_lower_bound, 5);
    assert_eq!(scope.whole_diff_budgets, None);
    assert!(
        scope
            .budget_disclosures
            .iter()
            .any(|disclosure| disclosure.starts_with(
                "1 changed file(s) each exceed their language's changed-line limit on their \
                     own (largest: 5 changed lines over RIPR_MAX_DIFF_CHANGED_RUST_LINES=4)"
            )),
        "{:?}",
        scope.budget_disclosures
    );
    assert_eq!(
        scope.widen_instruction(),
        "raise RIPR_MAX_DIFF_CHANGED_RUST_LINES to at least 6 (1 file(s) exceed it on their \
             own) and RIPR_PARTIAL_DIFF_LINE_BUDGET to at least 6, then re-run"
    );
    // The partial line budget is named once even when a budget stop and
    // an over-limit file both need it (#13641 review).
    let both = vec![
        changed_file("src/a.rs", 3, 2),
        changed_file("src/b.rs", 2, 0),
        changed_file("src/c.rs", 3, 0),
    ];
    let scope = select_partial_diff_partition(&both, &clamped, ALL_LANGUAGES)
        .ok_or("a budget stop beside an over-limit file must select a partition")?;
    assert_eq!(scope.stop_reason, PartialDiffStopReason::LineBudget);
    assert_eq!(
        scope
            .widen_instruction()
            .matches(PARTIAL_DIFF_LINE_BUDGET_ENV)
            .count(),
        1,
        "{}",
        scope.widen_instruction()
    );
    enforce_changed_rust_line_limit_on_selection(&oversized_first, Some(&scope), 4)?;

    // Nothing fits — one over-limit file alone, or several, all over —
    // is its own outcome and refuses explicitly; it never reads as a
    // full-scope run (#13641 review).
    for (label, nothing_fits) in [
        ("alone", vec![changed_file("src/a.rs", 3, 2)]),
        (
            "several",
            vec![
                changed_file("src/a.rs", 3, 2),
                changed_file("src/b.rs", 6, 0),
                changed_file("src/c.rs", 5, 0),
            ],
        ),
    ] {
        let selection = select_partial_diff_partition_with_identity(
            &nothing_fits,
            &nothing_fits,
            &clamped,
            ALL_LANGUAGES,
        );
        let PartialSelection::NothingFits(_) = &selection else {
            return Err(format!("{label}: expected NothingFits, got {selection:?}"));
        };
        let refusal = match selection.into_scope() {
            Ok(scope) => return Err(format!("{label}: must refuse, got {scope:?}")),
            Err(refusal) => refusal,
        };
        assert!(refusal.is_diff_scope_oversized(), "{label}: {refusal}");
        let refusal = refusal.to_string();
        if !refusal.contains(&format!(
            "every one of the {} changed file(s)",
            nothing_fits.len()
        )) {
            return Err(format!("{label}: incorrect refused file count: {refusal}"));
        }
        for needle in [
            "exceeds its language's changed-line limit on its own",
            "over the RIPR_MAX_DIFF_CHANGED_RUST_LINES limit (4)",
            "RIPR_MAX_DIFF_CHANGED_RUST_LINES=<number>",
            "--path <glob>",
        ] {
            assert!(refusal.contains(needle), "{label}: `{needle}` in {refusal}");
        }
        assert!(
            !refusal.contains("src/"),
            "{label}: no diff path echoed: {refusal}"
        );
    }

    // A file over the soft budget but within the limit keeps the
    // first-file exception: it is analyzed whole, never skipped.
    let roomy = PartialDiffBudgets {
        line_budget: 2,
        ..clamped
    };
    let within_limit = vec![
        changed_file("src/a.rs", 2, 1),
        changed_file("src/b.rs", 1, 0),
    ];
    let scope = select_partial_diff_partition(&within_limit, &roomy, ALL_LANGUAGES)
        .ok_or("an over-budget diff must select a partition")?;
    assert_eq!(
        scope.stop_reason,
        PartialDiffStopReason::LineBudgetExceededOnFirstFile
    );
    assert_eq!(scope.selected_files, vec!["src/a.rs"]);
    assert!(scope.over_limit_files.is_empty());
    Ok(())
}

#[test]
fn a_lowered_limit_only_clamps_diffs_that_contain_its_language() -> Result<(), String> {
    // #13641 review: with Rust and Python enabled and the Python limit
    // lowered to 500, an 800-line Rust-only diff stays within every limit
    // that applies to it, so it must run at full scope. The same Rust
    // change beside a small Python file is clamped by the Python limit.
    let languages = [LanguageId::Rust, LanguageId::Python];
    let config = crate::config::LanguagesConfig::default();
    let rust_only = vec![changed_file("src/a.rs", 800, 0)];
    assert_eq!(
        diff_budget_languages(&rust_only, &languages, &config),
        vec![LanguageId::Rust]
    );
    let full = with_forced_diff_limit_env(
        &[(crate::analysis::DIFF_CHANGED_PYTHON_LINE_LIMIT_ENV, "500")],
        || select_partial_diff_scope(&rust_only, &languages, &config),
    )?;
    assert!(
        full.is_none(),
        "a Rust-only diff must not be partitioned by the Python limit: {full:?}"
    );
    let mixed = vec![
        changed_file("src/a.rs", 800, 0),
        changed_file("pkg/mod.py", 10, 0),
    ];
    let partial = with_forced_diff_limit_env(
        &[(crate::analysis::DIFF_CHANGED_PYTHON_LINE_LIMIT_ENV, "500")],
        || select_partial_diff_scope(&mixed, &languages, &config),
    )?
    .ok_or("a diff with a Python file is clamped by the Python limit")?;
    assert_eq!(partial.line_budget, 500);
    assert!(
        partial
            .widen_instruction()
            .contains(crate::analysis::DIFF_CHANGED_PYTHON_LINE_LIMIT_ENV),
        "{}",
        partial.widen_instruction()
    );
    Ok(())
}

#[test]
fn each_file_is_judged_against_its_own_language_limit() -> Result<(), String> {
    // #13641 review: with the Python limit lowered to 500, an 800-line
    // `.py` beside small Rust files is over its own limit (not the Rust
    // one), left out, and named under the Python env.
    let budgets = with_forced_diff_limit_env(
        &[(crate::analysis::DIFF_CHANGED_PYTHON_LINE_LIMIT_ENV, "500")],
        || partial_diff_budgets(&[LanguageId::Rust, LanguageId::Python]),
    )?;
    assert_eq!(
        budgets.line_limit, 500,
        "clamped to the smallest language limit"
    );
    assert_eq!(budgets.line_budget, 500);
    let files = vec![
        changed_file("src/a.rs", 10, 0),
        changed_file("src/b.rs", 10, 0),
        changed_file("pkg/mod.py", 800, 0),
    ];
    let scope =
        select_partial_diff_partition(&files, &budgets, &[LanguageId::Rust, LanguageId::Python])
            .ok_or("the over-limit Python file must leave a partial scope")?;
    assert_eq!(scope.selected_files, vec!["src/a.rs", "src/b.rs"]);
    assert_eq!(
        scope.stop_reason,
        PartialDiffStopReason::FileExceedsAnalysisLimit
    );
    assert_eq!(
        scope.over_limit_files,
        vec![OverLimitFile {
            path: "pkg/mod.py".to_string(),
            changed_lines: 800,
            limit: 500,
            limit_env: crate::analysis::DIFF_CHANGED_PYTHON_LINE_LIMIT_ENV,
        }]
    );
    assert!(
        scope
            .widen_instruction()
            .starts_with("raise RIPR_MAX_DIFF_CHANGED_PYTHON_LINES to at least 820"),
        "{}",
        scope.widen_instruction()
    );
    assert!(
        !scope
            .widen_instruction()
            .contains(DIFF_CHANGED_RUST_LINE_LIMIT_ENV),
        "{}",
        scope.widen_instruction()
    );
    // The same 800-line file is within the default 2,000-line Rust
    // limit, so judging it by the Rust limit (the pre-review behavior)
    // would have selected it.

    // A raised TypeScript limit admits a file over the Rust limit: it is
    // judged by its own limit and analyzed alone, never full scope.
    let raised = with_forced_diff_limit_env(
        &[(
            crate::analysis::DIFF_CHANGED_TYPESCRIPT_LINE_LIMIT_ENV,
            "5000",
        )],
        || partial_diff_budgets(&[LanguageId::Rust, LanguageId::TypeScript]),
    )?;
    let ts = vec![
        changed_file("web/a.ts", 2_100, 0),
        changed_file("web/b.ts", 2_100, 0),
    ];
    let scope =
        select_partial_diff_partition(&ts, &raised, &[LanguageId::Rust, LanguageId::TypeScript])
            .ok_or("two raised-limit TS files over the budget must be partial, not full scope")?;
    assert_eq!(scope.selected_files, vec!["web/a.ts"]);
    assert!(scope.over_limit_files.is_empty());
    // Under the default TS limit both are over it: nothing fits.
    let default_ts = partial_diff_budgets(&[LanguageId::Rust, LanguageId::TypeScript])?;
    assert!(matches!(
        select_partial_diff_partition_with_identity(
            &ts,
            &ts,
            &default_ts,
            &[LanguageId::Rust, LanguageId::TypeScript],
        ),
        PartialSelection::NothingFits(_)
    ));
    Ok(())
}

#[test]
fn partial_budgets_read_only_enabled_language_limits() -> Result<(), String> {
    // #13641 review (F6): an invalid limit for a language the run does
    // not analyze cannot fail it; an enabled language's still does.
    let python_only = with_forced_diff_limit_env(
        &[(DIFF_CHANGED_RUST_LINE_LIMIT_ENV, "not-a-number")],
        || partial_diff_budgets(&[LanguageId::Python]),
    )?;
    assert_eq!(
        python_only.language_line_limits,
        vec![LanguageLineLimit {
            language: LanguageId::Python,
            limit: 2_000,
            env: crate::analysis::DIFF_CHANGED_PYTHON_LINE_LIMIT_ENV,
        }]
    );
    let rust_only = with_forced_diff_limit_env(
        &[(crate::analysis::DIFF_CHANGED_PYTHON_LINE_LIMIT_ENV, "0")],
        || partial_diff_budgets(&[LanguageId::Rust]),
    )?;
    assert_eq!(rust_only.line_limit, DIFF_CHANGED_RUST_LINE_LIMIT);
    if let Ok(budgets) = with_forced_diff_limit_env(
        &[(DIFF_CHANGED_RUST_LINE_LIMIT_ENV, "not-a-number")],
        || partial_diff_budgets(&[LanguageId::Rust]),
    ) {
        return Err(format!(
            "an invalid enabled-language limit must fail closed, got {budgets:?}"
        ));
    }
    Ok(())
}

#[test]
fn generated_preview_files_are_never_partition_candidates() -> Result<(), String> {
    // #13641 review (N1): a preview file its adapter's generated-name
    // authority refuses is never counted by that adapter, so it neither
    // consumes the budget nor is named over its limit (advice to raise a
    // limit that can never admit it). Generated-only: the run proceeds.
    let languages = [LanguageId::Rust, LanguageId::Python];
    let budgets = partial_diff_budgets(&languages)?;
    let generated_only = vec![changed_file("pkg/generated_models.py", 2_001, 0)];
    let selection = select_partial_diff_partition_with_identity(
        &generated_only,
        &generated_only,
        &budgets,
        &languages,
    );
    assert_eq!(selection, PartialSelection::Fits);
    // Beside admitted files over the budget, it is still no candidate:
    // never selected, never over-limit, never counted as uninspected.
    let mixed = vec![
        changed_file("pkg/generated_models.py", 2_001, 0),
        changed_file("pkg/a.py", 800, 0),
        changed_file("pkg/b.py", 800, 0),
    ];
    let scope = select_partial_diff_partition(&mixed, &budgets, &languages)
        .ok_or("two admitted 800-line files over the budget must be partial")?;
    assert_eq!(scope.selected_files, vec!["pkg/a.py"]);
    assert!(scope.over_limit_files.is_empty(), "{scope:?}");
    assert_eq!(scope.uninspected_files_lower_bound, 1);
    assert!(
        !scope
            .unselected_files
            .contains(&"pkg/generated_models.py".to_string())
    );
    Ok(())
}

#[test]
fn javascript_only_enablement_selects_javascript_files() -> Result<(), String> {
    // #13641 review (N2): `route` maps `.js` to the TypeScript adapter's
    // id, which a JavaScript-only run enables; its files are selectable.
    let languages = [LanguageId::JavaScript];
    let budgets = partial_diff_budgets(&languages)?;
    let files = vec![
        changed_file("web/a.js", 800, 0),
        changed_file("web/b.js", 800, 0),
        changed_file("web/c.js", 800, 0),
    ];
    let scope = select_partial_diff_partition(&files, &budgets, &languages)
        .ok_or("a JavaScript-only diff over the budget must be partial")?;
    assert_eq!(scope.selected_files, vec!["web/a.js"]);
    assert_eq!(scope.stop_reason, PartialDiffStopReason::LineBudget);
    Ok(())
}

/// The `{env} to at least {N}` minimum a widen instruction names.
fn advised_minimum(instruction: &str, env: &str) -> Option<String> {
    let tail = instruction.split(&format!("{env} to at least ")).nth(1)?;
    Some(tail.chars().take_while(char::is_ascii_digit).collect())
}

#[test]
fn widen_advice_raises_the_language_limit_that_clamps_the_line_budget() -> Result<(), String> {
    // #13641 review (N3): with the Python limit at 500 the line budget is
    // clamped to 500. Advice naming only a larger line budget would be
    // clamped back to the same partition on re-run; it must also name
    // the Python limit, and following it must widen the partition.
    let languages = [LanguageId::Rust, LanguageId::Python];
    let python_env = crate::analysis::DIFF_CHANGED_PYTHON_LINE_LIMIT_ENV;
    let files = vec![
        changed_file("src/a.rs", 300, 0),
        changed_file("pkg/a.py", 400, 0),
        changed_file("pkg/b.py", 400, 0),
    ];
    let budgets =
        with_forced_diff_limit_env(&[(python_env, "500")], || partial_diff_budgets(&languages))?;
    let scope = select_partial_diff_partition(&files, &budgets, &languages)
        .ok_or("the clamped run must be partial")?;
    assert_eq!(scope.selected_files, vec!["src/a.rs"]);
    let advice = scope.widen_instruction();
    let line = advised_minimum(&advice, PARTIAL_DIFF_LINE_BUDGET_ENV)
        .ok_or_else(|| format!("line budget raise missing: {advice}"))?;
    let python = advised_minimum(&advice, python_env)
        .ok_or_else(|| format!("the clamping Python limit must be named: {advice}"))?;
    assert_eq!((line.as_str(), python.as_str()), ("700", "700"), "{advice}");
    assert!(advice.contains("currently 500"), "{advice}");
    assert!(
        !advice.contains(DIFF_CHANGED_RUST_LINE_LIMIT_ENV),
        "the Rust limit does not clamp below 700: {advice}"
    );
    // The line budget raise alone re-selects the same partition...
    let budget_only = with_forced_diff_limit_env(
        &[(python_env, "500"), (PARTIAL_DIFF_LINE_BUDGET_ENV, &line)],
        || partial_diff_budgets(&languages),
    )?;
    let same =
        select_partial_diff_partition(&files, &budget_only, &languages).ok_or("still partial")?;
    assert_eq!(same.selected_files, scope.selected_files);
    // ...while following the whole advice widens it.
    let followed = with_forced_diff_limit_env(
        &[(python_env, &python), (PARTIAL_DIFF_LINE_BUDGET_ENV, &line)],
        || partial_diff_budgets(&languages),
    )?;
    let wider = select_partial_diff_partition(&files, &followed, &languages)
        .ok_or("one 400-line file is still left out")?;
    assert_eq!(wider.selected_files, vec!["src/a.rs", "pkg/a.py"]);
    Ok(())
}

#[test]
fn following_over_limit_advice_analyzes_the_whole_diff() -> Result<(), String> {
    // #13641 review: a 10-line file beside a 2,100-line one, in both
    // orders. Selection takes whole files in order, so advice naming only
    // the large file's own size (2,100) either leaves it out again (small
    // file first) or trades the analyzed small file for it (large file
    // first). The advice must cover both files.
    let languages = [LanguageId::Rust];
    for (label, files, selected) in [
        (
            "small-first",
            vec![
                changed_file("src/a.rs", 10, 0),
                changed_file("src/b.rs", 2_100, 0),
            ],
            "src/a.rs",
        ),
        (
            "large-first",
            vec![
                changed_file("src/a.rs", 2_100, 0),
                changed_file("src/b.rs", 10, 0),
            ],
            "src/b.rs",
        ),
    ] {
        let budgets = partial_diff_budgets(&languages)?;
        let scope = select_partial_diff_partition(&files, &budgets, &languages)
            .ok_or_else(|| format!("{label}: must be partial"))?;
        assert_eq!(scope.selected_files, vec![selected], "{label}");
        assert_eq!(
            scope.stop_reason,
            PartialDiffStopReason::FileExceedsAnalysisLimit,
            "{label}"
        );
        let advice = scope.widen_instruction();
        let rust = advised_minimum(&advice, DIFF_CHANGED_RUST_LINE_LIMIT_ENV)
            .ok_or_else(|| format!("{label}: the Rust limit raise is missing: {advice}"))?;
        let line = advised_minimum(&advice, PARTIAL_DIFF_LINE_BUDGET_ENV)
            .ok_or_else(|| format!("{label}: the line budget raise is missing: {advice}"))?;
        assert_eq!(
            (rust.as_str(), line.as_str()),
            ("2110", "2110"),
            "{label}: {advice}"
        );
        // The large file's own size alone does not analyze both files...
        let own_size = with_forced_diff_limit_env(
            &[
                (DIFF_CHANGED_RUST_LINE_LIMIT_ENV, "2100"),
                (PARTIAL_DIFF_LINE_BUDGET_ENV, "2100"),
            ],
            || partial_diff_budgets(&languages),
        )?;
        let short = select_partial_diff_partition(&files, &own_size, &languages)
            .ok_or_else(|| format!("{label}: 2,100 cannot hold both files"))?;
        assert_eq!(short.selected_files.len(), 1, "{label}");
        // ...while following the advice analyzes the whole diff.
        let followed = with_forced_diff_limit_env(
            &[
                (DIFF_CHANGED_RUST_LINE_LIMIT_ENV, &rust),
                (PARTIAL_DIFF_LINE_BUDGET_ENV, &line),
            ],
            || partial_diff_budgets(&languages),
        )?;
        assert_eq!(
            select_partial_diff_partition_with_identity(&files, &files, &followed, &languages,),
            PartialSelection::Fits,
            "{label}: following the advice must select both files"
        );
    }
    Ok(())
}

#[test]
fn changed_rust_line_limit_rejects_oversized_diff_before_probe_expansion() -> Result<(), String> {
    let files = vec![changed_file("src/lib.rs", 2, 1)];

    let message = match enforce_changed_rust_line_limit(&files, 2) {
        Ok(()) => return Err("three changed Rust lines should exceed limit two".to_string()),
        Err(error) if error.is_diff_scope_oversized() => error.to_string(),
        Err(other) => return Err(format!("expected typed Rust line guard: {other}")),
    };

    for needle in [
        "diff_scope_oversized",
        "3 changed Rust lines across 1 Rust files",
        "RIPR_MAX_DIFF_CHANGED_RUST_LINES",
        "split the extraction PR",
        "--path <glob>",
        "--exclude <glob>",
    ] {
        if !message.contains(needle) {
            return Err(format!("missing `{needle}` in message: {message}"));
        }
    }
    Ok(())
}

#[test]
fn changed_rust_line_limit_accepts_at_limit() -> Result<(), String> {
    let files = vec![changed_file("src/lib.rs", 1, 1)];
    Ok(enforce_changed_rust_line_limit(&files, 2)?)
}

// --- Partial diff-scope partition tests (RIPR-PROP-0019, #1999) ---

/// Every language selectable: the default for selection-unit tests that
/// do not exercise the enabled-language filter.
const ALL_LANGUAGES: &[LanguageId] = &[
    LanguageId::Rust,
    LanguageId::TypeScript,
    LanguageId::JavaScript,
    LanguageId::Python,
    LanguageId::Perl,
];

fn budgets(file_budget: usize, line_budget: usize) -> PartialDiffBudgets {
    PartialDiffBudgets {
        file_budget,
        line_budget,
        disclosures: Vec::new(),
        file_limit: usize::MAX,
        line_limit: usize::MAX,
        language_line_limits: Vec::new(),
    }
}

fn require_partial(
    scope: Option<PartialDiffScope>,
    label: &str,
) -> Result<PartialDiffScope, String> {
    scope.ok_or_else(|| format!("expected a partial partition for {label}"))
}

#[test]
fn partial_selection_is_deterministic_across_diff_orderings() -> Result<(), String> {
    // Same changed files, two different diff orderings: the partition and
    // its identity must not depend on diff ordering.
    let forward = vec![
        changed_file("crates/b/src/x.rs", 5, 0),
        changed_file("src/a.rs", 5, 0),
        changed_file("crates/a/src/y.rs", 5, 0),
    ];
    let reversed = vec![
        changed_file("crates/a/src/y.rs", 5, 0),
        changed_file("src/a.rs", 5, 0),
        changed_file("crates/b/src/x.rs", 5, 0),
    ];

    let first = require_partial(
        select_partial_diff_partition(&forward, &budgets(2, 100), ALL_LANGUAGES),
        "forward ordering",
    )?;
    let second = require_partial(
        select_partial_diff_partition(&reversed, &budgets(2, 100), ALL_LANGUAGES),
        "reversed ordering",
    )?;

    assert_eq!(first, second, "partition must be ordering-independent");
    assert_eq!(
        first.selected_files,
        vec!["src/a.rs".to_string(), "crates/a/src/y.rs".to_string()],
        "selection order: package path ascending, then file path ascending"
    );
    Ok(())
}

#[test]
fn partial_selection_orders_rust_before_preview_then_package_then_path() -> Result<(), String> {
    let files = vec![
        changed_file("app/z.ts", 4, 0),
        changed_file("crates/b/src/x.rs", 4, 0),
        changed_file("app/a.ts", 4, 0),
        changed_file("crates/a/src/y.rs", 4, 0),
        changed_file("src/a.rs", 4, 0),
    ];

    let scope = require_partial(
        select_partial_diff_partition(&files, &budgets(3, 1_000), ALL_LANGUAGES),
        "tier ordering",
    )?;

    assert_eq!(
        scope.selected_files,
        vec![
            "src/a.rs".to_string(),
            "crates/a/src/y.rs".to_string(),
            "crates/b/src/x.rs".to_string(),
        ],
        "supported-language files first (package then path ascending); preview files after"
    );
    assert_eq!(scope.stop_reason, PartialDiffStopReason::FileBudget);
    assert_eq!(scope.uninspected_files_lower_bound, 2);
    assert_eq!(scope.uninspected_changed_lines_lower_bound, 8);
    Ok(())
}

#[test]
fn partial_file_budget_stop_reports_exact_paths_and_lower_bounds() -> Result<(), String> {
    let files = vec![
        changed_file("src/d.rs", 10, 0),
        changed_file("src/a.rs", 10, 0),
        changed_file("src/c.rs", 10, 0),
        changed_file("src/b.rs", 10, 0),
    ];

    let scope = require_partial(
        select_partial_diff_partition(&files, &budgets(2, 1_000), ALL_LANGUAGES),
        "file budget stop",
    )?;

    assert_eq!(
        scope.selected_files,
        vec!["src/a.rs".to_string(), "src/b.rs".to_string()]
    );
    assert_eq!(scope.selected_changed_lines, 20);
    assert_eq!(scope.stop_reason, PartialDiffStopReason::FileBudget);
    assert_eq!(scope.uninspected_files_lower_bound, 2);
    assert_eq!(scope.uninspected_changed_lines_lower_bound, 20);
    assert_eq!(scope.file_budget, 2);
    assert_eq!(scope.line_budget, 1_000);
    assert_eq!(scope.run_status, PartialDiffScope::RUN_STATUS);
    Ok(())
}

#[test]
fn partial_line_budget_stop_excludes_later_file_without_overshoot() -> Result<(), String> {
    let files = vec![
        changed_file("src/a.rs", 60, 0),
        changed_file("src/b.rs", 50, 0),
        changed_file("src/c.rs", 10, 0),
    ];

    let scope = require_partial(
        select_partial_diff_partition(&files, &budgets(10, 100), ALL_LANGUAGES),
        "line budget stop",
    )?;

    assert_eq!(scope.selected_files, vec!["src/a.rs".to_string()]);
    assert_eq!(scope.selected_changed_lines, 60);
    assert!(
        scope.selected_changed_lines <= scope.line_budget,
        "a later whole file must be excluded, never included with overshoot"
    );
    assert_eq!(scope.stop_reason, PartialDiffStopReason::LineBudget);
    assert_eq!(scope.uninspected_files_lower_bound, 2);
    assert_eq!(scope.uninspected_changed_lines_lower_bound, 60);
    Ok(())
}

#[test]
fn partial_first_file_oversized_exception_analyzes_exactly_one_file() -> Result<(), String> {
    let files = vec![
        changed_file("src/a.rs", 150, 0),
        changed_file("src/b.rs", 10, 0),
    ];

    let scope = require_partial(
        select_partial_diff_partition(&files, &budgets(5, 100), ALL_LANGUAGES),
        "first-file exception",
    )?;

    assert_eq!(
        scope.selected_files,
        vec!["src/a.rs".to_string()],
        "the first oversized file is analyzed anyway — never an empty partition"
    );
    assert_eq!(scope.selected_changed_lines, 150);
    assert_eq!(
        scope.stop_reason,
        PartialDiffStopReason::LineBudgetExceededOnFirstFile
    );
    assert_eq!(scope.uninspected_files_lower_bound, 1);
    assert_eq!(scope.uninspected_changed_lines_lower_bound, 10);
    Ok(())
}

#[test]
fn partial_simultaneous_hit_reports_file_budget_with_line_count() -> Result<(), String> {
    // Selecting the second file would both exceed the file budget and
    // overshoot the remaining line budget: the stop reason is the file
    // budget, with the line count recorded on the scope record.
    let files = vec![
        changed_file("src/a.rs", 60, 0),
        changed_file("src/b.rs", 60, 0),
    ];

    let scope = require_partial(
        select_partial_diff_partition(&files, &budgets(1, 100), ALL_LANGUAGES),
        "simultaneous hit",
    )?;

    assert_eq!(scope.selected_files, vec!["src/a.rs".to_string()]);
    assert_eq!(scope.stop_reason, PartialDiffStopReason::FileBudget);
    assert_eq!(scope.selected_changed_lines, 60);
    assert_eq!(scope.uninspected_files_lower_bound, 1);
    assert_eq!(scope.uninspected_changed_lines_lower_bound, 60);
    Ok(())
}

/// The human partial-scope disclosure tests hand-build scope records; this
/// pins that the real selector produces those shapes, including a
/// first-file stop with a changed non-source file beside it: the file is
/// never a candidate, so no uninspected scope is known and the disclosure
/// may only claim that every file ripr's adapters read was selected.
#[test]
fn partial_stop_reason_shapes_match_the_human_disclosure_fixtures() -> Result<(), String> {
    let file_stop = require_partial(
        select_partial_diff_partition(
            &[
                changed_file("src/a.rs", 30, 0),
                changed_file("src/b.rs", 30, 0),
            ],
            &budgets(1, 40),
            ALL_LANGUAGES,
        ),
        "file-budget stop",
    )?;
    assert_eq!(file_stop.stop_reason, PartialDiffStopReason::FileBudget);
    assert_eq!(file_stop.selected_changed_lines, 30);
    assert!(file_stop.has_known_uninspected_scope());
    assert_eq!(file_stop.stopping_budget(), 1);
    assert_eq!(
        file_stop.stop_reason.budget_env(),
        PARTIAL_DIFF_FILE_BUDGET_ENV
    );

    let line_stop = require_partial(
        select_partial_diff_partition(
            &[
                changed_file("src/a.rs", 35, 0),
                changed_file("src/b.rs", 30, 0),
            ],
            &budgets(7, 40),
            ALL_LANGUAGES,
        ),
        "line-budget stop",
    )?;
    assert_eq!(line_stop.stop_reason, PartialDiffStopReason::LineBudget);
    assert_eq!(line_stop.selected_changed_lines, 35);
    assert!(line_stop.has_known_uninspected_scope());
    assert_eq!(line_stop.stopping_budget(), 40);
    assert_eq!(
        line_stop.stop_reason.budget_env(),
        PARTIAL_DIFF_LINE_BUDGET_ENV
    );
    // Every surface (human, JSON continuation, LSP, limitation recovery)
    // shares this wording. It names the minimum values that admit the next
    // file, stopping budget first: "above 40" alone would still reject a
    // 30-line next file after 35 selected lines.
    assert_eq!(file_stop.next_file_changed_lines, Some(30));
    assert_eq!(
        file_stop.widen_instruction(),
        "raise RIPR_PARTIAL_DIFF_FILE_BUDGET to at least 2 and \
             RIPR_PARTIAL_DIFF_LINE_BUDGET to at least 60, then re-run"
    );
    assert_eq!(line_stop.next_file_changed_lines, Some(30));
    assert_eq!(
        line_stop.widen_instruction(),
        "raise RIPR_PARTIAL_DIFF_LINE_BUDGET to at least 65, then re-run"
    );
    assert_eq!(
        line_stop.continuation_disclosure(),
        "partial result: raise RIPR_PARTIAL_DIFF_LINE_BUDGET to at least 65, then re-run; \
             named partition continuation is not available"
    );

    let first_file_stop = require_partial(
        select_partial_diff_partition(
            &[
                changed_file("src/a.rs", 60, 0),
                changed_file("README.md", 1, 0),
            ],
            &budgets(7, 40),
            ALL_LANGUAGES,
        ),
        "first-file stop beside a non-source file",
    )?;
    assert_eq!(
        first_file_stop.stop_reason,
        PartialDiffStopReason::LineBudgetExceededOnFirstFile
    );
    assert_eq!(first_file_stop.selected_changed_lines, 60);
    assert!(
        !first_file_stop.has_known_uninspected_scope(),
        "README.md is never a partition candidate, so no uninspected scope is known"
    );
    assert_eq!(first_file_stop.stopping_budget(), 40);
    assert_eq!(first_file_stop.next_file_changed_lines, None);
    assert_eq!(
        first_file_stop.widen_instruction(),
        "raise RIPR_PARTIAL_DIFF_LINE_BUDGET to at least 60, then re-run"
    );
    Ok(())
}

/// The printed minimums must actually widen the partition when the run
/// is repeated with them, and one less must not (Codex review on #4870).
#[test]
fn partial_widen_minimums_admit_the_next_file_and_one_less_does_not() -> Result<(), String> {
    let files = [
        changed_file("src/a.rs", 35, 0),
        changed_file("src/b.rs", 30, 0),
        changed_file("src/c.rs", 30, 0),
    ];
    let stopped = require_partial(
        select_partial_diff_partition(&files, &budgets(7, 40), ALL_LANGUAGES),
        "line-budget stop",
    )?;
    assert_eq!(stopped.selected_files, vec!["src/a.rs"]);
    assert_eq!(
        stopped.widen_instruction(),
        "raise RIPR_PARTIAL_DIFF_LINE_BUDGET to at least 65 (95 to select the whole diff), then re-run"
    );
    let widened = require_partial(
        select_partial_diff_partition(&files, &budgets(7, 65), ALL_LANGUAGES),
        "rerun at the printed minimum",
    )?;
    assert_eq!(widened.selected_files, vec!["src/a.rs", "src/b.rs"]);
    let same = require_partial(
        select_partial_diff_partition(&files, &budgets(7, 64), ALL_LANGUAGES),
        "rerun one below the printed minimum",
    )?;
    assert_eq!(same.selected_files, stopped.selected_files);

    let file_stopped = require_partial(
        select_partial_diff_partition(&files, &budgets(1, 40), ALL_LANGUAGES),
        "file-budget stop",
    )?;
    assert_eq!(
        file_stopped.widen_instruction(),
        "raise RIPR_PARTIAL_DIFF_FILE_BUDGET to at least 2 (3 to select the whole diff) and \
             RIPR_PARTIAL_DIFF_LINE_BUDGET to at least 65 (95 to select the whole diff), then re-run"
    );
    let file_widened = require_partial(
        select_partial_diff_partition(&files, &budgets(2, 65), ALL_LANGUAGES),
        "rerun at both printed minimums",
    )?;
    assert_eq!(file_widened.selected_files, vec!["src/a.rs", "src/b.rs"]);
    // #10894: the whole-diff budgets the hint names select no partition,
    // so one re-run at them analyzes the whole diff; one line less does not.
    assert!(select_partial_diff_partition(&files, &budgets(3, 95), ALL_LANGUAGES).is_none());
    assert!(select_partial_diff_partition(&files, &budgets(3, 94), ALL_LANGUAGES).is_some());
    Ok(())
}

#[test]
fn partial_widen_names_the_whole_diff_only_when_its_limits_can_grant_it() -> Result<(), String> {
    // #10894: a whole-diff budget above the effective analysis-cost limit
    // would be clamped back and stay partial, so the hint omits it.
    let files = [
        changed_file("src/a.rs", 35, 0),
        changed_file("src/b.rs", 30, 0),
        changed_file("src/c.rs", 30, 0),
    ];
    let capped = |line_limit| PartialDiffBudgets {
        line_limit,
        ..budgets(7, 40)
    };
    let over = require_partial(
        select_partial_diff_partition(&files, &capped(94), ALL_LANGUAGES),
        "whole diff over the line limit",
    )?;
    assert_eq!(over.whole_diff_budgets, None);
    assert_eq!(
        over.widen_instruction(),
        "raise RIPR_PARTIAL_DIFF_LINE_BUDGET to at least 65, then re-run"
    );
    let fits = require_partial(
        select_partial_diff_partition(&files, &capped(95), ALL_LANGUAGES),
        "whole diff at the line limit",
    )?;
    assert_eq!(fits.whole_diff_budgets, Some((3, 95)));
    // A budget the next file fits under but the whole diff does not is
    // still raised, to its whole-diff value.
    let file_stop = require_partial(
        select_partial_diff_partition(&files, &budgets(1, 70), ALL_LANGUAGES),
        "file stop under a roomy line budget",
    )?;
    assert_eq!(
        file_stop.widen_instruction(),
        "raise RIPR_PARTIAL_DIFF_FILE_BUDGET to at least 2 (3 to select the whole diff) and \
             RIPR_PARTIAL_DIFF_LINE_BUDGET to 95 to select the whole diff, then re-run"
    );
    // The next file already completes the run: no separate whole-diff
    // figure, and a raise the next file does not need is still named.
    let two = [
        changed_file("src/a.rs", 35, 0),
        changed_file("src/b.rs", 30, 0),
    ];
    let last = require_partial(
        select_partial_diff_partition(&two, &budgets(7, 40), ALL_LANGUAGES),
        "next file is the last file",
    )?;
    assert_eq!(
        last.widen_instruction(),
        "raise RIPR_PARTIAL_DIFF_LINE_BUDGET to at least 65, then re-run"
    );
    Ok(())
}

#[test]
fn partial_widen_counts_every_language_against_the_line_clamp() -> Result<(), String> {
    // #10894 review: the partial line budget is one aggregate over every
    // routed language, clamped to the Rust line limit. A mixed diff whose
    // Rust lines fit that limit but whose total does not cannot complete
    // by raising the budget: the raised budget is clamped and the run
    // stays partial, so no whole-diff figure is named.
    let files = [
        changed_file("src/a.rs", 35, 0),
        changed_file("pkg/b.py", 30, 0),
        changed_file("web/c.ts", 30, 0),
    ];
    let raised = partial_diff_budgets_from_env(
        Err(std::env::VarError::NotPresent),
        Ok("95".to_string()),
        10_000,
        94,
    )?;
    assert_eq!(raised.line_budget, 94);
    let clamped = require_partial(
        select_partial_diff_partition(&files, &raised, ALL_LANGUAGES),
        "a whole-diff line budget above the Rust line limit",
    )?;
    assert_eq!(clamped.whole_diff_budgets, None);
    let within = PartialDiffBudgets {
        line_limit: 95,
        ..budgets(7, 40)
    };
    let fits = require_partial(
        select_partial_diff_partition(&files, &within, ALL_LANGUAGES),
        "a mixed whole diff at the line limit",
    )?;
    assert_eq!(fits.whole_diff_budgets, Some((3, 95)));
    // Files of a disabled language are never selected and never stop
    // the walk, so the whole-diff figure counts enabled files only, and
    // budgets equal to it complete the run.
    let rust_files = [
        changed_file("src/a.rs", 35, 0),
        changed_file("src/b.rs", 30, 0),
        changed_file("pkg/c.py", 30, 0),
    ];
    let rust_only = require_partial(
        select_partial_diff_partition(&rust_files, &budgets(1, 40), &[LanguageId::Rust]),
        "a diff with disabled preview files",
    )?;
    assert_eq!(rust_only.whole_diff_budgets, Some((2, 65)));
    assert_eq!(
        select_partial_diff_partition(&rust_files, &budgets(2, 65), &[LanguageId::Rust]),
        None
    );
    assert!(
        select_partial_diff_partition(&rust_files, &budgets(2, 64), &[LanguageId::Rust]).is_some()
    );
    Ok(())
}

/// #10894 review: three crates of five files, one changed file each.
/// The partial run indexes one crate; the whole diff would index all
/// fifteen files, so under a 7-file guard the hint names no whole-diff
/// figure, and under a 15-file guard it names the figure that completes.
#[test]
fn partial_widen_omits_the_whole_diff_when_its_packages_exceed_the_index_guard()
-> Result<(), String> {
    let root = temp_root("partial-widen-index-guard")?;
    let members = ["p0", "p1", "p2"];
    write(
        &root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"p0\", \"p1\", \"p2\"]\nresolver = \"2\"\n",
    )?;
    let mut diff_text = String::new();
    for member in members {
        write(
            &root.join(format!("{member}/Cargo.toml")),
            &format!("[package]\nname = \"{member}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n"),
        )?;
        let mut lib = String::new();
        for module in 1..=4 {
            lib.push_str(&format!("mod m{module};\n"));
            write(
                &root.join(format!("{member}/src/m{module}.rs")),
                &format!("pub fn f{module}() -> u8 {{\n    {module}\n}}\n"),
            )?;
        }
        lib.push_str("pub fn gate(flag: bool) -> bool {\n    flag\n}\n");
        write(&root.join(format!("{member}/src/lib.rs")), &lib)?;
        diff_text.push_str(&format!(
            "diff --git a/{member}/src/lib.rs b/{member}/src/lib.rs\n\
                 --- a/{member}/src/lib.rs\n\
                 +++ b/{member}/src/lib.rs\n\
                 @@ -5,3 +5,3 @@\n\
                 \x20pub fn gate(flag: bool) -> bool {{\n\
                 -    !flag\n\
                 +    flag\n\
                 \x20}}\n"
        ));
    }
    let changed = diff::parse_unified_diff(&diff_text);
    assert_eq!(changed.len(), 3, "three changed files: {changed:?}");
    let run = |index_limit: &str| {
        with_forced_diff_limit_env(
            &[
                (DIFF_INDEX_FILE_LIMIT_ENV, index_limit),
                (PARTIAL_DIFF_FILE_BUDGET_ENV, "1"),
                (PARTIAL_DIFF_LINE_BUDGET_ENV, "3"),
            ],
            || {
                RustAdapter.analyze_diff(
                    &diff_options(root.clone(), AnalysisMode::Draft),
                    &OraclePolicy::default(),
                    &changed,
                )
            },
        )
    };
    let guarded = require_partial(run("7")?.partial_scope, "a 7-file index guard")?;
    assert_eq!(guarded.selected_files.len(), 1, "{guarded:?}");
    assert_eq!(guarded.whole_diff_budgets, None);
    let roomy = require_partial(run("15")?.partial_scope, "a 15-file index guard")?;
    assert_eq!(roomy.whole_diff_budgets, Some((3, 6)));
    Ok(())
}

#[test]
fn partial_first_file_exception_wins_over_simultaneous_hit() -> Result<(), String> {
    // file_budget=1 means the second file would hit both budgets, but the
    // FIRST file alone exceeds the line budget: the exception always wins.
    let files = vec![
        changed_file("src/a.rs", 60, 0),
        changed_file("src/b.rs", 10, 0),
    ];

    let scope = require_partial(
        select_partial_diff_partition(&files, &budgets(1, 50), ALL_LANGUAGES),
        "first-file exception precedence",
    )?;

    assert_eq!(scope.selected_files, vec!["src/a.rs".to_string()]);
    assert_eq!(
        scope.stop_reason,
        PartialDiffStopReason::LineBudgetExceededOnFirstFile,
        "first-file overshoot wins regardless of the file-budget state"
    );
    Ok(())
}

#[test]
fn partial_context_only_files_are_never_selected_or_budgeted() -> Result<(), String> {
    let files = vec![
        changed_file("src/context.rs", 0, 0),
        changed_file("src/a.rs", 10, 0),
        changed_file("src/b.rs", 10, 0),
    ];

    let scope = require_partial(
        select_partial_diff_partition(&files, &budgets(1, 1_000), ALL_LANGUAGES),
        "context-only exclusion",
    )?;

    assert_eq!(scope.selected_files, vec!["src/a.rs".to_string()]);
    assert_eq!(
        scope.uninspected_files_lower_bound, 1,
        "the context-only file is not counted as uninspected changed-line scope"
    );
    assert_eq!(scope.uninspected_changed_lines_lower_bound, 10);

    // A diff with only context-only files fits every budget: no partial.
    let context_only = vec![changed_file("src/context.rs", 0, 0)];
    assert!(select_partial_diff_partition(&context_only, &budgets(1, 1), ALL_LANGUAGES).is_none());
    Ok(())
}

#[test]
fn partial_selection_never_selects_disabled_preview_files() -> Result<(), String> {
    // Enabled set is Rust-only: a preview-only over-budget diff must not
    // fabricate a limited_partial_scope run advertising inspected paths
    // no enabled adapter will inspect (#2142 review).
    let files = vec![
        changed_file("app/a.ts", 4, 0),
        changed_file("app/b.ts", 4, 0),
        changed_file("app/c.ts", 4, 0),
    ];
    assert!(
        select_partial_diff_partition(&files, &budgets(2, 1_000), &[LanguageId::Rust]).is_none()
    );
    Ok(())
}

#[test]
fn partial_selection_counts_disabled_preview_files_as_uninspected() -> Result<(), String> {
    // Rust enabled, TypeScript disabled: the partition selects only Rust
    // files, but the disabled preview files stay counted in the
    // uninspected lower bounds so the scope record never hides them.
    let files = vec![
        changed_file("src/a.rs", 4, 0),
        changed_file("src/b.rs", 4, 0),
        changed_file("src/c.rs", 4, 0),
        changed_file("app/a.ts", 4, 0),
        changed_file("app/b.ts", 4, 0),
        changed_file("app/c.ts", 4, 0),
    ];
    let scope = require_partial(
        select_partial_diff_partition(&files, &budgets(2, 1_000), &[LanguageId::Rust]),
        "rust-only enabled set",
    )?;
    assert_eq!(scope.selected_files.len(), 2);
    assert!(
        scope
            .selected_files
            .iter()
            .all(|path| path.ends_with(".rs"))
    );
    assert_eq!(scope.uninspected_files_lower_bound, 4);
    Ok(())
}

#[test]
fn partial_simultaneous_hit_on_later_file_reports_file_budget() -> Result<(), String> {
    // The first file fits and is selected; the second file would cross
    // BOTH budgets. The simultaneous-hit rule reports file_budget — the
    // first-file exception does not apply because a file was already
    // selected (#2142 review).
    let files = vec![
        changed_file("src/a.rs", 5, 0),
        changed_file("src/b.rs", 200, 0),
    ];
    let scope = require_partial(
        select_partial_diff_partition(&files, &budgets(1, 100), ALL_LANGUAGES),
        "simultaneous hit on second file",
    )?;
    assert_eq!(scope.selected_files, vec!["src/a.rs".to_string()]);
    assert_eq!(scope.stop_reason, PartialDiffStopReason::FileBudget);
    assert_eq!(scope.selected_changed_lines, 5);
    Ok(())
}

#[test]
fn partial_selection_returns_none_when_diff_fits_budgets() {
    let files = vec![
        changed_file("src/a.rs", 10, 5),
        changed_file("src/b.rs", 4, 0),
    ];
    assert!(select_partial_diff_partition(&files, &budgets(2, 19), ALL_LANGUAGES).is_none());
    assert!(select_partial_diff_partition(&files, &budgets(200, 1_000), ALL_LANGUAGES).is_none());
}

#[test]
fn partial_budget_env_defaults_when_unset() -> Result<(), String> {
    let resolved = partial_diff_budgets_from_env(
        Err(VarError::NotPresent),
        Err(VarError::NotPresent),
        DIFF_INDEX_FILE_LIMIT,
        DIFF_CHANGED_RUST_LINE_LIMIT,
    )?;
    assert_eq!(resolved.file_budget, PARTIAL_DIFF_FILE_BUDGET_DEFAULT);
    assert_eq!(resolved.line_budget, PARTIAL_DIFF_LINE_BUDGET_DEFAULT);
    assert!(resolved.disclosures.is_empty());
    assert!(
        resolved.file_budget <= DIFF_INDEX_FILE_LIMIT
            && resolved.line_budget <= DIFF_CHANGED_RUST_LINE_LIMIT,
        "defaults must sit inside the hard analysis-cost guards"
    );
    Ok(())
}

fn invalid_budget_message(file: &str, line: &str) -> String {
    match partial_diff_budgets_from_env(
        Ok(file.to_string()),
        Ok(line.to_string()),
        DIFF_INDEX_FILE_LIMIT,
        DIFF_CHANGED_RUST_LINE_LIMIT,
    ) {
        Ok(resolved) => format!(
            "expected partial_budget_invalid for file={file:?} line={line:?}, got {resolved:?}"
        ),
        Err(message) => message,
    }
}

#[test]
fn partial_budget_env_rejects_invalid_overrides() -> Result<(), String> {
    for (file, line, label) in [
        ("", "100", "empty file budget"),
        ("100", "  ", "whitespace-only line budget"),
        ("lots", "100", "non-numeric file budget"),
        ("100", "1.5", "non-integer line budget"),
        ("0", "100", "zero file budget"),
        ("100", "0", "zero line budget"),
        ("-5", "100", "negative file budget"),
        ("100", "-1", "negative line budget"),
        (
            "99999999999999999999999999",
            "100",
            "overflowing file budget",
        ),
    ] {
        let message = invalid_budget_message(file, line);
        if !message.starts_with("partial_budget_invalid:") {
            return Err(format!(
                "{label}: override must fail closed as partial_budget_invalid, got: {message}"
            ));
        }
        if !message.contains(PARTIAL_DIFF_FILE_BUDGET_ENV)
            && !message.contains(PARTIAL_DIFF_LINE_BUDGET_ENV)
        {
            return Err(format!(
                "{label}: error must name the offending env var, got: {message}"
            ));
        }
    }
    Ok(())
}

#[test]
fn partial_budget_env_rejects_non_unicode() {
    let result = partial_diff_budgets_from_env(
        Err(VarError::NotUnicode("x".into())),
        Err(VarError::NotPresent),
        DIFF_INDEX_FILE_LIMIT,
        DIFF_CHANGED_RUST_LINE_LIMIT,
    );
    assert!(
        matches!(&result, Err(message) if message.starts_with("partial_budget_invalid:")),
        "non-unicode override must fail closed as partial_budget_invalid, got {result:?}"
    );
}

#[test]
fn partial_budget_env_clamps_above_guard_with_disclosure() -> Result<(), String> {
    let resolved = partial_diff_budgets_from_env(
        Ok((DIFF_INDEX_FILE_LIMIT + 1).to_string()),
        Ok((DIFF_CHANGED_RUST_LINE_LIMIT + 1).to_string()),
        DIFF_INDEX_FILE_LIMIT,
        DIFF_CHANGED_RUST_LINE_LIMIT,
    )?;

    assert_eq!(resolved.file_budget, DIFF_INDEX_FILE_LIMIT);
    assert_eq!(resolved.line_budget, DIFF_CHANGED_RUST_LINE_LIMIT);
    assert_eq!(resolved.disclosures.len(), 2);
    for disclosure in &resolved.disclosures {
        assert!(
            disclosure.contains("clamped"),
            "clamp must be disclosed: {disclosure}"
        );
    }
    assert!(resolved.disclosures[0].contains(PARTIAL_DIFF_FILE_BUDGET_ENV));
    assert!(resolved.disclosures[1].contains(PARTIAL_DIFF_LINE_BUDGET_ENV));

    // A valid in-range override applies without disclosure.
    let resolved = partial_diff_budgets_from_env(
        Ok(" 50 ".to_string()),
        Ok("250".to_string()),
        DIFF_INDEX_FILE_LIMIT,
        DIFF_CHANGED_RUST_LINE_LIMIT,
    )?;
    assert_eq!(resolved.file_budget, 50);
    assert_eq!(resolved.line_budget, 250);
    assert!(resolved.disclosures.is_empty());
    Ok(())
}

#[test]
fn partial_budget_clamp_bounds_against_effective_limit_not_default() -> Result<(), String> {
    // When RIPR_MAX_DIFF_CHANGED_RUST_LINES raises the analysis-cost
    // limit, the partial-budget clamp must follow the effective limit,
    // not the built-in 2000 default (#3595 review): otherwise a CI runner
    // that raises the limit and the budget together still truncates the
    // partition back to the default ceiling and loses full-scope
    // evidence.
    let effective_max = diff_changed_rust_line_limit_from_env(Ok("2500".to_string()))?;
    assert_eq!(effective_max, 2500);

    // 2001 exceeds the 2000 default but sits inside the raised limit, so
    // it applies verbatim with no clamp disclosure.
    let resolved = partial_diff_budgets_from_env(
        Err(VarError::NotPresent),
        Ok((DIFF_CHANGED_RUST_LINE_LIMIT + 1).to_string()),
        DIFF_INDEX_FILE_LIMIT,
        effective_max,
    )?;
    assert_eq!(
        resolved.line_budget,
        DIFF_CHANGED_RUST_LINE_LIMIT + 1,
        "an override inside the raised limit must not clamp to the 2000 default"
    );
    assert!(resolved.disclosures.is_empty());

    // An override above the raised limit still clamps, to the raised
    // limit — never to the default.
    let clamped = partial_diff_budgets_from_env(
        Err(VarError::NotPresent),
        Ok("3000".to_string()),
        DIFF_INDEX_FILE_LIMIT,
        effective_max,
    )?;
    assert_eq!(clamped.line_budget, 2500);
    assert_eq!(clamped.disclosures.len(), 1);
    assert!(
        clamped.disclosures[0].contains("2500"),
        "clamp must bound against the raised limit: {:?}",
        clamped.disclosures[0]
    );
    Ok(())
}

#[test]
fn partition_identity_is_stable_for_same_inputs() -> Result<(), String> {
    let files = vec![
        changed_file("src/a.rs", 60, 0),
        changed_file("src/b.rs", 60, 0),
    ];
    let first = require_partial(
        select_partial_diff_partition(&files, &budgets(1, 100), ALL_LANGUAGES),
        "identity stability (first)",
    )?;
    let second = require_partial(
        select_partial_diff_partition(&files, &budgets(1, 100), ALL_LANGUAGES),
        "identity stability (second)",
    )?;

    assert_eq!(first.partition_identity, second.partition_identity);
    assert_eq!(first.diff_identity, second.diff_identity);
    assert!(
        first.partition_identity.len() == 64
            && first
                .partition_identity
                .chars()
                .all(|ch| ch.is_ascii_hexdigit() && !ch.is_ascii_uppercase()),
        "partition identity must be lowercase hex sha256: {}",
        first.partition_identity
    );
    Ok(())
}

#[test]
fn partition_identity_discriminates_budget_diff_and_version() -> Result<(), String> {
    let files = vec![
        changed_file("src/a.rs", 60, 0),
        changed_file("src/b.rs", 60, 0),
    ];
    let baseline = require_partial(
        select_partial_diff_partition(&files, &budgets(1, 100), ALL_LANGUAGES),
        "identity discrimination baseline",
    )?;

    let other_budget = require_partial(
        select_partial_diff_partition(&files, &budgets(1, 101), ALL_LANGUAGES),
        "different line budget",
    )?;
    assert_ne!(
        baseline.partition_identity, other_budget.partition_identity,
        "a different budget must produce a different identity"
    );

    let mut changed = files.clone();
    changed[0].added_lines[0].text = "let value = input + 2;".to_string();
    let other_diff = require_partial(
        select_partial_diff_partition(&changed, &budgets(1, 100), ALL_LANGUAGES),
        "different diff",
    )?;
    assert_ne!(
        baseline.partition_identity, other_diff.partition_identity,
        "a different diff must produce a different identity"
    );
    assert_ne!(
        baseline.diff_identity, other_diff.diff_identity,
        "diff identity must track diff content"
    );

    // A selection-version bump must produce a different identity even for
    // the same remaining inputs (canonical form, not a generic map
    // serialization whose key order is not guaranteed).
    let selected_sorted = baseline.selected_files.clone();
    let canonical = partition_canonical_form(
        &baseline.diff_identity,
        baseline.file_budget,
        baseline.line_budget,
        &selected_sorted,
    );
    assert_eq!(
        sha256_hex(canonical.as_bytes()),
        baseline.partition_identity,
        "the identity must be the sha256 of the canonical form"
    );
    // A test-only version string no release will use, so the replacement
    // stays a real change whatever the production version is.
    let bumped = canonical.replacen(
        PARTIAL_DIFF_SELECTION_VERSION,
        "partial-diff-test-only-bump",
        1,
    );
    assert_ne!(
        bumped, canonical,
        "the version bump must change the canonical form"
    );
    assert_ne!(
        sha256_hex(bumped.as_bytes()),
        baseline.partition_identity,
        "a selection-version bump must change the identity"
    );
    Ok(())
}

#[test]
fn partition_canonical_form_is_field_per_line_not_map_json() -> Result<(), String> {
    let canonical = partition_canonical_form(
        "sha256:abc",
        2,
        100,
        &["src/a.rs".to_string(), "src/b.rs".to_string()],
    );

    let lines: Vec<&str> = canonical.lines().collect();
    let expected = vec![
        format!("selection_version={PARTIAL_DIFF_SELECTION_VERSION}"),
        format!("language_tier_version={PARTIAL_DIFF_LANGUAGE_TIER_VERSION}"),
        "diff_identity=sha256:abc".to_string(),
        "file_budget=2".to_string(),
        "line_budget=100".to_string(),
        "selected=src/a.rs".to_string(),
        "selected=src/b.rs".to_string(),
    ];
    assert_eq!(lines, expected, "canonical form must be field-per-line");
    assert!(!canonical.contains('{') && !canonical.contains('['));
    assert!(!canonical.contains('\r'), "canonical form is LF-separated");
    Ok(())
}

#[test]
fn diff_identity_tracks_parsed_diff_content() -> Result<(), String> {
    let files = vec![changed_file("src/a.rs", 2, 1)];
    let identity = diff_identity_from_changed_files(&files);
    assert!(identity.starts_with("sha256:"), "got: {identity}");
    assert_eq!(identity, diff_identity_from_changed_files(&files));

    // File ordering in the diff does not change the identity.
    let multi_forward = vec![
        changed_file("src/a.rs", 1, 0),
        changed_file("src/b.rs", 1, 0),
    ];
    let multi_reversed = vec![
        changed_file("src/b.rs", 1, 0),
        changed_file("src/a.rs", 1, 0),
    ];
    assert_eq!(
        diff_identity_from_changed_files(&multi_forward),
        diff_identity_from_changed_files(&multi_reversed),
        "diff identity must not depend on diff file ordering"
    );
    Ok(())
}

#[test]
fn partial_scope_selects_matches_normalized_paths() -> Result<(), String> {
    let files = vec![
        changed_file("src/a.rs", 60, 0),
        changed_file("src/b.rs", 60, 0),
    ];
    let scope = require_partial(
        select_partial_diff_partition(&files, &budgets(1, 100), ALL_LANGUAGES),
        "selects helper",
    )?;

    assert!(scope.selects(Path::new("src/a.rs")));
    assert!(scope.selects(Path::new("./src/a.rs")));
    // A backslash is a separator on Windows only; on Unix `src\a.rs` is a
    // different file that this scope does not select (#15908).
    assert_eq!(scope.selects(Path::new("src\\a.rs")), !cfg!(unix));
    assert!(!scope.selects(Path::new("src/b.rs")));
    Ok(())
}

/// End-to-end: a diff over the default partial line budget but inside the
/// hard guards returns a `limited_partial_scope` result whose findings
/// cover exactly the selected partition — never a silent subset.
#[test]
fn analyze_diff_returns_limited_partial_scope_for_over_budget_diff() -> Result<(), String> {
    // Default line budget is 1_000; two 600-changed-line files exceed it
    // (1_200) while staying under the 2_000 hard guard.
    fn source(lines: usize, name: &str) -> String {
        let mut out = format!("pub fn {name}(x: i32) -> i32 {{\n    if x > 0 {{\n");
        for index in 0..lines.saturating_sub(7) {
            out.push_str(&format!("        let v{index} = x + {index};\n"));
        }
        out.push_str("        1\n    } else {\n        0\n    }\n}\n");
        out
    }
    fn new_file_diff(path: &str, content: &str) -> String {
        let mut out = format!(
            "diff --git a/{path} b/{path}\nnew file mode 100644\n--- /dev/null\n+++ b/{path}\n@@ -0,0 +1,{} @@\n",
            content.lines().count()
        );
        for line in content.lines() {
            out.push_str(&format!("+{line}\n"));
        }
        out
    }

    let root = temp_root("partial-scope-end-to-end")?;
    write(
        &root.join("Cargo.toml"),
        "[package]\nname='partial-scope'\nversion='0.1.0'\nedition='2024'\n",
    )?;
    let a_source = source(600, "alpha");
    let b_source = source(600, "beta");
    write(&root.join("src/a.rs"), &a_source)?;
    write(&root.join("src/b.rs"), &b_source)?;
    let diff_text = format!(
        "{}{}",
        new_file_diff("src/a.rs", &a_source),
        new_file_diff("src/b.rs", &b_source)
    );
    let changed_files = diff::parse_unified_diff(&diff_text);

    let result = RustAdapter.analyze_diff(
        &AnalysisOptions {
            root,
            base: None,
            diff_file: None,
            mode: AnalysisMode::Draft,
            resolved_subject_identity: None,
            open_rust_index_paths: Default::default(),
            include_unchanged_tests: true,
            resolve_tsconfig_paths: false,
            perl_facts_path: None,
            perl_producer_failure: None,
            git_timeout: None,
            git_candidate: None,
            production_like_targets: Default::default(),
            test_harnesses: Vec::new(),
            scip_index_path: None,
            scip_manifest_path: None,
        },
        &OraclePolicy::default(),
        &changed_files,
    )?;

    let scope = result
        .partial_scope
        .ok_or("over-budget diff must return a partial partition")?;
    let per_file_lines = a_source.lines().count();
    assert_eq!(scope.run_status, PartialDiffScope::RUN_STATUS);
    assert_eq!(scope.selected_files, vec!["src/a.rs".to_string()]);
    assert_eq!(scope.stop_reason, PartialDiffStopReason::LineBudget);
    assert_eq!(scope.selected_changed_lines, per_file_lines);
    assert_eq!(scope.uninspected_files_lower_bound, 1);
    assert_eq!(scope.uninspected_changed_lines_lower_bound, per_file_lines);
    assert_eq!(result.changed_files, 1);
    assert!(
        result.findings.iter().all(|finding| {
            finding
                .probe
                .location
                .file
                .to_string_lossy()
                .replace('\\', "/")
                .ends_with("src/a.rs")
        }),
        "findings must cover the selected partition only: {:?}",
        result.findings
    );
    Ok(())
}

#[test]
fn witnessed_no_path_limitation_does_not_claim_no_tests_found() {
    let mut finding = no_path_finding_with_infection_summary(
        super::NO_TESTS_INFECTION_SUMMARY,
        vec![
            "first evidence".to_string(),
            super::NO_TESTS_INFECTION_SUMMARY.to_string(),
        ],
    );

    replace_witnessed_no_path_infection_summary(&mut finding);

    assert_eq!(
        finding.ripr.infect.summary,
        super::NO_STATICALLY_REACHABLE_TEST_PATH_INFECTION_SUMMARY
    );
    assert!(
        finding
            .evidence
            .iter()
            .all(|line| line != super::NO_TESTS_INFECTION_SUMMARY),
        "witnessed limitations must not say no tests were found: {:?}",
        finding.evidence
    );
    assert!(
        finding
            .evidence
            .iter()
            .any(|line| line == super::NO_STATICALLY_REACHABLE_TEST_PATH_INFECTION_SUMMARY),
        "replacement evidence line should be preserved for renderers"
    );
}

#[test]
fn witnessed_no_path_limitation_preserves_other_infection_summaries() {
    let summary = "No reachable tests were found, so infection cannot be established";
    let mut finding = no_path_finding_with_infection_summary(summary, vec![summary.to_string()]);

    replace_witnessed_no_path_infection_summary(&mut finding);

    assert_eq!(finding.ripr.infect.summary, summary);
    assert_eq!(finding.evidence, vec![summary.to_string()]);
}

#[test]
fn cargo_binary_invocation_shape_is_conservative_and_deterministic() {
    assert!(is_cargo_binary_invocation(
        r#"let output = Command::new(env!("CARGO_BIN_EXE_worker"))
                .output().expect("binary output");
            assert!(output.status.success());"#
    ));
    assert!(is_cargo_binary_invocation(
        r#"Command::cargo_bin("worker").unwrap().assert().success();"#
    ));
    assert!(!is_cargo_binary_invocation(
        r#"Command::new("sh").arg("-c").output().unwrap();"#
    ));
    assert!(!is_cargo_binary_invocation(
        r#"let _binary = env!("CARGO_BIN_EXE_worker");
            Command::new("sh").status().unwrap();"#
    ));
    assert!(!is_cargo_binary_invocation(
        r#"assert!(output.stdout.contains("receipt:"));"#
    ));
}

#[test]
fn subprocess_limit_only_applies_to_binary_source_paths_and_integration_tests() -> Result<(), String>
{
    let mut index = RustIndex::default();
    index.push_test(TestFact {
        name: "cli_receipt".to_string(),
        file: PathBuf::from("tests/cli.rs"),
        start_line: 12,
        end_line: 18,
        body: r#"Command::new(env!("CARGO_BIN_EXE_worker")).output().unwrap();"#.into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        assertions: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    });
    let root = temp_root("subprocess-package")?;
    let paths = [
        "src/main.rs",
        "tests/cli.rs",
        "sibling/src/main.rs",
        "sibling/tests/cli.rs",
    ]
    .map(PathBuf::from);
    for path in &paths {
        write(&root.join(path), "")?;
    }
    for (path, name) in [("Cargo.toml", "worker"), ("sibling/Cargo.toml", "sibling")] {
        write(
            &root.join(path),
            &format!("[package]\nname='{name}'\nversion='0.1.0'\n"),
        )?;
    }
    index.workspace_authority = Some(
        crate::analysis::facts::WorkspaceRootAuthority::from_sources(
            &root,
            paths.iter().map(|p| (p, "")),
        ),
    );
    index.member_crates = crate::analysis::facts::member_crates::MemberCrates::new(&root);
    let report = |index: &RustIndex, path: &str| {
        let owner = root.join(path);
        let mentions = super::oracles::PropertyMacroMentionIndex::new(index, &root);
        let mut finding = no_path_finding_with_infection_summary("", Vec::new());
        if let Some(limit) = super::find_subprocess_binary_test(
            index,
            &owner,
            mentions.subprocess_package_filter(&owner),
            || mentions.always_built(index),
        ) {
            limit.record(&mut finding);
        }
        (finding.static_limit_kind, finding.evidence)
    };
    let limit = Some(StaticLimitKind::RustSubprocessBinaryReachUnresolved);
    let (kind, local) = report(&index, "src/main.rs");
    assert_eq!(kind, limit);
    let pointer = format!(
        "Where to inspect: {}:12 (cli_receipt)",
        Path::new("tests/cli.rs").display()
    );
    assert_eq!(local.last(), Some(&pointer));
    let (kind, foreign) = report(&index, "sibling/src/main.rs");
    assert_eq!(kind, limit);
    assert_eq!(foreign, local[..local.len() - 1]);
    assert!(is_binary_source_path(Path::new("src/main.rs")));
    // #21526: library sources in a binary-building package share the subprocess limit.
    assert_eq!(report(&index, "src/lib.rs").0, limit);

    // The sibling's path sorts before tests/cli.rs. A local witness
    // retains its pointer even in the presence of the earlier foreign test.
    let mut sibling = index.tests()[0].clone();
    sibling.file = PathBuf::from("sibling/tests/cli.rs");
    index.push_test(sibling);
    assert_eq!(report(&index, "src/main.rs"), (limit, local));

    for i in 0..2 {
        index.test_at_mut(i).file = PathBuf::from("src/lib.rs");
    }
    assert_eq!(report(&index, "src/main.rs").0, None);
    fs::remove_dir_all(root).map_err(|err| err.to_string())
}

fn changed_file(path: &str, added: usize, removed: usize) -> ChangedFile {
    ChangedFile {
        path: PathBuf::from(path),
        added_lines: changed_lines(added),
        removed_lines: changed_lines(removed),
    }
}

#[test]
fn generated_rust_paths_use_conservative_name_and_directory_rules() {
    for path in [
        "src/proto/generated.rs",
        "src/model.gen.rs",
        "src/model_generated.rs",
        "src/generated_model.rs",
        "src/bindings.rs",
        "src/schema.rs",
        "src/generated/model.rs",
        "src/gen/model.rs",
        "target/out/model.rs",
        "crates/api/src/gen/model.rs",
        "tools/gen/src/out/model.rs",
    ] {
        assert!(
            is_generated_rust_file(Path::new(path)),
            "expected generated Rust path: {path}"
        );
    }
    for path in [
        "src/lib.rs",
        "src/engine.rs",
        "tests/behavior.rs",
        "src/proto/generated/data.ts",
        "out/data.py",
        // #17527: the directory names only mark generated code below `src`.
        "regex-automata/tests/gen/dense/mod.rs",
        "crates/a/tests/generated/main.rs",
        "tools/gen/src/lib.rs",
        "tools/out/src/main.rs",
        "examples/gen/demo.rs",
    ] {
        assert!(
            !is_generated_rust_file(Path::new(path)),
            "unexpected generated Rust path: {path}"
        );
    }
}

#[test]
fn custom_generated_rust_patterns_match_names_and_repository_paths() {
    let patterns = vec!["*.gen.rs".to_string(), "src/generated/**/*.rs".to_string()];
    for path in [
        "src/proto/messages.gen.rs",
        "src/generated/model.rs",
        "src/generated/nested/model.rs",
    ] {
        assert!(
            is_generated_rust_file_with_patterns(Path::new(path), &patterns),
            "expected custom generated Rust path: {path}"
        );
    }
    for path in ["src/model.rs", "generated/model.py", "src/not-generated.rs"] {
        assert!(
            !is_generated_rust_file_with_patterns(Path::new(path), &patterns),
            "unexpected custom generated Rust path: {path}"
        );
    }
}

#[test]
fn generator_headers_and_cargo_vendor_crates_mark_rust_source_generated() -> Result<(), String> {
    let root = temp_root("generated-rust-source")?;
    let write = |path: &str, text: &str| -> Result<(), String> {
        let path = root.join(path);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|err| err.to_string())?;
        }
        fs::write(path, text).map_err(|err| err.to_string())
    };
    write(
        "src/pb/shop.v1.rs",
        "// This file is @generated by prost-build.\npub struct Order;\n",
    )?;
    write(
        "src/ffi.rs",
        "/* automatically generated by rust-bindgen 0.69.4 */\npub const A: u32 = 1;\n",
    )?;
    write(
        "src/api.rs",
        "#![allow(clippy::all)]\n// Code generated by protoc-gen-rust. DO NOT EDIT.\npub fn a() {}\n",
    )?;
    // A marker after a first line longer than a small read buffer.
    write(
        "src/licensed.rs",
        &format!("// {}\n// @generated\npub fn a() {{}}\n", "x".repeat(8192)),
    )?;
    write("vendor/serde/.cargo-checksum.json", "{}")?;
    write("vendor/serde/src/de/mod.rs", "pub fn f() {}\n")?;
    // Near misses stay analyzed: a marker in code or below the header
    // window, a `vendor` module without a checksum file.
    write(
        "src/marker.rs",
        "pub const MARKER: &str = \"@generated\";\n",
    )?;
    write(
        "src/late.rs",
        "//! Lint rules.\n\n\n\n\npub fn a() {}\n// @generated\n",
    )?;
    write("src/vendor/mod.rs", "pub fn seller() {}\n")?;
    write("src/lib.rs", "pub fn a() {}\n")?;

    let config = crate::config::RustLanguageConfig::default();
    let generated = GeneratedRustSources::for_repo(&root, &config);
    for path in [
        "src/pb/shop.v1.rs",
        "src/ffi.rs",
        "src/api.rs",
        "src/licensed.rs",
        "vendor/serde/src/de/mod.rs",
    ] {
        assert!(
            generated.contains(Path::new(path)),
            "expected generated or vendored Rust source: {path}"
        );
    }
    for path in [
        "src/marker.rs",
        "src/late.rs",
        "src/vendor/mod.rs",
        "src/lib.rs",
        "src/missing.rs",
    ] {
        assert!(
            !generated.contains(Path::new(path)),
            "unexpected generated Rust source: {path}"
        );
    }

    // A crate `cargo vendor` deleted is gone from disk; the diff's own
    // checksum change still marks its removed files vendored.
    let removed = |path: &str| ChangedFile {
        path: PathBuf::from(path),
        added_lines: Vec::new(),
        removed_lines: Vec::new(),
    };
    let diff = [
        removed("vendor/gone/.cargo-checksum.json"),
        removed("vendor/gone/src/lib.rs"),
    ];
    assert!(
        GeneratedRustSources::for_diff(&root, &crate::config::RustLanguageConfig::default(), &diff)
            .contains(Path::new("vendor/gone/src/lib.rs"))
    );
    assert!(
        !GeneratedRustSources::for_repo(&root, &crate::config::RustLanguageConfig::default())
            .contains(Path::new("vendor/gone/src/lib.rs"))
    );
    let _ = fs::remove_dir_all(&root);
    Ok(())
}

/// A committed-history check indexes HEAD bytes, so the header decision
/// must read HEAD bytes too: a marker added or removed only in the
/// working tree must not change which committed files are analyzed.
#[test]
fn generator_header_reads_the_committed_source_overlay() -> Result<(), String> {
    use crate::analysis::committed_source::{CommittedSourceOverlay, with_overlay};
    use std::sync::Arc;

    let root = temp_root("generated-rust-overlay")?;
    fs::create_dir_all(root.join("src")).map_err(|err| err.to_string())?;
    fs::write(root.join("src/pb.rs"), "pub fn edited() {}\n").map_err(|err| err.to_string())?;
    fs::write(root.join("src/hand.rs"), "// @generated\npub fn a() {}\n")
        .map_err(|err| err.to_string())?;
    let overlay = CommittedSourceOverlay::from_entries(
        &root,
        [
            ("src/pb.rs", Some(&b"// @generated\npub fn a() {}\n"[..])),
            ("src/hand.rs", Some(&b"pub fn a() {}\n"[..])),
        ],
    );
    with_overlay(Some(Arc::new(overlay)), || {
        let config = crate::config::RustLanguageConfig::default();
        let generated = GeneratedRustSources::for_repo(&root, &config);
        assert!(generated.contains(Path::new("src/pb.rs")));
        assert!(!generated.contains(Path::new("src/hand.rs")));
    });
    let _ = fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn committed_root_target_is_build_output_but_a_nested_target_module_is_not() {
    // #9277: only the repository-root `target/` is Cargo build output.
    assert!(is_generated_rust_file(Path::new(
        "target/debug/build/x/out.rs"
    )));
    assert!(is_generated_rust_file(Path::new("target/lib.rs")));
    assert!(!is_generated_rust_file(Path::new("src/target/mod.rs")));
    assert!(!is_generated_rust_file(Path::new(
        "crates/target/src/lib.rs"
    )));
    assert!(!is_generated_rust_file(Path::new("targets/lib.rs")));
}

#[test]
fn custom_generated_rust_patterns_are_additive_to_builtin_rules() {
    let patterns = vec!["src/custom/**/*.rs".to_string()];
    assert!(is_generated_rust_file_with_patterns(
        Path::new("src/schema.rs"),
        &patterns
    ));
    assert!(is_generated_rust_file_with_patterns(
        Path::new("src/custom/model.rs"),
        &patterns
    ));
}

#[test]
fn custom_generated_rust_patterns_bound_wildcard_backtracking() {
    let patterns = vec![
        "src/**/**/**/**/**/**/**/**/**/**/generated/*.gen.rs".to_string(),
        "*?*?*?*?*?*?*?*?*?*?*?*?*?*?*?*?*.rs".to_string(),
    ];
    assert!(is_generated_rust_file_with_patterns(
        Path::new("src/a/b/c/d/e/f/g/h/i/j/generated/messages.gen.rs"),
        &patterns
    ));
    assert!(is_generated_rust_file_with_patterns(
        Path::new("src/this_is_a_long_generated_file_name.rs"),
        &patterns
    ));
}

#[test]
fn partial_scope_identity_includes_skipped_generated_files() -> Result<(), String> {
    let analyzable = vec![
        changed_file("src/a.rs", 1, 0),
        changed_file("src/b.rs", 1, 0),
    ];
    let mut identity_a = analyzable.clone();
    identity_a.push(changed_file("src/generated.rs", 1, 0));
    let mut identity_b = analyzable.clone();
    identity_b.push(changed_file("src/schema.rs", 1, 0));

    let first = select_partial_diff_partition_with_identity(
        &analyzable,
        &identity_a,
        &budgets(1, 1),
        ALL_LANGUAGES,
    )
    .into_scope()?
    .ok_or_else(|| "two changed files exceed the partial budget".to_string())?;
    let second = select_partial_diff_partition_with_identity(
        &analyzable,
        &identity_b,
        &budgets(1, 1),
        ALL_LANGUAGES,
    )
    .into_scope()?
    .ok_or_else(|| "two changed files exceed the partial budget".to_string())?;

    assert_ne!(first.diff_identity, second.diff_identity);
    assert_ne!(first.partition_identity, second.partition_identity);
    Ok(())
}

fn changed_lines(count: usize) -> Vec<ChangedLine> {
    (1..=count)
        .map(|line| ChangedLine {
            line,
            text: "let value = input + 1;".to_string(),
            new_side_line: line,
        })
        .collect()
}

fn no_path_finding_with_infection_summary(summary: &str, evidence: Vec<String>) -> Finding {
    let stage = |state| StageEvidence::new(state, Confidence::Low, "stage");
    Finding {
        analysis_scope: crate::domain::AnalysisScope::Diff,
        confidence_basis: Vec::new(),
        id: "probe:src_lib.rs:predicate:test".to_string(),
        canonical_gap: None,
        probe: Probe {
            before_condition: None,
            id: ProbeId("probe:src_lib.rs:predicate:test".to_string()),
            location: SourceLocation::new("src/lib.rs", 2, 1),
            owner: Some(SymbolId("src/lib.rs::inner".to_string())),
            family: ProbeFamily::Predicate,
            delta: DeltaKind::Control,
            before: None,
            after: Some("if a >= b {".to_string()),
            expression: "if a >= b {".to_string(),
            expected_sinks: Vec::new(),
            required_oracles: Vec::new(),
        },
        class: ExposureClass::NoStaticPath,
        ripr: RiprEvidence {
            reach: stage(StageState::No),
            infect: StageEvidence::new(StageState::Unknown, Confidence::Low, summary),
            propagate: stage(StageState::Yes),
            reveal: RevealEvidence {
                observe: stage(StageState::No),
                discriminate: stage(StageState::No),
            },
        },
        confidence: 0.48,
        evidence,
        missing: Vec::new(),
        flow_sinks: Vec::new(),
        activation: ActivationEvidence::default(),
        stop_reasons: Vec::new(),
        related_tests_matched_total: None,
        related_tests: Vec::new(),
        recommended_next_step: None,
        language: None,
        language_status: None,
        owner_kind: None,
        static_limit_kind: None,
        changed_sink: None,
        observed_sink: None,
        oracle_alignment: None,
        alignment_reason: None,
        superseded_alignment_reason: None,
        source_currentness: crate::domain::SourceCurrentness::CandidateCurrent,
        base_line: None,
        base_file: None,
    }
}

fn changed_lib_rs_diff() -> Vec<ChangedFile> {
    diff::parse_unified_diff(
        "diff --git a/src/lib.rs b/src/lib.rs\n\
             --- a/src/lib.rs\n\
             +++ b/src/lib.rs\n\
             @@ -1,3 +1,3 @@\n\
             pub fn gate_state(flag: bool) -> bool {\n\
             -    if flag { true } else { false }\n\
             +    if flag { false } else { true }\n\
             }\n",
    )
}

fn analyze_diff_error_with_cancelled_token(root: PathBuf) -> Result<String, String> {
    // #1972: a token cancelled before analysis starts (e.g. an expired
    // physical refresh deadline) must surface as a prompt cooperative
    // cancellation error, not a completed or partial result.
    let token = cancellation::AnalysisCancellationToken::new();
    if !token.cancel(cancellation::AnalysisAbortKind::DeadlineExceeded) {
        return Err("test setup: deadline cancel must win on a fresh token".to_string());
    }
    let changed_files = changed_lib_rs_diff();
    let options = AnalysisOptions {
        root,
        base: None,
        diff_file: None,
        mode: AnalysisMode::Ready,
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
        include_unchanged_tests: true,
        resolve_tsconfig_paths: false,
        perl_facts_path: None,
        perl_producer_failure: None,
        git_timeout: None,
        git_candidate: None,
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
        scip_index_path: None,
        scip_manifest_path: None,
    };
    let policy = OraclePolicy::default();
    let result = cancellation::with_token(&token, || {
        RustAdapter.analyze_diff(&options, &policy, &changed_files)
    });
    match result {
        Err(error) => Ok(error),
        Ok(_) => Err("a pre-cancelled token must not produce a result".to_string()),
    }
}

#[test]
fn pre_cancelled_token_stops_the_diff_file_load_loop() -> Result<(), String> {
    // The changed file exists on disk, so it is selected into the index
    // working set; the load loop's per-file checkpoint is the first
    // checkpoint in program order and must surface the cancellation.
    let root = temp_root("cancel-load-loop")?;
    write(
        &root.join("Cargo.toml"),
        "[package]\nname='cancel-load'\nversion='0.1.0'\nedition='2024'\n",
    )?;
    write(
        &root.join("src/lib.rs"),
        "pub fn gate_state(flag: bool) -> bool {\n    if flag { true } else { false }\n}\n",
    )?;
    let error = analyze_diff_error_with_cancelled_token(root)?;
    if !error.contains("DeadlineExceeded") {
        return Err(format!(
            "expected a deadline-exceeded cancellation from the load loop, got: {error}"
        ));
    }
    Ok(())
}

#[test]
fn pre_cancelled_token_stops_the_classify_loop() -> Result<(), String> {
    // The changed file is absent from the on-disk workspace, so the index
    // working set is empty and the load loop never iterates; the first
    // checkpoint hit is the classify loop's per-file checkpoint.
    let root = temp_root("cancel-classify-loop")?;
    write(
        &root.join("Cargo.toml"),
        "[package]\nname='cancel-classify'\nversion='0.1.0'\nedition='2024'\n",
    )?;
    let error = analyze_diff_error_with_cancelled_token(root)?;
    if !error.contains("DeadlineExceeded") {
        return Err(format!(
            "expected a deadline-exceeded cancellation from the classify loop, got: {error}"
        ));
    }
    Ok(())
}

#[test]
fn diff_analysis_treats_cargo_benches_as_evidence_not_production() -> Result<(), String> {
    // #3283: benches/** is excluded from the repo production set today,
    // but the diff path seeds production probes from changed bench files
    // — harness plumbing (`iter!`, black_box, Ok(()) returns) generates
    // recursive obligations. A changed bench must stay indexed evidence
    // without seeding production findings, exactly like tests/**.
    let root = temp_root("benches-are-evidence")?;
    write(
        &root.join("Cargo.toml"),
        "[package]\nname='bench-role'\nversion='0.1.0'\nedition='2024'\n\n[[bench]]\nname='exposure'\nharness = false\n",
    )?;
    write(
        &root.join("src/lib.rs"),
        "pub fn price(amount: i32) -> i32 {\n    if amount > 100 { amount - 10 } else { amount }\n}\n",
    )?;
    write(
        &root.join("benches/exposure.rs"),
        "use criterion::Criterion;\nfn bench_price(c: &mut Criterion) {\n    c.bench_function(\"price\", |b| b.iter(|| price(120)));\n}\ncriterion_group!(benches, bench_price);\ncriterion_main!(benches);\n",
    )?;
    let changed_files = diff::parse_unified_diff(
        "diff --git a/src/lib.rs b/src/lib.rs\n\
         new file mode 100644\n\
         --- /dev/null\n\
         +++ b/src/lib.rs\n\
         @@ -0,0 +1,3 @@\n\
         +pub fn price(amount: i32) -> i32 {\n\
         +    if amount > 100 { amount - 10 } else { amount }\n\
         +}\n\
         diff --git a/benches/exposure.rs b/benches/exposure.rs\n\
         new file mode 100644\n\
         --- /dev/null\n\
         +++ b/benches/exposure.rs\n\
         @@ -0,0 +1,6 @@\n\
         +use criterion::Criterion;\n\
         +fn bench_price(c: &mut Criterion) {\n\
         +    c.bench_function(\"price\", |b| b.iter(|| price(120)));\n\
         +}\n\
         +criterion_group!(benches, bench_price);\n\
         +criterion_main!(benches);\n",
    );

    let result = RustAdapter.analyze_diff(
        &AnalysisOptions {
            root,
            base: None,
            diff_file: None,
            mode: AnalysisMode::Ready,
            resolved_subject_identity: None,
            open_rust_index_paths: Default::default(),
            include_unchanged_tests: true,
            resolve_tsconfig_paths: false,
            perl_facts_path: None,
            perl_producer_failure: None,
            git_timeout: None,
            git_candidate: None,
            production_like_targets: Default::default(),
            test_harnesses: Vec::new(),
            scip_index_path: None,
            scip_manifest_path: None,
        },
        &OraclePolicy::default(),
        &changed_files,
    )?;

    assert_eq!(
        result.changed_files, 2,
        "changed-file accounting must retain the bench file"
    );
    assert!(
        result.findings.iter().all(|finding| !finding
            .probe
            .location
            .file
            .to_string_lossy()
            .replace('\\', "/")
            .contains("benches/")),
        "bench harness plumbing must not become production probes: {:?}",
        result.findings
    );
    Ok(())
}

#[test]
fn diff_analysis_seeds_probes_for_changed_repo_automation_files() -> Result<(), String> {
    // `xtask/` is evidence role for repo-mode indexing, but a changed
    // automation file is reviewed behavior. Without the automation
    // exemption the whole diff counted as a changed Rust file yet
    // produced zero candidate lines and no disclosure (the 0.11 Rust
    // challenge p1745 case: 329 changed xtask lines, 0 probes). The
    // exemption must not reach xtask's own integration tests: an
    // unannotated helper under `xtask/tests/` stays evidence.
    let root = temp_root("xtask-automation-seeds")?;
    write(
        &root.join("Cargo.toml"),
        "[workspace]\nmembers = ['xtask']\nresolver = '2'\n",
    )?;
    write(
        &root.join("xtask/Cargo.toml"),
        "[package]\nname='xtask'\nversion='0.1.0'\nedition='2024'\n",
    )?;
    write(
        &root.join("xtask/src/main.rs"),
        "fn wedged(stuck: usize, limit: usize) -> bool {\n    stuck > limit\n}\nfn main() {\n    let _ = wedged(1, 0);\n}\n",
    )?;
    write(
        &root.join("xtask/tests/help.rs"),
        "fn rendered(ok: bool) -> &'static str {\n    if ok { \"out\" } else { \"err\" }\n}\n#[test]\nfn help_renders() {\n    assert_eq!(rendered(true), \"out\");\n}\n",
    )?;
    let changed_files = diff::parse_unified_diff(
        "diff --git a/xtask/src/main.rs b/xtask/src/main.rs\n\
         new file mode 100644\n\
         --- /dev/null\n\
         +++ b/xtask/src/main.rs\n\
         @@ -0,0 +1,6 @@\n\
         +fn wedged(stuck: usize, limit: usize) -> bool {\n\
         +    stuck > limit\n\
         +}\n\
         +fn main() {\n\
         +    let _ = wedged(1, 0);\n\
         +}\n\
         diff --git a/xtask/tests/help.rs b/xtask/tests/help.rs\n\
         new file mode 100644\n\
         --- /dev/null\n\
         +++ b/xtask/tests/help.rs\n\
         @@ -0,0 +1,7 @@\n\
         +fn rendered(ok: bool) -> &'static str {\n\
         +    if ok { \"out\" } else { \"err\" }\n\
         +}\n\
         +#[test]\n\
         +fn help_renders() {\n\
         +    assert_eq!(rendered(true), \"out\");\n\
         +}\n",
    );

    let result = RustAdapter.analyze_diff(
        &AnalysisOptions {
            root: root.clone(),
            base: None,
            diff_file: None,
            mode: AnalysisMode::Ready,
            resolved_subject_identity: None,
            open_rust_index_paths: Default::default(),
            include_unchanged_tests: true,
            resolve_tsconfig_paths: false,
            perl_facts_path: None,
            perl_producer_failure: None,
            git_timeout: None,
            git_candidate: None,
            production_like_targets: Default::default(),
            test_harnesses: Vec::new(),
            scip_index_path: None,
            scip_manifest_path: None,
        },
        &OraclePolicy::default(),
        &changed_files,
    )?;

    assert_eq!(result.changed_files, 2);
    assert!(
        result.candidate_line_count > 0,
        "a changed automation file must seed candidate lines"
    );
    assert!(
        result.findings.iter().any(|finding| finding
            .probe
            .location
            .file
            .to_string_lossy()
            .replace('\\', "/")
            .ends_with("xtask/src/main.rs")
            && finding.probe.location.line == 2),
        "the changed xtask predicate must become a probe: {:?}",
        result.findings
    );
    assert!(
        result.findings.iter().all(|finding| !finding
            .probe
            .location
            .file
            .to_string_lossy()
            .replace('\\', "/")
            .contains("xtask/tests/")),
        "xtask integration-test helpers must stay evidence: {:?}",
        result.findings
    );
    fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
    Ok(())
}

#[test]
fn diff_analysis_seeds_probes_for_changed_build_scripts() -> Result<(), String> {
    // A root `build.rs` has no `src` component, so repo mode keeps it
    // out of the production set. A changed one used to count as a
    // changed Rust file with zero candidate lines and no disclosure.
    let root = temp_root("build-script-seeds")?;
    write(
        &root.join("Cargo.toml"),
        "[package]\nname='sample'\nversion='0.1.0'\nedition='2024'\n",
    )?;
    write(&root.join("src/lib.rs"), "pub fn value() -> u32 { 1 }\n")?;
    write(
        &root.join("build.rs"),
        "fn wants_rerun(stamp: u64, limit: u64) -> bool {\n    stamp > limit\n}\nfn main() {\n    let _ = wants_rerun(1, 0);\n}\n",
    )?;
    let changed_files = diff::parse_unified_diff(
        "diff --git a/build.rs b/build.rs\n\
         new file mode 100644\n\
         --- /dev/null\n\
         +++ b/build.rs\n\
         @@ -0,0 +1,6 @@\n\
         +fn wants_rerun(stamp: u64, limit: u64) -> bool {\n\
         +    stamp > limit\n\
         +}\n\
         +fn main() {\n\
         +    let _ = wants_rerun(1, 0);\n\
         +}\n",
    );

    let result = RustAdapter.analyze_diff(
        &AnalysisOptions {
            root: root.clone(),
            base: None,
            diff_file: None,
            mode: AnalysisMode::Ready,
            resolved_subject_identity: None,
            open_rust_index_paths: Default::default(),
            include_unchanged_tests: true,
            resolve_tsconfig_paths: false,
            perl_facts_path: None,
            perl_producer_failure: None,
            git_timeout: None,
            git_candidate: None,
            production_like_targets: Default::default(),
            test_harnesses: Vec::new(),
            scip_index_path: None,
            scip_manifest_path: None,
        },
        &OraclePolicy::default(),
        &changed_files,
    )?;

    assert_eq!(result.changed_files, 1);
    assert!(
        result.findings.iter().any(|finding| finding
            .probe
            .location
            .file
            .to_string_lossy()
            .replace('\\', "/")
            .ends_with("build.rs")
            && finding.probe.location.line == 2),
        "the changed build-script predicate must become a probe: {:?}",
        result.findings
    );
    fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
    Ok(())
}

#[test]
fn diff_analysis_seeds_declared_lib_root_outside_src_with_its_tests() -> Result<(), String> {
    // `[lib] path = "lib/odd.rs"` has no `src` component. A change there
    // used to report one changed file, zero candidate lines and a
    // complete analysis; Draft narrowing also dropped the package's
    // tests, so even a seeded probe read as `no_static_path`.
    let root = temp_root("declared-lib-root")?;
    write(
        &root.join("Cargo.toml"),
        "[package]\nname='odd'\nversion='0.1.0'\nedition='2021'\n[lib]\npath='lib/odd.rs'\n",
    )?;
    write(
        &root.join("lib/odd.rs"),
        "pub fn discount(total: u32) -> u32 {\n    if total > 100 { total - 10 } else { total }\n}\n",
    )?;
    write(
        &root.join("tests/t.rs"),
        "#[test]\nfn discount_applies() {\n    assert_eq!(odd::discount(150), 140);\n}\n",
    )?;
    let changed_files = diff::parse_unified_diff(
        "diff --git a/lib/odd.rs b/lib/odd.rs\n\
         --- a/lib/odd.rs\n\
         +++ b/lib/odd.rs\n\
         @@ -1,3 +1,3 @@\n\
          pub fn discount(total: u32) -> u32 {\n\
         -    if total >= 100 { total - 10 } else { total }\n\
         +    if total > 100 { total - 10 } else { total }\n\
          }\n",
    );

    let result = RustAdapter.analyze_diff(
        &AnalysisOptions {
            root: root.clone(),
            base: None,
            diff_file: None,
            mode: AnalysisMode::Draft,
            resolved_subject_identity: None,
            open_rust_index_paths: Default::default(),
            include_unchanged_tests: true,
            resolve_tsconfig_paths: false,
            perl_facts_path: None,
            perl_producer_failure: None,
            git_timeout: None,
            git_candidate: None,
            production_like_targets: Default::default(),
            test_harnesses: Vec::new(),
            scip_index_path: None,
            scip_manifest_path: None,
        },
        &OraclePolicy::default(),
        &changed_files,
    )?;

    assert_eq!(result.changed_files, 1);
    let finding = result
        .findings
        .iter()
        .find(|finding| {
            finding
                .probe
                .location
                .file
                .to_string_lossy()
                .replace('\\', "/")
                .ends_with("lib/odd.rs")
        })
        .ok_or_else(|| {
            format!(
                "the changed lib-root predicate must become a probe: {:?}",
                result.findings
            )
        })?;
    assert!(
        finding
            .related_tests
            .iter()
            .any(|test| test.name == "discount_applies"),
        "the package's integration test must stay in the Draft index: {:?}",
        finding.related_tests
    );
    fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
    Ok(())
}

/// Runs a Draft diff analysis over `diff` in `root` (#4435 fixtures).
fn module_graph_diff(
    root: &Path,
    diff: &str,
) -> Result<crate::analysis::language::LanguageDiffResult, String> {
    RustAdapter.analyze_diff(
        &AnalysisOptions {
            root: root.to_path_buf(),
            base: None,
            diff_file: None,
            mode: AnalysisMode::Draft,
            resolved_subject_identity: None,
            open_rust_index_paths: Default::default(),
            include_unchanged_tests: true,
            resolve_tsconfig_paths: false,
            perl_facts_path: None,
            perl_producer_failure: None,
            git_timeout: None,
            git_candidate: None,
            production_like_targets: Default::default(),
            test_harnesses: Vec::new(),
            scip_index_path: None,
            scip_manifest_path: None,
        },
        &OraclePolicy::default(),
        &diff::parse_unified_diff(diff),
    )
}

/// A one-line predicate change in `path`, from `>=` to `>`.
fn predicate_change_diff(path: &str) -> String {
    format!(
        "diff --git a/{path} b/{path}\n\
             --- a/{path}\n\
             +++ b/{path}\n\
             @@ -1,3 +1,3 @@\n \
             pub fn discount(total: u32) -> u32 {{\n\
             -    if total >= 100 {{ total - 10 }} else {{ total }}\n\
             +    if total > 100 {{ total - 10 }} else {{ total }}\n \
             }}\n"
    )
}

const DISCOUNT_SOURCE: &str =
    "pub fn discount(total: u32) -> u32 {\n    if total > 100 { total - 10 } else { total }\n}\n";

/// Root-relative finding anchors (the adapter reports them anchored).
fn finding_files(
    root: &Path,
    result: &crate::analysis::language::LanguageDiffResult,
) -> Vec<String> {
    result
        .findings
        .iter()
        .map(|finding| {
            let file = &finding.probe.location.file;
            file.strip_prefix(root)
                .unwrap_or(file)
                .to_string_lossy()
                .replace('\\', "/")
        })
        .collect()
}

fn orphan_limitation_paths(result: &crate::analysis::language::LanguageDiffResult) -> Vec<String> {
    result
        .limitations
        .iter()
        .filter(|limitation| {
            limitation
                .bounded_detail
                .as_deref()
                .is_some_and(|detail| detail.contains("No Cargo target's module tree"))
        })
        .filter_map(|limitation| limitation.path.clone())
        .collect()
}

#[test]
fn diff_analysis_skips_src_file_no_module_declares() -> Result<(), String> {
    // #4435: `src/unused.rs` sits in the source layout, but no `mod`
    // names it, so rustc never compiles it. The declared sibling in the
    // same diff is the positive control.
    let root = temp_root("module-graph-src-orphan")?;
    write(
        &root.join("Cargo.toml"),
        "[package]\nname='shop'\nversion='0.1.0'\nedition='2021'\n",
    )?;
    write(&root.join("src/lib.rs"), "pub mod used;\n")?;
    write(&root.join("src/used.rs"), DISCOUNT_SOURCE)?;
    write(&root.join("src/unused.rs"), DISCOUNT_SOURCE)?;
    let diff = format!(
        "{}{}",
        predicate_change_diff("src/used.rs"),
        predicate_change_diff("src/unused.rs")
    );

    let result = module_graph_diff(&root, &diff)?;

    let files = finding_files(&root, &result);
    assert!(
        files.iter().any(|file| file == "src/used.rs"),
        "the declared module must seed: {files:?}"
    );
    assert!(
        !files.iter().any(|file| file == "src/unused.rs"),
        "an undeclared src file must not seed: {files:?}"
    );
    assert_eq!(orphan_limitation_paths(&result), vec!["src/unused.rs"]);
    fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
    Ok(())
}

/// The related test names of the finding anchored in `file`.
fn related_test_names(
    root: &Path,
    result: &crate::analysis::language::LanguageDiffResult,
    file: &str,
) -> Vec<String> {
    result
        .findings
        .iter()
        .filter(|finding| {
            let path = &finding.probe.location.file;
            path.strip_prefix(root)
                .unwrap_or(path)
                .to_string_lossy()
                .replace('\\', "/")
                == file
        })
        .flat_map(|finding| finding.related_tests.iter().map(|test| test.name.clone()))
        .collect()
}

const ORPHAN_TEST_SOURCE: &str = "use crate::used::discount;\n\n#[test]\nfn discount_applies() {\n    assert_eq!(discount(150), 140);\n}\n";

#[test]
fn diff_analysis_ignores_tests_in_a_file_no_module_declares() -> Result<(), String> {
    // #6965: `src/used_tests.rs` pins the changed function, but no `mod`
    // names it, so rustc never compiles it and its test never runs.
    // Declaring the same file (the control) restores the relation.
    for declared in [false, true] {
        let root = temp_root(if declared {
            "module-graph-declared-test-file"
        } else {
            "module-graph-orphan-test-file"
        })?;
        write(
            &root.join("Cargo.toml"),
            "[package]\nname='shop'\nversion='0.1.0'\nedition='2021'\n",
        )?;
        // The orphan's lib spells the declaration only in a comment,
        // which must not spare it the walk (#6984 review).
        let lib = if declared {
            "pub mod used;\n\n#[cfg(test)]\nmod used_tests;\n"
        } else {
            "pub mod used;\n\n// #[cfg(test)]\n// mod used_tests;\n"
        };
        write(&root.join("src/lib.rs"), lib)?;
        write(&root.join("src/used.rs"), DISCOUNT_SOURCE)?;
        write(&root.join("src/used_tests.rs"), ORPHAN_TEST_SOURCE)?;

        let result = module_graph_diff(&root, &predicate_change_diff("src/used.rs"))?;

        let related = related_test_names(&root, &result, "src/used.rs");
        assert_eq!(
            related.iter().any(|name| name == "discount_applies"),
            declared,
            "declared={declared}: {related:?}"
        );
        fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
    }
    Ok(())
}

#[test]
fn diff_analysis_ignores_an_orphan_under_a_src_tests_module_directory() -> Result<(), String> {
    // #6979: `src/tests/` is a module directory, not a Cargo test target.
    // `src/tests/mod.rs` never declares `used_tests`, so rustc never
    // compiles `src/tests/used_tests.rs`. The layout owner must be the
    // package (manifest beside `src/`), not `src/` itself, or the walk
    // finds no manifest there and fails closed. Declaring the file in
    // `src/tests/mod.rs` (the control) restores the relation.
    for declared in [false, true] {
        let root = temp_root(if declared {
            "module-graph-declared-src-tests-file"
        } else {
            "module-graph-orphan-src-tests-file"
        })?;
        write(
            &root.join("Cargo.toml"),
            "[package]\nname='shop'\nversion='0.1.0'\nedition='2021'\n",
        )?;
        write(
            &root.join("src/lib.rs"),
            "pub mod used;\n\n#[cfg(test)]\nmod tests;\n",
        )?;
        write(&root.join("src/used.rs"), DISCOUNT_SOURCE)?;
        let tests_mod = if declared { "mod used_tests;\n" } else { "" };
        write(&root.join("src/tests/mod.rs"), tests_mod)?;
        write(&root.join("src/tests/used_tests.rs"), ORPHAN_TEST_SOURCE)?;

        let result = module_graph_diff(&root, &predicate_change_diff("src/used.rs"))?;

        let related = related_test_names(&root, &result, "src/used.rs");
        assert_eq!(
            related.iter().any(|name| name == "discount_applies"),
            declared,
            "declared={declared}: {related:?}"
        );
        fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
    }
    Ok(())
}

#[test]
fn diff_analysis_ignores_tests_in_a_declared_test_target_cargo_skips() -> Result<(), String> {
    // #8016: `tests/x.rs` pins the changed function, but its `[[test]]`
    // entry keeps `cargo test` from running it. The empty entry (the
    // control) is a normal target and keeps the relation.
    let test_source = "use shop::used::discount;\n\n#[test]\nfn discount_applies() {\n    assert_eq!(discount(150), 140);\n}\n\nfn main() {}\n";
    for (label, key, runs) in [
        ("control", "", true),
        ("test-false", "test = false\n", false),
        ("harness-false", "harness = false\n", false),
        (
            "required-features",
            "required-features = [\"never\"]\n",
            false,
        ),
    ] {
        let root = temp_root(&format!("skipped-test-target-{label}"))?;
        write(
            &root.join("Cargo.toml"),
            &format!(
                "[package]\nname='shop'\nversion='0.1.0'\nedition='2021'\n\n[workspace]\n\n[features]\nnever = []\n\n[[test]]\nname = \"x\"\n{key}"
            ),
        )?;
        write(&root.join("src/lib.rs"), "pub mod used;\n")?;
        write(&root.join("src/used.rs"), DISCOUNT_SOURCE)?;
        write(&root.join("tests/x.rs"), test_source)?;

        let result = module_graph_diff(&root, &predicate_change_diff("src/used.rs"))?;

        let related = related_test_names(&root, &result, "src/used.rs");
        assert_eq!(
            related.iter().any(|name| name == "discount_applies"),
            runs,
            "{label}: {related:?}"
        );
        fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
    }
    Ok(())
}

fn skipped_target_fixture(name: &str, key: &str, test_path: &str) -> Result<PathBuf, String> {
    let root = temp_root(name)?;
    write(
        &root.join("Cargo.toml"),
        &format!(
            "[package]\nname='shop'\nversion='0.1.0'\nedition='2021'\n\n[workspace]\n\n[[test]]\nname = \"old\"\npath = \"{test_path}\"\n{key}"
        ),
    )?;
    write(
        &root.join("src/lib.rs"),
        "pub mod used;\n\n#[cfg(test)]\nmod unit {\n    #[test]\n    fn lib_test() {}\n}\n",
    )?;
    write(&root.join("src/used.rs"), DISCOUNT_SOURCE)?;
    write(
        &root.join("tests/old.rs"),
        "#[test]\nfn old_test() {}\n\nfn main() {}\n",
    )?;
    Ok(root)
}

use super::{cargo_skipped_test_files, contains_bytes};
use std::collections::BTreeSet;

fn skipped_files(
    root: &Path,
    harnesses: &[crate::config::TestHarnessRegistration],
) -> Result<BTreeSet<String>, String> {
    let loaded = [
        "src/lib.rs",
        "tests/old.rs",
        "src/main.rs",
        "build.rs",
        "src/bin/tool.rs",
    ]
    .iter()
    .filter(|file| root.join(file).is_file())
    .map(|file| {
        fs::read(root.join(file))
            .map(|bytes| (PathBuf::from(file), bytes))
            .map_err(|err| err.to_string())
    })
    .collect::<Result<Vec<_>, _>>()?;
    Ok(cargo_skipped_test_files(
        root,
        harnesses,
        &loaded,
        &|bytes| contains_bytes(bytes, b"test"),
    ))
}

#[test]
fn skipped_target_sharing_a_live_library_source_keeps_the_library_tests() -> Result<(), String> {
    // #8016 review: `[[test]] path = "src/lib.rs"; test = false` is
    // skipped, but `cargo test --lib` still runs the library's tests.
    let root = skipped_target_fixture("skipped-target-shares-lib", "test = false\n", "src/lib.rs")?;
    assert!(skipped_files(&root, &[])?.is_empty());
    for crate_root in ["src/main.rs", "build.rs", "src/bin/tool.rs"] {
        let name = format!("skipped-target-shares-{}", crate_root.replace('/', "-"));
        let shared = skipped_target_fixture(&name, "test = false\n", crate_root)?;
        write(
            &shared.join(crate_root),
            "#[test]\nfn root_test() {}\n\nfn main() {}\n",
        )?;
        assert!(skipped_files(&shared, &[])?.is_empty(), "{crate_root}");
        fs::remove_dir_all(shared).map_err(|error| format!("remove fixture: {error}"))?;
    }
    let own = skipped_target_fixture("skipped-target-own-file", "test = false\n", "tests/old.rs")?;
    assert_eq!(
        skipped_files(&own, &[])?,
        BTreeSet::from(["tests/old.rs".to_string()])
    );
    fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
    fs::remove_dir_all(own).map_err(|error| format!("remove fixture: {error}"))?;
    Ok(())
}

#[test]
fn an_unrelated_harness_registration_does_not_spare_a_harness_off_target() -> Result<(), String> {
    use crate::config::{TestHarnessAdapter, TestHarnessKind, TestHarnessRegistration};
    let root = skipped_target_fixture(
        "skipped-target-registration",
        "harness = false\n",
        "tests/old.rs",
    )?;
    let registration = |target: &str| TestHarnessRegistration {
        registration_id: "mimic".to_string(),
        target: PathBuf::from(target),
        kind: TestHarnessKind::CustomHarnessTarget,
        adapter: TestHarnessAdapter::LibtestMimicV1,
        marker: "trial".to_string(),
    };
    let skipped = BTreeSet::from(["tests/old.rs".to_string()]);
    assert_eq!(
        skipped_files(&root, &[registration("tests/mimic.rs")])?,
        skipped
    );
    assert!(skipped_files(&root, &[registration("tests/old.rs")])?.is_empty());
    fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
    Ok(())
}

#[test]
fn a_dirty_manifest_stands_the_skip_pass_down() -> Result<(), String> {
    use crate::analysis::committed_source::{CommittedSourceOverlay, with_overlay};
    use std::sync::Arc;
    let root = skipped_target_fixture("skipped-target-dirty", "test = false\n", "tests/old.rs")?;
    let overlay = CommittedSourceOverlay::from_entries(
        &root,
        [("Cargo.toml", Some(&b"[package]\nname='shop'\n"[..]))],
    );
    let stood_down = with_overlay(Some(Arc::new(overlay)), || skipped_files(&root, &[]))?;
    assert!(stood_down.is_empty(), "{stood_down:?}");
    assert_eq!(skipped_files(&root, &[])?.len(), 1);
    fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
    Ok(())
}

#[test]
fn diff_analysis_ignores_a_new_test_file_whose_mod_was_forgotten() -> Result<(), String> {
    // #6984 review: the diff adds `src/used_tests.rs` beside the changed
    // function but no `mod` declares it, so it never compiles. Its own
    // orphan check stops its probes; its tests must not relate to
    // `src/used.rs` either. Declaring it (the control) relates them.
    for declared in [false, true] {
        let root = temp_root(if declared {
            "module-graph-declared-new-test-file"
        } else {
            "module-graph-orphan-new-test-file"
        })?;
        write(
            &root.join("Cargo.toml"),
            "[package]\nname='shop'\nversion='0.1.0'\nedition='2021'\n",
        )?;
        let lib = if declared {
            "pub mod used;\n\n#[cfg(test)]\nmod used_tests;\n"
        } else {
            "pub mod used;\n"
        };
        write(&root.join("src/lib.rs"), lib)?;
        write(&root.join("src/used.rs"), DISCOUNT_SOURCE)?;
        write(&root.join("src/used_tests.rs"), ORPHAN_TEST_SOURCE)?;
        let added = ORPHAN_TEST_SOURCE
            .lines()
            .map(|line| format!("+{line}\n"))
            .collect::<String>();
        let diff = format!(
            "{}diff --git a/src/used_tests.rs b/src/used_tests.rs\n\
                 new file mode 100644\n\
                 --- /dev/null\n\
                 +++ b/src/used_tests.rs\n\
                 @@ -0,0 +1,{} @@\n{added}",
            predicate_change_diff("src/used.rs"),
            ORPHAN_TEST_SOURCE.lines().count(),
        );

        let result = module_graph_diff(&root, &diff)?;

        let related = related_test_names(&root, &result, "src/used.rs");
        assert_eq!(
            related.iter().any(|name| name == "discount_applies"),
            declared,
            "declared={declared}: {related:?}"
        );
        fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
    }
    Ok(())
}

#[test]
fn a_changed_orphan_opted_in_as_production_like_stays_indexed() {
    // #6984 review: an opted-in target seeds probes even when no module
    // tree reaches it, so dropping it would leave those probes without
    // owners (a false `no_static_path`). Without the opt-in it drops.
    let file = PathBuf::from("src/support.rs");
    let loaded = vec![(file.clone(), b"#[test]\nfn check() {}\n".to_vec())];
    for opted_in in [false, true] {
        let mut context = crate::analysis::workspace::SourceRoleContext::empty();
        context.module_graph_orphans.insert(file.clone());
        if opted_in {
            context.production_like_targets.insert(file.clone());
        }
        let kept = super::drop_unreached_test_files(
            Path::new("/nonexistent-ripr-root"),
            &context,
            std::slice::from_ref(&file),
            &[],
            loaded.clone(),
        );
        assert_eq!(kept.len(), usize::from(opted_in), "opted_in={opted_in}");
    }
}

#[test]
fn the_unreached_test_file_pass_stores_its_module_scans() -> Result<(), String> {
    // #11613: the pass parsed every file that declares a module on every
    // check. The next check finds each unchanged one in the stored bundle.
    use crate::analysis::seam_cache::{RepoModuleTreeScanCache, module_tree_scan_key};
    let root = std::env::temp_dir().join(format!(
        "ripr-mention-scans-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos()
    ));
    let files = [
        (
            "Cargo.toml",
            "[package]\nname = \"x\"\nversion = \"0.1.0\"\n",
        ),
        ("src/lib.rs", "mod a;\n"),
        ("src/a.rs", "#[test]\nfn check() {}\n"),
        // No target reaches these two, so only this pass reads them.
        ("src/lost.rs", "mod gone;\n#[test]\nfn lost() {}\n"),
        ("src/plain.rs", "#[test]\nfn plain() {}\n"),
    ];
    fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    for (path, text) in files {
        fs::write(root.join(path), text).map_err(|error| error.to_string())?;
    }
    let loaded = files[1..]
        .iter()
        .map(|(path, text)| (PathBuf::from(path), text.as_bytes().to_vec()))
        .collect::<Vec<_>>();
    let kept = super::drop_unreached_test_files(
        &root,
        &crate::analysis::workspace::SourceRoleContext::empty(),
        &[],
        &[],
        loaded,
    );
    let stored = RepoModuleTreeScanCache::at(&root).load();
    let _ = fs::remove_dir_all(&root);
    // Control: the pass read the declarations.
    let kept = kept
        .iter()
        .map(|(path, _)| path.to_string_lossy().replace('\\', "/"))
        .collect::<Vec<_>>();
    assert_eq!(kept, ["src/lib.rs", "src/a.rs"]);
    let (_, declares) = files[3];
    assert_eq!(
        stored.get(&module_tree_scan_key(declares)),
        Some(&crate::analysis::syntax::rust_module_tree_scan(declares))
    );
    // A file that spells no module edge needs no scan and stores none.
    assert_eq!(stored.get(&module_tree_scan_key(files[4].1)), None);
    Ok(())
}

/// #8629: the pass read the workspace manifest three times for every file of
/// `tests/`, although the edition belongs to the package.
#[test]
fn the_unreached_test_file_pass_reads_an_inherited_edition_once() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-inherited-edition-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos()
    ));
    fs::create_dir_all(root.join("a/tests")).map_err(|error| error.to_string())?;
    let mut files = vec![
        (
            "Cargo.toml".to_string(),
            "[workspace]\nmembers = [\"a\"]\n[workspace.package]\nedition = \"2021\"\n",
        ),
        (
            "a/Cargo.toml".to_string(),
            "[package]\nname = \"a\"\nversion = \"0.1.0\"\nedition.workspace = true\n\
             [[test]]\nname = \"t0\"\n",
        ),
    ];
    files.extend((0..6).map(|n| (format!("a/tests/t{n}.rs"), "#[test]\nfn check() {}\n")));
    for (path, text) in &files {
        fs::write(root.join(path), text).map_err(|error| error.to_string())?;
    }
    let loaded = files[2..]
        .iter()
        .map(|(path, text)| (PathBuf::from(path), text.as_bytes().to_vec()))
        .collect::<Vec<_>>();
    let before = super::EDITION_LOOKUPS.with(std::cell::Cell::get);
    let kept = super::drop_unreached_test_files(
        &root,
        &crate::analysis::workspace::SourceRoleContext::empty(),
        &[],
        &[],
        loaded,
    );
    let lookups = super::EDITION_LOOKUPS.with(std::cell::Cell::get) - before;
    let _ = fs::remove_dir_all(&root);
    assert_eq!(kept.len(), 6, "edition 2021 discovers every test file");
    assert_eq!(lookups, 1, "one package, one lookup");
    Ok(())
}

#[test]
fn an_unreached_file_of_quickcheck_tests_drops() {
    // #6984 review: `#[quickcheck]` is a built-in test attribute that
    // never spells `test`. A file without any test attribute stays.
    let file = PathBuf::from("src/props.rs");
    let mut context = crate::analysis::workspace::SourceRoleContext::empty();
    context.module_graph_orphans.insert(file.clone());
    for (source, kept) in [
        (
            &b"#[quickcheck]\nfn holds(x: u32) -> bool { x == x }\n"[..],
            0,
        ),
        (&b"#[inline]\nfn holds(x: u32) -> bool { x == x }\n"[..], 1),
    ] {
        let loaded = vec![(file.clone(), source.to_vec())];
        let remaining = super::drop_unreached_test_files(
            Path::new("/nonexistent-ripr-root"),
            &context,
            std::slice::from_ref(&file),
            &[],
            loaded,
        );
        assert_eq!(remaining.len(), kept);
    }
}

#[test]
fn an_unreached_file_of_registered_attribute_tests_drops() {
    // #6984 review: a registered marker that never spells `test` still
    // marks the file as holding tests. Without the registration the
    // file holds no tests and stays.
    let file = PathBuf::from("tests/contracts.rs");
    let loaded = vec![(file.clone(), b"#[myco::spec]\nfn check() {}\n".to_vec())];
    let harness = crate::config::TestHarnessRegistration {
        registration_id: "contracts".to_string(),
        target: file.clone(),
        kind: crate::config::TestHarnessKind::RegisteredAttribute,
        adapter: crate::config::TestHarnessAdapter::ExactAttributeV1,
        marker: "myco::spec".to_string(),
    };
    let mut context = crate::analysis::workspace::SourceRoleContext::empty();
    context.module_graph_orphans.insert(file.clone());
    for registered in [false, true] {
        let harnesses = if registered {
            vec![harness.clone()]
        } else {
            Vec::new()
        };
        let kept = super::drop_unreached_test_files(
            Path::new("/nonexistent-ripr-root"),
            &context,
            std::slice::from_ref(&file),
            &harnesses,
            loaded.clone(),
        );
        assert_eq!(
            kept.len(),
            usize::from(!registered),
            "registered={registered}"
        );
    }
}

#[test]
fn diff_analysis_ignores_integration_tests_autotests_false_leaves_unbuilt() -> Result<(), String> {
    // #6965: with `autotests = false` Cargo builds only declared test
    // targets. `tests/unbuilt.rs` is never built; `tests/registered.rs`
    // is declared by name alone and keeps its default path.
    let root = temp_root("module-graph-autotests-off")?;
    write(
        &root.join("Cargo.toml"),
        "[package]\nname='shop'\nversion='0.1.0'\nedition='2021'\nautotests=false\n\n[[test]]\nname='registered'\n",
    )?;
    write(&root.join("src/lib.rs"), "pub mod used;\n")?;
    write(&root.join("src/used.rs"), DISCOUNT_SOURCE)?;
    write(
        &root.join("tests/unbuilt.rs"),
        "use shop::used::discount;\n\n#[test]\nfn discount_applies_unbuilt() {\n    assert_eq!(discount(150), 140);\n}\n",
    )?;
    write(
        &root.join("tests/registered.rs"),
        "use shop::used::discount;\n\n#[test]\nfn discount_applies_registered() {\n    assert_eq!(discount(150), 140);\n}\n",
    )?;

    let result = module_graph_diff(&root, &predicate_change_diff("src/used.rs"))?;

    let related = related_test_names(&root, &result, "src/used.rs");
    assert!(
        related
            .iter()
            .any(|name| name == "discount_applies_registered"),
        "the declared test target must relate: {related:?}"
    );
    assert!(
        !related
            .iter()
            .any(|name| name == "discount_applies_unbuilt"),
        "a test autotests=false leaves unbuilt must not relate: {related:?}"
    );
    fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
    Ok(())
}

#[test]
fn diff_analysis_discloses_an_unchanged_file_a_parse_limit_declined() -> Result<(), String> {
    // #9308: `src/deep.rs` is over the nesting budget and outside the
    // diff. The changed file analyzes normally, but the run must not read
    // complete: lexical fallback gave the declined file no probe shapes.
    let root = temp_root("declined-unchanged-file")?;
    write(
        &root.join("Cargo.toml"),
        "[package]\nname='shop'\nversion='0.1.0'\nedition='2021'\n",
    )?;
    write(&root.join("src/lib.rs"), "pub mod used;\npub mod deep;\n")?;
    write(&root.join("src/used.rs"), DISCOUNT_SOURCE)?;
    write(
        &root.join("src/deep.rs"),
        &format!(
            "pub fn deep() -> i32 {{ {}1{} }}\n",
            "(".repeat(5_000),
            ")".repeat(5_000)
        ),
    )?;

    let result = module_graph_diff(&root, &predicate_change_diff("src/used.rs"))?;

    let declined = result
        .limitations
        .iter()
        .filter(|limitation| {
            limitation
                .bounded_detail
                .as_deref()
                .is_some_and(|detail| detail.contains("declined by a parse limit"))
        })
        .collect::<Vec<_>>();
    assert_eq!(declined.len(), 1, "{:?}", result.limitations);
    let detail = declined[0].bounded_detail.as_deref().unwrap_or_default();
    assert!(
        detail.contains("src/deep.rs (rust_nesting_budget)"),
        "{detail}"
    );
    assert!(!detail.contains("src/used.rs"), "{detail}");
    assert_eq!(
        declined[0].kind,
        crate::analysis_outcome::AnalysisLimitationKind::ProducerFailure
    );
    Ok(())
}

#[test]
fn diff_analysis_gives_a_declined_changed_file_only_its_own_limitation() -> Result<(), String> {
    // The changed declined file already carries the per-file #4722
    // limitation, so the unchanged-file aggregate must not name it again.
    let root = temp_root("declined-changed-file")?;
    write(
        &root.join("Cargo.toml"),
        "[package]\nname='shop'\nversion='0.1.0'\nedition='2021'\n",
    )?;
    write(&root.join("src/lib.rs"), "pub mod deep;\n")?;
    let deep = format!(
        "pub fn deep(total: u32) -> u32 {{\n    if total > 100 {{ {}1{} }} else {{ 0 }}\n}}\n",
        "(".repeat(5_000),
        ")".repeat(5_000)
    );
    write(&root.join("src/deep.rs"), &deep)?;
    let diff = "diff --git a/src/deep.rs b/src/deep.rs\n\
                    --- a/src/deep.rs\n\
                    +++ b/src/deep.rs\n\
                    @@ -2,1 +2,1 @@\n\
                    -    if total >= 100 { 1 } else { 0 }\n\
                    +    if total > 100 { 1 } else { 0 }\n";

    let result = module_graph_diff(&root, diff)?;

    assert!(
        !result.limitations.iter().any(|limitation| limitation
            .bounded_detail
            .as_deref()
            .is_some_and(|detail| detail.contains("outside the diff"))),
        "{:?}",
        result.limitations
    );
    Ok(())
}

#[test]
fn diff_analysis_names_the_unresolved_path_a_changed_file_is_reached_through() -> Result<(), String>
{
    // #4435 follow-up: `src/platform/unix_impl.rs` enters the crate only
    // through `#[cfg_attr(unix, path = ...)] mod sys;`, which ripr cannot
    // resolve, so it gets no module context and its findings can miss
    // related tests. It still seeds, and the run names the declaration.
    // `src/used.rs` is reached by a resolved `mod` and earns nothing;
    // `src/sys.rs` (the default resolution) changes only a comment, so
    // it has no finding to qualify.
    let root = temp_root("module-graph-unresolved-route")?;
    write(
        &root.join("Cargo.toml"),
        "[package]\nname='shop'\nversion='0.1.0'\nedition='2021'\n",
    )?;
    write(
        &root.join("src/lib.rs"),
        "pub mod used;\n#[cfg_attr(unix, path = \"platform/unix_impl.rs\")]\nmod sys;\n",
    )?;
    write(&root.join("src/used.rs"), DISCOUNT_SOURCE)?;
    write(&root.join("src/platform/unix_impl.rs"), DISCOUNT_SOURCE)?;
    write(
        &root.join("src/sys.rs"),
        "// fallback\npub fn fallback() {}\n",
    )?;
    let diff = format!(
        "{}{}diff --git a/src/sys.rs b/src/sys.rs\n\
             --- a/src/sys.rs\n\
             +++ b/src/sys.rs\n\
             @@ -1,2 +1,2 @@\n\
             -// old fallback\n\
             +// fallback\n \
             pub fn fallback() {{}}\n",
        predicate_change_diff("src/used.rs"),
        predicate_change_diff("src/platform/unix_impl.rs"),
    );

    let result = module_graph_diff(&root, &diff)?;

    let files = finding_files(&root, &result);
    for seeded in ["src/used.rs", "src/platform/unix_impl.rs"] {
        assert!(
            files.iter().any(|file| file == seeded),
            "{seeded} must still seed: {files:?}"
        );
    }
    let routes = result
        .limitations
        .iter()
        .filter(|limitation| {
            limitation
                .bounded_detail
                .as_deref()
                .is_some_and(|detail| detail.contains("unresolved `#[path]` target"))
        })
        .collect::<Vec<_>>();
    assert_eq!(
        routes
            .iter()
            .filter_map(|limitation| limitation.path.clone())
            .collect::<Vec<_>>(),
        vec!["src/platform/unix_impl.rs"]
    );
    let recovery = routes
        .first()
        .map(|limitation| limitation.recovery.detail.clone())
        .unwrap_or_default();
    assert!(
        recovery.contains("the `mod` at src/lib.rs:3"),
        "the limitation must name the declaration: {recovery}"
    );
    assert!(orphan_limitation_paths(&result).is_empty());
    fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
    Ok(())
}

#[test]
fn unresolved_route_limitation_bounds_long_paths() -> Result<(), String> {
    let long = PathBuf::from(format!("src/{}.rs", "deep/".repeat(80)));
    let route = (
        PathBuf::from(format!("src/{}/lib.rs", "x".repeat(300))),
        usize::MAX,
    );
    let limitations = super::unresolved_route_limitations(std::iter::once((&long, &route)))?;
    let recovery = limitations
        .first()
        .map(|limitation| limitation.recovery.detail.clone())
        .unwrap_or_default();
    assert!(
        recovery.contains('…') && recovery.contains(&format!(":{}", usize::MAX)),
        "{recovery}"
    );
    Ok(())
}

#[test]
fn diff_analysis_limits_only_orphans_the_layout_rule_would_seed() -> Result<(), String> {
    // #4802 review: an unreached fixture or `tests/data` source was
    // evidence under the layout rule and never seeded, so the module
    // tree takes nothing from it and it earns no limitation. The
    // undeclared `src` file is the control that still does.
    let root = temp_root("module-graph-evidence-orphans")?;
    write(
        &root.join("Cargo.toml"),
        "[package]\nname='shop'\nversion='0.1.0'\nedition='2021'\n",
    )?;
    write(&root.join("src/lib.rs"), "pub mod used;\n")?;
    write(&root.join("src/used.rs"), DISCOUNT_SOURCE)?;
    write(&root.join("src/unused.rs"), DISCOUNT_SOURCE)?;
    write(&root.join("fixtures/case/input.rs"), DISCOUNT_SOURCE)?;
    write(&root.join("tests/data/sample.rs"), DISCOUNT_SOURCE)?;
    let diff = format!(
        "{}{}{}",
        predicate_change_diff("src/unused.rs"),
        predicate_change_diff("fixtures/case/input.rs"),
        predicate_change_diff("tests/data/sample.rs")
    );

    let result = module_graph_diff(&root, &diff)?;

    assert_eq!(orphan_limitation_paths(&result), vec!["src/unused.rs"]);
    fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
    Ok(())
}

#[test]
fn diff_analysis_skips_orphan_beside_declared_root_outside_src() -> Result<(), String> {
    // #4435 / #4422 review: below `[lib] path = "lib/odd.rs"` the layout
    // rule granted every file the package owns. `lib/helper.rs` is
    // declared by the root and seeds; `lib/stray.rs` is not and must not.
    let root = temp_root("module-graph-lib-orphan")?;
    write(
        &root.join("Cargo.toml"),
        "[package]\nname='odd'\nversion='0.1.0'\nedition='2021'\n[lib]\npath='lib/odd.rs'\n",
    )?;
    write(&root.join("lib/odd.rs"), "pub mod helper;\n")?;
    write(&root.join("lib/helper.rs"), DISCOUNT_SOURCE)?;
    write(&root.join("lib/stray.rs"), DISCOUNT_SOURCE)?;
    let diff = format!(
        "{}{}",
        predicate_change_diff("lib/helper.rs"),
        predicate_change_diff("lib/stray.rs")
    );

    let result = module_graph_diff(&root, &diff)?;

    let files = finding_files(&root, &result);
    assert!(
        files.iter().any(|file| file == "lib/helper.rs"),
        "the root's declared module must seed: {files:?}"
    );
    assert!(
        !files.iter().any(|file| file == "lib/stray.rs"),
        "an undeclared file beside the root must not seed: {files:?}"
    );
    assert_eq!(orphan_limitation_paths(&result), vec!["lib/stray.rs"]);
    fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
    Ok(())
}

#[test]
fn diff_analysis_seeds_external_root_module_with_its_package_tests() -> Result<(), String> {
    // #4435 / #4422 review: `[lib] path = "../shared/lib.rs"` resolves the
    // root's `mod helper;` to `shared/helper.rs`, whose nearest manifest
    // is not the declaring package. The module seeds and the declaring
    // package's integration test relates to it.
    let root = temp_root("module-graph-external-root")?;
    write(
        &root.join("Cargo.toml"),
        "[workspace]\nmembers=['pkg']\nresolver='2'\n",
    )?;
    write(
        &root.join("pkg/Cargo.toml"),
        "[package]\nname='pkg'\nversion='0.1.0'\nedition='2021'\n[lib]\npath='../shared/lib.rs'\n",
    )?;
    write(
        &root.join("shared/lib.rs"),
        "mod helper;\npub use helper::discount;\n#[path = \"../other/redirected.rs\"]\npub mod redirected;\n",
    )?;
    write(&root.join("shared/helper.rs"), DISCOUNT_SOURCE)?;
    write(&root.join("shared/stray.rs"), DISCOUNT_SOURCE)?;
    // A `#[path]` edge from the external root may leave its directory
    // entirely; that file is declared by `pkg` too.
    write(&root.join("other/redirected.rs"), DISCOUNT_SOURCE)?;
    write(
        &root.join("pkg/tests/t.rs"),
        "#[test]\nfn discount_applies() {\n    assert_eq!(pkg::discount(150), 140);\n}\n",
    )?;
    let diff = format!(
        "{}{}",
        predicate_change_diff("shared/helper.rs"),
        predicate_change_diff("shared/stray.rs")
    );
    let diff = format!("{diff}{}", predicate_change_diff("other/redirected.rs"));

    let result = module_graph_diff(&root, &diff)?;

    let finding = result
        .findings
        .iter()
        .find(|finding| finding.probe.location.file.ends_with("shared/helper.rs"))
        .ok_or_else(|| {
            format!(
                "the external root's module must seed: {:?}",
                finding_files(&root, &result)
            )
        })?;
    assert!(
        finding
            .related_tests
            .iter()
            .any(|test| test.name == "discount_applies"),
        "the declaring package's test must relate: {:?}",
        finding.related_tests
    );
    assert!(
        !finding_files(&root, &result)
            .iter()
            .any(|file| file == "shared/stray.rs"),
        "an undeclared file beside the external root must not seed"
    );
    assert!(
        finding_files(&root, &result)
            .iter()
            .any(|file| file == "other/redirected.rs"),
        "a `#[path]` module outside the external root's directory must seed: {:?}",
        finding_files(&root, &result)
    );
    fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
    Ok(())
}

#[test]
fn diff_analysis_keeps_every_package_sharing_an_external_root_in_scope() -> Result<(), String> {
    // #4802 review: two packages compile the same external root. Only
    // the second holds the discriminating test, so keeping just the
    // first declaring package would drop the test that relates.
    let root = temp_root("module-graph-shared-external-root")?;
    write(
        &root.join("Cargo.toml"),
        "[workspace]\nmembers=['first','second']\nresolver='2'\n",
    )?;
    for name in ["first", "second"] {
        write(
            &root.join(format!("{name}/Cargo.toml")),
            &format!(
                "[package]\nname='{name}'\nversion='0.1.0'\nedition='2021'\n[lib]\npath='../shared/lib.rs'\n"
            ),
        )?;
    }
    write(
        &root.join("shared/lib.rs"),
        "mod helper;\npub use helper::discount;\n",
    )?;
    write(&root.join("shared/helper.rs"), DISCOUNT_SOURCE)?;
    write(
        &root.join("second/tests/t.rs"),
        "#[test]\nfn discount_applies() {\n    assert_eq!(second::discount(150), 140);\n}\n",
    )?;
    let diff = predicate_change_diff("shared/helper.rs");

    let result = module_graph_diff(&root, &diff)?;

    let finding = result
        .findings
        .iter()
        .find(|finding| finding.probe.location.file.ends_with("shared/helper.rs"))
        .ok_or_else(|| {
            format!(
                "the shared root's module must seed: {:?}",
                finding_files(&root, &result)
            )
        })?;
    assert!(
        finding
            .related_tests
            .iter()
            .any(|test| test.name == "discount_applies"),
        "the second declaring package's test must relate: {:?}",
        finding.related_tests
    );
    fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
    Ok(())
}

#[test]
fn diff_analysis_skips_children_of_a_replaced_default_lib_root() -> Result<(), String> {
    // #4802 review: `[lib] path = "lib/real.rs"` replaces `src/lib.rs` as
    // the library root, so a module only the unused `src/lib.rs`
    // declares is never compiled. The real root's module is the control.
    let root = temp_root("module-graph-replaced-lib-root")?;
    write(
        &root.join("Cargo.toml"),
        "[package]\nname='real'\nversion='0.1.0'\nedition='2021'\n[lib]\npath='lib/real.rs'\n",
    )?;
    write(&root.join("lib/real.rs"), "pub mod declared;\n")?;
    write(&root.join("lib/declared.rs"), DISCOUNT_SOURCE)?;
    write(&root.join("src/lib.rs"), "pub mod orphan;\n")?;
    write(&root.join("src/orphan.rs"), DISCOUNT_SOURCE)?;
    let diff = format!(
        "{}{}",
        predicate_change_diff("lib/declared.rs"),
        predicate_change_diff("src/orphan.rs")
    );

    let result = module_graph_diff(&root, &diff)?;

    let files = finding_files(&root, &result);
    assert!(
        files.iter().any(|file| file == "lib/declared.rs"),
        "the declared library root's module must seed: {files:?}"
    );
    assert!(
        !files.iter().any(|file| file == "src/orphan.rs"),
        "a module only the replaced src/lib.rs declares must not seed: {files:?}"
    );
    assert_eq!(orphan_limitation_paths(&result), vec!["src/orphan.rs"]);
    fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
    Ok(())
}

#[test]
fn diff_analysis_follows_path_include_and_nested_module_edges() -> Result<(), String> {
    // #4435: `#[path]`, literal `include!`, an out-of-line module nested
    // in an inline one, and a raw-identifier module (`mod r#type;` loads
    // `type.rs`) are all module-tree evidence.
    let root = temp_root("module-graph-edges")?;
    write(
        &root.join("Cargo.toml"),
        "[package]\nname='edges'\nversion='0.1.0'\nedition='2021'\n",
    )?;
    write(
        &root.join("src/lib.rs"),
        "#[path = \"elsewhere/placed.rs\"]\npub mod placed;\n\
             pub mod outer { pub mod inner; }\n\
             pub mod r#type;\n\
             include!(\"fragment.rs\");\n",
    )?;
    write(&root.join("src/elsewhere/placed.rs"), DISCOUNT_SOURCE)?;
    write(&root.join("src/outer/inner.rs"), DISCOUNT_SOURCE)?;
    write(&root.join("src/fragment.rs"), DISCOUNT_SOURCE)?;
    write(&root.join("src/type.rs"), DISCOUNT_SOURCE)?;
    let diff = format!(
        "{}{}{}{}",
        predicate_change_diff("src/elsewhere/placed.rs"),
        predicate_change_diff("src/outer/inner.rs"),
        predicate_change_diff("src/fragment.rs"),
        predicate_change_diff("src/type.rs")
    );

    let result = module_graph_diff(&root, &diff)?;

    let files = finding_files(&root, &result);
    for expected in [
        "src/elsewhere/placed.rs",
        "src/outer/inner.rs",
        "src/fragment.rs",
        "src/type.rs",
    ] {
        assert!(
            files.iter().any(|file| file == expected),
            "`{expected}` is in the module tree and must seed: {files:?}"
        );
    }
    assert!(orphan_limitation_paths(&result).is_empty());
    fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
    Ok(())
}

#[test]
fn diff_analysis_keeps_layout_rule_when_module_tree_is_unknown() -> Result<(), String> {
    // #4435: a `cfg_if!`-wrapped declaration only exists after macro
    // expansion. The walk cannot prove the file unreached, so the
    // layout rule still seeds it rather than dropping a real change.
    let root = temp_root("module-graph-unknown")?;
    write(
        &root.join("Cargo.toml"),
        "[package]\nname='plat'\nversion='0.1.0'\nedition='2021'\n",
    )?;
    write(
        &root.join("src/lib.rs"),
        "cfg_if::cfg_if! {\n    if #[cfg(unix)] { mod unix; }\n}\n",
    )?;
    write(&root.join("src/unix.rs"), DISCOUNT_SOURCE)?;

    let result = module_graph_diff(&root, &predicate_change_diff("src/unix.rs"))?;

    assert!(
        finding_files(&root, &result)
            .iter()
            .any(|file| file == "src/unix.rs"),
        "an unresolvable module tree must keep the layout rule: {:?}",
        finding_files(&root, &result)
    );
    assert!(orphan_limitation_paths(&result).is_empty());
    fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
    Ok(())
}

#[test]
fn diff_analysis_skips_build_scripts_cargo_never_compiles() -> Result<(), String> {
    // `package.build = false`: Cargo never compiles this `build.rs`
    // (it may not even type-check), so it must not seed findings.
    let root = temp_root("build-script-disabled")?;
    write(
        &root.join("Cargo.toml"),
        "[package]\nname='sample'\nversion='0.1.0'\nedition='2024'\nbuild=false\n",
    )?;
    write(&root.join("src/lib.rs"), "pub fn value() -> u32 { 1 }\n")?;
    write(
        &root.join("build.rs"),
        "fn wants_rerun(stamp: u64, limit: u64) -> bool {\n    stamp > limit\n}\nfn main() {\n    let _ = wants_rerun(1, 0);\n}\n",
    )?;
    let changed_files = diff::parse_unified_diff(
        "diff --git a/build.rs b/build.rs\n\
         new file mode 100644\n\
         --- /dev/null\n\
         +++ b/build.rs\n\
         @@ -0,0 +1,6 @@\n\
         +fn wants_rerun(stamp: u64, limit: u64) -> bool {\n\
         +    stamp > limit\n\
         +}\n\
         +fn main() {\n\
         +    let _ = wants_rerun(1, 0);\n\
         +}\n",
    );

    let result = RustAdapter.analyze_diff(
        &AnalysisOptions {
            root: root.clone(),
            base: None,
            diff_file: None,
            mode: AnalysisMode::Ready,
            resolved_subject_identity: None,
            open_rust_index_paths: Default::default(),
            include_unchanged_tests: true,
            resolve_tsconfig_paths: false,
            perl_facts_path: None,
            perl_producer_failure: None,
            git_timeout: None,
            git_candidate: None,
            production_like_targets: Default::default(),
            test_harnesses: Vec::new(),
            scip_index_path: None,
            scip_manifest_path: None,
        },
        &OraclePolicy::default(),
        &changed_files,
    )?;

    assert_eq!(result.changed_files, 1);
    assert!(
        result.findings.is_empty(),
        "a disabled build script must not seed probes: {:?}",
        result.findings
    );
    fs::remove_dir_all(root).map_err(|error| format!("remove fixture: {error}"))?;
    Ok(())
}

#[test]
fn diff_analysis_confirms_declared_test_targets_but_not_unconfirmed_names() -> Result<(), String> {
    // #3283: a `[[test]]` target with an explicit path confirms
    // evidence role outside tests/; the same filename without a
    // declaration stays a production subject.
    let root = temp_root("declared-test-target")?;
    write(
        &root.join("Cargo.toml"),
        "[package]\nname='declared-target'\nversion='0.1.0'\nedition='2024'\n\n[[test]]\nname='contract'\npath='src/contract_test.rs'\n",
    )?;
    write(
        &root.join("src/lib.rs"),
        // #4435: the declarations keep the files in the module tree;
        // the diff below covers only the first three lines.
        "pub fn price(amount: i32) -> i32 {\n    if amount > 100 { amount - 10 } else { amount }\n}\nmod unconfirmed_test;\n",
    )?;
    write(
        &root.join("src/contract_test.rs"),
        "fn setup_price(amount: i32) -> i32 {\n    if amount < 0 { 0 } else { price(amount) }\n}\n\n#[test]\nfn price_at_boundary() {\n    assert_eq!(setup_price(100), 90);\n}\n",
    )?;
    write(
        &root.join("src/unconfirmed_test.rs"),
        "pub fn helper_path(amount: i32) -> i32 {\n    if amount < 0 { 0 } else { amount }\n}\n",
    )?;
    let changed_files = diff::parse_unified_diff(
        "diff --git a/src/lib.rs b/src/lib.rs\n\
             new file mode 100644\n\
             --- /dev/null\n\
             +++ b/src/lib.rs\n\
             @@ -0,0 +1,3 @@\n\
             +pub fn price(amount: i32) -> i32 {\n\
             +    if amount > 100 { amount - 10 } else { amount }\n\
             +}\n\
             diff --git a/src/contract_test.rs b/src/contract_test.rs\n\
             new file mode 100644\n\
             --- /dev/null\n\
             +++ b/src/contract_test.rs\n\
             @@ -0,0 +1,8 @@\n\
             +fn setup_price(amount: i32) -> i32 {\n\
             +    if amount < 0 { 0 } else { price(amount) }\n\
             +}\n\
             +\n\
             +#[test]\n\
             +fn price_at_boundary() {\n\
             +    assert_eq!(setup_price(100), 90);\n\
             +}\n\
             diff --git a/src/unconfirmed_test.rs b/src/unconfirmed_test.rs\n\
             new file mode 100644\n\
             --- /dev/null\n\
             +++ b/src/unconfirmed_test.rs\n\
             @@ -0,0 +1,3 @@\n\
             +pub fn helper_path(amount: i32) -> i32 {\n\
             +    if amount < 0 { 0 } else { amount }\n\
             +}\n",
    );
    let result = RustAdapter.analyze_diff(
        &AnalysisOptions {
            root,
            base: None,
            diff_file: None,
            mode: AnalysisMode::Ready,
            resolved_subject_identity: None,
            open_rust_index_paths: Default::default(),
            include_unchanged_tests: true,
            resolve_tsconfig_paths: false,
            perl_facts_path: None,
            perl_producer_failure: None,
            git_timeout: None,
            git_candidate: None,
            production_like_targets: Default::default(),
            test_harnesses: Vec::new(),
            scip_index_path: None,
            scip_manifest_path: None,
        },
        &OraclePolicy::default(),
        &changed_files,
    )?;
    let path_text = |finding: &crate::domain::Finding| {
        finding
            .probe
            .location
            .file
            .to_string_lossy()
            .replace('\\', "/")
    };
    assert!(
        result
            .findings
            .iter()
            .all(|finding| !path_text(finding).ends_with("src/contract_test.rs")),
        "a declared [[test]] target must not seed production probes: {:?}",
        result.findings
    );
    assert!(
        result
            .findings
            .iter()
            .any(|finding| path_text(finding).ends_with("src/unconfirmed_test.rs")),
        "an unconfirmed *_test.rs filename stays a production subject: {:?}",
        result.findings
    );
    // The confirmed target's test still relates to the changed owner:
    // evidence stays indexed and usable.
    assert!(
        result
            .findings
            .iter()
            .any(|finding| path_text(finding).ends_with("src/lib.rs")
                && finding
                    .related_tests
                    .iter()
                    .any(|test| test.name == "price_at_boundary")),
        "the declared target's test must remain usable evidence: {:?}",
        result.findings
    );
    Ok(())
}

#[test]
fn diff_analysis_registered_harness_target_never_seeds_production_probes() -> Result<(), String> {
    // #3532: an exact `[analysis.test_harnesses]` registration makes a
    // `harness = false` custom target evidence role outside tests/ —
    // its inert `#[test]` attributes and helper plumbing seed no
    // production probes, while an unregistered sibling does.
    let root = temp_root("registered-harness-diff")?;
    write(
        &root.join("Cargo.toml"),
        "[package]\nname='registered-harness'\nversion='0.1.0'\nedition='2024'\n\n\
             [workspace]\n\n\
             [[test]]\nname='price_mimic'\npath='src/price_mimic.rs'\nharness=false\n",
    )?;
    write(
        &root.join("src/lib.rs"),
        // #4435: the declarations keep the files in the module tree;
        // the diff below covers only the first three lines.
        "pub fn price(amount: i32) -> i32 {\n    if amount > 100 { amount - 10 } else { amount }\n}\nmod unregistered_helper;\n",
    )?;
    write(
        &root.join("src/price_mimic.rs"),
        "use libtest_mimic::Trial;\n\nfn setup_price(amount: i32) -> i32 {\n    if amount < 0 { 0 } else { price(amount) }\n}\n\n#[test]\nfn inert_without_the_harness() {\n    assert_eq!(setup_price(100), 90);\n}\n\nfn trials() -> Vec<Trial> {\n    vec![Trial::test(\"price_at_boundary\", || {\n        assert_eq!(setup_price(100), 90);\n    })]\n}\n",
    )?;
    write(
        &root.join("src/unregistered_helper.rs"),
        "pub fn helper_path(amount: i32) -> i32 {\n    if amount < 0 { 0 } else { amount }\n}\n",
    )?;
    let mut diff_text = String::new();
    let mut add_file = |path: &str, lines: &[&str]| {
        diff_text.push_str(&format!("diff --git a{path} b{path}\n"));
        diff_text.push_str("new file mode 100644\n");
        diff_text.push_str("--- /dev/null\n");
        diff_text.push_str(&format!("+++ b{path}\n"));
        diff_text.push_str(&format!("@@ -0,0 +1,{} @@\n", lines.len()));
        for line in lines {
            diff_text.push_str(&format!("+{line}\n"));
        }
    };
    add_file(
        "/src/lib.rs",
        &[
            "pub fn price(amount: i32) -> i32 {",
            "    if amount > 100 { amount - 10 } else { amount }",
            "}",
        ],
    );
    add_file(
        "/src/price_mimic.rs",
        &[
            "use libtest_mimic::Trial;",
            "",
            "fn setup_price(amount: i32) -> i32 {",
            "    if amount < 0 { 0 } else { price(amount) }",
            "}",
            "",
            "#[test]",
            "fn inert_without_the_harness() {",
            "    assert_eq!(setup_price(100), 90);",
            "}",
            "",
            "fn trials() -> Vec<Trial> {",
            "    vec![Trial::test(\"price_at_boundary\", || {",
            "        assert_eq!(setup_price(100), 90);",
            "    })]",
            "}",
        ],
    );
    add_file(
        "/src/unregistered_helper.rs",
        &[
            "pub fn helper_path(amount: i32) -> i32 {",
            "    if amount < 0 { 0 } else { amount }",
            "}",
        ],
    );
    let changed_files = diff::parse_unified_diff(&diff_text);
    let result = RustAdapter.analyze_diff(
        &AnalysisOptions {
            root,
            base: None,
            diff_file: None,
            mode: AnalysisMode::Ready,
            resolved_subject_identity: None,
            open_rust_index_paths: Default::default(),
            include_unchanged_tests: true,
            resolve_tsconfig_paths: false,
            perl_facts_path: None,
            perl_producer_failure: None,
            git_timeout: None,
            git_candidate: None,
            production_like_targets: Default::default(),
            test_harnesses: vec![crate::config::TestHarnessRegistration {
                registration_id: "mimic-suite".to_string(),
                target: std::path::PathBuf::from("src/price_mimic.rs"),
                kind: crate::config::TestHarnessKind::CustomHarnessTarget,
                adapter: crate::config::TestHarnessAdapter::LibtestMimicV1,
                marker: "libtest_mimic".to_string(),
            }],
            scip_index_path: None,
            scip_manifest_path: None,
        },
        &OraclePolicy::default(),
        &changed_files,
    )?;
    let finding_files = result
        .findings
        .iter()
        .map(|finding| {
            finding
                .probe
                .location
                .file
                .to_string_lossy()
                .replace('\\', "/")
        })
        .collect::<Vec<_>>();
    assert!(
        finding_files
            .iter()
            .all(|file| !file.ends_with("src/price_mimic.rs")),
        "a registered harness target must not seed production probes: {finding_files:?}"
    );
    assert!(
        finding_files
            .iter()
            .any(|file| file.ends_with("src/unregistered_helper.rs")),
        "an unregistered sibling stays a production subject: {finding_files:?}"
    );
    // The harness registry's subject facts ride on the diff result.
    assert_eq!(result.harness_projections.len(), 1);
    assert_eq!(result.harness_projections[0].registration_id, "mimic-suite");
    assert!(
        result.harness_projections[0]
            .subjects
            .iter()
            .any(|subject| subject.name == "price_at_boundary"),
        "the exact trial registration is a projected subject"
    );
    Ok(())
}

#[test]
fn diff_analysis_misdeclared_harness_target_keeps_seeding_and_records_the_conflict()
-> Result<(), String> {
    // #3608: a `custom_harness` registration whose target does not
    // match any Cargo `[[test]]` target keeps seeding production
    // seams (no file-wide evidence role on an unverified premise) and
    // records the conflict as a typed limitation.
    let root = temp_root("misdeclared-harness-diff")?;
    write(
        &root.join("Cargo.toml"),
        // The manifest carries a [workspace] table so the fixture is a
        // standalone workspace root, and deliberately declares nothing
        // for src/price_mimic.rs: the registration below is misdeclared.
        "[package]\nname='registered-harness'\nversion='0.1.0'\nedition='2024'\n\n[workspace]\n",
    )?;
    write(
        &root.join("src/lib.rs"),
        // #4435: the declarations keep the files in the module tree;
        // the diff below covers only the first three lines.
        "pub fn price(amount: i32) -> i32 {\n    if amount > 100 { amount - 10 } else { amount }\n}\nmod price_mimic;\nmod unregistered_helper;\n",
    )?;
    write(
        &root.join("src/price_mimic.rs"),
        "use libtest_mimic::Trial;\n\nfn setup_price(amount: i32) -> i32 {\n    if amount < 0 { 0 } else { price(amount) }\n}\n\nfn trials() -> Vec<Trial> {\n    vec![Trial::test(\"price_at_boundary\", || {\n        assert_eq!(setup_price(100), 90);\n    })]\n}\n",
    )?;
    write(
        &root.join("src/unregistered_helper.rs"),
        "pub fn helper_path(amount: i32) -> i32 {\n    if amount < 0 { 0 } else { amount }\n}\n",
    )?;
    let mut diff_text = String::new();
    let mut add_file = |path: &str, lines: &[&str]| {
        diff_text.push_str(&format!("diff --git a{path} b{path}\n"));
        diff_text.push_str("new file mode 100644\n");
        diff_text.push_str("--- /dev/null\n");
        diff_text.push_str(&format!("+++ b{path}\n"));
        diff_text.push_str(&format!("@@ -0,0 +1,{} @@\n", lines.len()));
        for line in lines {
            diff_text.push_str(&format!("+{line}\n"));
        }
    };
    add_file(
        "/src/lib.rs",
        &[
            "pub fn price(amount: i32) -> i32 {",
            "    if amount > 100 { amount - 10 } else { amount }",
            "}",
        ],
    );
    add_file(
        "/src/price_mimic.rs",
        &[
            "use libtest_mimic::Trial;",
            "",
            "fn setup_price(amount: i32) -> i32 {",
            "    if amount < 0 { 0 } else { price(amount) }",
            "}",
            "",
            "fn trials() -> Vec<Trial> {",
            "    vec![Trial::test(\"price_at_boundary\", || {",
            "        assert_eq!(setup_price(100), 90);",
            "    })]",
            "}",
        ],
    );
    add_file(
        "/src/unregistered_helper.rs",
        &[
            "pub fn helper_path(amount: i32) -> i32 {",
            "    if amount < 0 { 0 } else { amount }",
            "}",
        ],
    );
    let changed_files = diff::parse_unified_diff(&diff_text);
    let result = RustAdapter.analyze_diff(
        &AnalysisOptions {
            root,
            base: None,
            diff_file: None,
            mode: AnalysisMode::Ready,
            resolved_subject_identity: None,
            open_rust_index_paths: Default::default(),
            include_unchanged_tests: true,
            resolve_tsconfig_paths: false,
            perl_facts_path: None,
            perl_producer_failure: None,
            git_timeout: None,
            git_candidate: None,
            production_like_targets: Default::default(),
            test_harnesses: vec![crate::config::TestHarnessRegistration {
                registration_id: "mimic-suite".to_string(),
                target: std::path::PathBuf::from("src/price_mimic.rs"),
                kind: crate::config::TestHarnessKind::CustomHarnessTarget,
                adapter: crate::config::TestHarnessAdapter::LibtestMimicV1,
                marker: "libtest_mimic".to_string(),
            }],
            scip_index_path: None,
            scip_manifest_path: None,
        },
        &OraclePolicy::default(),
        &changed_files,
    )?;
    let finding_files = result
        .findings
        .iter()
        .map(|finding| {
            finding
                .probe
                .location
                .file
                .to_string_lossy()
                .replace('\\', "/")
        })
        .collect::<Vec<_>>();
    assert!(
        finding_files
            .iter()
            .any(|file| file.ends_with("src/price_mimic.rs")),
        "the misdeclared target keeps seeding production seams: {finding_files:?}"
    );
    let projection = result
        .harness_projections
        .iter()
        .find(|projection| projection.registration_id == "mimic-suite")
        .ok_or("missing harness projection")?;
    assert!(
        projection.subjects.is_empty(),
        "a misdeclared target establishes no trial subjects: {:?}",
        projection.subjects
    );
    assert!(
        projection.limitations.iter().any(|limitation| {
            limitation.code == "target_not_declared"
                && limitation.detail.contains("src/price_mimic.rs")
        }),
        "the conflict is recorded with the target named: {:?}",
        projection.limitations
    );
    Ok(())
}

#[test]
fn diff_analysis_opt_in_restores_production_like_analysis() -> Result<(), String> {
    // #3283: `production_like_targets` restores ordinary production
    // analysis for the selected target only.
    let root = temp_root("production-like-opt-in")?;
    write(
        &root.join("Cargo.toml"),
        "[package]\nname='opt-in'\nversion='0.1.0'\nedition='2024'\n",
    )?;
    write(
        &root.join("src/lib.rs"),
        "pub fn price(amount: i32) -> i32 {\n    if amount > 100 { amount - 10 } else { amount }\n}\n",
    )?;
    write(
        &root.join("tests/api_contract.rs"),
        "pub fn contract_helper(amount: i32) -> i32 {\n    if amount < 0 { 0 } else { amount }\n}\n",
    )?;
    write(
        &root.join("tests/other.rs"),
        "pub fn other_helper(amount: i32) -> i32 {\n    if amount < 0 { 0 } else { amount }\n}\n",
    )?;
    let changed_files = diff::parse_unified_diff(
        "diff --git a/src/lib.rs b/src/lib.rs\n\
             new file mode 100644\n\
             --- /dev/null\n\
             +++ b/src/lib.rs\n\
             @@ -0,0 +1,3 @@\n\
             +pub fn price(amount: i32) -> i32 {\n\
             +    if amount > 100 { amount - 10 } else { amount }\n\
             +}\n\
             diff --git a/tests/api_contract.rs b/tests/api_contract.rs\n\
             new file mode 100644\n\
             --- /dev/null\n\
             +++ b/tests/api_contract.rs\n\
             @@ -0,0 +1,3 @@\n\
             +pub fn contract_helper(amount: i32) -> i32 {\n\
             +    if amount < 0 { 0 } else { amount }\n\
             +}\n\
             diff --git a/tests/other.rs b/tests/other.rs\n\
             new file mode 100644\n\
             --- /dev/null\n\
             +++ b/tests/other.rs\n\
             @@ -0,0 +1,3 @@\n\
             +pub fn other_helper(amount: i32) -> i32 {\n\
             +    if amount < 0 { 0 } else { amount }\n\
             +}\n",
    );
    let mut production_like = std::collections::BTreeSet::new();
    production_like.insert(std::path::PathBuf::from("tests/api_contract.rs"));
    let result = RustAdapter.analyze_diff(
        &AnalysisOptions {
            root,
            base: None,
            diff_file: None,
            mode: AnalysisMode::Ready,
            resolved_subject_identity: None,
            open_rust_index_paths: Default::default(),
            include_unchanged_tests: true,
            resolve_tsconfig_paths: false,
            perl_facts_path: None,
            perl_producer_failure: None,
            git_timeout: None,
            git_candidate: None,
            production_like_targets: production_like,
            test_harnesses: Vec::new(),
            scip_index_path: None,
            scip_manifest_path: None,
        },
        &OraclePolicy::default(),
        &changed_files,
    )?;
    let path_text = |finding: &crate::domain::Finding| {
        finding
            .probe
            .location
            .file
            .to_string_lossy()
            .replace('\\', "/")
    };
    assert!(
        result
            .findings
            .iter()
            .any(|finding| path_text(finding).ends_with("tests/api_contract.rs")),
        "the opted-in target is analyzed as production-like: {:?}",
        result.findings
    );
    assert!(
        result
            .findings
            .iter()
            .all(|finding| !path_text(finding).ends_with("tests/other.rs")),
        "sibling test targets stay evidence-only: {:?}",
        result.findings
    );
    Ok(())
}

#[test]
fn façade_reexports_lexical_helpers_owned_by_probes() {
    assert_eq!(
        super::changed_let_binding("let end = input.len();"),
        Some(("end", "input.len()"))
    );
    assert_eq!(
        super::changed_let_binding("let end = input.len();"),
        super::probes::changed_let_binding("let end = input.len();"),
        "the façade must not keep a second changed_let_binding implementation"
    );
    let source = "// hidden\nkeep();";
    let masked = super::mask_rust_comments_and_strings(source);
    assert_eq!(
        masked,
        super::probes::mask_rust_comments_and_strings(source)
    );
    assert!(masked.contains("keep();"));
    assert!(!masked.contains("hidden"));
    assert_eq!(masked.len(), source.len());
}

#[test]
fn probe_and_oracle_limit_sequence_lets_ffi_replace_wrapper_error() {
    let mut finding = no_path_finding_with_infection_summary("stage", Vec::new());
    finding.class = ExposureClass::WeaklyExposed;
    finding.probe.family = ProbeFamily::ErrorPath;
    finding.probe.expression = "try_parse(raw).map_err(Into::into)".to_string();
    finding.probe.owner = Some(SymbolId("src/lib.rs::exported_fn".to_string()));
    finding.related_tests = vec![RelatedTest {
        name: "covers".to_string(),
        file: PathBuf::from("tests/it.rs"),
        line: 4,
        oracle: None,
        oracle_kind: OracleKind::Unknown,
        oracle_strength: OracleStrength::None,
        relation_reason: None,
        relation_confidence: None,
        miss: None,
        miss_support: None,
        role: crate::domain::RelatedTestRole::Contributing,
    }];

    let rust_owner = FunctionSummary {
        id: SymbolId("src/lib.rs::exported_fn".to_string()),
        name: "exported_fn".to_string(),
        file: PathBuf::from("src/lib.rs"),
        start_line: 1,
        end_line: 5,
        body: "pub fn exported_fn(raw: &str) -> Result<(), Box<dyn std::error::Error>> { try_parse(raw).map_err(Into::into) }".into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        returns: vec![],
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        source_role: FunctionSourceRole::Production,
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        impl_attrs: Vec::new(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        impl_context: Default::default(),
        item: Default::default(),
    };
    let rust_index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![rust_owner.clone()],
        ..Default::default()
    });
    let probe = finding.probe.clone();
    apply_probe_and_oracle_limits(&mut finding, &probe, &rust_index, None, None, None, true);
    assert_eq!(
        finding.static_limit_kind,
        Some(StaticLimitKind::WrapperErrorBindingUnresolved),
        "without FFI attrs the wrapper-error owner must win"
    );

    let mut ffi_finding = finding.clone();
    ffi_finding.static_limit_kind = None;
    ffi_finding.evidence.clear();
    let mut ffi_owner = rust_owner;
    ffi_owner.attrs = vec!["#[no_mangle]".to_string()].into();
    let ffi_index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: vec![ffi_owner],
        ..Default::default()
    });
    let probe = ffi_finding.probe.clone();
    apply_probe_and_oracle_limits(&mut ffi_finding, &probe, &ffi_index, None, None, None, true);
    assert_eq!(
        ffi_finding.static_limit_kind,
        Some(StaticLimitKind::CrossLanguageOracleVisibilityUnresolved),
        "cross-language must replace a Rust-gap wrapper-error limitation"
    );
}

/// #11613: the changed files of one diff are read side by side. One file is
/// read in line by the caller, and a cancelled run starts no file.
#[test]
fn changed_files_are_read_ahead_only_when_there_are_several() {
    let read_on = |files: &[usize]| {
        let threads = std::sync::Mutex::new(Vec::new());
        let read = super::files_read_ahead(files, |file| {
            if let Ok(mut threads) = threads.lock() {
                let name = std::thread::current().name().map(str::to_string);
                threads.push((
                    file,
                    name.is_some_and(|name| name.starts_with("ripr-probes-")),
                ));
            }
        });
        let mut threads = threads.into_inner().unwrap_or_default();
        threads.sort_unstable();
        (read.into_keys().collect::<Vec<_>>(), threads)
    };
    assert_eq!(read_on(&[]), (vec![], vec![]));
    assert_eq!(read_on(&[4]), (vec![], vec![]));
    assert_eq!(
        read_on(&[7, 1, 4]),
        (vec![1, 4, 7], vec![(1, true), (4, true), (7, true)])
    );
    let cancelled = cancellation::AnalysisCancellationToken::new();
    assert!(cancelled.cancel(cancellation::AnalysisAbortKind::DeadlineExceeded));
    cancellation::with_token(&cancelled, || {
        assert_eq!(read_on(&[7, 1, 4]), (vec![], vec![]));
    });
}

/// #11613: the old sides that function-end alignment parses are read on the
/// workers, and the files come back in diff order.
#[test]
fn function_ends_of_several_files_are_realigned_off_the_calling_thread() -> Result<(), String> {
    use crate::analysis::syntax::{RaRustSyntaxAdapter, RustSyntaxAdapter, nesting_parse_calls};
    let line = |number: usize, text: &str| ChangedLine {
        line: number,
        new_side_line: number,
        text: text.to_string(),
    };
    // The edit of `scaled` with `added` appended: Git matched the old `}` of
    // `scaled` with the one that closes `added`.
    let source = "pub fn scaled() -> u64 {\n    3\n}\nfn added() {\n    noop();\n}\n";
    let mut files = Vec::new();
    let mut facts = std::collections::BTreeMap::new();
    for n in [5, 0, 3, 1, 4, 2] {
        let path = PathBuf::from(format!("src/m{n}.rs"));
        facts.insert(
            path.clone(),
            RaRustSyntaxAdapter.summarize_file(&path, source)?,
        );
        let new = source.lines().enumerate().skip(1).take(4);
        files.push(ChangedFile {
            path,
            added_lines: new.map(|(at, text)| line(at + 1, text)).collect(),
            removed_lines: vec![line(2, "    2")],
        });
    }
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        files: facts,
        ..Default::default()
    });

    let parsed = |files: &[ChangedFile]| {
        let before = nesting_parse_calls();
        let read = super::with_function_ends_realigned(files, &index);
        (read, nesting_parse_calls() - before)
    };
    let (realigned, parsed_here) = parsed(&files);
    assert_eq!(parsed_here, 0, "the workers parse the old sides");
    assert_eq!(realigned.len(), files.len());
    for (file, read) in files.iter().zip(&realigned) {
        assert_eq!(file.path, read.path);
        let added: Vec<usize> = read.added_lines.iter().map(|l| l.new_side_line).collect();
        assert_eq!(added, [2, 4, 5, 6], "{}", file.path.display());
    }
    // One file is read in line, with the same answer.
    let (alone, parsed_here) = parsed(&files[..1]);
    assert!(parsed_here > 0, "fixture premise: the old side is parsed");
    assert_eq!(format!("{alone:?}"), format!("{:?}", &realigned[..1]));
    Ok(())
}

/// Loaded files for the mention-read tests: `count` files, every one with a
/// declaration, a path literal and an `include!`, plus edge-free neighbours.
fn mention_read_fixture(count: usize) -> Vec<(PathBuf, Vec<u8>)> {
    (0..count)
        .map(|n| {
            let source = if n % 3 == 0 {
                format!("fn plain_{n}() -> u8 {{ 1 }}\n")
            } else {
                format!(
                    "mod child_{n};\n#[path = \"moved/target_{n}.rs\"]\nmod moved_{n};\n\
                     include!(\"frag_{n}.rs\");\n#[test]\nfn check_{n}() {{}}\n"
                )
            };
            (
                PathBuf::from(format!("pkg/src/file_{n}.rs")),
                source.into_bytes(),
            )
        })
        .collect()
}

/// #13738: the pool reads each file's mentions as the in-line loop does, in
/// input order.
#[test]
fn parallel_mention_reads_equal_the_in_line_reads() {
    let loaded = mention_read_fixture(96);
    let files: Vec<&(PathBuf, Vec<u8>)> = loaded.iter().collect();
    let root = Path::new("/nonexistent-ripr-root");
    let in_line = super::read_file_mentions(root, &files, false);
    assert_eq!(super::read_file_mentions(root, &files, true), in_line);
    assert_eq!(in_line.len(), 96);
    assert_eq!(in_line[0], super::FileMentions::default());
    assert_eq!(in_line[1].declared, ["child_1", "moved_1"]);
    assert_eq!(in_line[1].path_stems, ["target_1", "frag_1"]);
    assert_eq!(
        in_line[1].targets,
        [
            PathBuf::from("pkg/src/child_1.rs"),
            PathBuf::from("pkg/src/child_1/mod.rs"),
            PathBuf::from("pkg/src/file_1/child_1.rs"),
            PathBuf::from("pkg/src/file_1/child_1/mod.rs"),
            PathBuf::from("pkg/src/moved/target_1.rs"),
            PathBuf::from("pkg/src/frag_1.rs"),
        ]
    );
}

/// The merged mentions do not depend on how many files are read at once:
/// a set past the fan-out bound merges to what its files give one by one.
#[test]
fn mentions_of_a_fanned_out_set_equal_the_union_of_single_file_mentions() {
    use std::collections::{BTreeMap, BTreeSet};
    let loaded = mention_read_fixture(super::MENTION_FAN_OUT_MIN_FILES * 2);
    let root = Path::new("/nonexistent-ripr-root");
    let whole = super::mentioned_module_names(root, loaded.iter(), &mut BTreeMap::new());
    let mut declared = BTreeMap::new();
    let mut path_stems = BTreeSet::new();
    let mut path_targets = BTreeMap::new();
    for file in &loaded {
        let one = super::mentioned_module_names(root, std::iter::once(file), &mut BTreeMap::new());
        for (package, names) in one.declared {
            let merged: &mut BTreeMap<String, BTreeSet<PathBuf>> =
                declared.entry(package).or_default();
            for (name, files) in names {
                merged.entry(name).or_default().extend(files);
            }
        }
        path_stems.extend(one.path_stems);
        for (target, files) in one.path_targets {
            let merged: &mut BTreeSet<PathBuf> = path_targets.entry(target).or_default();
            merged.extend(files);
        }
    }
    assert_eq!(whole.declared, declared);
    assert_eq!(whole.path_stems, path_stems);
    assert_eq!(whole.path_targets, path_targets);
    assert!(
        whole
            .path_targets
            .contains_key(Path::new("pkg/src/moved/target_1.rs")),
        "{:?}",
        whole.path_targets.keys().take(8).collect::<Vec<_>>()
    );
    assert!(whole.mentions(&None, "child_1"));
}

/// #21685: the stepping search answers what the search at every offset did.
#[test]
fn contains_bytes_agrees_with_a_search_at_every_offset() {
    let at_every_offset = |haystack: &[u8], needle: &[u8]| {
        needle.is_empty()
            || haystack
                .windows(needle.len())
                .any(|window| window == needle)
    };
    // Every text of up to six bytes over a two-letter alphabet, against
    // every needle of up to three: repeats, overlaps, ends and the empty text.
    let texts = |longest: usize| -> Vec<Vec<u8>> {
        let mut all = vec![Vec::new()];
        let mut last = vec![Vec::new()];
        for _ in 0..longest {
            last = last
                .iter()
                .flat_map(|text: &Vec<u8>| {
                    (*b"ab").map(|byte| {
                        let mut longer = text.clone();
                        longer.push(byte);
                        longer
                    })
                })
                .collect();
            all.extend(last.iter().cloned());
        }
        all
    };
    let mut hits = 0;
    let mut misses = 0;
    for haystack in texts(6) {
        for needle in texts(3) {
            let expected = at_every_offset(&haystack, &needle);
            assert_eq!(
                contains_bytes(&haystack, &needle),
                expected,
                "{haystack:?} {needle:?}"
            );
            if expected {
                hits += 1;
            } else {
                misses += 1;
            }
        }
    }
    assert!(hits > 100 && misses > 100, "{hits} {misses}");
    assert!(contains_bytes(b"#[tokio::test]", b"test"));
    assert!(contains_bytes(b"tes test", b"test"));
    assert!(!contains_bytes(b"tes tes t", b"test"));
    assert!(!contains_bytes(b"tes", b"test"));
}

/// #21685: dropping a repeated marker, or one that contains another, leaves
/// "holds any marker" unchanged for every text.
#[test]
fn the_shortened_marker_list_marks_the_same_texts() {
    use super::needles_no_other_implies;

    let markers: Vec<&[u8]> = [
        "test",
        "test",
        "rstest",
        "quickcheck",
        "test_case",
        "spec",
        "quickcheck",
        "kani",
        "bench",
        "proptest",
    ]
    .map(str::as_bytes)
    .to_vec();
    let kept = needles_no_other_implies(markers.clone());
    assert_eq!(
        kept,
        ["test", "quickcheck", "spec", "kani", "bench"].map(str::as_bytes),
        "first spelling kept, in order; `rstest`, `test_case` and `proptest` hold `test`"
    );
    let texts: [&[u8]; 9] = [
        b"#[rstest]",
        b"#[test_case(1)]",
        b"proptest! {}",
        b"#[quickcheck]",
        b"#[myco::spec]",
        b"#[kani::proof]",
        b"fn tes() { let t = 1; }",
        b"rstes quickchec",
        b"",
    ];
    let any =
        |needles: &[&[u8]], text: &[u8]| needles.iter().any(|needle| contains_bytes(text, needle));
    let marked = texts.map(|text| any(&markers, text));
    assert_eq!(marked, texts.map(|text| any(&kept, text)));
    assert_eq!(
        marked,
        [true, true, true, true, true, true, false, false, false]
    );
    // An empty marker is held by every text and by every other marker.
    let with_empty = needles_no_other_implies(vec![b"test".as_slice(), b"".as_slice()]);
    assert_eq!(with_empty, [b"".as_slice()]);
    assert!(any(&with_empty, b"fn plain() {}"));
}
