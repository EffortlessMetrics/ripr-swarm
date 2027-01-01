#![cfg(not(ripr_lib_test_skip = "analysis::language::rust"))]
use super::*;
use std::path::PathBuf;

fn owner(file: &str, qualified: &str) -> SymbolId {
    SymbolId(format!("{file}::{qualified}"))
}

fn gap_for(
    file: &Path,
    owner: Option<SymbolId>,
    probe_family: &ProbeFamily,
    expression: &str,
) -> Result<FindingCanonicalGap, String> {
    canonical_rust_gap_for(file, owner.as_ref(), probe_family, expression).ok_or_else(|| {
        format!("an owned {probe_family:?} probe must carry a canonical gap: {expression:?}")
    })
}

#[test]
fn predicate_comparison_names_the_rendered_equality_boundary() -> Result<(), String> {
    // The changed line `if amount >= discount_threshold {` renders the
    // same `amount == discount_threshold` boundary the classifier's
    // missing-discriminator statement renders (activation.rs), normalized
    // through the shared key conventions.
    let gap = gap_for(
        Path::new("src/pricing.rs"),
        Some(owner("src/pricing.rs", "pricing::discounted_total")),
        &ProbeFamily::Predicate,
        "if amount >= discount_threshold {",
    )?;
    assert_eq!(gap.language, "rust");
    assert_eq!(gap.file, "src/pricing.rs");
    assert_eq!(gap.owner, "pricing::discounted_total");
    assert_eq!(gap.behavior_kind, "predicate_boundary");
    assert_eq!(gap.probe_kind, "predicate");
    assert_eq!(gap.normalized_discriminator, "amount==discount_threshold");
    assert_eq!(
        gap.id,
        "gap:rust:src/pricing.rs:pricing::discounted_total:\
             predicate_boundary:predicate:amount==discount_threshold"
    );
    Ok(())
}

#[test]
fn reversed_and_braced_predicates_keep_the_boundary_readable() -> Result<(), String> {
    let gap = gap_for(
        Path::new("src/lib.rs"),
        Some(owner("src/lib.rs", "gate")),
        &ProbeFamily::Predicate,
        "100 < amount",
    )?;
    // Equality is symmetric, so a reversed comparison still names the
    // same boundary case.
    assert_eq!(gap.normalized_discriminator, "100==amount");

    let braced = gap_for(
        Path::new("src/lib.rs"),
        Some(owner("src/lib.rs", "gate")),
        &ProbeFamily::Predicate,
        "if amount == discount_threshold {",
    )?;
    assert_eq!(
        braced.normalized_discriminator,
        "amount==discount_threshold"
    );
    Ok(())
}

#[test]
fn compound_predicate_names_only_its_one_comparison() -> Result<(), String> {
    // #14719: `a && s.len() > 1` names `s.len() == 1`, the boundary the
    // classifier reads (#9637), never the conjunction split at `>`.
    let gap = gap_for(
        Path::new("src/lib.rs"),
        Some(owner("src/lib.rs", "flag")),
        &ProbeFamily::Predicate,
        "s.starts_with('-') && s.len() > 1",
    )?;
    assert_eq!(gap.normalized_discriminator, "s.len==1");
    let gated = gap_for(
        Path::new("src/lib.rs"),
        Some(owner("src/lib.rs", "discount")),
        &ProbeFamily::Predicate,
        "if member && total >= 120 {",
    )?;
    assert_eq!(gated.normalized_discriminator, "total==120");
    assert_eq!(
        gated.id,
        "gap:rust:src/lib.rs:discount:predicate_boundary:predicate:total==120"
    );
    // A quoted operator in the sibling is not a second comparison.
    let quoted = gap_for(
        Path::new("src/lib.rs"),
        Some(owner("src/lib.rs", "flag")),
        &ProbeFamily::Predicate,
        "s.starts_with('>') && s.len() > 1",
    )?;
    assert_eq!(quoted.normalized_discriminator, "s.len==1");
    // Two comparisons have no single boundary, so the id stays the one
    // the whole-text reading always minted.
    let ranged = gap_for(
        Path::new("src/lib.rs"),
        Some(owner("src/lib.rs", "is_adult")),
        &ProbeFamily::Predicate,
        "age >= 18 && age < 65",
    )?;
    assert_eq!(ranged.normalized_discriminator, "age==18_age<65");
    Ok(())
}

