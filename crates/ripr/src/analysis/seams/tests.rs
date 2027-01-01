#![cfg(not(ripr_lib_test_skip = "analysis::seams"))]
use super::*;

#[test]
fn grip_and_exposure_counterparts_share_one_plain_word() {
    use crate::domain::ExposureClass;
    // The same judgment at seam scope (`pilot`) and changed-line scope
    // (`check`) must read the same to a person; the values stay distinct.
    let pairs = [
        (SeamGripClass::StronglyGripped, ExposureClass::Exposed),
        (SeamGripClass::WeaklyGripped, ExposureClass::WeaklyExposed),
        (SeamGripClass::Ungripped, ExposureClass::NoStaticPath),
        (
            SeamGripClass::ReachableUnrevealed,
            ExposureClass::ReachableUnrevealed,
        ),
        (
            SeamGripClass::PropagationUnknown,
            ExposureClass::PropagationUnknown,
        ),
    ];
    for (grip, exposure) in pairs {
        assert_eq!(grip.plain_label(), exposure.plain_label(), "{grip:?}");
    }
    assert_eq!(SeamGripClass::WeaklyGripped.plain_label(), "weak");
    for class in SeamGripClass::ALL {
        assert_eq!(
            SeamGripClass::from_schema_value(class.as_str()),
            Some(class)
        );
    }
    assert_eq!(SeamGripClass::from_schema_value("weakly_exposed"), None);
}

/// #14683: a head-only match-arm seam reads its same-line result from
/// the file; a block result, a non-arm seam and a full-arm expression
/// read nothing.
#[test]
fn match_arm_seam_result_reads_the_heads_line() {
    let source = "fn f(x: u8) -> u8 {\n    match x {\n        0 => 450,\n        1 => { 2 }\n        _ => 3,\n    }\n}\n";
    let arm = |line: usize, expression: &str, kind: SeamKind| {
        RepoSeam::new(
            "src/lib.rs",
            "f",
            kind,
            line * 10,
            line,
            expression,
            RequiredDiscriminator::MatchArmTaken {
                arm: expression.to_string(),
            },
            ExpectedSink::ReturnValue,
        )
    };
    assert_eq!(
        match_arm_seam_result(&arm(3, "0 =>", SeamKind::MatchArm), source).as_deref(),
        Some("450")
    );
    assert_eq!(
        match_arm_seam_result(&arm(4, "1 =>", SeamKind::MatchArm), source),
        None
    );
    assert_eq!(
        match_arm_seam_result(&arm(3, "0 =>", SeamKind::ReturnValue), source),
        None
    );
    assert_eq!(
        match_arm_seam_result(&arm(5, "_ => 3,", SeamKind::MatchArm), source),
        None
    );
    // A head another line now holds is not read from this line.
    assert_eq!(
        match_arm_seam_result(&arm(5, "0 =>", SeamKind::MatchArm), source),
        None
    );
}

fn make_seam(file: &str, owner: &str, kind: SeamKind, off: usize) -> RepoSeam {
    RepoSeam::new(
        file,
        owner,
        kind,
        off,
        1,
        "amount >= threshold",
        RequiredDiscriminator::BoundaryValue {
            description: "amount >= threshold".to_string(),
        },
        ExpectedSink::ReturnValue,
    )
}

#[test]
fn byte_span_derives_one_based_line_and_columns() -> Result<(), String> {
    let source = "pub fn f() { a + b }\nlet z = 1;\n";
    // "a + b" occupies bytes 13..18 on line 1.
    let span =
        byte_span_to_lines(source, 1, 13, 18).ok_or_else(|| "span must derive".to_string())?;
    assert_eq!(span.start_line, 1);
    assert_eq!(span.start_column, 14);
    assert_eq!(span.end_line, 1);
    assert_eq!(span.end_column, 19);
    Ok(())
}

#[test]
fn byte_span_tracks_multiline_ranges() -> Result<(), String> {
    let source = "fn f() {\n    a + b\n}\n";
    // bytes 13..20 run from "a" on line 2 to the newline ending line 3.
    let span =
        byte_span_to_lines(source, 2, 13, 20).ok_or_else(|| "span must derive".to_string())?;
    assert_eq!((span.start_line, span.start_column), (2, 5));
    assert_eq!((span.end_line, span.end_column), (3, 2));
    Ok(())
}

