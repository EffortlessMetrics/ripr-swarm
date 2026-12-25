#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::super::discovery::{CAP_RECOVERY_ROUTES, RepoWorkingSetCapSource};
use super::*;
use std::path::PathBuf;

fn write_file(path: &Path, contents: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|err| format!("create parent: {err}"))?;
    }
    std::fs::write(path, contents).map_err(|err| format!("write {}: {err}", path.display()))
}

fn unique_test_root(label: &str) -> std::path::PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "ripr-py-repo-evidence-{label}-{}-{stamp}",
        std::process::id()
    ))
}

fn default_limit() -> RepoWorkingSetLimit {
    RepoWorkingSetLimit {
        limit: 800,
        source: RepoWorkingSetCapSource::Default,
    }
}

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn find_owner<'a>(
    evidence: &'a PythonRepoEvidence,
    owner: &str,
) -> Result<&'a PythonRepoOwnerEvidence, String> {
    evidence
        .owners
        .iter()
        .find(|candidate| candidate.owner == owner)
        .ok_or_else(|| format!("owner {owner} missing from evidence"))
}

fn find_file<'a>(
    evidence: &'a PythonRepoEvidence,
    path: &str,
) -> Result<&'a PythonRepoFileRecord, String> {
    evidence
        .files
        .iter()
        .find(|candidate| candidate.path == path)
        .ok_or_else(|| format!("file {path} missing from evidence"))
}