#[test]
fn non_comparison_predicates_fall_back_to_the_statement_text() -> Result<(), String> {
    let gap = gap_for(
        Path::new("src/lib.rs"),
        Some(owner("src/lib.rs", "gate")),
        &ProbeFamily::Predicate,
        "if cache.is_empty() {",
    )?;
    assert_eq!(gap.normalized_discriminator, "cache.is_empty");
    Ok(())
}

#[test]
fn return_and_match_families_strip_their_statement_shapes() -> Result<(), String> {
    let returned = gap_for(
        Path::new("src/lib.rs"),
        Some(owner("src/lib.rs", "rate")),
        &ProbeFamily::ReturnValue,
        "return amount - 10;",
    )?;
    assert_eq!(returned.behavior_kind, "return_value");
    assert_eq!(returned.normalized_discriminator, "amount-10");

    let arm = gap_for(
        Path::new("src/lib.rs"),
        Some(owner("src/lib.rs", "parse")),
        &ProbeFamily::MatchArm,
        "OutputFormat::Json =>",
    )?;
    assert_eq!(arm.behavior_kind, "match_arm");
    assert_eq!(arm.normalized_discriminator, "outputformat_json");
    Ok(())
}

#[test]
fn windows_separators_normalize_into_the_identity() -> Result<(), String> {
    let path = PathBuf::from("src\\pricing.rs");
    // The owner names the file the way the seam side spells it.
    let owner_file = crate::analysis::stable_path_text(&path);
    let gap = gap_for(
        &path,
        Some(owner(&owner_file, "discounted_total")),
        &ProbeFamily::Predicate,
        "if amount >= discount_threshold {",
    )?;
    // A backslash is a separator on Windows and a file-name byte, spelled
    // `%5C`, on Unix (#15908).
    let expected = if cfg!(unix) {
        "src%5Cpricing.rs"
    } else {
        "src/pricing.rs"
    };
    assert_eq!(gap.file, expected);
    assert_eq!(gap.owner, "discounted_total");
    Ok(())
}

/// Two files never share a gap id, whichever way one spells the other's line
/// break, and the id stays one line (review of #22655).
#[test]
fn a_file_name_that_spells_an_escape_keeps_its_own_gap_id() {
    let id = |file: &str| {
        // As every caller does: the name reaches the id as its stable text,
        // which has escaped the `%` once.
        let file = crate::analysis::stable_path_text(Path::new(file));
        rust_gap_id_for_seam_shape(
            &file,
            &format!("{file}::over"),
            SeamKind::PredicateBoundary,
            "n > 10",
        )
        .unwrap_or_default()
    };
    let (broken, spelled) = (id("src/a\nb.rs"), id("src/a%0Ab.rs"));
    assert!(
        broken.starts_with("gap:rust:src/a%0Ab.rs:over:"),
        "{broken}"
    );
    assert!(
        spelled.starts_with("gap:rust:src/a%250Ab.rs:over:"),
        "{spelled}"
    );
}

#[test]
fn ownerless_probes_anchor_no_canonical_gap() {
    assert!(
        canonical_rust_gap_for(
            Path::new("src/lib.rs"),
            None,
            &ProbeFamily::Predicate,
            "if amount >= threshold {",
        )
        .is_none()
    );
}

#[test]
fn foreign_symbol_id_survives_as_the_owner() -> Result<(), String> {
    // An id that does not carry the expected file prefix (an exotic
    // producer) degrades to the full symbol id instead of a wrong owner.
    let gap = gap_for(
        Path::new("src/lib.rs"),
        Some(SymbolId("impl W::f".to_string())),
        &ProbeFamily::ReturnValue,
        "return 1;",
    )?;
    assert_eq!(gap.owner, "impl W::f");
    Ok(())
}

#[test]
fn empty_key_text_falls_back_to_unknown() {
    assert_eq!(rust_gap_key_text("   ()  "), "unknown");
}

// #5268 review: two distinct string predicates name two different test
// inputs, so their literal contents must survive the key normalization
// byte-exactly and the derived ids must never collide (a shared id would
// merge their LSP canonical groups and MCP lookups).
#[test]
fn distinct_string_literals_never_share_one_gap_identity() -> Result<(), String> {
    let spaced = gap_for(
        Path::new("src/lib.rs"),
        Some(owner("src/lib.rs", "classify")),
        &ProbeFamily::Predicate,
        "if s == \"a b\" {",
    )?;
    let underscored = gap_for(
        Path::new("src/lib.rs"),
        Some(owner("src/lib.rs", "classify")),
        &ProbeFamily::Predicate,
        "if s == \"a_b\" {",
    )?;
    assert_eq!(spaced.normalized_discriminator, "s==lit612062");
    assert_eq!(underscored.normalized_discriminator, "s==lit615f62");
    assert_ne!(spaced.id, underscored.id);
    assert_ne!(spaced.normalized_discriminator, "s==a_b");
    Ok(())
}

