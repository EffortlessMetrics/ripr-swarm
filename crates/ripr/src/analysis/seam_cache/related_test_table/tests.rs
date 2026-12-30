use super::*;
use crate::analysis::seams::{ExpectedSink, RequiredDiscriminator, SeamKind};
use crate::analysis::test_grip_evidence::{TestKind, TestTargetEvidence};
use crate::domain::{
    Confidence, OracleKind, OracleStrength, RelationConfidence, RelationReason, StageState,
    SymbolId,
};
use std::collections::BTreeMap;
#[derive(Serialize, Deserialize)]
struct Body {
    #[serde(with = "super")]
    seams: Vec<ClassifiedSeam>,
}

pub(in crate::analysis::seam_cache) fn related(
    name: &str,
    reason: RelationReason,
) -> RelatedTestGrip {
    RelatedTestGrip {
        assertion_targets_non_function: None,
        test_name: name.to_owned(),
        file: PathBuf::from("tests/it.rs"),
        line: 7,
        test_target: Some(TestTargetEvidence::from_index(
            SymbolId(format!("tests/it.rs::{name}")),
            PathBuf::from("tests/it.rs"),
            7,
            TestKind::Integration,
            reason,
            "sha256:workspace".to_owned(),
        )),
        oracle_kind: OracleKind::ExactValue,
        oracle_strength: OracleStrength::Strong,
        evidence_summary: "exact value assertion".to_owned(),
        relation_reason: reason,
        relation_confidence: RelationConfidence::Medium,
    }
}

pub(in crate::analysis::seam_cache) fn seam(
    line: usize,
    related_tests: Vec<RelatedTestGrip>,
) -> ClassifiedSeam {
    let seam = RepoSeam::new(
        PathBuf::from("src/foo.rs"),
        "src/foo.rs::foo",
        SeamKind::PredicateBoundary,
        line * 10,
        line,
        "x > 5".to_owned(),
        RequiredDiscriminator::BoundaryValue {
            description: "x > 5".to_owned(),
        },
        ExpectedSink::ReturnValue,
    );
    let evidence = TestGripEvidence {
        seam_id: seam.id().clone(),
        related_tests: related_tests.into_iter().map(Arc::new).collect(),
        reach: StageEvidence::new(StageState::Yes, Confidence::High, "reach"),
        unresolved_reach_limit: None,
        activate: StageEvidence::new(StageState::Unknown, Confidence::Medium, "activate"),
        propagate: StageEvidence::new(StageState::Unknown, Confidence::Medium, "propagate"),
        observe: StageEvidence::new(StageState::Weak, Confidence::Low, "observe"),
        discriminate: StageEvidence::new(StageState::No, Confidence::Low, "discriminate"),
        observed_values: Vec::new(),
        missing_discriminators: Vec::new(),
        statically_contradicted_related_tests: 0,
        new_test_target: None,
        repair_target_spelled_function_names: BTreeMap::new(),
    };
    ClassifiedSeam {
        seam,
        evidence,
        class: SeamGripClass::Ungripped,
    }
}

