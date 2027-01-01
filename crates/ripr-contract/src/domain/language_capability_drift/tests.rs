use super::*;

fn all_bindings() -> Vec<&'static Binding> {
    BINDINGS.iter().collect()
}

#[test]
fn the_generated_registry_block_matches_the_table() {
    assert_eq!(
        registry_block_violations(
            &current_support_tiers(),
            CAPABILITY_CELLS,
            "docs/status/SUPPORT_TIERS.md"
        ),
        Vec::<String>::new()
    );
}

fn synthetic_doc() -> String {
    format!(
        "# Doc\n\nprose\n\n{}\n\nmore prose\n",
        render_registry_block(CAPABILITY_CELLS)
    )
}

#[test]
fn a_changed_cell_state_makes_the_registry_block_stale() {
    let doc = synthetic_doc();
    assert_eq!(
        registry_block_violations(&doc, CAPABILITY_CELLS, "doc"),
        Vec::<String>::new()
    );
    let mut cells = CAPABILITY_CELLS.to_vec();
    cells[0].state = super::super::language_capability::SupportState::Stale;
    assert_ne!(cells[0].state, CAPABILITY_CELLS[0].state);
    let violations = registry_block_violations(&doc, &cells, "doc");
    assert!(
        violations.iter().any(|v| v.contains("stale")),
        "{violations:?}"
    );
}

#[test]
fn a_hand_edited_or_missing_registry_block_is_drift() {
    let doc = synthetic_doc();
    let edited = doc.replacen("| `supported", "| `edited", 1);
    assert_ne!(edited, doc);
    assert!(
        registry_block_violations(&edited, CAPABILITY_CELLS, "doc")
            .iter()
            .any(|v| v.contains("stale"))
    );
    let removed = doc.replace(REGISTRY_END, "");
    assert_ne!(removed, doc);
    assert!(
        registry_block_violations(&removed, CAPABILITY_CELLS, "doc")
            .iter()
            .any(|v| v.contains("marker"))
    );
}

#[test]
fn the_preview_guide_agrees_with_the_registry() {
    assert_eq!(
        preview_guide_violations(&current_preview_guide(), CAPABILITY_CELLS),
        Vec::<String>::new()
    );
}

#[test]
fn the_preview_guide_not_proven_claims_are_read() {
    let doc = current_preview_guide();
    let claims = prose_not_proven_claims(&doc);
    assert!(
        claims.contains(&"python/any/repo/repair_routing".to_string())
            && claims.contains(&"typescript/any/repo/repair_routing".to_string()),
        "{claims:?}"
    );
}

#[test]
fn a_hand_edited_preview_guide_block_is_drift() {
    let doc = current_preview_guide();
    let edited = doc.replacen("| `preview` |", "| `usable_alpha` |", 1);
    assert_ne!(edited, doc);
    let violations = preview_guide_violations(&edited, CAPABILITY_CELLS);
    assert!(
        violations.iter().any(|v| v.contains("stale")),
        "{violations:?}"
    );
    let removed = doc.replace(REGISTRY_END, "");
    assert!(
        preview_guide_violations(&removed, CAPABILITY_CELLS)
            .iter()
            .any(|v| v.contains("marker"))
    );
}

#[test]
fn preview_guide_prose_contradicting_the_registry_is_drift() {
    let doc = current_preview_guide();
    // Claims a cell the registry supports is not_proven.
    let wrong_state = doc.replacen(
        "typescript/any/repo/repair_routing is not_proven",
        "typescript/any/diff/repair_routing is not_proven",
        1,
    );
    assert_ne!(wrong_state, doc);
    assert!(
        preview_guide_violations(&wrong_state, CAPABILITY_CELLS)
            .iter()
            .any(|v| v.contains("typescript/any/diff/repair_routing is not_proven"))
    );
    // Re-introduces a hand-written per-cell tier.
    let tier = doc.replacen(
        "scoped repair-routing lane",
        "scoped `usable alpha` lane",
        1,
    );
    assert_ne!(tier, doc);
    assert!(
        preview_guide_violations(&tier, CAPABILITY_CELLS)
            .iter()
            .any(|v| v.contains("usable alpha"))
    );
    // The same prose is consistent against a registry where that cell
    // really is absent (an unclaimed cell is not a contradiction).
    let without: Vec<CapabilityCell> = CAPABILITY_CELLS
        .iter()
        .filter(|c| cell_id(c) != "typescript/any/diff/repair_routing")
        .cloned()
        .collect();
    assert!(
        !preview_guide_violations(&wrong_state, &without)
            .iter()
            .any(|v| v.contains("is not_proven"))
    );
}

#[test]
fn not_proven_claims_survive_backticks_emphasis_verbs_lists_and_wraps() {
    let held = "perl/any/diff/static_facts";
    for text in [
        "`perl/any/diff/static_facts` is not_proven",
        "perl/any/diff/static_facts is **not_proven**",
        "perl/any/diff/static_facts are `not_proven`",
        "perl/any/diff/static_facts remains not_proven",
        "perl/any/diff/static_facts stays *not_proven*",
        "perl/any/diff/static_facts\nis\n  not_proven",
        "`perl/any/diff/static_facts` and `perl/any/repo/static_facts` are not_proven",
    ] {
        assert!(
            prose_not_proven_claims(text).contains(&held.to_string()),
            "{text:?}"
        );
    }
    // Not claims: no verb, no cell-id subject, or a different sentence.
    for text in [
        "absent = `not_proven`, #5531",
        "registry `not_proven`",
        "the Perl cells are `not_proven` in the registry",
        "perl/any/diff/static_facts. Elsewhere it is not_proven",
    ] {
        assert!(prose_not_proven_claims(text).is_empty(), "{text:?}");
    }
}