#[test]
fn bounded_discriminators_preserve_short_ids_and_name_the_exact_seam() -> Result<(), String> {
    let prefix = "gap:rust:src/lib.rs:calc:return_value:return_value:";
    let exact = "a".repeat(256);
    let spaced = r#"return "a b";"#;
    let cases = [
        (spaced.to_string(), "lit612062".to_string()),
        (exact.clone(), exact),
        (
            "a".repeat(257),
            "sha256~e8d95cc2b4bc198c54b40bd214df958afb65f5e73d2c2eafe0593cf5c635c1f0".to_string(),
        ),
        (
            format!(r#"x * 2 + "{}".len()"#, "a".repeat(2000)),
            "sha256~25578d0848c47891e227e09c7560bc6ffcdc741ade0c824fe93583118aed94ce".to_string(),
        ),
        (
            format!(r#"x * 2 + "{}b".len()"#, "a".repeat(1999)),
            "sha256~fc896d466b15d52f35cb4f5ced854e6c88c037607c36f367dac8e1ee098e9c07".to_string(),
        ),
        (
            format!(r#"x * 2 + "{}".len()"#, "é🚀".repeat(5000)),
            "sha256~6f805134fdc47fd0d1fabc2aa902146f112317923eb18e9f20cf63e12b5a687d".to_string(),
        ),
    ];
    for (expression, expected) in cases {
        let gap = gap_for(
            Path::new("src/lib.rs"),
            Some(owner("src/lib.rs", "calc")),
            &ProbeFamily::ReturnValue,
            &expression,
        )?;
        assert_eq!(gap.normalized_discriminator, expected);
        assert_eq!(gap.id, format!("{prefix}{expected}"));
        assert!(producer_gap_names_seam_shape(
            &gap.id,
            "src/lib.rs",
            "calc",
            SeamKind::ReturnValue,
            &expression
        ));
    }
    Ok(())
}

#[test]
fn non_ascii_text_outside_literals_stays_lossless() -> Result<(), String> {
    // The literal encoder copies non-literal text by exact slice, so
    // multibyte characters keep their bytes (never byte-as-char mojibake).
    let encoded = encode_rust_string_literals("check árrow == \"x\"");
    assert!(encoded.starts_with("check árrow == lit78"));
    Ok(())
}

/// The join reads the producer id from the seam side, so it must accept
/// exactly what the producer mints for the same file, owner, kind and
/// changed line, and nothing a different seam shape would mint.
#[test]
fn producer_gap_id_names_only_the_seam_it_was_minted_from() -> Result<(), String> {
    let cases = [
        (
            ProbeFamily::Predicate,
            SeamKind::PredicateBoundary,
            "if amount >= discount_threshold {",
        ),
        (
            ProbeFamily::ReturnValue,
            SeamKind::ReturnValue,
            "return amount - 10;",
        ),
        (
            ProbeFamily::ErrorPath,
            SeamKind::ErrorVariant,
            "return Err(PriceError::Negative);",
        ),
        (
            ProbeFamily::MatchArm,
            SeamKind::MatchArm,
            "Tier::Gold => 20,",
        ),
    ];
    for (family, kind, expression) in cases {
        let gap = gap_for(
            Path::new("src/pricing.rs"),
            Some(owner("src/pricing.rs", "pricing::score")),
            &family,
            expression,
        )?;
        let names = |file: &str, owner: &str, kind: SeamKind, expression: &str| {
            producer_gap_names_seam_shape(&gap.id, file, owner, kind, expression)
        };
        // Both owner spellings a repo seam carries resolve.
        assert!(
            names(
                "src/pricing.rs",
                "src/pricing.rs::pricing::score",
                kind,
                expression
            ),
            "{family:?} id must name the seam it was minted from: {}",
            gap.id
        );
        assert!(names("src/pricing.rs", "pricing::score", kind, expression));
        // Each identity dimension discriminates.
        assert!(!names(
            "src/other.rs",
            "src/other.rs::pricing::score",
            kind,
            expression
        ));
        assert!(!names(
            "src/pricing.rs",
            "src/pricing.rs::pricing::other",
            kind,
            expression
        ));
        assert!(!names(
            "src/pricing.rs",
            "src/pricing.rs::pricing",
            kind,
            expression
        ));
        assert!(!names(
            "src/pricing.rs",
            "src/pricing.rs::pricing::score",
            SeamKind::CallPresence,
            expression
        ));
        assert!(!names(
            "src/pricing.rs",
            "src/pricing.rs::pricing::score",
            kind,
            "let unrelated = 1;"
        ));
    }
    Ok(())
}

/// #8638: the seam-side re-mint and the finding-side producer share one
/// minter, so the id a repair card reports for a seam is byte-equal to the
/// id `ripr check` / `ripr_list_gaps` print for the finding that names it.
#[test]
fn seam_side_remint_equals_the_finding_side_id() -> Result<(), String> {
    let cases = [
        (
            ProbeFamily::Predicate,
            SeamKind::PredicateBoundary,
            "if age >= 18 {",
        ),
        (
            ProbeFamily::ReturnValue,
            SeamKind::ReturnValue,
            "return age - 1;",
        ),
        (
            ProbeFamily::MatchArm,
            SeamKind::MatchArm,
            "Tier::Gold => 20,",
        ),
    ];
    for (family, kind, expression) in cases {
        let gap = gap_for(
            Path::new("src/lib.rs"),
            Some(owner("src/lib.rs", "m::is_adult")),
            &family,
            expression,
        )?;
        assert_eq!(
            rust_gap_id_for_seam_shape("src/lib.rs", "src/lib.rs::m::is_adult", kind, expression)
                .as_deref(),
            Some(gap.id.as_str())
        );
    }
    Ok(())
}

/// #8638: the finding side mints from the producer's path and the seam
/// side from the seam's path after `stable_path_text`; both spell the file
/// the same way (`/` for a Windows separator, `%5C` for a literal Unix
/// backslash, #15908), so the ids match byte-for-byte.
#[test]
fn finding_and_seam_paths_agree_after_stable_path_text() -> Result<(), String> {
    let windows = PathBuf::from("src\\pricing.rs");
    let seam_file = crate::analysis::stable_path_text(&windows);
    let gap = gap_for(
        &windows,
        Some(owner(&seam_file, "score")),
        &ProbeFamily::Predicate,
        "if a >= b {",
    )?;
    assert_eq!(
        rust_gap_id_for_seam_shape(
            &seam_file,
            &format!("{seam_file}::score"),
            SeamKind::PredicateBoundary,
            "if a >= b {"
        )
        .as_deref(),
        Some(gap.id.as_str())
    );
    Ok(())
}

#[test]
fn check_gap_location_splits_file_owner_and_tail() -> Result<(), String> {
    let id = rust_gap_id_for_seam_shape(
        "src/a.rs",
        "src/a.rs::fee",
        SeamKind::PredicateBoundary,
        "amount == threshold",
    )
    .ok_or_else(|| "rust gap id".to_string())?;
    assert_eq!(
        super::rust_check_gap_location(&id),
        Some(("src/a.rs", "fee"))
    );
    Ok(())
}

#[test]
fn check_gap_file_agnostic_key_strips_only_the_file_segment() -> Result<(), String> {
    let id = rust_gap_id_for_seam_shape(
        "src/lib.rs",
        "src/lib.rs::fee",
        SeamKind::PredicateBoundary,
        "amount == threshold",
    )
    .ok_or_else(|| "rust gap id".to_string())?;
    assert_eq!(
        super::rust_check_gap_file_agnostic_key(&id).as_deref(),
        Some("gap:rust:fee:predicate_boundary:predicate:amount==threshold")
    );
    Ok(())
}

#[test]
fn producer_gap_id_rejects_other_languages_and_hash_ids() {
    for id in [
        "gap:python:src/pricing.py:score:predicate_boundary:predicate:a==b",
        "gap:4b5fdc1a2a157b0d",
        "probe:src_pricing.rs:predicate:b6638ef3",
    ] {
        assert!(!producer_gap_names_seam_shape(
            id,
            "src/pricing.rs",
            "score",
            SeamKind::PredicateBoundary,
            "if a >= b {"
        ));
    }
}