#[test]
fn table_round_trip_keeps_every_seam_and_shares_repeated_tests() -> Result<(), String> {
    let a = related("a", RelationReason::SameModule);
    let b = related("b", RelationReason::SameModule);
    // Same test under another relation is a distinct record, not a repeat.
    let a_direct = related("a", RelationReason::DirectOwnerCall);
    let mut seams = vec![
        seam(1, vec![a.clone(), b.clone()]),
        seam(2, vec![b.clone(), a.clone(), a_direct]),
        seam(3, Vec::new()),
        seam(4, vec![a]),
    ];
    seams[0].evidence.activate.static_limit_kind =
        Some(crate::domain::StaticLimitKind::ActivationBoundaryInputUnresolved);
    let encoded = serde_json::to_value(Body {
        seams: seams.clone(),
    })
    .map_err(|err| err.to_string())?;
    let encoded_seams = &encoded["seams"]["seams"];
    assert_eq!(
        encoded_seams[0]["evidence"]["activate"]["static_limit_kind"],
        "activation_boundary_input_unresolved"
    );
    assert!(
        encoded_seams[1]["evidence"]["activate"]
            .get("static_limit_kind")
            .is_none()
    );
    let table = encoded["seams"]["related_tests"]
        .as_array()
        .ok_or("missing related test table")?;
    assert_eq!(table.len(), 3);
    assert_eq!(
        encoded["seams"]["seams"][1]["evidence"]["related_tests"],
        serde_json::json!([1, 0, 2])
    );
    let decoded: Body = serde_json::from_value(encoded).map_err(|err| err.to_string())?;
    assert_eq!(
        decoded.seams[0].evidence.activate.static_limit_kind,
        seams[0].evidence.activate.static_limit_kind
    );
    assert_eq!(decoded.seams[1].evidence.activate.static_limit_kind, None);
    assert_eq!(
        serde_json::to_value(&decoded.seams).map_err(|err| err.to_string())?,
        serde_json::to_value(&seams).map_err(|err| err.to_string())?
    );
    // A warm load hands every seam the table's one record, so a decoded
    // cache holds each distinct test once (#5341).
    let tests = |position: usize| &decoded.seams[position].evidence.related_tests;
    assert!(Arc::ptr_eq(&tests(0)[0], &tests(1)[1]));
    assert!(Arc::ptr_eq(&tests(0)[0], &tests(3)[0]));
    assert!(Arc::ptr_eq(&tests(0)[1], &tests(1)[0]));
    assert!(!Arc::ptr_eq(&tests(0)[0], &tests(1)[2]));
    Ok(())
}

#[test]
fn classified_reference_budget_tracks_byte_ceiling_and_pretty_writer() -> Result<(), String> {
    let ceiling = super::super::CLASSIFIED_SEAM_CACHE_ENCODED_SHARD_CEILING_BYTES;
    let slot_bytes = std::mem::size_of::<Arc<RelatedTestGrip>>();
    let limit = classified_reference_limit_for_ceiling(ceiling);
    assert_eq!(limit, ceiling / slot_bytes.max(8));
    assert!(limit.saturating_mul(slot_bytes) <= ceiling);
    assert_eq!(classified_reference_limit_for_ceiling(0), 0);
    let configured =
        super::super::classified_seam_cache_encoded_shard_ceiling_bytes().unwrap_or(ceiling);
    assert_eq!(
        classified_reference_limit(),
        classified_reference_limit_for_ceiling(configured)
    );

    let row = Arc::new(related("budget", RelationReason::SameModule));
    for count in [1, 2, 10, 1_024] {
        let mut classified = seam(1, Vec::new());
        classified.evidence.related_tests = vec![Arc::clone(&row); count];
        let encoded = serde_json::to_vec_pretty(&Body {
            seams: vec![classified],
        })
        .map_err(|err| err.to_string())?;
        assert!(
            classified_reference_limit_for_ceiling(encoded.len()) >= count,
            "the pretty writer's {count} references must fit the derived limit"
        );
    }
    Ok(())
}

#[test]
fn shared_rows_are_serialized_once_for_table_keys() -> Result<(), String> {
    let mut large = related("large", RelationReason::SameModule);
    large.evidence_summary = "x".repeat(64 * 1024);
    let row = Arc::new(large);
    let mut first = seam(1, Vec::new());
    first.evidence.related_tests = vec![Arc::clone(&row); 1024];
    let mut second = seam(2, Vec::new());
    // A separately allocated, equal row must still deduplicate by value.
    second.evidence.related_tests = vec![Arc::new((*row).clone()), Arc::clone(&row)];
    ROW_KEY_SERIALIZATIONS.with(|count| count.set(0));
    let encoded = serde_json::to_value(Body {
        seams: vec![first, second],
    })
    .map_err(|err| err.to_string())?;
    let count = ROW_KEY_SERIALIZATIONS.with(std::cell::Cell::get);
    assert_eq!(count, 2, "one key serialization per distinct live row");
    assert_eq!(
        encoded["seams"]["related_tests"].as_array().map(Vec::len),
        Some(1)
    );
    let indices = encoded["seams"]["seams"][0]["evidence"]["related_tests"]
        .as_array()
        .ok_or("missing indices")?;
    assert_eq!(indices.len(), 1024);
    assert!(indices.iter().all(|index| index == 0));
    assert_eq!(
        encoded["seams"]["seams"][1]["evidence"]["related_tests"],
        serde_json::json!([0, 0])
    );
    let decoded: Body = serde_json::from_value(encoded.clone()).map_err(|err| err.to_string())?;
    ROW_KEY_SERIALIZATIONS.with(|count| count.set(0));
    let reencoded = serde_json::to_value(decoded).map_err(|err| err.to_string())?;
    assert_eq!(ROW_KEY_SERIALIZATIONS.with(std::cell::Cell::get), 1);
    assert_eq!(reencoded, encoded);
    Ok(())
}

