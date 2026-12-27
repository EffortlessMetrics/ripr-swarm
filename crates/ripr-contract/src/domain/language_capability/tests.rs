use super::*;

#[test]
fn repo_mode_no_repair_routing_reason_is_registry_derived() {
    for (language, name) in [
        (LanguageId::Python, "python"),
        (LanguageId::TypeScript, "typescript"),
        (LanguageId::JavaScript, "javascript"),
    ] {
        assert_eq!(
            cell_state(language, Repo, CapabilityFamily::RepairRouting),
            NotProven
        );
        assert_eq!(
            repo_mode_no_repair_routing_reason(language),
            Some(format!(
                "repo-mode findings have no repair routing ({name}/any/repo/repair_routing is not_proven)"
            ))
        );
    }
}

/// Rust repo-mode repair routing is absent on purpose (#5531): the Rust
/// repair path (RIPR-SPEC-0057) is validated for diff-scoped findings only,
/// and repo-mode static facts being established implies nothing about it.
#[test]
fn rust_repo_repair_routing_is_deliberately_absent_and_fails_closed() {
    assert_eq!(cell_state(LanguageId::Rust, Repo, RepairRouting), NotProven);
    assert!(
        !CAPABILITY_CELLS
            .iter()
            .any(|cell| cell.mode == Repo && cell.family == RepairRouting),
        "no language registers repo-mode repair routing; adding one needs its own validated path and this test updated"
    );
    assert!(!family_established_for_any_framework(
        LanguageId::Rust,
        Repo,
        RepairRouting
    ));
    assert_eq!(
        repo_mode_no_repair_routing_reason(LanguageId::Rust),
        Some(
            "repo-mode findings have no repair routing (rust/any/repo/repair_routing is not_proven)"
                .to_string()
        )
    );
    // Neighbors stay established: absence is not inherited from them, and
    // they do not imply the absent cell.
    assert!(state_establishes_capability(cell_state(
        LanguageId::Rust,
        Repo,
        StaticFacts
    )));
    assert!(state_establishes_capability(cell_state(
        LanguageId::Rust,
        Diff,
        RepairRouting
    )));
}

/// Exhaustive on purpose: adding a family is a compile error here until the
/// author records which producer/consumer needs it and registers cells.
#[test]
fn capability_families_are_the_two_backed_by_consumers() {
    fn backed(family: CapabilityFamily) -> &'static str {
        match family {
            CapabilityFamily::StaticFacts => "static_facts",
            CapabilityFamily::RepairRouting => "repair_routing",
        }
    }
    for cell in CAPABILITY_CELLS {
        assert_eq!(backed(cell.family), cell.family.as_str());
    }
}

#[test]
fn absent_repo_repair_routing_cells_are_not_proven_and_fail_closed() {
    for language in [LanguageId::TypeScript, LanguageId::JavaScript] {
        assert_eq!(
            cell_state(language, Repo, RepairRouting),
            NotProven,
            "{language:?} has no repo repair_routing cell"
        );
        assert!(!state_establishes_capability(cell_state(
            language,
            Repo,
            RepairRouting
        )));
        assert!(state_establishes_capability(cell_state(
            language,
            Diff,
            RepairRouting
        )));
    }
}

#[test]
fn current_table_is_consistent() {
    assert_eq!(
        capability_violations(CAPABILITY_CELLS),
        Vec::<String>::new()
    );
}