#[test]
fn a_decorated_false_not_proven_claim_is_drift() {
    let doc = current_preview_guide();
    for claim in [
        "`python/pytest/diff/repair_routing` is not_proven",
        "python/pytest/diff/repair_routing is **not_proven**",
        "python/pytest/diff/repair_routing remains `not_proven`",
        "python/pytest/diff/repair_routing\nare not_proven",
    ] {
        let edited = format!("{doc}\n{claim}\n");
        assert!(
            preview_guide_violations(&edited, CAPABILITY_CELLS)
                .iter()
                .any(|v| v.contains("python/pytest/diff/repair_routing")),
            "{claim:?}"
        );
    }
}

#[test]
fn the_support_map_has_rows_to_check() {
    assert!(
        support_map(&current_support_tiers()).len() >= BINDINGS.len(),
        "SUPPORT_TIERS.md Current Support Map was not read"
    );
}

#[test]
fn the_table_agrees_with_the_support_map() {
    assert_eq!(
        drift_violations(&current_support_tiers(), CAPABILITY_CELLS, &all_bindings()),
        Vec::<String>::new()
    );
}

#[test]
fn a_documented_tier_below_the_ceiling_is_drift() {
    let doc = current_support_tiers().replacen(
        "| Python repair routing | `usable alpha` |",
        "| Python repair routing | `preview` |",
        1,
    );
    let violations = drift_violations(&doc, CAPABILITY_CELLS, &all_bindings());
    assert!(
        violations
            .iter()
            .any(|v| v.contains("python/pytest/diff/repair_routing")),
        "{violations:?}"
    );
}

#[test]
fn a_documented_tier_above_the_ceiling_is_drift() {
    let doc = current_support_tiers().replacen(
        "| Perl repair routing | `preview` |",
        "| Perl repair routing | `usable alpha` |",
        1,
    );
    let violations = drift_violations(&doc, CAPABILITY_CELLS, &all_bindings());
    assert!(
        violations.iter().any(|v| v.contains("perl/any/")),
        "{violations:?}"
    );
}

#[test]
fn a_removed_row_is_drift() {
    let doc: String = current_support_tiers()
        .lines()
        .filter(|line| !line.starts_with("| Rust gap repair loop |"))
        .collect::<Vec<_>>()
        .join("\n");
    let violations = drift_violations(&doc, CAPABILITY_CELLS, &all_bindings());
    assert!(
        violations
            .iter()
            .any(|v| v.contains("Rust gap repair loop")),
        "{violations:?}"
    );
}

#[test]
fn a_duplicate_support_row_is_drift() {
    let with_dup = current_support_tiers().replacen(
        "| Python repair routing | `usable alpha` |",
        "| Python repair routing | `usable alpha` |\n| Python repair routing | `preview` |",
        1,
    );
    assert_ne!(with_dup, current_support_tiers());
    let violations = drift_violations(&with_dup, CAPABILITY_CELLS, &all_bindings());
    assert!(
        violations
            .iter()
            .any(|v| v.contains("2 rows named `Python repair routing`")),
        "{violations:?}"
    );
}

#[test]
fn a_cell_bound_to_two_rows_is_drift() {
    let extra = Binding {
        row: "Rust gap repair loop",
        cells: &["perl/any/diff/static_facts"],
    };
    let mut bindings = all_bindings();
    bindings.push(&extra);
    let violations = drift_violations(&current_support_tiers(), CAPABILITY_CELLS, &bindings);
    assert!(
        violations
            .iter()
            .any(|v| v.contains("perl/any/diff/static_facts") && v.contains("2 support-map")),
        "{violations:?}"
    );
}

#[test]
fn a_binding_to_an_unknown_cell_is_drift() {
    let extra = Binding {
        row: "Perl repair routing",
        cells: &["perl/any/diff/nonexistent"],
    };
    let mut bindings = all_bindings();
    bindings.push(&extra);
    let violations = drift_violations(&current_support_tiers(), CAPABILITY_CELLS, &bindings);
    assert!(
        violations
            .iter()
            .any(|v| v.contains("not a capability cell")),
        "{violations:?}"
    );
}

#[test]
fn an_unknown_tier_word_is_drift() {
    let doc = current_support_tiers().replacen(
        "| Perl repair routing | `preview` |",
        "| Perl repair routing | `experimental` |",
        1,
    );
    let violations = drift_violations(&doc, CAPABILITY_CELLS, &all_bindings());
    assert!(
        violations.iter().any(|v| v.contains("`experimental`")),
        "{violations:?}"
    );
}

#[test]
fn a_new_cell_without_an_explicit_binding_is_drift() {
    let mut cells = CAPABILITY_CELLS.to_vec();
    let mut extra = cells[0];
    extra.framework = "vitest";
    extra.language = super::super::LanguageId::TypeScript;
    cells.push(extra);
    let violations = drift_violations(&current_support_tiers(), &cells, &all_bindings());
    assert!(
        violations
            .iter()
            .any(|v| v.contains("typescript/vitest/") && v.contains("0 support-map")),
        "{violations:?}"
    );
}

#[test]
fn a_cell_without_a_documented_row_is_drift() {
    let without_perl: Vec<&Binding> = BINDINGS
        .iter()
        .filter(|binding| binding.row != "Perl repair routing")
        .collect();
    let violations = drift_violations(&current_support_tiers(), CAPABILITY_CELLS, &without_perl);
    assert!(
        violations
            .iter()
            .any(|v| v.contains("perl/any/diff/static_facts") && v.contains("0 support-map rows")),
        "{violations:?}"
    );
}