#[test]
fn byte_span_columns_count_chars_not_bytes() -> Result<(), String> {
    // Greek alpha is two bytes in UTF-8; cargo-mutants columns are
    // 1-based character columns (measured against cargo-mutants 26.1.2
    // list output), so the seam projection matches that unit. The plus
    // sits after the multibyte char, where byte and char columns differ.
    let source = "fn f() { α + β }\n";
    let plus_at = source
        .find('+')
        .ok_or_else(|| "plus must exist".to_string())?;
    let span = byte_span_to_lines(source, 1, plus_at, plus_at + 1)
        .ok_or_else(|| "span must derive".to_string())?;
    // Byte column would be plus_at + 1 = 13; the character column is 12.
    assert_eq!(span.start_column, 12);
    assert_eq!(span.end_column, 13);
    Ok(())
}

#[test]
fn byte_span_with_shared_starts_matches_single_shot() -> Result<(), String> {
    let source = "fn f() {\n    a + b\n}\n";
    let starts = build_line_starts(source);
    let (shared, single) = (
        byte_span_to_lines_with_starts(source, &starts, 2, 13, 18),
        byte_span_to_lines(source, 2, 13, 18),
    );
    assert_eq!(shared, single);
    let span = shared.ok_or_else(|| "span must derive".to_string())?;
    assert_eq!((span.start_line, span.start_column), (2, 5));
    assert_eq!((span.end_line, span.end_column), (2, 10));
    Ok(())
}

#[test]
fn byte_span_refuses_mid_character_offsets() -> Result<(), String> {
    // Splitting the two-byte alpha is not a character boundary, so both
    // endpoints fail closed instead of emitting shifted columns.
    let source = "fn f() { α }\n";
    let alpha_at = source
        .find('α')
        .ok_or_else(|| "alpha must exist".to_string())?;
    assert_eq!(
        byte_span_to_lines(source, 1, alpha_at + 1, alpha_at + 3),
        None
    );
    assert_eq!(byte_span_to_lines(source, 1, alpha_at, alpha_at + 1), None);
    Ok(())
}

#[test]
fn byte_span_fails_closed_on_bad_geometry() {
    let source = "fn f() { a }\n";
    // Inverted, empty, out-of-range, and line-mismatched ranges all
    // refuse rather than emit wrong coordinates.
    assert_eq!(byte_span_to_lines(source, 1, 8, 8), None);
    assert_eq!(byte_span_to_lines(source, 1, 9, 8), None);
    assert_eq!(byte_span_to_lines(source, 1, 8, source.len() + 1), None);
    assert_eq!(byte_span_to_lines(source, 2, 8, 9), None);
}

#[test]
fn seam_id_is_stable_when_span_attaches() {
    let span = SeamSpan {
        start_line: 1,
        start_column: 14,
        end_line: 1,
        end_column: 19,
    };
    let base = make_seam(
        "src/pricing.rs",
        "pricing::quote",
        SeamKind::PredicateBoundary,
        88,
    );
    let with_span = make_seam(
        "src/pricing.rs",
        "pricing::quote",
        SeamKind::PredicateBoundary,
        88,
    )
    .with_span(span);
    assert_eq!(base.id(), with_span.id());
    assert_eq!(with_span.span(), Some(span));
    assert_eq!(base.span(), None);
}

#[test]
fn seam_id_is_deterministic_for_identical_inputs() {
    let a = make_seam(
        "src/pricing.rs",
        "pricing::quote",
        SeamKind::PredicateBoundary,
        88,
    );
    let b = make_seam(
        "src/pricing.rs",
        "pricing::quote",
        SeamKind::PredicateBoundary,
        88,
    );
    assert_eq!(a.id(), b.id());
}

#[test]
fn seam_id_differs_when_any_canonical_field_differs() {
    let base = make_seam(
        "src/pricing.rs",
        "pricing::quote",
        SeamKind::PredicateBoundary,
        88,
    );
    let other_file = make_seam(
        "src/checkout.rs",
        "pricing::quote",
        SeamKind::PredicateBoundary,
        88,
    );
    let other_owner = make_seam(
        "src/pricing.rs",
        "pricing::compute",
        SeamKind::PredicateBoundary,
        88,
    );
    let other_kind = make_seam(
        "src/pricing.rs",
        "pricing::quote",
        SeamKind::ReturnValue,
        88,
    );
    let other_offset = make_seam(
        "src/pricing.rs",
        "pricing::quote",
        SeamKind::PredicateBoundary,
        89,
    );

    assert_ne!(base.id(), other_file.id());
    assert_ne!(base.id(), other_owner.id());
    assert_ne!(base.id(), other_kind.id());
    assert_ne!(base.id(), other_offset.id());
}