/// Independent transcription of `docs/status/SUPPORT_TIERS.md` and
/// `docs/LANGUAGE_ADAPTER_PREVIEW.md`: widening any cell must fail here.
#[test]
fn table_matches_the_documented_support_statement() {
    const FALLBACK: &str = "supported_with_required_fallback";
    let expected: [(&str, &str, &str); 16] = [
        ("rust/any/diff/static_facts", FALLBACK, "usable_alpha"),
        ("rust/any/repo/static_facts", FALLBACK, "usable_alpha"),
        ("rust/any/diff/repair_routing", FALLBACK, "usable_alpha"),
        ("python/any/diff/static_facts", FALLBACK, "preview"),
        ("python/any/repo/static_facts", FALLBACK, "preview"),
        (
            "python/pytest/diff/repair_routing",
            FALLBACK,
            "usable_alpha",
        ),
        (
            "python/unittest/diff/repair_routing",
            FALLBACK,
            "usable_alpha",
        ),
        ("typescript/any/diff/static_facts", FALLBACK, "preview"),
        ("typescript/any/repo/static_facts", FALLBACK, "preview"),
        ("typescript/any/diff/repair_routing", FALLBACK, "preview"),
        ("javascript/any/diff/static_facts", FALLBACK, "preview"),
        ("javascript/any/repo/static_facts", FALLBACK, "preview"),
        ("javascript/any/diff/repair_routing", FALLBACK, "preview"),
        ("perl/any/diff/static_facts", "not_proven", "preview"),
        ("perl/any/repo/static_facts", "not_proven", "preview"),
        ("perl/any/diff/repair_routing", "not_proven", "preview"),
    ];
    let mut actual: Vec<(String, &str, &str)> = CAPABILITY_CELLS
        .iter()
        .map(|cell| {
            (
                format!(
                    "{}/{}/{}/{}",
                    cell.language.as_str(),
                    cell.framework,
                    cell.mode.as_str(),
                    cell.family.as_str()
                ),
                cell.state.as_str(),
                cell.tier_ceiling.as_str(),
            )
        })
        .collect();
    actual.sort();
    let mut wanted: Vec<(String, &str, &str)> = expected
        .iter()
        .map(|(id, state, tier)| (id.to_string(), *state, *tier))
        .collect();
    wanted.sort();
    assert_eq!(actual, wanted);
}

#[test]
fn every_routed_language_has_a_cell() {
    for language in LanguageId::ALL
        .into_iter()
        .filter(|language| in_published_registry(*language))
    {
        assert!(
            cells_for(language).next().is_some(),
            "missing cells for {}",
            language.as_str()
        );
    }
}

/// Capability contract 0.1 closes its language enum over five languages.
#[test]
fn julia_is_left_out_of_the_published_registry() {
    let listed: Vec<_> = LanguageId::ALL
        .into_iter()
        .filter(|language| in_published_registry(*language))
        .map(|language| language.as_str())
        .collect();
    assert_eq!(
        listed,
        ["rust", "typescript", "javascript", "python", "perl"]
    );
    assert!(cells_for(LanguageId::Julia).next().is_none());
}

#[test]
fn typescript_and_javascript_keep_distinct_identity() {
    let ts: Vec<_> = cells_for(LanguageId::TypeScript).map(cell_id).collect();
    let js: Vec<_> = cells_for(LanguageId::JavaScript).map(cell_id).collect();
    assert_eq!(ts.len(), js.len());
    assert!(ts.iter().all(|id| id.starts_with("typescript/")));
    assert!(js.iter().all(|id| id.starts_with("javascript/")));
}

#[test]
fn python_repo_repair_routing_is_not_established_but_diff_is() {
    assert!(family_established_for_any_framework(
        LanguageId::Python,
        Diff,
        RepairRouting
    ));
    assert!(!family_established_for_any_framework(
        LanguageId::Python,
        Repo,
        RepairRouting
    ));
    assert!(finding_is_repo_scoped(&[
        REPO_SCOPE_EVIDENCE_LINE.to_string()
    ]));
    assert!(!finding_is_repo_scoped(&["owner: f".to_string()]));
}

#[test]
fn framework_specific_repair_does_not_widen_to_language_wide() {
    let python_repair_any = cells_for(LanguageId::Python).any(|cell| {
        cell.family == CapabilityFamily::RepairRouting && cell.framework == FRAMEWORK_ANY
    });
    assert!(!python_repair_any);
    assert!(cells_for(LanguageId::Python).any(|cell| cell.framework == "pytest"));
    assert!(cells_for(LanguageId::Python).any(|cell| cell.framework == "unittest"));
}

