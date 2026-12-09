#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "output"))]
use super::{FORMAT_SPECS, OutputFormat};

/// #11598: the machine/human split decides whether piped progress is off
/// by default, so pin both sides by CLI name.
#[test]
fn machine_readable_formats_are_the_documents_and_the_agent_report() {
    for (name, machine) in [
        ("json", true),
        ("json-compact", true),
        ("json-terse", true),
        ("sarif", true),
        ("sarif-compact", true),
        ("repo-sarif-compact", true),
        ("badge-json", true),
        ("repo-exposure-json", true),
        ("agent", true),
        ("missed-txt", true),
        ("human", false),
        ("human-full", false),
        ("github", false),
        ("repo-seams-md", false),
    ] {
        let parsed = OutputFormat::parse_cli_name(name);
        assert_eq!(
            parsed.map(|format| format.is_machine_readable()),
            Some(machine),
            "{name}"
        );
    }
}

#[test]
fn parses_missed_txt_as_a_single_name() {
    assert_eq!(
        OutputFormat::parse_cli_name("missed-txt"),
        Some(OutputFormat::MissedTxt)
    );
    assert_eq!(OutputFormat::MissedTxt.primary_cli_name(), "missed-txt");
}

#[test]
fn parses_human_full_aliases() {
    assert_eq!(
        OutputFormat::parse_cli_name("human-full"),
        Some(OutputFormat::HumanFull)
    );
    assert_eq!(
        OutputFormat::parse_cli_name("text-full"),
        Some(OutputFormat::HumanFull)
    );
}

#[test]
fn human_full_is_not_repo_scope() {
    assert!(!OutputFormat::HumanFull.is_repo_scope());
    assert!(!OutputFormat::HumanFull.is_repo_seam_inventory());
}

#[test]
fn output_format_is_repo_scope_only_for_repo_variants() {
    for spec in FORMAT_SPECS {
        assert_eq!(
            spec.format.is_repo_scope(),
            spec.is_repo_seam_inventory,
            "repo scope should match metadata for {:?}",
            spec.format
        );
    }
}

#[test]
fn repo_artifact_formats_use_repo_seam_short_circuit() {
    for spec in FORMAT_SPECS {
        assert_eq!(
            spec.format.is_repo_seam_inventory(),
            spec.is_repo_seam_inventory,
            "repo seam short-circuit should match metadata for {:?}",
            spec.format
        );
    }
}