#[test]
fn seam_ids_do_not_depend_on_construction_order() -> Result<(), String> {
    let inputs = [
        ("src/a.rs", "a::f", SeamKind::PredicateBoundary, 10),
        ("src/b.rs", "b::g", SeamKind::ErrorVariant, 20),
        ("src/c.rs", "c::h", SeamKind::ReturnValue, 30),
    ];

    let forward: Vec<String> = inputs
        .iter()
        .map(|(f, o, k, off)| make_seam(f, o, *k, *off).id().as_str().to_string())
        .collect();

    let mut reversed: Vec<String> = inputs
        .iter()
        .rev()
        .map(|(f, o, k, off)| make_seam(f, o, *k, *off).id().as_str().to_string())
        .collect();
    reversed.reverse();

    if forward != reversed {
        return Err("seam IDs depend on construction order".to_string());
    }
    Ok(())
}

#[test]
fn seam_id_normalizes_windows_path_separators() {
    let unix = make_seam(
        "src/pricing.rs",
        "pricing::quote",
        SeamKind::PredicateBoundary,
        88,
    );
    let windows = make_seam(
        "src\\pricing.rs",
        "pricing::quote",
        SeamKind::PredicateBoundary,
        88,
    );
    // A backslash is a separator on Windows only; on Unix `src\pricing.rs`
    // is a different file and keeps its own seam ID (#15908).
    assert_eq!(unix.id() == windows.id(), !cfg!(unix));
}

#[test]
fn seam_id_normalizes_leading_dot_slash() {
    let plain = make_seam(
        "src/pricing.rs",
        "pricing::quote",
        SeamKind::PredicateBoundary,
        88,
    );
    let dotted = make_seam(
        "./src/pricing.rs",
        "pricing::quote",
        SeamKind::PredicateBoundary,
        88,
    );
    assert_eq!(plain.id(), dotted.id());
}

/// #7203: the ID's local coordinate is the offset in the file's logical
/// CRLF→LF-normalized content, so the same source spelled with CRLF
/// terminators (`core.autocrlf=true` checkout) hashes to the same seam
/// ID as the LF spelling, while the stored raw offset — what rendering
/// and span geometry index — keeps its position in the actual bytes.
#[test]
fn seam_in_source_hashes_the_lf_normalized_offset_and_keeps_the_raw_one() -> Result<(), String> {
    let lf = "fn f(x: i32) -> bool {\n    x >= 0\n}\n";
    let crlf = lf.replace('\n', "\r\n");
    let lf_offset = lf
        .find("x >= 0")
        .ok_or_else(|| "fixture predicate must exist".to_string())?;
    let crlf_offset = crlf
        .find("x >= 0")
        .ok_or_else(|| "fixture predicate must exist".to_string())?;
    let lf_seam = RepoSeam::new_in_source(
        "src/pricing.rs",
        "pricing::f",
        SeamKind::PredicateBoundary,
        lf_offset,
        2,
        "x >= 0",
        RequiredDiscriminator::BoundaryValue {
            description: "x >= 0".to_string(),
        },
        ExpectedSink::ReturnValue,
        &CrlfPairPositions::build(lf),
    );
    let crlf_seam = RepoSeam::new_in_source(
        "src/pricing.rs",
        "pricing::f",
        SeamKind::PredicateBoundary,
        crlf_offset,
        2,
        "x >= 0",
        RequiredDiscriminator::BoundaryValue {
            description: "x >= 0".to_string(),
        },
        ExpectedSink::ReturnValue,
        &CrlfPairPositions::build(&crlf),
    );
    // The fixture must exercise the shift: the CRLF spelling moves the
    // raw byte behind line 1's two-byte terminator.
    assert_ne!(
        lf_seam.byte_offset(),
        crlf_seam.byte_offset(),
        "fixture must place the predicate behind a CRLF pair"
    );
    assert_eq!(
        lf_seam.id(),
        crlf_seam.id(),
        "line-ending spelling must not move the seam ID"
    );
    assert_eq!(
        crlf_seam.byte_offset(),
        crlf_offset,
        "the stored offset stays raw so rendering indexes the real bytes"
    );
    Ok(())
}