/// #8948: a cached seam keeps each observed value's test file, so a warm
/// load renders `path:line` and compares equal to a fresh fact. Values
/// without a file stay without one, and the stored object omits the key.
#[test]
fn observed_value_file_survives_the_cache_round_trip() -> Result<(), String> {
    use crate::domain::ValueContext;
    let fact = |file: Option<&str>, line: usize| ValueFact {
        file: file.map(PathBuf::from),
        line,
        text: "assert_eq!(f(5), 6)".to_owned(),
        value: "5".to_owned(),
        context: ValueContext::FunctionArgument,
    };
    let mut with_files = seam(1, Vec::new());
    with_files.evidence.observed_values = vec![
        fact(Some("tests/a.rs"), 12),
        fact(Some("tests/b.rs"), 12),
        fact(None, 30),
    ];
    let seams = vec![with_files];
    let encoded = serde_json::to_value(Body {
        seams: seams.clone(),
    })
    .map_err(|err| err.to_string())?;
    let stored = &encoded["seams"]["seams"][0]["evidence"]["observed_values"];
    assert_eq!(stored[0]["file"], "tests/a.rs");
    assert!(stored[2].get("file").is_none(), "{stored:#}");
    let decoded: Body = serde_json::from_value(encoded).map_err(|err| err.to_string())?;
    assert_eq!(
        decoded.seams[0].evidence.observed_values, seams[0].evidence.observed_values,
        "a cached fact must equal the fresh fact, file included"
    );
    // Public serde shape stays file-free: JSON consumers are unchanged.
    let public = serde_json::to_value(&seams[0].evidence.observed_values[0])
        .map_err(|err| err.to_string())?;
    assert!(public.get("file").is_none());
    Ok(())
}

/// A non-UTF-8 test path (Unix) round-trips exactly, not lossily.
#[cfg(unix)]
#[test]
fn non_utf8_observed_value_file_round_trips_exactly() -> Result<(), String> {
    use crate::domain::ValueContext;
    use std::os::unix::ffi::OsStringExt;
    let path = PathBuf::from(std::ffi::OsString::from_vec(b"tests/\xFF/case.rs".to_vec()));
    let mut classified = seam(1, Vec::new());
    classified.evidence.observed_values = vec![ValueFact {
        file: Some(path),
        line: 4,
        text: "t".to_owned(),
        value: "v".to_owned(),
        context: ValueContext::ReturnValue,
    }];
    let encoded = serde_json::to_value(Body {
        seams: vec![classified.clone()],
    })
    .map_err(|err| err.to_string())?;
    let decoded: Body = serde_json::from_value(encoded).map_err(|err| err.to_string())?;
    assert_eq!(
        decoded.seams[0].evidence.observed_values,
        classified.evidence.observed_values
    );
    Ok(())
}

/// An entry written before `file` was cached has no key; it decodes to
/// `None` rather than failing (the schema bump retires such entries, this
/// pins that the decoder is not the thing that would break).
#[test]
fn observed_value_without_a_cached_file_decodes_to_none() -> Result<(), String> {
    let mut encoded = serde_json::to_value(Body {
        seams: vec![seam(1, Vec::new())],
    })
    .map_err(|err| err.to_string())?;
    encoded["seams"]["seams"][0]["evidence"]["observed_values"] = serde_json::json!([
        {"line": 3, "text": "t", "value": "v", "context": "return_value"}
    ]);
    let decoded: Body = serde_json::from_value(encoded).map_err(|err| err.to_string())?;
    assert_eq!(decoded.seams[0].evidence.observed_values[0].file, None);
    Ok(())
}