/// #4945: the invocation-time audit-path cost disclosure covers exactly
/// the full-repo analysis formats — the help's "Repo-scope
/// (full-repo analysis)" group, `agent-seam-packets-json`, and (since
/// #5261 moved their basis onto the full classified inventory) the two
/// seam-native repo badge formats — and no diff-scoped, badge-plus, or
/// gap-ledger surface claims minutes it does not charge. The warm-rerun
/// clause is honest per format: only the cache-backed
/// classified/compact-classified walks claim seam-facts cache reuse; the
/// raw `repo-seams-*` walks disclose that every run pays the full walk
/// (#4945 review).
#[test]
fn repo_format_audit_path_disclosure_covers_exactly_the_full_repo_analysis_group()
-> Result<(), String> {
    let workspace_root = std::env::temp_dir().join(format!(
        "ripr-format-audit-disclosure-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&workspace_root);
    std::fs::create_dir_all(&workspace_root).map_err(|err| err.to_string())?;
    if crate::analysis::seam_cache::RepoSeamFactCache::at(&workspace_root).has_stored_entries() {
        // An inherited `RIPR_CACHE_DIR` already holds entries; the cold
        // assertions below need an empty cache scoped to this workspace.
        eprintln!("skipped: ambient cache directory already holds entries");
        let _ = std::fs::remove_dir_all(&workspace_root);
        return Ok(());
    }
    for spec in FORMAT_SPECS {
        let disclosure = spec.format.repo_audit_path_disclosure(&workspace_root);
        assert_eq!(
            spec.format.is_full_repo_analysis(),
            spec.is_full_repo_analysis,
            "full-repo-analysis predicate should match metadata for {:?}",
            spec.format
        );
        assert_eq!(
            spec.format.is_seam_fact_cache_backed(),
            spec.is_seam_fact_cache_backed,
            "cache-backed predicate should match metadata for {:?}",
            spec.format
        );
        if spec.is_full_repo_analysis {
            let disclosure =
                disclosure.ok_or_else(|| format!("missing disclosure for {:?}", spec.format))?;
            assert!(
                disclosure.contains("full-repo audit path"),
                "disclosure must name the audit path: {disclosure}"
            );
            assert!(
                disclosure.contains("minutes"),
                "disclosure must name the cold-run cost class: {disclosure}"
            );
            assert!(
                disclosure.contains(spec.format.primary_cli_name()),
                "disclosure must name the format: {disclosure}"
            );
            if spec.is_seam_fact_cache_backed {
                assert!(
                    disclosure.contains("no seam-facts cache present yet"),
                    "cache-backed format without cache must not promise warm reruns: {disclosure}"
                );
                assert!(
                    !disclosure.contains("warm reruns can reuse the seam-facts cache"),
                    "cache-backed format without cache must not promise warm reruns: {disclosure}"
                );
            } else {
                assert!(
                    disclosure.contains("every run pays the full walk"),
                    "raw seam format must disclose the uncached walk: {disclosure}"
                );
                assert!(
                    !disclosure.contains("warm reruns reuse"),
                    "raw seam format must not claim cache-backed warm reruns: {disclosure}"
                );
            }
        } else {
            assert!(
                disclosure.is_none(),
                "non-audit format {:?} must not claim audit-path cost: {disclosure:?}",
                spec.format
            );
            assert!(
                !spec.is_seam_fact_cache_backed,
                "non-audit format {:?} must not claim cache-backed warm reruns",
                spec.format
            );
        }
    }
    let _ = std::fs::remove_dir_all(&workspace_root);
    Ok(())
}

/// #12505: cache-presence-aware warm-rerun disclosure flips once a family
/// has stored entries.
#[test]
fn repo_audit_path_disclosure_is_cache_presence_aware() -> Result<(), String> {
    let workspace_root =
        std::env::temp_dir().join(format!("ripr-format-cache-presence-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&workspace_root);
    std::fs::create_dir_all(&workspace_root).map_err(|err| err.to_string())?;
    let format = OutputFormat::RepoExposureJson;
    let cache = crate::analysis::seam_cache::RepoSeamFactCache::at(&workspace_root);
    // `RIPR_CACHE_DIR` can point the cache at a shared directory; this
    // test writes probe entries, so it only runs against a cache that is
    // empty and scoped to its own workspace.
    if cache.has_stored_entries() {
        eprintln!("skipped: ambient cache directory already holds entries");
        let _ = std::fs::remove_dir_all(&workspace_root);
        return Ok(());
    }
    let cold = format
        .repo_audit_path_disclosure(&workspace_root)
        .ok_or("missing disclosure")?;
    assert!(
        cold.contains("no seam-facts cache present yet"),
        "cold disclosure: {cold}"
    );
    // Leftovers of a skipped or failed store are not entries (#12505
    // review): a publication lock and an empty key directory.
    for (dir, sharded) in cache.entry_dirs() {
        std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
        std::fs::write(dir.join("abc.lock"), b"x").map_err(|err| err.to_string())?;
        if sharded {
            std::fs::create_dir_all(dir.join("empty-key")).map_err(|err| err.to_string())?;
        }
    }
    let leftovers = format
        .repo_audit_path_disclosure(&workspace_root)
        .ok_or("missing leftovers disclosure")?;
    assert!(
        leftovers.contains("no seam-facts cache present yet"),
        "lock-only cache must not promise warm reruns: {leftovers}"
    );
    for (dir, sharded) in cache.entry_dirs() {
        if sharded {
            let key_dir = dir.join("published-key");
            std::fs::create_dir_all(&key_dir).map_err(|err| err.to_string())?;
            std::fs::write(key_dir.join("manifest.json"), b"{}").map_err(|err| err.to_string())?;
        } else {
            std::fs::write(dir.join("presence-probe.json"), b"{}")
                .map_err(|err| err.to_string())?;
        }
    }
    let warm = format
        .repo_audit_path_disclosure(&workspace_root)
        .ok_or("missing warm disclosure")?;
    assert!(
        warm.contains("warm reruns can reuse the seam-facts cache"),
        "warm disclosure: {warm}"
    );
    for (dir, _) in cache.entry_dirs() {
        let _ = std::fs::remove_dir_all(dir);
    }
    let _ = std::fs::remove_dir_all(&workspace_root);
    Ok(())
}

#[test]
fn repo_format_audit_path_group_is_the_full_repo_analysis_formats() {
    let expected: Vec<&str> = vec![
        "repo-seams-json",
        "repo-seams-md",
        "repo-exposure-json",
        "repo-exposure-summary-json",
        "repo-exposure-md",
        "repo-sarif",
        "repo-sarif-compact",
        "agent-seam-packets-json",
        // #5261/#5263 review: the seam-native repo badge formats walk
        // the same full classified inventory as repo-exposure, so they
        // disclose the same cost class.
        "repo-badge-json",
        "repo-badge-shields",
        "repo-badge-plus-json",
        "repo-badge-plus-shields",
    ];
    let mut observed: Vec<&str> = FORMAT_SPECS
        .iter()
        .filter(|spec| spec.is_full_repo_analysis)
        .map(|spec| spec.format.primary_cli_name())
        .collect();
    observed.sort_unstable();
    let mut sorted_expected = expected.clone();
    sorted_expected.sort_unstable();
    assert_eq!(
        observed, sorted_expected,
        "the audit-path disclosure group must be exactly the full-repo analysis formats"
    );
}

/// #4945 review: only the classified/compact-classified audit walks read
/// a seam-facts cache. The raw `repo-seams-*` walks rebuild the corpus
/// index every run (`inventory_seams_at_with_config` never touches
/// `RepoSeamFactCache`), so exactly these classified walks may claim
/// warm reruns.
#[test]
fn repo_format_audit_path_cache_backed_group_is_exactly_the_classified_walks() {
    let expected: Vec<&str> = vec![
        "repo-exposure-json",
        "repo-exposure-summary-json",
        "repo-exposure-md",
        "repo-sarif",
        "repo-sarif-compact",
        "agent-seam-packets-json",
        // #5261/#5263 review: the seam-native repo badge formats read
        // the same classified cache, so their disclosures may claim warm
        // reruns too.
        "repo-badge-json",
        "repo-badge-shields",
        "repo-badge-plus-json",
        "repo-badge-plus-shields",
    ];
    let mut observed: Vec<&str> = FORMAT_SPECS
        .iter()
        .filter(|spec| spec.is_seam_fact_cache_backed)
        .map(|spec| spec.format.primary_cli_name())
        .collect();
    observed.sort_unstable();
    let mut sorted_expected = expected.clone();
    sorted_expected.sort_unstable();
    assert_eq!(
        observed, sorted_expected,
        "the warm-rerun cache claim must cover exactly the classified walks"
    );
}

#[test]
fn output_format_parse_cli_name_uses_declared_names() {
    for spec in FORMAT_SPECS {
        for cli_name in spec.cli_names {
            assert_eq!(
                OutputFormat::parse_cli_name(cli_name),
                Some(spec.format),
                "CLI name {:?} should parse to {:?}",
                cli_name,
                spec.format
            );
        }
    }
    assert_eq!(OutputFormat::parse_cli_name("xml"), None);
}