/// Existing LF-only inventories keep their IDs byte-for-byte: for an LF
/// source the normalized coordinate equals the raw offset, so
/// `new_in_source` agrees with the offset-as-given constructor.
#[test]
fn seam_in_source_matches_the_legacy_id_for_lf_sources() -> Result<(), String> {
    let source = "fn f(x: i32) -> bool {\n    x >= 0\n}\n";
    let offset = source
        .find("x >= 0")
        .ok_or_else(|| "fixture predicate must exist".to_string())?;
    let from_source = RepoSeam::new_in_source(
        "src/pricing.rs",
        "pricing::f",
        SeamKind::PredicateBoundary,
        offset,
        2,
        "x >= 0",
        RequiredDiscriminator::BoundaryValue {
            description: "x >= 0".to_string(),
        },
        ExpectedSink::ReturnValue,
        &CrlfPairPositions::build(source),
    );
    let legacy = RepoSeam::new(
        "src/pricing.rs",
        "pricing::f",
        SeamKind::PredicateBoundary,
        offset,
        2,
        "x >= 0",
        RequiredDiscriminator::BoundaryValue {
            description: "x >= 0".to_string(),
        },
        ExpectedSink::ReturnValue,
    );
    assert_eq!(from_source.id(), legacy.id());
    Ok(())
}

/// Only a CRLF pair spells a line break for identity purposes. A
/// standalone CR shifts nothing, mirroring
/// `normalize_workspace_file_bytes` (#3118): treating lone CR as a
/// removed terminator would collide text that never held a line break
/// with the LF spelling of different content.
#[test]
fn identity_offset_normalizes_crlf_pairs_and_preserves_standalone_cr() {
    let normalize = |source: &str, offset: usize| {
        CrlfPairPositions::build(source).normalized_identity_offset(offset)
    };
    // "ab\r\ncd": the 'd' sits at raw 5, normalized 4 — behind one pair.
    assert_eq!(normalize("ab\r\ncd", 5), 4);
    // LF-only coordinates pass through unchanged.
    assert_eq!(normalize("ab\ncd", 4), 4);
    // A standalone CR is not a line break: nothing shifts.
    assert_eq!(normalize("ab\rcd", 4), 4);
    // An offset pointing at the CR of a pair is still at the pair.
    assert_eq!(normalize("ab\r\ncd", 2), 2);
    // An offset pointing at the LF of a pair lands where the pair
    // collapses to.
    assert_eq!(normalize("ab\r\ncd", 3), 2);
    // Multiple pairs each shift once.
    assert_eq!(normalize("a\r\nb\r\ncd", 7), 5);
    // An offset past the source end saturates to the normalized length.
    assert_eq!(normalize("ab\r\n", 100), 3);
    assert_eq!(normalize("", 0), 0);
}

#[test]
fn seam_id_is_16_lowercase_hex_chars() -> Result<(), String> {
    let seam = make_seam("src/x.rs", "x::y", SeamKind::PredicateBoundary, 0);
    let id = seam.id().as_str();
    if id.len() != 16 {
        return Err(format!(
            "seam id should be 16 chars, got {}: {id}",
            id.len()
        ));
    }
    for c in id.chars() {
        if !c.is_ascii_hexdigit() {
            return Err(format!("seam id should be hex, got: {id}"));
        }
        if c.is_ascii_alphabetic() && !c.is_ascii_lowercase() {
            return Err(format!("seam id hex should be lowercase, got: {id}"));
        }
    }
    Ok(())
}

#[test]
fn seam_kind_round_trips_through_str() -> Result<(), String> {
    let all = [
        SeamKind::PredicateBoundary,
        SeamKind::ErrorVariant,
        SeamKind::ReturnValue,
        SeamKind::FieldConstruction,
        SeamKind::SideEffect,
        SeamKind::MatchArm,
        SeamKind::CallPresence,
    ];
    for kind in all {
        let s = kind.as_str();
        let parsed = SeamKind::from_str(s)
            .ok_or_else(|| format!("SeamKind::from_str rejected its own as_str: {s}"))?;
        if parsed != kind {
            return Err(format!("round-trip failed for {s}"));
        }
    }
    if SeamKind::from_str("nonsense").is_some() {
        return Err("SeamKind::from_str should reject unknown strings".to_string());
    }
    Ok(())
}