#[test]
fn flat_layout_yields_nonzero_evidence_with_relations_and_oracles() -> Result<(), String> {
    let root = unique_test_root("flat");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    write_file(&root.join("app.py"), "def run():\n    return 1\n")?;
    write_file(
        &root.join("test_app.py"),
        "from app import run\n\n\ndef test_run():\n    assert run() == 1\n",
    )?;
    let input = super::super::select_repo_input_with_limit(&root, default_limit());
    let evidence = build_repo_evidence(&input, &root);

    assert_eq!(evidence.status, PythonRepoRunStatus::Complete);
    assert!(evidence.status.can_support_full_denominator());
    let counts = &evidence.counts;
    assert_eq!(counts.discovered, 2);
    assert_eq!(counts.selected, 2);
    assert_eq!(counts.analyzed_candidates, 1);
    assert_eq!(counts.analyzed, 2);
    assert_eq!(counts.failed, 0);
    assert_eq!(counts.analyzed + counts.failed, counts.selected);
    assert!(evidence.limitations.is_empty());

    // Per-file input identity.
    let app = find_file(&evidence, "app.py")?;
    assert_eq!(app.role, "production");
    assert!(app.analyzed);
    assert_eq!(app.owner_count, 2, "module owner + run");
    assert_eq!(app.behavior_item_count, 1);
    let test = find_file(&evidence, "test_app.py")?;
    assert_eq!(test.role, "physical_test");
    assert!(test.analyzed);
    assert_eq!(test.test_count, 1);
    assert_eq!(test.owner_count, 0);
    assert_eq!(evidence.files.len(), 2);

    // Native behavior item identity for the `run` owner.
    let run = find_owner(&evidence, "run")?;
    assert_eq!(run.file, "app.py");
    assert_eq!(run.owner_kind, "function");
    assert_eq!(run.symbol, "python:app.py::run");
    assert_eq!(run.behavior_items.len(), 1);
    let item = &run.behavior_items[0];
    assert_eq!(item.line, 2);
    assert_eq!(item.family, ProbeFamily::ReturnValue);
    assert_eq!(item.delta, DeltaKind::Value);
    assert_eq!(item.discriminator, "return 1");
    let gap = item
        .canonical_gap
        .as_ref()
        .ok_or("canonical gap expected without static limits")?;
    assert!(
        gap.id.starts_with("gap:python:app.py:run:return_value:"),
        "{}",
        gap.id
    );
    assert_eq!(gap.language, "python");
    assert_eq!(gap.owner, "run");

    // Related-test evidence through the shared matcher.
    assert_eq!(run.related_tests.len(), 1);
    let related = &run.related_tests[0];
    assert_eq!(related.test_name, "test_run");
    assert_eq!(related.test_file, "test_app.py");
    assert_eq!(related.relation, "syntactic_call");
    assert!(related.relation_uses_oracle);
    assert!(!related.relation_uncertain);
    assert_eq!(related.oracle_kind, OracleKind::ExactValue);
    assert_eq!(related.oracle_strength, OracleStrength::Strong);
    assert_eq!(related.oracle_text.as_deref(), Some("assert run() == 1"));
    assert!(item.has_oracle_eligible_relation);
    assert_eq!(item.strongest_oracle_kind, OracleKind::ExactValue);
    assert_eq!(item.strongest_oracle_strength, OracleStrength::Strong);
    assert!(
        [
            "direct",
            "alias",
            "changed_sink_token",
            "orthogonal",
            "unknown"
        ]
        .contains(&item.oracle_alignment.as_str()),
        "unexpected alignment {}",
        item.oracle_alignment
    );
    assert!(!item.alignment_reason.is_empty());

    // The module owner is inventoried without behavior items.
    let module = find_owner(&evidence, "<module>")?;
    assert_eq!(module.file, "app.py");
    assert_eq!(module.owner_kind, "module_function");
    assert!(module.behavior_items.is_empty());
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn src_layout_yields_nonzero_evidence() -> Result<(), String> {
    let root = unique_test_root("src-layout");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    write_file(&root.join("src/pkg/core.py"), "def core():\n    return 1\n")?;
    write_file(
        &root.join("tests/test_core.py"),
        "from pkg.core import core\n\n\ndef test_core():\n    assert core() == 1\n",
    )?;
    let input = super::super::select_repo_input_with_limit(&root, default_limit());
    let evidence = build_repo_evidence(&input, &root);

    assert_eq!(evidence.status, PythonRepoRunStatus::Complete);
    let core_file = find_file(&evidence, "src/pkg/core.py")?;
    assert_eq!(core_file.role, "production");
    assert!(core_file.behavior_item_count > 0);
    let core = find_owner(&evidence, "core")?;
    assert_eq!(core.file, "src/pkg/core.py");
    assert_eq!(core.symbol, "python:src/pkg/core.py::core");
    assert_eq!(core.behavior_items.len(), 1);
    assert_eq!(core.behavior_items[0].family, ProbeFamily::ReturnValue);
    assert_eq!(core.related_tests[0].relation, "syntactic_call");
    assert_eq!(
        core.related_tests[0].oracle_strength,
        OracleStrength::Strong
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn test_and_helper_files_contribute_evidence_but_never_seed_production_findings()
-> Result<(), String> {
    let root = unique_test_root("no-seed");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    write_file(&root.join("app.py"), "def app_value():\n    return 1\n")?;
    // A production-looking def inside a test file must not become an
    // owner, and a conftest helper must stay an evidence source.
    write_file(
        &root.join("test_helper.py"),
        "def seeded():\n    return 42\n\n\ndef test_real():\n    assert True\n",
    )?;
    write_file(
        &root.join("conftest.py"),
        "def test_in_conftest():\n    assert True\n",
    )?;
    let input = super::super::select_repo_input_with_limit(&root, default_limit());
    let evidence = build_repo_evidence(&input, &root);

    assert_eq!(evidence.status, PythonRepoRunStatus::Complete);
    // Production findings come only from production files.
    assert!(evidence.owners.iter().all(|owner| owner.file == "app.py"));
    assert_eq!(find_owner(&evidence, "app_value")?.behavior_items.len(), 1);
    assert!(evidence.owners.iter().all(|owner| owner.owner != "seeded"));
    // The evidence files were analyzed into the test pool, not as owners.
    let helper = find_file(&evidence, "conftest.py")?;
    assert_eq!(helper.role, "inline_helper");
    assert!(helper.analyzed);
    assert_eq!(helper.owner_count, 0);
    assert_eq!(helper.test_count, 1);
    let physical = find_file(&evidence, "test_helper.py")?;
    assert_eq!(physical.role, "physical_test");
    assert_eq!(physical.test_count, 1);
    assert_eq!(physical.owner_count, 0);
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn generated_and_vendor_paths_are_excluded_with_counts() -> Result<(), String> {
    let root = unique_test_root("excluded");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    write_file(&root.join("app.py"), "def run():\n    return 1\n")?;
    write_file(&root.join("gen_pb2.py"), "# generated\n")?;
    write_file(&root.join("vendor/dep.py"), "VALUE = 2\n")?;
    let input = super::super::select_repo_input_with_limit(&root, default_limit());
    let evidence = build_repo_evidence(&input, &root);

    assert_eq!(evidence.counts.discovered, 3);
    assert_eq!(evidence.counts.excluded_by_role, 2);
    assert_eq!(evidence.counts.selected, 1);
    assert_eq!(evidence.counts.analyzed, 1);
    assert_eq!(evidence.files.len(), 1);
    assert_eq!(evidence.files[0].path, "app.py");
    assert!(evidence.owners.iter().all(|owner| owner.file == "app.py"));
    assert_eq!(evidence.status, PythonRepoRunStatus::Complete);
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn parse_failure_is_typed_and_adjusts_the_denominator() -> Result<(), String> {
    let root = unique_test_root("parse-failure");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    write_file(&root.join("good.py"), "def good():\n    return 1\n")?;
    write_file(&root.join("broken.py"), "def broken(:\n    pass\n")?;
    let input = super::super::select_repo_input_with_limit(&root, default_limit());
    let evidence = build_repo_evidence(&input, &root);

    // Typed limitation with the file path and producer-owned reason.
    assert_eq!(evidence.limitations.len(), 1);
    let PythonRepoLimitation::ParseFailure { file, reason } = &evidence.limitations[0] else {
        return Err(format!(
            "expected a ParseFailure limitation, got {:?}",
            evidence.limitations
        ));
    };
    assert_eq!(file, "broken.py");
    assert!(reason.starts_with("source_fact_parse_error"), "{reason}");
    // The failed file leaves the analyzed denominator; the rest stays.
    let counts = &evidence.counts;
    assert_eq!(counts.selected, 2);
    assert_eq!(counts.failed, 1);
    assert_eq!(counts.analyzed, 1);
    assert_eq!(counts.analyzed + counts.failed, counts.selected);
    // The run is honestly partial, never clean-complete.
    assert_eq!(
        evidence.status,
        PythonRepoRunStatus::Partial {
            reason: PartialRunReason::ParseFailures { failed: 1 }
        }
    );
    assert!(!evidence.status.can_support_full_denominator());
    // The failed file produced no owners; the good one still did.
    let broken = find_file(&evidence, "broken.py")?;
    assert!(!broken.analyzed);
    assert_eq!(broken.owner_count, 0);
    assert!(evidence.owners.iter().all(|owner| owner.file == "good.py"));
    assert_eq!(find_owner(&evidence, "good")?.behavior_items.len(), 1);
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn unreadable_file_is_a_typed_read_failure() -> Result<(), String> {
    let root = unique_test_root("read-failure");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    // Hand-built input naming a production file that does not exist, so
    // the read itself fails (discovery cannot select a vanished file).
    let input = PythonRepoInput {
        status: PythonRepoRunStatus::Selected,
        production_files: vec![PathBuf::from("missing.py")],
        test_files: Vec::new(),
        helper_files: Vec::new(),
        capped_source_paths: Vec::new(),
        ambiguous_files: Vec::new(),
        counts: DiscoveryCounts {
            discovered: 1,
            selected: 1,
            analyzed_candidates: 1,
            skipped: 0,
            excluded_by_role: 0,
            capped: 0,
            failed: 0,
            analyzed: 0,
            unreadable_subtrees: 0,
        },
        working_set_limit: default_limit(),
        recovery_routes: CAP_RECOVERY_ROUTES,
        test_framework: None,
    };
    let evidence = build_repo_evidence(&input, &root);
    let PythonRepoLimitation::ParseFailure { file, reason } = &evidence.limitations[0] else {
        return Err(format!(
            "expected a ParseFailure limitation, got {:?}",
            evidence.limitations
        ));
    };
    assert!(file.ends_with("missing.py"), "{file}");
    assert!(reason.starts_with("read_error:"), "{reason}");
    assert_eq!(evidence.counts.failed, 1);
    assert_eq!(evidence.counts.analyzed, 0);
    assert_eq!(
        evidence.status,
        PythonRepoRunStatus::Partial {
            reason: PartialRunReason::ParseFailures { failed: 1 }
        }
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn no_python_source_workspace_is_an_honest_zero() -> Result<(), String> {
    let root = unique_test_root("no-python");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    write_file(
        &root.join("test_only.py"),
        "def test_only():\n    assert True\n",
    )?;
    let input = super::super::select_repo_input_with_limit(&root, default_limit());
    assert_eq!(input.status, PythonRepoRunStatus::NoPythonSource);
    let evidence = build_repo_evidence(&input, &root);

    assert_eq!(evidence.status, PythonRepoRunStatus::NoPythonSource);
    assert!(!evidence.status.can_support_full_denominator());
    assert!(evidence.owners.is_empty());
    assert!(evidence.files.is_empty());
    assert!(evidence.limitations.is_empty());
    assert_eq!(evidence.counts.analyzed, 0);
    assert_eq!(evidence.counts.failed, 0);
    // The discovery identities survive untouched.
    assert_eq!(evidence.counts.discovered, 1);
    assert_eq!(evidence.counts.selected, 1);
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn capped_workspace_preserves_the_capped_status_and_denominator() -> Result<(), String> {
    let root = unique_test_root("capped");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    for name in ["alpha.py", "beta.py", "gamma.py"] {
        write_file(&root.join(name), "def value():\n    return 1\n")?;
    }
    let limit = RepoWorkingSetLimit {
        limit: 2,
        source: RepoWorkingSetCapSource::EnvOverride,
    };
    let input = super::super::select_repo_input_with_limit(&root, limit);
    assert_eq!(input.status, PythonRepoRunStatus::Capped);
    let evidence = build_repo_evidence(&input, &root);

    assert_eq!(evidence.status, PythonRepoRunStatus::Capped);
    assert!(!evidence.status.can_support_full_denominator());
    assert_eq!(evidence.working_set_limit, limit);
    assert_eq!(evidence.recovery_routes.len(), 2);
    let counts = &evidence.counts;
    assert_eq!(counts.selected, 2);
    assert_eq!(counts.capped, 1);
    assert_eq!(counts.analyzed, 2);
    assert_eq!(counts.failed, 0);
    assert_eq!(counts.analyzed + counts.failed, counts.selected);
    // Only the selected files produced evidence.
    assert_eq!(evidence.files.len(), 2);
    assert!(
        evidence
            .owners
            .iter()
            .all(|owner| { owner.file == "alpha.py" || owner.file == "beta.py" })
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn ambiguous_selected_files_block_a_complete_status() -> Result<(), String> {
    let root = unique_test_root("ambiguous");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    write_file(&root.join("app.py"), "def run():\n    return 1\n")?;
    // Hand-built input with an ambiguous-role selected file: counted,
    // never read, and it must keep the run partial (fail-closed).
    let input = PythonRepoInput {
        status: PythonRepoRunStatus::Selected,
        production_files: vec![PathBuf::from("app.py")],
        test_files: Vec::new(),
        helper_files: Vec::new(),
        capped_source_paths: Vec::new(),
        ambiguous_files: vec![PathBuf::from("mystery.py")],
        counts: DiscoveryCounts {
            discovered: 2,
            selected: 2,
            analyzed_candidates: 1,
            skipped: 0,
            excluded_by_role: 0,
            capped: 0,
            failed: 0,
            analyzed: 0,
            unreadable_subtrees: 0,
        },
        working_set_limit: default_limit(),
        recovery_routes: CAP_RECOVERY_ROUTES,
        test_framework: None,
    };
    let evidence = build_repo_evidence(&input, &root);
    assert_eq!(
        evidence.status,
        PythonRepoRunStatus::Partial {
            reason: PartialRunReason::UnanalyzedAmbiguous { count: 1 }
        }
    );
    assert!(!evidence.status.can_support_full_denominator());
    let mystery = find_file(&evidence, "mystery.py")?;
    assert_eq!(mystery.role, "unknown");
    assert!(!mystery.analyzed);
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn weak_oracle_relation_is_distinguishable_from_no_relation() -> Result<(), String> {
    let root = unique_test_root("weak-vs-none");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    // `observed` reaches a smoke oracle; `lonely` has no related test.
    write_file(
        &root.join("app.py"),
        "def observed():\n    return 1\n\n\ndef lonely():\n    return 2\n",
    )?;
    write_file(
        &root.join("test_app.py"),
        "from app import observed\n\n\ndef test_observed():\n    assert observed()\n",
    )?;
    let input = super::super::select_repo_input_with_limit(&root, default_limit());
    let evidence = build_repo_evidence(&input, &root);

    let observed = find_owner(&evidence, "observed")?;
    assert_eq!(observed.related_tests.len(), 1);
    assert!(observed.related_tests[0].relation_uses_oracle);
    assert_eq!(
        observed.related_tests[0].oracle_strength,
        OracleStrength::Smoke
    );
    let item = &observed.behavior_items[0];
    assert!(item.has_oracle_eligible_relation);
    assert_eq!(item.strongest_oracle_strength, OracleStrength::Smoke);

    // No relation at all — a different fact from a weak oracle. The
    // same-stem file (`test_app` stem == owner file stem) only exercises
    // the sibling `observed`, and a test is related to an owner only when
    // it references the owner (RIPR-SPEC-0028), so `lonely` has no link
    // that could be read as reach (the wrong-owner guard surface).
    let lonely = find_owner(&evidence, "lonely")?;
    assert!(
        lonely.related_tests.is_empty(),
        "a sibling-only same-stem test must not relate `lonely`: {:?}",
        lonely.related_tests
    );
    assert!(!lonely.behavior_items[0].has_oracle_eligible_relation);
    assert_eq!(
        lonely.behavior_items[0].strongest_oracle_strength,
        OracleStrength::Unknown
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn module_object_write_is_limited_by_a_rebinding_test_unless_a_live_reader_credits_it()
-> Result<(), String> {
    let route = "from types import SimpleNamespace\n\nresponse = SimpleNamespace(status_code=200)\n\n\ndef checkout(expired):\n    response.status_code = 400\n";
    let live = "from route import checkout, response\n\n\ndef test_live():\n    checkout(True)\n    assert response.status_code == 400\n";
    let reload = "import importlib\nimport route\nfrom route import checkout, response\n\n\ndef test_reload():\n    importlib.reload(route)\n    checkout(True)\n    assert response.status_code == 400\n";
    let limits =
        |label: &str, tests: &[(&str, &str)]| -> Result<Vec<Option<StaticLimitKind>>, String> {
            let root = unique_test_root(label);
            std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
            write_file(&root.join("route.py"), route)?;
            for (name, body) in tests {
                write_file(&root.join(name), body)?;
            }
            let input = super::super::select_repo_input_with_limit(&root, default_limit());
            let evidence = build_repo_evidence(&input, &root);
            let checkout = find_owner(&evidence, "checkout")?;
            let kinds = checkout
                .behavior_items
                .iter()
                .map(|item| item.static_limit)
                .collect();
            std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
            Ok(kinds)
        };
    // The rebinding test alone limits the write.
    assert_eq!(
        limits("rebind-only", &[("test_reload.py", reload)])?,
        vec![Some(StaticLimitKind::MockedModule)]
    );
    // A live reader beside it credits the write, so the item is not
    // limited, matching the finding classifier.
    assert_eq!(
        limits(
            "rebind-live",
            &[("test_reload.py", reload), ("test_live.py", live)]
        )?,
        vec![None]
    );
    Ok(())
}

#[test]
fn dynamic_import_site_yields_a_typed_static_limit_row() -> Result<(), String> {
    let root = unique_test_root("static-limit");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    write_file(
        &root.join("loader.py"),
        "import importlib\n\n\ndef load(name):\n    return importlib.import_module(name)\n",
    )?;
    let input = super::super::select_repo_input_with_limit(&root, default_limit());
    let evidence = build_repo_evidence(&input, &root);

    assert_eq!(evidence.status, PythonRepoRunStatus::Complete);
    let load = find_owner(&evidence, "load")?;
    let item = load
        .behavior_items
        .iter()
        .find(|item| item.static_limit.is_some())
        .ok_or("expected a statically limited behavior item")?;
    assert_eq!(item.static_limit, Some(StaticLimitKind::MissingImportGraph));
    // A limited item carries no canonical gap, mirroring diff mode.
    assert!(item.canonical_gap.is_none());
    let [
        PythonRepoLimitation::StaticLimit {
            file,
            owner,
            line,
            kind,
        },
    ] = &evidence.limitations[..]
    else {
        return Err(format!(
            "expected one StaticLimit limitation, got {:?}",
            evidence.limitations
        ));
    };
    assert_eq!(file, "loader.py");
    assert_eq!(owner, "load");
    assert_eq!(*line, item.line);
    assert_eq!(*kind, StaticLimitKind::MissingImportGraph);
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn repeated_runs_are_byte_and_digest_deterministic() -> Result<(), String> {
    let root = unique_test_root("determinism");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    write_file(
        &root.join("app.py"),
        "def run(flag):\n    if flag:\n        return 1\n    return 2\n",
    )?;
    write_file(
        &root.join("test_app.py"),
        "from app import run\n\n\ndef test_run():\n    assert run(True) == 1\n",
    )?;
    write_file(&root.join("gen_pb2.py"), "# generated\n")?;
    write_file(&root.join("vendor/dep.py"), "VALUE = 2\n")?;
    let first = build_repo_evidence(
        &super::super::select_repo_input_with_limit(&root, default_limit()),
        &root,
    );
    let second = build_repo_evidence(
        &super::super::select_repo_input_with_limit(&root, default_limit()),
        &root,
    );

    // Identical evidence, identical serialization, identical digest.
    assert_eq!(first, second);
    let first_bytes = format!("{first:?}");
    let second_bytes = format!("{second:?}");
    assert_eq!(first_bytes, second_bytes);
    assert_eq!(
        fnv1a64(first_bytes.as_bytes()),
        fnv1a64(second_bytes.as_bytes())
    );
    // Non-vacuous: the run carries owners, items, and excluded counts.
    assert!(!first.owners.is_empty());
    assert!(
        first
            .owners
            .iter()
            .any(|owner| !owner.behavior_items.is_empty())
    );
    assert_eq!(first.counts.excluded_by_role, 2);
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

#[test]
fn repeated_identical_statements_in_owner_get_sequential_finding_and_probe_ids()
-> Result<(), String> {
    let root = unique_test_root("repeated_stmt_ids");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    // Three identical statements under the same function
    write_file(
        &root.join("app.py"),
        "def run():\n    x = 1\n    x = 1\n    x = 1\n",
    )?;
    let evidence = build_repo_evidence(
        &super::super::select_repo_input_with_limit(&root, default_limit()),
        &root,
    );
    assert_eq!(evidence.findings.len(), 3);
    let id0 = &evidence.findings[0].id;
    let id1 = &evidence.findings[1].id;
    let id2 = &evidence.findings[2].id;
    assert_ne!(id0, id1);
    assert_ne!(id1, id2);
    assert_ne!(id0, id2);
    assert_eq!(id1, &format!("{id0}.2"));
    assert_eq!(id2, &format!("{id0}.3"));
    assert_eq!(&evidence.findings[0].probe.id.0, id0);
    assert_eq!(&evidence.findings[1].probe.id.0, id1);
    assert_eq!(&evidence.findings[2].probe.id.0, id2);
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    Ok(())
}

/// #18735: repo-mode behavior items compute result selectors like check mode.
#[test]
fn build_behavior_item_matches_check_mode_subscript_alignment() -> Result<(), String> {
    use super::super::super::owners_tests::{extract_owners, extract_tests};
    use super::super::super::{classify_change_with_old, related_test_candidates};
    use crate::domain::ExposureClass;
    use std::path::Path;

    const SOURCE: &str =
        "class View:\n    def payload(self):\n        return {\"changed\": 1, \"stable\": 7}\n";
    const TEST_CHANGED: &str = "from app.view import View\n\n\ndef test_payload():\n    response = View().payload()\n    assert response[\"changed\"] == 2\n";
    let path = Path::new("app/view.py");
    let owners = extract_owners(path, SOURCE);
    let owner = owners
        .iter()
        .find(|candidate| candidate.qualified_name == "View.payload")
        .ok_or("expected the payload owner")?;
    let after = "        return {\"changed\": 2, \"stable\": 7}";
    let before = "        return {\"changed\": 1, \"stable\": 7}";

    let tests = extract_tests(Path::new("tests/test_view.py"), TEST_CHANGED);
    let candidates = related_test_candidates(owner, &tests);
    let check = classify_change_with_old(path, 3, after, Some(before), &owners, &tests)
        .ok_or("expected a check-mode finding")?;
    let owner_bundle = (
        candidates,
        Vec::new(),
        crate::analysis::language::python::sink_alignment::owner_global_names(SOURCE, owner),
    );
    let behavior_ctx = BehaviorItemContext {
        owner_source: SOURCE,
        owner_bundle: &owner_bundle,
        owners: &owners,
    };
    let item = build_behavior_item(path, owner, 3, after, &tests, &behavior_ctx);
    assert_eq!(check.class, ExposureClass::Exposed);
    assert_eq!(item.oracle_alignment, "direct");
    Ok(())
}