/// #9198: the contradiction count is the contradiction gate's completeness
/// authority and feeds the repair-card id, so a warm load must equal the
/// cold evidence, and an entry without the count must not decode as zero.
#[test]
fn statically_contradicted_count_survives_the_cache_round_trip() -> Result<(), String> {
    let mut contradicted = seam(1, vec![related("a", RelationReason::SameModule)]);
    contradicted.evidence.statically_contradicted_related_tests = 2;
    let encoded = serde_json::to_value(Body {
        seams: vec![contradicted],
    })
    .map_err(|err| err.to_string())?;
    let stored = &encoded["seams"]["seams"][0]["evidence"];
    assert_eq!(stored["statically_contradicted_related_tests"], 2);
    let decoded: Body = serde_json::from_value(encoded.clone()).map_err(|err| err.to_string())?;
    assert_eq!(
        decoded.seams[0]
            .evidence
            .statically_contradicted_related_tests,
        2,
        "a warm seam must carry the cold contradiction count"
    );
    // Zero is a real count, stored and decoded as zero.
    let zero = serde_json::to_value(Body {
        seams: vec![seam(2, Vec::new())],
    })
    .map_err(|err| err.to_string())?;
    assert_eq!(
        zero["seams"]["seams"][0]["evidence"]["statically_contradicted_related_tests"],
        0
    );
    let decoded_zero: Body = serde_json::from_value(zero).map_err(|err| err.to_string())?;
    assert_eq!(
        decoded_zero.seams[0]
            .evidence
            .statically_contradicted_related_tests,
        0
    );
    let mut stale = encoded;
    let Some(evidence) = stale["seams"]["seams"][0]["evidence"].as_object_mut() else {
        return Err("missing evidence object".to_owned());
    };
    evidence.remove("statically_contradicted_related_tests");
    assert!(serde_json::from_value::<Body>(stale).is_err());
    Ok(())
}

#[test]
fn unresolved_reach_limit_survives_table_round_trip() -> Result<(), String> {
    let mut classified = seam(1, Vec::new());
    classified.evidence.unresolved_reach_limit = Some(StaticLimitKind::RustTraitDispatchUnresolved);
    let encoded = serde_json::to_value(Body {
        seams: vec![classified.clone()],
    })
    .map_err(|err| err.to_string())?;
    assert_eq!(
        encoded["seams"]["seams"][0]["evidence"]["unresolved_reach_limit"],
        "rust_trait_dispatch_unresolved"
    );
    let decoded: Body = serde_json::from_value(encoded).map_err(|err| err.to_string())?;
    assert_eq!(
        decoded.seams[0].evidence.unresolved_reach_limit,
        Some(StaticLimitKind::RustTraitDispatchUnresolved)
    );
    Ok(())
}

#[test]
fn affinity_owner_survives_cache_and_only_legacy_affinity_requires_rebuild() -> Result<(), String> {
    let mut function = related("candidate", RelationReason::AssertionTargetAffinity);
    function.assertion_targets_non_function = Some(false);
    let mut module = function.clone();
    module.assertion_targets_non_function = Some(true);
    // The same record with different private attribution has identical
    // public bytes, therefore identical repair-card detail and identity inputs.
    if serde_json::to_vec(&module).map_err(|e| e.to_string())?
        != serde_json::to_vec(&function).map_err(|e| e.to_string())?
        || serde_json::to_value(&module)
            .map_err(|e| e.to_string())?
            .get("assertion_targets_non_function")
            .is_some()
    {
        return Err("cache-only owner authority leaked into public evidence".into());
    }
    let direct = related("direct", RelationReason::DirectOwnerCall);
    let mut encoded = serde_json::to_value(Body {
        seams: vec![seam(1, vec![direct, module, function])],
    })
    .map_err(|err| err.to_string())?;
    let decoded: Body = serde_json::from_value(encoded.clone()).map_err(|err| err.to_string())?;
    let flags: Vec<_> = decoded
        .seams
        .iter()
        .flat_map(|s| &s.evidence.related_tests)
        .map(|row| row.assertion_targets_non_function)
        .collect();
    if flags != [None, Some(true), Some(false)] {
        return Err(format!("warm owner facts differ: {flags:?}"));
    }
    if encoded
        .pointer("/seams/related_tests/0/assertion_targets_non_function")
        .is_some()
    {
        return Err("direct row unexpectedly changed wire shape".into());
    }
    encoded
        .pointer_mut("/seams/related_tests/1")
        .and_then(|row| row.as_object_mut())
        .ok_or("missing module affinity row")?
        .remove("assertion_targets_non_function");
    match serde_json::from_value::<Body>(encoded) {
        Err(err) if err.to_string().contains("lacks owner evidence") => Ok(()),
        _ => Err("legacy affinity row must invalidate the cached entry".into()),
    }
}