#[test]
fn typescript_repo_cell_is_bounded_preview_with_partial_disclosure() {
    let state = |mode| {
        cells_for(LanguageId::TypeScript)
            .find(|cell| cell.mode == mode && cell.family == CapabilityFamily::StaticFacts)
            .map(|cell| cell.state)
    };
    assert_eq!(
        state(AnalysisMode::Diff),
        Some(SupportState::SupportedWithRequiredFallback)
    );
    assert_eq!(
        state(AnalysisMode::Repo),
        Some(SupportState::SupportedWithRequiredFallback)
    );
    let repo_limit = cells_for(LanguageId::TypeScript)
        .find(|cell| {
            cell.mode == AnalysisMode::Repo && cell.family == CapabilityFamily::StaticFacts
        })
        .and_then(|cell| cell.limit);
    assert!(repo_limit.is_some_and(|limit| limit.contains("partial_reason")));
}

#[test]
fn duplicate_missing_proof_and_missing_limit_are_rejected() {
    let base = CAPABILITY_CELLS[0];
    let mut no_proof = base;
    no_proof.framework = "other";
    no_proof.proof_refs = &[];
    let mut no_limit = base;
    no_limit.framework = "third";
    no_limit.limit = None;
    let violations = capability_violations(&[base, base, no_proof, no_limit]);
    assert!(
        violations.iter().any(|v| v.contains("duplicate")),
        "{violations:?}"
    );
    assert!(
        violations.iter().any(|v| v.contains("no proof reference")),
        "{violations:?}"
    );
    assert!(
        violations
            .iter()
            .any(|v| v.contains("no limit or fallback")),
        "{violations:?}"
    );
    assert!(
        violations
            .iter()
            .any(|v| v.contains("has no capability cell")),
        "{violations:?}"
    );
}

#[test]
fn digest_ignores_row_order_and_tracks_semantics() {
    let mut reordered = CAPABILITY_CELLS.to_vec();
    reordered.reverse();
    assert_eq!(
        semantic_digest(CAPABILITY_CELLS),
        semantic_digest(&reordered)
    );
    let mut changed = CAPABILITY_CELLS.to_vec();
    changed[0].state = SupportState::NotProven;
    assert_ne!(semantic_digest(CAPABILITY_CELLS), semantic_digest(&changed));
}

#[test]
fn support_vocabulary_is_closed_and_unique() {
    let mut wires: Vec<_> = SupportState::ALL.iter().map(|s| s.as_str()).collect();
    wires.sort_unstable();
    wires.dedup();
    assert_eq!(wires.len(), 7);
}

#[test]
fn a_cell_is_never_borrowed_from_another_language_or_framework() {
    // Python has only framework-specific repair cells, and Perl's cells
    // establish nothing, while Rust establishes both families.
    assert_eq!(
        cell_state(LanguageId::Rust, Diff, RepairRouting),
        SupportState::SupportedWithRequiredFallback
    );
    assert_eq!(
        cell_state(LanguageId::Python, Diff, RepairRouting),
        NotProven
    );
    assert_eq!(
        cell_state(LanguageId::Perl, Diff, CapabilityFamily::StaticFacts),
        NotProven
    );
    assert!(family_established_for_any_framework(
        LanguageId::Rust,
        Diff,
        CapabilityFamily::StaticFacts
    ));
    assert!(!family_established_for_any_framework(
        LanguageId::Perl,
        Diff,
        CapabilityFamily::StaticFacts
    ));
}

#[test]
fn repo_scope_is_read_from_any_one_evidence_line() {
    assert!(finding_is_repo_scoped(&[
        "owner: f".to_string(),
        REPO_SCOPE_EVIDENCE_LINE.to_string(),
    ]));
    assert!(!finding_is_repo_scoped(&[]));
}