#[test]
fn required_discriminator_carries_kind_via_as_str() {
    let cases: &[(RequiredDiscriminator, &str)] = &[
        (
            RequiredDiscriminator::BoundaryValue {
                description: "amount >= threshold".to_string(),
            },
            "boundary_value",
        ),
        (
            RequiredDiscriminator::ErrorVariant {
                variant: "QuoteError::Insolvent".to_string(),
            },
            "error_variant",
        ),
        (
            RequiredDiscriminator::ReturnValue {
                description: "non-zero discount".to_string(),
            },
            "return_value",
        ),
        (
            RequiredDiscriminator::FieldValue {
                field: "Discount.amount".to_string(),
            },
            "field_value",
        ),
        (
            RequiredDiscriminator::Effect {
                sink: "log::error".to_string(),
            },
            "effect",
        ),
        (
            RequiredDiscriminator::MatchArmTaken {
                arm: "Pricing::Premium".to_string(),
            },
            "match_arm_taken",
        ),
        (
            RequiredDiscriminator::CallSite {
                target: "metrics::record".to_string(),
            },
            "call_site",
        ),
    ];
    for (case, expected) in cases {
        assert_eq!(case.as_str(), *expected);
    }
}

#[test]
fn expected_sink_str_covers_all_variants() {
    let all = [
        (ExpectedSink::ReturnValue, "return_value"),
        (ExpectedSink::OutputField, "output_field"),
        (ExpectedSink::ErrorChannel, "error_channel"),
        (ExpectedSink::SideEffect, "side_effect"),
    ];
    for (sink, expected) in all {
        assert_eq!(sink.as_str(), expected);
    }
}

#[test]
fn repo_seam_accessors_round_trip_construction_inputs() -> Result<(), String> {
    let seam = RepoSeam::new(
        "src/pricing.rs",
        "pricing::check_discount",
        SeamKind::PredicateBoundary,
        1234,
        88,
        "amount >= discount_threshold",
        RequiredDiscriminator::BoundaryValue {
            description: "amount >= discount_threshold".to_string(),
        },
        ExpectedSink::ReturnValue,
    );
    assert_eq!(seam.kind(), SeamKind::PredicateBoundary);
    assert_eq!(seam.owner(), "pricing::check_discount");
    assert_eq!(seam.byte_offset(), 1234);
    assert_eq!(seam.display_line(), 88);
    assert_eq!(seam.expression(), "amount >= discount_threshold");
    assert_eq!(seam.expected_sink(), ExpectedSink::ReturnValue);
    assert_eq!(seam.file().to_string_lossy(), "src/pricing.rs");
    match seam.required_discriminator() {
        RequiredDiscriminator::BoundaryValue { description } => {
            assert_eq!(description, "amount >= discount_threshold");
            Ok(())
        }
        other => Err(format!("expected BoundaryValue, got {}", other.as_str())),
    }
}

/// #5357: the call shape decides the call syntax. Before the fix every
/// shape rendered as the `Free` form, so the method and associated cases
/// below failed and the `Unknown` case presented a free call.
#[test]
fn owner_call_shape_renders_receiver_path_or_honest_placeholder() {
    let hint = "/* boundary input where unit == 0 */";
    assert_eq!(
        OwnerCallShape::Free.call("clamp_units", hint),
        "clamp_units(/* boundary input where unit == 0 */)"
    );
    assert_eq!(
        OwnerCallShape::Method {
            self_type: "ByteSize".to_string()
        }
        .call("as_whole_units", hint),
        "/* ByteSize value */.as_whole_units(/* boundary input where unit == 0 */)"
    );
    assert_eq!(
        OwnerCallShape::Associated {
            self_type: "ByteSize".to_string()
        }
        .call("from_kib", "/* input */"),
        "ByteSize::from_kib(/* input */)"
    );
    let unknown = OwnerCallShape::Unknown.call("as_whole_units", hint);
    assert_eq!(
        unknown,
        "/* call as_whole_units (receiver or path not established) with boundary input where unit == 0 */"
    );
    assert!(
        !unknown.contains("as_whole_units("),
        "an unestablished shape must not present a call: {unknown}"
    );
    assert_eq!(
        OwnerCallShape::Unknown.call("emit", "..."),
        "/* call emit (receiver or path not established) with ... */"
    );
}