#[test]
fn duplicate_occurrences_in_one_seam_survive_decode() -> Result<(), String> {
    // Sharing reuses the backing record but never deduplicates a seam's
    // occurrence list (#5341).
    let a = related("a", RelationReason::SameModule);
    let b = related("b", RelationReason::SameModule);
    let seams = vec![seam(1, vec![a.clone(), b, a])];
    let encoded = serde_json::to_value(Body {
        seams: seams.clone(),
    })
    .map_err(|err| err.to_string())?;
    assert_eq!(
        encoded["seams"]["seams"][0]["evidence"]["related_tests"],
        serde_json::json!([0, 1, 0])
    );
    let decoded: Body = serde_json::from_value(encoded).map_err(|err| err.to_string())?;
    assert_eq!(
        serde_json::to_value(&decoded.seams).map_err(|err| err.to_string())?,
        serde_json::to_value(&seams).map_err(|err| err.to_string())?
    );
    let tests = &decoded.seams[0].evidence.related_tests;
    assert_eq!(tests.len(), 3);
    assert!(Arc::ptr_eq(&tests[0], &tests[2]));
    assert!(!Arc::ptr_eq(&tests[0], &tests[1]));
    Ok(())
}

#[test]
fn high_fan_out_table_decodes_to_one_record_per_row() -> Result<(), String> {
    // 2,000 seams naming the same three tests decode to three records,
    // and a forged run of repeated indices costs one pointer per index,
    // not one record (#5341, #5124).
    let names = ["a", "b", "c"];
    let seams: Vec<ClassifiedSeam> = (1..=2_000)
        .map(|line| {
            seam(
                line,
                names
                    .iter()
                    .map(|name| related(name, RelationReason::SameModule))
                    .collect(),
            )
        })
        .collect();
    let mut encoded = serde_json::to_value(Body { seams }).map_err(|err| err.to_string())?;
    assert_eq!(
        encoded["seams"]["related_tests"]
            .as_array()
            .ok_or("missing related test table")?
            .len(),
        names.len()
    );
    encoded["seams"]["seams"][0]["evidence"]["related_tests"] = serde_json::json!(vec![0; 100_000]);
    let decoded: Body = serde_json::from_value(encoded).map_err(|err| err.to_string())?;
    let occurrences: usize = decoded
        .seams
        .iter()
        .map(|classified| classified.evidence.related_tests.len())
        .sum();
    let records: std::collections::HashSet<*const RelatedTestGrip> = decoded
        .seams
        .iter()
        .flat_map(|classified| classified.evidence.related_tests.iter())
        .map(Arc::as_ptr)
        .collect();
    assert_eq!(occurrences, 100_000 + 1_999 * names.len());
    assert_eq!(records.len(), names.len());
    Ok(())
}

#[test]
fn index_outside_the_table_is_a_decode_error() -> Result<(), String> {
    let mut encoded = serde_json::to_value(Body {
        seams: vec![seam(1, vec![related("a", RelationReason::SameModule)])],
    })
    .map_err(|err| err.to_string())?;
    encoded["seams"]["seams"][0]["evidence"]["related_tests"] = serde_json::json!([1]);
    let Err(err) = serde_json::from_value::<Body>(encoded) else {
        return Err("an out-of-range index must not decode".to_owned());
    };
    assert!(
        err.to_string()
            .contains("related test index 1 outside a table of 1")
    );
    Ok(())
}