/// A seam built without parser facts, or read from a cache entry older
/// than the field, has no established call shape.
#[test]
fn owner_call_defaults_to_unknown_for_new_and_legacy_seams() -> Result<(), String> {
    let seam = make_seam("src/lib.rs", "src/lib.rs::f", SeamKind::ReturnValue, 0);
    assert_eq!(seam.owner_call(), &OwnerCallShape::Unknown);
    let mut legacy = serde_json::to_value(&seam).map_err(|err| err.to_string())?;
    legacy
        .as_object_mut()
        .ok_or("seam serializes as an object")?
        .remove("owner_call");
    let restored: RepoSeam = serde_json::from_value(legacy).map_err(|err| err.to_string())?;
    assert_eq!(restored.owner_call(), &OwnerCallShape::Unknown);
    let shaped = seam.with_owner_call(OwnerCallShape::Free);
    assert_eq!(shaped.owner_call(), &OwnerCallShape::Free);
    Ok(())
}

/// #14139: a seam without an owner opt-out serializes exactly as before
/// (no key), and a seam with one keeps it through the cache's serde round
/// trip under the stable reason token, without changing its ID.
#[test]
fn owner_opt_out_is_absent_by_default_and_survives_a_cache_round_trip() -> Result<(), String> {
    use crate::analysis::owner_opt_out::OwnerOptOutReason;
    let seam = make_seam("src/lib.rs", "src/lib.rs::f", SeamKind::ReturnValue, 0);
    let plain = serde_json::to_value(&seam).map_err(|err| err.to_string())?;
    assert!(plain.get("owner_opt_out").is_none(), "{plain}");
    assert_eq!(seam.owner_opt_out(), None);

    let skipped = seam
        .clone()
        .with_owner_opt_out(Some(OwnerOptOutReason::MutantsSkip));
    assert_eq!(skipped.id(), seam.id());
    let stored = serde_json::to_value(&skipped).map_err(|err| err.to_string())?;
    assert_eq!(stored["owner_opt_out"], "owner_mutants_skip");
    let restored: RepoSeam = serde_json::from_value(stored).map_err(|err| err.to_string())?;
    assert_eq!(
        restored.owner_opt_out(),
        Some(OwnerOptOutReason::MutantsSkip)
    );
    let legacy: RepoSeam = serde_json::from_value(plain).map_err(|err| err.to_string())?;
    assert_eq!(legacy.owner_opt_out(), None);
    Ok(())
}

#[test]
fn seam_span_strictly_encloses_proper_subsets_only() {
    let outer = SeamSpan {
        start_line: 2,
        start_column: 1,
        end_line: 4,
        end_column: 10,
    };
    let inner = SeamSpan {
        start_line: 2,
        start_column: 5,
        end_line: 2,
        end_column: 11,
    };
    assert!(outer.strictly_encloses(&inner));
    assert!(!inner.strictly_encloses(&outer));
    assert!(!outer.strictly_encloses(&outer));

    // Same line, column subset
    let same_line_outer = SeamSpan {
        start_line: 10,
        start_column: 5,
        end_line: 10,
        end_column: 30,
    };
    let same_line_inner = SeamSpan {
        start_line: 10,
        start_column: 10,
        end_line: 10,
        end_column: 20,
    };
    assert!(same_line_outer.strictly_encloses(&same_line_inner));
    assert!(!same_line_inner.strictly_encloses(&same_line_outer));

    // Equal spans do not strictly enclose
    assert!(!same_line_outer.strictly_encloses(&same_line_outer));

    // Disjoint spans
    let disjoint = SeamSpan {
        start_line: 11,
        start_column: 1,
        end_line: 12,
        end_column: 1,
    };
    assert!(!outer.strictly_encloses(&disjoint));
    assert!(!disjoint.strictly_encloses(&outer));
}

// #20561: a boundary worded apart from its expression is still a head-source
// reading; only `read_at_boundary` marks one read against a diff.
#[test]
fn only_a_diff_reading_marks_the_boundary() -> Result<(), String> {
    let head = RepoSeam::new(
        "src/pricing.rs",
        "pricing::discount",
        SeamKind::PredicateBoundary,
        10,
        2,
        "amount >= threshold",
        RequiredDiscriminator::BoundaryValue {
            description: "amount == threshold".to_string(),
        },
        ExpectedSink::ReturnValue,
    );
    assert!(!head.boundary_read_against_diff());

    let read = head
        .read_at_boundary("amount >= 100".to_string())
        .spelled_as(&head);
    assert!(read.boundary_read_against_diff());
    assert_eq!(read.expression(), head.expression());
    assert_eq!(read.id(), head.id());

    let json = serde_json::to_string(&read).map_err(|error| error.to_string())?;
    let stored: RepoSeam = serde_json::from_str(&json).map_err(|error| error.to_string())?;
    assert!(!stored.boundary_read_against_diff());
    Ok(())
}
