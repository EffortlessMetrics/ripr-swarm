#![cfg(not(ripr_lib_test_skip = "output"))]
use super::*;

const FULL_DOC: &str = r#"{
  "schema_version": "0.2",
  "tool": "ripr",
  "mode": "draft",
  "root": ".",
  "summary": {"findings": 2},
  "findings": [
    {
      "id": "probe:a",
      "classification": "weakly_exposed",
      "severity": "warn",
      "confidence": 0.8,
      "probe": {"id": "probe:a"},
      "evidence_path": [
        "reach yes: Related tests appear to reach the changed behavior",
        "infection yes: Reachable tests can plausibly activate this changed behavior"
      ],
      "evidence": [
        "Related tests appear to reach the changed behavior",
        "Reachable tests can plausibly activate this changed behavior"
      ],
      "assertion_texts": {"10": "assert_eq!(masked(2)(3), 2);"},
      "recommended_next_step": "Add a focused assertion that discriminates the changed behavior.",
      "suggested_next_action": "Add a focused assertion that discriminates the changed behavior.",
      "language": "rust"
    },
    {
      "id": "probe:b",
      "classification": "exposed",
      "severity": "error",
      "confidence": 0.9,
      "probe": {"id": "probe:b"},
      "evidence_path": [
        "reach yes: Related tests appear to reach the changed behavior"
      ],
      "evidence": [
        "Related tests appear to reach the changed behavior"
      ],
      "assertion_texts": {"12": "assert_eq!(masked(2)(3), 2);"},
      "language": "rust"
    }
  ]
}
"#;

fn legend_of(terse: &Value) -> BTreeMap<String, String> {
    let mut legend = BTreeMap::new();
    if let Some(entries) = terse.get(LEGEND_KEY).and_then(Value::as_object) {
        for (code, text) in entries {
            if let Some(text) = text.as_str() {
                legend.insert(code.clone(), text.to_string());
            }
        }
    }
    legend
}

fn expand_array(
    terse_finding: &Value,
    key: &str,
    legend: &BTreeMap<String, String>,
) -> Vec<String> {
    terse_finding
        .get(key)
        .and_then(Value::as_array)
        .map(|entries| {
            entries
                .iter()
                .filter_map(Value::as_str)
                .map(|text| expand_terse_string(text, legend))
                .collect()
        })
        .unwrap_or_default()
}

fn expand_repair_card_for_test(card: &mut Value, legend: &BTreeMap<String, String>) {
    let Some(entries) = card.as_object_mut() else {
        return;
    };
    for key in REPAIR_CARD_TEXT_FIELDS {
        if let Some(item) = entries.get_mut(key)
            && let Some(text) = item.as_str()
        {
            let expanded = expand_terse_string(text, legend);
            *item = Value::String(expanded);
        }
    }
    for key in REPAIR_CARD_TEXT_ARRAYS {
        if let Some(items) = entries.get_mut(key).and_then(Value::as_array_mut) {
            for entry in items.iter_mut() {
                if let Some(text) = entry.as_str() {
                    let expanded = expand_terse_string(text, legend);
                    *entry = Value::String(expanded);
                }
            }
        }
    }
    if let Some(guidance) = entries
        .get_mut("receipt")
        .and_then(|receipt| receipt.get_mut("guidance"))
        && let Some(text) = guidance.as_str()
    {
        let expanded = expand_terse_string(text, legend);
        *guidance = Value::String(expanded);
    }
}

#[test]
fn terse_aliases_keep_their_named_owner_and_record_once() -> Result<(), String> {
    let text = "Long coincidentally equal values are not all semantic aliases.";
    let different = "Keep a distinct suggested next action verbatim.";
    let full = serde_json::json!({"findings": [
        {"id": text, "alignment_reason": text, "recommended_next_step": text,
         "suggested_next_action": text, "static_limit_kind": text},
        {"recommended_next_step": text, "suggested_next_action": text},
        {"recommended_next_step": text, "suggested_next_action": different},
        {"recommended_next_step": "short", "suggested_next_action": "short"}
    ]});
    let input = serde_json::to_string(&full).map_err(|error| error.to_string())?;
    let output = super::render_terse(&input)?;
    let terse: Value = serde_json::from_str(&output).map_err(|error| error.to_string())?;
    assert_eq!(
        terse["dropped_aliases"],
        serde_json::json!(["suggested_next_action"])
    );
    for key in [
        "id",
        "alignment_reason",
        "recommended_next_step",
        "static_limit_kind",
    ] {
        assert_eq!(terse["findings"][0][key], full["findings"][0][key], "{key}");
    }
    for index in [0, 1] {
        assert!(
            terse["findings"][index]
                .get("suggested_next_action")
                .is_none()
        );
        assert_eq!(terse["findings"][index]["recommended_next_step"], text);
    }
    for index in [2, 3] {
        assert_eq!(terse["findings"][index], full["findings"][index]);
    }
    Ok(())
}

#[test]
fn terse_drops_finding_activation_copies_only_when_equal_and_non_empty() -> Result<(), String> {
    let values =
        serde_json::json!([{"line": 8, "value": "age = 30", "context": "function_argument"}]);
    let missing = serde_json::json!([{"value": "age == 18", "reason": "no input at 18"}]);
    let other =
        serde_json::json!([{"line": 9, "value": "age = 31", "context": "function_argument"}]);
    let distinct_owner =
        serde_json::json!([{"line": 10, "value": "age = 32", "context": "function_argument"}]);
    let full = serde_json::json!({"findings": [
        {"activation": {"observed_values": values, "missing_discriminators": missing},
         "observed_values": values, "missing_discriminators": missing},
        {"activation": {"observed_values": distinct_owner, "missing_discriminators": []},
         "observed_values": other, "missing_discriminators": []},
        {"observed_values": values, "missing_discriminators": missing}
    ]});
    let input = serde_json::to_string(&full).map_err(|error| error.to_string())?;
    let terse: Value =
        serde_json::from_str(&super::render_terse(&input)?).map_err(|error| error.to_string())?;
    assert_eq!(
        terse["dropped_aliases"],
        serde_json::json!(["observed_values", "missing_discriminators"])
    );
    // Equal non-empty copies drop; the activation owner keeps the value.
    assert!(terse["findings"][0].get("observed_values").is_none());
    assert!(terse["findings"][0].get("missing_discriminators").is_none());
    assert_eq!(
        terse["findings"][0]["activation"],
        full["findings"][0]["activation"]
    );
    // A differing copy, an empty copy and a finding without an owner stay.
    assert_eq!(terse["findings"][1], full["findings"][1]);
    assert_eq!(terse["findings"][2], full["findings"][2]);
    Ok(())
}

#[test]
fn terse_drops_gap_id_and_stage_rows_only_when_they_restate_their_owner() -> Result<(), String> {
    let ripr = serde_json::json!({
        "reach": {"state": "yes", "confidence": "high", "summary": "r"},
        "infect": {"state": "weak", "confidence": "medium", "summary": "i"},
        "propagate": {"state": "yes", "confidence": "medium", "summary": "p"},
        "observe": {"state": "yes", "confidence": "medium", "summary": "o"},
        "discriminate": {"state": "no", "confidence": "low", "summary": "d"}
    });
    let rows = serde_json::json!([
        {"stage": "reach", "state": "yes", "confidence": "high"},
        {"stage": "infect", "state": "weak", "confidence": "medium"},
        {"stage": "propagate", "state": "yes", "confidence": "medium"},
        {"stage": "observe", "state": "yes", "confidence": "medium"},
        {"stage": "discriminate", "state": "no", "confidence": "low"}
    ]);
    let mut with_basis = rows.clone();
    with_basis[4]["basis"] = serde_json::json!([{"code": "C1", "summary": "cap"}]);
    let mut wrong_state = rows.clone();
    wrong_state[1]["state"] = serde_json::json!("yes");
    let mut wrong_confidence = rows.clone();
    wrong_confidence[2]["confidence"] = serde_json::json!("low");
    let mut wrong_name = rows.clone();
    wrong_name[3]["stage"] = serde_json::json!("reach");
    let gap = serde_json::json!({"id": "gap:a", "owner": "f"});
    let full = serde_json::json!({"findings": [
        {"ripr": ripr, "evidence_stages": rows,
         "canonical_gap": gap, "canonical_gap_id": "gap:a"},
        {"ripr": ripr, "evidence_stages": with_basis,
         "canonical_gap": gap, "canonical_gap_id": "gap:b"},
        {"ripr": ripr, "evidence_stages": wrong_state},
        {"ripr": ripr, "evidence_stages": wrong_confidence},
        {"ripr": ripr, "evidence_stages": wrong_name}
    ]});
    let input = serde_json::to_string(&full).map_err(|error| error.to_string())?;
    let terse: Value =
        serde_json::from_str(&super::render_terse(&input)?).map_err(|error| error.to_string())?;
    assert_eq!(
        terse["dropped_aliases"],
        serde_json::json!(["canonical_gap_id", "evidence_stages"])
    );
    assert!(terse["findings"][0].get("evidence_stages").is_none());
    assert!(terse["findings"][0].get("canonical_gap_id").is_none());
    // Basis rows, a different gap id, and a state, confidence or stage-name
    // mismatch are all kept verbatim.
    for kept in 1..=4 {
        assert_eq!(terse["findings"][kept], full["findings"][kept]);
    }
    Ok(())
}

/// #13453: terse leaves `tests` out of every stage row. The rows then drop
/// as the `ripr` alias, or stay inline when one carries a `basis`.
#[test]
fn terse_leaves_stage_test_attribution_to_the_full_profiles() -> Result<(), String> {
    let render = |basis: Option<Value>| -> Result<(Value, Value), String> {
        let mut ripr = serde_json::Map::new();
        let mut rows = Vec::new();
        for stage in STAGE_ORDER {
            ripr.insert(
                stage.to_string(),
                serde_json::json!({"state": "yes", "confidence": "medium", "summary": "s"}),
            );
            rows.push(serde_json::json!({
                "stage": stage, "state": "yes", "confidence": "medium",
            }));
        }
        if let Some(basis) = basis {
            rows[1]["basis"] = basis;
        }
        let without_tests = Value::Array(rows.clone());
        for index in [0, 4] {
            rows[index]["tests"] =
                serde_json::json!([{"role": "establishing", "related_test_index": 0}]);
        }
        let full = serde_json::json!({"findings": [{"ripr": ripr, "evidence_stages": rows}]});
        let input = serde_json::to_string(&full).map_err(|error| error.to_string())?;
        let terse = serde_json::from_str(&super::render_terse(&input)?)
            .map_err(|error| error.to_string())?;
        Ok((terse, without_tests))
    };

    let (terse, _) = render(None)?;
    assert!(
        terse["findings"][0].get("evidence_stages").is_none(),
        "{terse}"
    );
    assert_eq!(
        terse["dropped_aliases"],
        serde_json::json!(["evidence_stages"])
    );

    let (terse, rows) = render(Some(serde_json::json!(["value_changed"])))?;
    assert_eq!(terse["findings"][0]["evidence_stages"], rows);
    assert!(terse.get("dropped_aliases").is_none(), "{terse}");
    Ok(())
}

/// #14083 T4: an alias is dropped only when it is present. Two absent
/// values compare equal, so without the presence guards a finding with no
/// gap id, or a stage row lacking `state` or `confidence` beside an owner
/// that lacks it too, would be recorded as a dropped alias and the row
/// content (which the legend cannot rebuild) would be lost.
#[test]
fn terse_never_records_an_absent_alias_as_dropped() -> Result<(), String> {
    let stage_rows = |missing: &str| -> (Value, Value) {
        let mut ripr = serde_json::Map::new();
        let mut rows = Vec::new();
        for stage in STAGE_ORDER {
            let mut owner = serde_json::json!({"state": "yes", "confidence": "high"});
            let mut row = serde_json::json!({"stage": stage, "state": "yes", "confidence": "high"});
            for value in [&mut owner, &mut row] {
                if let Some(object) = value.as_object_mut() {
                    object.remove(missing);
                }
            }
            // Keep the row at three keys so only the presence guard, not
            // the key count, decides.
            row["note"] = serde_json::json!("kept");
            ripr.insert(stage.to_string(), owner);
            rows.push(row);
        }
        (Value::Object(ripr), Value::Array(rows))
    };
    let (ripr_no_state, rows_no_state) = stage_rows("state");
    let (ripr_no_confidence, rows_no_confidence) = stage_rows("confidence");
    // Each case renders alone, so one failing guard cannot hide another.
    let cases = [
        ("no gap fields", serde_json::json!({"id": "probe:a"})),
        (
            "gap without an id",
            serde_json::json!({"id": "probe:b", "canonical_gap": {"owner": "f"}}),
        ),
        (
            "rows and owner without state",
            serde_json::json!({"ripr": ripr_no_state, "evidence_stages": rows_no_state}),
        ),
        (
            "rows and owner without confidence",
            serde_json::json!({"ripr": ripr_no_confidence, "evidence_stages": rows_no_confidence}),
        ),
    ];
    assert_eq!(cases[2].1["evidence_stages"][0]["note"], "kept");
    assert!(cases[2].1["evidence_stages"][0].get("state").is_none());
    assert!(cases[3].1["ripr"]["reach"].get("confidence").is_none());
    let mut failures = Vec::new();
    for (label, finding) in cases {
        let full = serde_json::json!({"findings": [finding]});
        let input = serde_json::to_string(&full).map_err(|error| error.to_string())?;
        let terse: Value = serde_json::from_str(&super::render_terse(&input)?)
            .map_err(|error| error.to_string())?;
        if terse.get("dropped_aliases").is_some() || terse["findings"] != full["findings"] {
            failures.push(format!("{label}: {terse}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}

#[test]
fn terse_round_trips_prose_and_drops_only_alias_fields() -> Result<(), String> {
    let full: Value = serde_json::from_str(FULL_DOC).map_err(|error| error.to_string())?;
    let terse_text = super::render_terse(FULL_DOC)?;
    let terse: Value = serde_json::from_str(&terse_text).map_err(|error| error.to_string())?;
    let legend = legend_of(&terse);

    // Head block: rendering marker, legend, dropped-alias record.
    assert_eq!(
        terse.get(RENDERING_MODE_KEY).and_then(Value::as_str),
        Some(RENDERING_MODE_VALUE)
    );
    assert!(
        !legend.is_empty(),
        "repeated prose must be coded: {terse_text}"
    );
    assert_eq!(
        terse
            .get(DROPPED_ALIASES_KEY)
            .and_then(Value::as_array)
            .map(|keys| keys.len()),
        Some(1),
        "only suggested_next_action duplicates a same-level value: {terse_text}"
    );

    // No finding dropped, verdicts and identity fields untouched.
    let full_findings = full
        .get("findings")
        .and_then(Value::as_array)
        .cloned()
        .ok_or("full document has no findings array")?;
    let terse_findings = terse
        .get("findings")
        .and_then(Value::as_array)
        .cloned()
        .ok_or("terse document has no findings array")?;
    assert_eq!(full_findings.len(), terse_findings.len());
    for (full_finding, terse_finding) in full_findings.iter().zip(terse_findings.iter()) {
        for key in [
            "id",
            "classification",
            "severity",
            "confidence",
            "probe",
            "language",
        ] {
            assert_eq!(full_finding[key], terse_finding[key], "{key} moved");
        }
        for key in super::PROSE_ARRAYS {
            let original: Vec<String> = full_finding
                .get(key)
                .and_then(serde_json::Value::as_array)
                .map(|entries| {
                    entries
                        .iter()
                        .filter_map(|entry| entry.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            assert_eq!(
                expand_array(terse_finding, key, &legend),
                original,
                "{key} did not round-trip"
            );
        }
        // assertion_texts values round-trip through the legend.
        let full_asserts = full_finding
            .get(ASSERTION_TEXTS)
            .and_then(serde_json::Value::as_object)
            .cloned()
            .unwrap_or_default();
        let terse_asserts = terse_finding
            .get(ASSERTION_TEXTS)
            .and_then(serde_json::Value::as_object)
            .cloned()
            .unwrap_or_default();
        assert_eq!(full_asserts.len(), terse_asserts.len());
        for (line, text) in &terse_asserts {
            let terse_text = text
                .as_str()
                .ok_or("terse assertion_texts value not a string")?;
            let full_text = full_asserts
                .get(line)
                .and_then(serde_json::Value::as_str)
                .ok_or("full assertion_texts value missing")?;
            assert_eq!(expand_terse_string(terse_text, &legend), full_text);
        }
        // The dropped alias value survives in the kept field.
        if terse
            .get(DROPPED_ALIASES_KEY)
            .and_then(Value::as_array)
            .is_some_and(|keys| keys.iter().any(|key| key == "suggested_next_action"))
        {
            assert_eq!(
                terse_finding["suggested_next_action"],
                Value::Null,
                "alias key must be omitted"
            );
            assert_eq!(
                terse_finding["recommended_next_step"],
                full_finding["recommended_next_step"]
            );
        }
    }
    // Identity/head fields untouched.
    for key in ["schema_version", "tool", "mode", "root", "summary"] {
        assert_eq!(full[key], terse[key], "{key} moved");
    }
    Ok(())
}

#[test]
fn terse_is_smaller_than_compact_on_repeated_prose() -> Result<(), String> {
    let terse = super::render_terse(FULL_DOC)?;
    let compact = crate::output::compact_json::finish(
        FULL_DOC.to_string(),
        &crate::output::format::OutputFormat::JsonCompact,
    );
    assert!(
        terse.len() < compact.len(),
        "terse {} must beat compact {} on repeated prose",
        terse.len(),
        compact.len()
    );
    Ok(())
}

#[test]
fn terse_codes_only_profitable_repetitions_and_avoids_literal_codes() -> Result<(), String> {
    let long = "A repeated sentence with enough content to pay for its legend entry.";
    let unique = "A unique sentence long enough to have been coded before.";
    let escaped = "Escaped quotes \" and backslashes \\ and Unicode 雪 repeat here.";
    let input = serde_json::json!({"findings": [{
        "id": "same-id", "evidence": ["E0001", unique, long, long, escaped, escaped],
        "missing": ["short", "short"], "assertion_texts": {"1": long}
    }]});
    let original = serde_json::to_string(&input).map_err(|error| error.to_string())?;
    let output = super::render_terse(&original)?;
    assert_eq!(output, super::render_terse(&original)?);
    let terse: Value = serde_json::from_str(&output).map_err(|error| error.to_string())?;
    let legend = legend_of(&terse);
    assert!(!legend.contains_key("E0001"));
    assert_eq!(terse["findings"][0]["evidence"][0], "E0001");
    assert_eq!(terse["findings"][0]["evidence"][1], unique);
    assert!(legend.values().any(|text| text == long));
    assert!(legend.values().any(|text| text == escaped));
    for (original, compact) in input["findings"][0]["evidence"]
        .as_array()
        .ok_or("missing original evidence")?
        .iter()
        .zip(
            terse["findings"][0]["evidence"]
                .as_array()
                .ok_or("missing terse evidence")?,
        )
    {
        let text = compact.as_str().ok_or("non-string evidence")?;
        assert_eq!(
            Some(expand_terse_string(text, &legend).as_str()),
            original.as_str()
        );
    }
    assert_eq!(terse["findings"][0]["id"], "same-id");
    Ok(())
}

#[test]
fn terse_keeps_marginal_repetitions_inline_in_either_order() -> Result<(), String> {
    let marginal = "123456789012345678901234";
    let profitable = "A much longer sentence repeated often enough to pay for its legend entry.";
    let mut sizes = Vec::new();
    for evidence in [
        vec![marginal, profitable, profitable, profitable, marginal],
        vec![profitable, profitable, profitable, marginal, marginal],
    ] {
        let input = serde_json::json!({"findings": [{"evidence": evidence}]});
        let original = serde_json::to_string(&input).map_err(|error| error.to_string())?;
        let output = super::render_terse(&original)?;
        let terse: Value = serde_json::from_str(&output).map_err(|error| error.to_string())?;
        let legend = legend_of(&terse);
        assert_eq!(terse["rendering"], "terse");
        assert_eq!(legend.len(), 1);
        assert!(legend.values().any(|text| text == profitable));
        assert!(!legend.values().any(|text| text == marginal));
        let entries = terse["findings"][0]["evidence"]
            .as_array()
            .ok_or("missing terse evidence")?;
        for (entry, expected) in entries.iter().zip(&evidence) {
            let text = entry.as_str().ok_or("expected string")?;
            assert_eq!(expand_terse_string(text, &legend), *expected);
            if *expected == marginal {
                assert_eq!(text, marginal);
            }
        }
        sizes.push(output.len());
    }
    assert_eq!(sizes[0], sizes[1]);
    Ok(())
}

#[test]
fn terse_requires_a_standalone_margin_for_each_legend_entry() -> Result<(), String> {
    // Collective byte savings do not override the per-entry admission
    // margin. A 41-byte repeated value exactly breaks even alone; the
    // next byte pays the complete field cost and is admitted.
    for (width, count, codes) in [
        (24usize, 1usize, false),
        (26, 4, false),
        (24, 7, false),
        (41, 1, false),
        (42, 1, true),
    ] {
        let evidence: Vec<String> = (0..count)
            .flat_map(|index| {
                let text = format!("{index:0width$}");
                [text.clone(), text]
            })
            .collect();
        let mut inline = serde_json::json!({"findings": [{"evidence": evidence}]});
        let original = serde_json::to_string(&inline).map_err(|error| error.to_string())?;
        let output = super::render_terse(&original)?;
        let terse: Value = serde_json::from_str(&output).map_err(|error| error.to_string())?;
        let legend = legend_of(&terse);
        inline["rendering"] = Value::String("terse".to_string());
        if codes {
            assert_eq!(legend.len(), count);
            let inline_text = serde_json::to_string(&inline).map_err(|error| error.to_string())?;
            assert!(output.len() < inline_text.len() + 1);
            let entries = terse["findings"][0]["evidence"]
                .as_array()
                .ok_or("missing terse evidence")?;
            for (entry, expected) in entries.iter().zip(&evidence) {
                let code = entry.as_str().ok_or("expected code")?;
                assert_eq!(legend.get(code), Some(expected));
            }
        } else {
            assert_eq!(terse, inline);
            assert!(legend.is_empty());
        }
    }
    Ok(())
}

#[test]
fn terse_keeps_empty_and_singleton_documents_inline() -> Result<(), String> {
    for input in [
        r#"{"findings":[]}"#,
        r#"{"findings":[{"evidence":["Only one long sentence should stay in the output."]}]}"#,
        r#"{"findings":[{"evidence":["First unique long sentence remains inline.","Second unique long sentence remains inline."]}]}"#,
    ] {
        let output = super::render_terse(input)?;
        let value: Value = serde_json::from_str(&output).map_err(|error| error.to_string())?;
        let original: Value = serde_json::from_str(input).map_err(|error| error.to_string())?;
        assert_eq!(value["findings"], original["findings"]);
        assert!(value.get(LEGEND_KEY).is_none());
        // The profile marker is an unavoidable constant overhead.
        let compact = crate::output::compact_json::finish(
            input.to_string(),
            &crate::output::format::OutputFormat::JsonCompact,
        );
        assert!(output.len() > compact.len());
    }
    Ok(())
}

#[test]
fn terse_fails_closed_on_non_json_input() -> Result<(), String> {
    let error = match super::render_terse("not json") {
        Err(error) => error,
        Ok(document) => {
            return Err(format!("non-JSON input must not pass through: {document}"));
        }
    };
    assert!(error.contains("terse"), "unexpected error: {error}");
    Ok(())
}

#[test]
fn terse_never_drops_unrelated_fields_even_when_values_repeat() -> Result<(), String> {
    // Equal values do not make `language` and `note` semantic aliases.
    let doc = r#"{"schema_version":"0.2","findings":[{"id":"probe:x","language":"Reachable tests can plausibly activate this changed behavior","note":"Reachable tests can plausibly activate this changed behavior"}]}"#;
    let terse = super::render_terse(doc)?;
    let terse: Value = serde_json::from_str(&terse).map_err(|error| error.to_string())?;
    let finding = &terse["findings"][0];
    assert_eq!(
        finding["language"].as_str(),
        Some("Reachable tests can plausibly activate this changed behavior")
    );
    assert_eq!(finding["note"], finding["language"]);
    Ok(())
}

#[test]
fn terse_codes_follow_document_order_with_summaries_first() -> Result<(), String> {
    // The full renderer writes `ripr` before `evidence`, so a repeated
    // stage summary takes an earlier code than a distinct repeated
    // evidence sentence in the same finding.
    let summary = "A stage summary sentence long enough to be worth coding here";
    let evidence = "A different evidence sentence long enough to be worth coding";
    let full = serde_json::json!({"findings": [{
        "id": "probe:a",
        "ripr": {
            "reach": {"state": "yes", "confidence": "high", "summary": summary},
            "infect": {"state": "yes", "confidence": "high", "summary": summary}
        },
        "evidence": [evidence, evidence]
    }]});
    let input = serde_json::to_string(&full).map_err(|error| error.to_string())?;
    let terse: Value =
        serde_json::from_str(&super::render_terse(&input)?).map_err(|e| e.to_string())?;
    let finding = &terse["findings"][0];
    let summary_code = finding["ripr"]["reach"]["summary"]
        .as_str()
        .ok_or("reach summary")?;
    let evidence_code = finding["evidence"][0].as_str().ok_or("evidence")?;
    assert_ne!(summary_code, summary, "{terse}");
    assert_ne!(evidence_code, evidence, "{terse}");
    assert!(summary_code < evidence_code, "{terse}");
    Ok(())
}

#[test]
fn terse_codes_related_test_oracle_and_why_and_round_trips() -> Result<(), String> {
    // #13673: every finding lists the same test rows, so the oracle line
    // and the `why` sentence repeat across findings; the oracle also
    // repeats the finding's `assertion_texts` value and shares its code.
    let oracle = "assert_eq!(clamp(5, 0, 10), 5);";
    let why = "no established call path to the changed code; linked by file location only";
    let row = serde_json::json!({
        "file": "src/lib.rs", "line": 10, "name": "clamp_ok",
        "oracle": oracle, "why": why, "relation_reason": "same_test_file"
    });
    let finding = |id: &str| {
        serde_json::json!({
            "id": id,
            "assertion_texts": {"10": oracle},
            "related_tests": [row.clone(), {"name": "short", "oracle": "assert!(x);", "why": why}]
        })
    };
    let full = serde_json::json!({"findings": [finding("probe:a"), finding("probe:b")]});
    let input = serde_json::to_string(&full).map_err(|error| error.to_string())?;
    let terse: Value =
        serde_json::from_str(&super::render_terse(&input)?).map_err(|e| e.to_string())?;
    let legend = terse[LEGEND_KEY].as_object().ok_or("legend")?;
    let findings = super::restore_related_test_rows(&terse)?;
    let rows = findings[0]["related_tests"].as_array().ok_or("rows")?;
    let oracle_code = rows[0]["oracle"].as_str().ok_or("oracle")?;
    let why_code = rows[0]["why"].as_str().ok_or("why")?;
    assert_eq!(
        legend.get(oracle_code).and_then(Value::as_str),
        Some(oracle)
    );
    assert_eq!(legend.get(why_code).and_then(Value::as_str), Some(why));
    assert_eq!(
        terse["findings"][0]["assertion_texts"]["10"].as_str(),
        Some(oracle_code),
        "the assertion text and the oracle line share one code: {terse}"
    );
    // Short oracle lines stay inline; non-prose row fields never move.
    assert_eq!(rows[1]["oracle"].as_str(), Some("assert!(x);"));
    assert_eq!(rows[1]["why"].as_str(), Some(why_code));
    assert_eq!(rows[0]["name"], row["name"]);
    assert_eq!(rows[0]["relation_reason"], row["relation_reason"]);
    // Expanding every code restores the full document's rows exactly.
    let mut restored = findings.clone();
    for finding in restored.as_array_mut().ok_or("findings")? {
        for row in finding["related_tests"].as_array_mut().ok_or("rows")? {
            for key in RELATED_TEST_PROSE {
                if let Some(text) = row[key].as_str()
                    && let Some(original) = legend.get(text)
                {
                    row[key] = original.clone();
                }
            }
        }
        if let Some(text) = finding["assertion_texts"]["10"].as_str()
            && let Some(original) = legend.get(text)
        {
            finding["assertion_texts"]["10"] = original.clone();
        }
    }
    assert_eq!(restored, full["findings"]);
    Ok(())
}

#[test]
fn terse_hoists_repeated_related_test_cores_into_one_table() -> Result<(), String> {
    // #13673: the same test row (name, file, line, oracle, kind, strength)
    // repeats in every finding; only the relation fields differ.
    let core = serde_json::json!({
        "name": "clamp_ok", "file": "src/lib.rs", "line": 10,
        "oracle": "assert_eq!(clamp(5, 0, 10), 5);",
        "oracle_kind": "exact_value", "oracle_strength": "strong"
    });
    let row = |reason: &str, miss: &str| {
        let mut row = core.clone();
        row["relation_reason"] = Value::from(reason);
        row["miss"] = Value::from(miss);
        row
    };
    let once = serde_json::json!({"name": "only_once", "file": "src/lib.rs", "line": 3});
    let full = serde_json::json!({"findings": [
        {"id": "probe:a", "related_tests": [row("direct_owner_call", "missing_input"), once.clone()]},
        {"id": "probe:b", "related_tests": [row("same_test_file", "no_call_path"), {"relation_reason": "x"}]},
        {"id": "probe:c", "related_tests": []},
        {"id": "probe:d"}
    ]});
    let input = serde_json::to_string(&full).map_err(|error| error.to_string())?;
    let terse: Value =
        serde_json::from_str(&super::render_terse(&input)?).map_err(|e| e.to_string())?;
    let table = terse[RELATED_TEST_TABLE_KEY].as_array().ok_or("table")?;
    assert_eq!(table.len(), 1, "only the repeated core is hoisted: {terse}");
    assert_eq!(table[0], core);
    // Each hoisted row keeps only its index and per-finding fields.
    assert_eq!(
        terse["findings"][0]["related_tests"][0],
        serde_json::json!({"table_row": 0, "relation_reason": "direct_owner_call", "miss": "missing_input"})
    );
    assert_eq!(
        terse["findings"][1]["related_tests"][0],
        serde_json::json!({"table_row": 0, "relation_reason": "same_test_file", "miss": "no_call_path"})
    );
    // A core seen once and a row without core fields stay verbatim.
    assert_eq!(terse["findings"][0]["related_tests"][1], once);
    assert_eq!(
        terse["findings"][1]["related_tests"][1],
        serde_json::json!({"relation_reason": "x"})
    );
    assert_eq!(super::restore_related_test_rows(&terse)?, full["findings"]);

    // A literal `table_row` anywhere would be ambiguous, so the whole
    // document stays unhoisted and every row stays verbatim.
    let mut literal = full.clone();
    literal["findings"][1]["related_tests"][1] = serde_json::json!({"table_row": 7});
    let input = serde_json::to_string(&literal).map_err(|error| error.to_string())?;
    let terse: Value =
        serde_json::from_str(&super::render_terse(&input)?).map_err(|e| e.to_string())?;
    assert!(terse.get(RELATED_TEST_TABLE_KEY).is_none(), "{terse}");
    assert_eq!(terse["findings"], literal["findings"]);
    assert_eq!(
        super::restore_related_test_rows(&terse)?,
        literal["findings"]
    );

    // A literal code-shaped oracle that now lives only in the table still
    // reserves its code, so a coded evidence entry cannot collide with it.
    let sentence = "evidence sentence long enough to code through the legend";
    let coded = |id: &str| {
        serde_json::json!({"id": id, "evidence": [sentence],
            "related_tests": [{"name": "t", "oracle": "E0001"}]})
    };
    let reserved = serde_json::json!({"findings": [coded("probe:a"), coded("probe:b")]});
    let input = serde_json::to_string(&reserved).map_err(|error| error.to_string())?;
    let terse: Value =
        serde_json::from_str(&super::render_terse(&input)?).map_err(|e| e.to_string())?;
    assert_eq!(
        terse[RELATED_TEST_TABLE_KEY][0]["oracle"], "E0001",
        "{terse}"
    );
    let code = terse["findings"][0]["evidence"][0].as_str().ok_or("code")?;
    assert_ne!(
        code, "E0001",
        "the table's literal oracle reserves E0001: {terse}"
    );
    assert_eq!(terse[LEGEND_KEY][code], sentence);

    // Without a repeated core, no table is emitted.
    let single =
        serde_json::json!({"findings": [{"id": "probe:a", "related_tests": [core.clone()]}]});
    let input = serde_json::to_string(&single).map_err(|error| error.to_string())?;
    let terse: Value =
        serde_json::from_str(&super::render_terse(&input)?).map_err(|e| e.to_string())?;
    assert!(terse.get(RELATED_TEST_TABLE_KEY).is_none(), "{terse}");
    assert_eq!(terse["findings"], single["findings"]);
    Ok(())
}

#[test]
fn terse_codes_a_stage_summary_that_repeats_an_evidence_entry() -> Result<(), String> {
    // #13673: the infect summary appears once in `ripr` and once in
    // `evidence`; both copies share one code and expand back exactly.
    let long = "Predicate compares `a` with `b`, and ripr can read no literal for either, so it cannot tell which side of the boundary a test reaches";
    let short = "Short stage summary";
    let full = serde_json::json!({"findings": [{
        "id": "probe:a",
        "ripr": {
            "reach": {"state": "yes", "confidence": "high", "summary": short},
            "observe": {"state": "yes", "confidence": "high", "summary": "E0001"},
            "infect": {"state": "unknown", "confidence": "low", "summary": long},
            "discriminate": {"state": "no", "confidence": "medium", "summary": long}
        },
        "evidence": [long, short]
    }]});
    let input = serde_json::to_string(&full).map_err(|error| error.to_string())?;
    let terse: Value =
        serde_json::from_str(&super::render_terse(&input)?).map_err(|e| e.to_string())?;
    let legend = legend_of(&terse);
    let finding = &terse["findings"][0];
    let code = finding["ripr"]["infect"]["summary"]
        .as_str()
        .ok_or("infect summary")?;
    assert_ne!(code, long, "the repeated summary must be coded: {terse}");
    assert_eq!(finding["evidence"][0], Value::String(code.to_string()));
    assert_eq!(
        finding["ripr"]["discriminate"]["summary"],
        Value::String(code.to_string())
    );
    for stage in ["reach", "infect", "discriminate"] {
        let expanded = expand_terse_string(
            finding["ripr"][stage]["summary"]
                .as_str()
                .unwrap_or_default(),
            &legend,
        );
        assert_eq!(
            Value::String(expanded),
            full["findings"][0]["ripr"][stage]["summary"]
        );
        assert_eq!(
            finding["ripr"][stage]["state"],
            full["findings"][0]["ripr"][stage]["state"]
        );
        assert_eq!(
            finding["ripr"][stage]["confidence"],
            full["findings"][0]["ripr"][stage]["confidence"]
        );
    }
    // A literal summary spelled like a code reserves that code.
    assert!(!legend.contains_key("E0001"), "{terse}");
    assert_eq!(finding["ripr"]["observe"]["summary"], "E0001");
    // Control: a short summary below the admission threshold stays inline.
    assert_eq!(
        finding["ripr"]["reach"]["summary"],
        Value::String(short.to_string())
    );
    Ok(())
}

#[test]
fn terse_hoists_repeated_activation_and_flow_rows_into_tables() -> Result<(), String> {
    // #13673: exact observed-value and flow-sink rows repeat across findings.
    // The compatibility observed_values alias is encoded the same way before
    // alias comparison, so it is still recognized and omitted.
    let shared_observed = serde_json::json!({
        "line": 10, "value": "boundary input value", "context": "assertion_argument"
    });
    let shared_flow = serde_json::json!({
        "kind": "return_value", "line": 4,
        "text": "returns input"
    });
    let finding = |id: &str, unique_line: usize| {
        let unique_observed = serde_json::json!({
            "line": unique_line, "value": "unique input value", "context": "assertion_argument"
        });
        let unique_flow = serde_json::json!({
            "kind": "return_value", "line": unique_line + 10, "text": "unique result"
        });
        serde_json::json!({
            "id": id,
            "activation": {"observed_values": [shared_observed.clone(), unique_observed.clone()]},
            "observed_values": [shared_observed.clone(), unique_observed],
            "flow_sinks": [shared_flow.clone(), unique_flow]
        })
    };
    let mut full =
        serde_json::json!({"findings": [finding("probe:a", 11), finding("probe:b", 12)]});
    // The second compatibility alias has the same rows in a different order.
    // It is not an alias and must remain, with its shared row still indexed.
    full["findings"][1]["observed_values"]
        .as_array_mut()
        .ok_or("second observed_values")?
        .reverse();
    let input = serde_json::to_string(&full).map_err(|error| error.to_string())?;
    let terse: Value =
        serde_json::from_str(&super::render_terse(&input)?).map_err(|error| error.to_string())?;

    assert_eq!(
        terse[OBSERVED_VALUE_TABLE_KEY].as_array().map(Vec::len),
        Some(1),
        "{terse}"
    );
    assert_eq!(terse[OBSERVED_VALUE_TABLE_KEY][0], shared_observed);
    assert_eq!(
        terse[FLOW_SINK_TABLE_KEY].as_array().map(Vec::len),
        Some(1),
        "{terse}"
    );
    assert_eq!(terse[FLOW_SINK_TABLE_KEY][0], shared_flow);
    for index in 0..2 {
        let finding = &terse["findings"][index];
        assert_eq!(finding["activation"]["observed_values"][0], 0);
        assert_eq!(
            finding["activation"]["observed_values"][1],
            full["findings"][index]["activation"]["observed_values"][1]
        );
        assert_eq!(finding["flow_sinks"][0], 0);
        assert_eq!(
            finding["flow_sinks"][1],
            full["findings"][index]["flow_sinks"][1]
        );
    }
    assert!(terse["findings"][0].get("observed_values").is_none());
    assert_eq!(
        terse["findings"][1]["observed_values"][0],
        full["findings"][1]["observed_values"][0]
    );
    assert_eq!(terse["findings"][1]["observed_values"][1], 0);
    assert_eq!(
        terse[DROPPED_ALIASES_KEY],
        serde_json::json!(["observed_values"])
    );

    let mut restored = super::restore_terse_row_tables(&terse)?;
    for finding in restored.as_array_mut().ok_or("findings")? {
        if finding.get("observed_values").is_none() {
            finding["observed_values"] = finding["activation"]["observed_values"].clone();
        }
    }
    assert_eq!(restored, full["findings"]);

    // A non-object row would make integer indexes ambiguous, so that surface
    // stays wholly unindexed even when other rows repeat.
    for key in ["observed", "flow"] {
        let malformed_finding = |id: &str| {
            if key == "observed" {
                serde_json::json!({"id": id, "activation": {"observed_values": [shared_observed.clone(), "literal"]}})
            } else {
                serde_json::json!({"id": id, "flow_sinks": [shared_flow.clone(), "literal"]})
            }
        };
        let malformed = serde_json::json!({"findings": [malformed_finding("probe:a"), malformed_finding("probe:b")]});
        let input = serde_json::to_string(&malformed).map_err(|error| error.to_string())?;
        let terse: Value = serde_json::from_str(&super::render_terse(&input)?)
            .map_err(|error| error.to_string())?;
        let table_key = if key == "observed" {
            OBSERVED_VALUE_TABLE_KEY
        } else {
            FLOW_SINK_TABLE_KEY
        };
        assert!(terse.get(table_key).is_none(), "{key}: {terse}");
        assert_eq!(terse["findings"], malformed["findings"]);
    }
    Ok(())
}

#[test]
fn terse_indexes_rows_only_when_their_table_pays_for_itself() -> Result<(), String> {
    // #13673: an integer reference is cheap in tokens, so a row with any
    // positive marginal byte saving may join a table once the selected set
    // pays for the shared table field. A marginal set by itself stays inline.
    let tiny = serde_json::json!({"a": 1});
    let large = serde_json::json!({
        "line": 10,
        "value": "a boundary input value long enough to pay for the table field",
        "context": "assertion_argument"
    });
    let finding = |id: &str, rows: Vec<Value>| serde_json::json!({"id": id, "activation": {"observed_values": rows}});
    let full = serde_json::json!({"findings": [
        finding("probe:a", vec![tiny.clone(), large.clone()]),
        finding("probe:b", vec![tiny.clone(), large.clone()])
    ]});
    let input = serde_json::to_string(&full).map_err(|error| error.to_string())?;
    let terse: Value =
        serde_json::from_str(&super::render_terse(&input)?).map_err(|error| error.to_string())?;
    assert_eq!(
        terse[OBSERVED_VALUE_TABLE_KEY].as_array().map(Vec::len),
        Some(2),
        "the large row funds the table and the tiny row joins it: {terse}"
    );
    assert_eq!(terse[OBSERVED_VALUE_TABLE_KEY][0], tiny);
    assert_eq!(terse[OBSERVED_VALUE_TABLE_KEY][1], large);
    assert_eq!(
        terse["findings"][0]["activation"]["observed_values"],
        serde_json::json!([0, 1])
    );

    let tiny_only = serde_json::json!({"findings": [
        finding("probe:a", vec![tiny.clone()]),
        finding("probe:b", vec![tiny])
    ]});
    let input = serde_json::to_string(&tiny_only).map_err(|error| error.to_string())?;
    let terse: Value =
        serde_json::from_str(&super::render_terse(&input)?).map_err(|error| error.to_string())?;
    assert!(
        terse.get(OBSERVED_VALUE_TABLE_KEY).is_none(),
        "a marginal row alone does not pay for the table field: {terse}"
    );
    assert_eq!(terse["findings"], tiny_only["findings"]);
    Ok(())
}

#[test]
fn terse_codes_flow_sink_text_and_repair_card_guidance_without_coding_routes() -> Result<(), String>
{
    // #13673: explanatory flow-sink and repair-card strings repeat across
    // findings. Commands, file names, identifiers, discriminator expressions
    // and assertion drafts stay verbatim even when the same string repeats.
    let guidance = "The changed branch can silently accept a boundary input because no assertion checks the returned value.";
    // The literal E0001 flow-sink text reserves E0001, so the first legend
    // entry is E0002. Using E0002 as a source-derived discriminator proves
    // that field stays literal even when the same string is a legend code.
    let discriminator = "E0002";
    let assertion = "expect(discountedTotal(10000)).toBe(expected)";
    let suggested = "Assert the returned value equals the expected value for the changed inputs.";
    let command = "python -m pytest tests/test_boundary.py -q";
    let card = serde_json::json!({
        "changed_behavior": guidance,
        "missing_discriminator": discriminator,
        "current_test_evidence": guidance,
        "recommended_test_shape": guidance,
        "suggested_assertion": suggested,
        "assertion_shape": assertion,
        "receipt": {"guidance": guidance},
        "stop_conditions": [guidance],
        "limits": [guidance],
        "must_not_change": [guidance],
        "verify": {"command": command},
        "suggested_location": {"test_file": "tests/test_boundary.py"}
    });
    // A real `typescript_repair_packet` carries its commands at the top level
    // and has no `verify` object (`output/json/report.rs`).
    let typescript_verify = "npx jest tests/pricing.test.ts --runInBand";
    let receipt_command = "ripr receipt write --gap-id gap:typescript:pricing --out receipt.json";
    let mut packet = card.clone();
    let fields = packet.as_object_mut().ok_or("packet")?;
    fields.remove("verify");
    fields.insert("verify_command".to_string(), typescript_verify.into());
    fields.insert("receipt_command".to_string(), receipt_command.into());
    let flow = serde_json::json!({"kind": "return_value", "line": 4, "text": guidance});
    let literal_code = serde_json::json!({"kind": "return_value", "line": 8, "text": "E0001"});
    let full = serde_json::json!({"findings": [
        {"id": "probe:a", "python_repair_card": card.clone(), "flow_sinks": [flow.clone()]},
        {"id": "probe:b", "typescript_repair_packet": packet.clone(), "flow_sinks": [flow.clone()]},
        {"id": "probe:c", "flow_sinks": [literal_code]},
        {"id": "probe:d", "python_repair_card": card, "flow_sinks": []},
        {"id": "probe:e", "typescript_repair_packet": packet.clone(), "flow_sinks": []},
        {"id": "probe:f", "typescript_repair_packet": packet, "flow_sinks": []}
    ]});
    let input = serde_json::to_string(&full).map_err(|error| error.to_string())?;
    let terse: Value =
        serde_json::from_str(&super::render_terse(&input)?).map_err(|error| error.to_string())?;
    let legend = legend_of(&terse);
    assert!(legend.values().any(|text| text == guidance), "{terse}");
    assert!(
        !legend
            .values()
            .any(|text| [command, typescript_verify, receipt_command].contains(&text.as_str())),
        "verification commands are routes, not prose: {terse}"
    );

    let python_card = &terse["findings"][0]["python_repair_card"];
    let typescript_card = &terse["findings"][1]["typescript_repair_packet"];
    let code = python_card["changed_behavior"]
        .as_str()
        .ok_or("coded changed_behavior")?;
    assert_ne!(code, guidance, "{terse}");
    assert_ne!(
        code, "E0001",
        "a literal E0001 flow-sink string reserves that code: {terse}"
    );
    assert_eq!(legend.get(code).map(String::as_str), Some(guidance));
    assert_eq!(
        code, discriminator,
        "the collision case is load-bearing: one string is both a legend code and a literal discriminator"
    );
    assert_eq!(python_card["receipt"]["guidance"], code);
    assert_eq!(python_card["stop_conditions"][0], code);
    assert_eq!(python_card["missing_discriminator"], discriminator);
    assert_eq!(python_card["suggested_assertion"], suggested);
    assert_eq!(typescript_card["missing_discriminator"], discriminator);
    assert_eq!(typescript_card["assertion_shape"], assertion);
    assert!(
        !legend
            .values()
            .any(|text| { [discriminator, assertion, suggested].contains(&text.as_str()) }),
        "machine-actionable inputs are not legend prose: {terse}"
    );
    assert_eq!(terse[FLOW_SINK_TABLE_KEY][0]["text"], code);
    assert_eq!(terse["findings"][0]["flow_sinks"][0], 0);
    assert_eq!(terse["findings"][1]["flow_sinks"][0], 0);
    assert_eq!(terse["findings"][2]["flow_sinks"][0]["text"], "E0001");
    assert_eq!(python_card["verify"]["command"], command);
    assert_eq!(typescript_card["verify_command"], typescript_verify);
    assert_eq!(typescript_card["receipt_command"], receipt_command);
    assert_eq!(
        python_card["suggested_location"]["test_file"],
        "tests/test_boundary.py"
    );

    // Restoring indexed rows, then expanding the coded surfaces, restores the
    // full findings byte-for-byte as JSON values.
    let mut restored = super::restore_terse_row_tables(&terse)?;
    for finding in restored.as_array_mut().ok_or("findings")? {
        for key in REPAIR_CARDS {
            if let Some(card) = finding.get_mut(key) {
                expand_repair_card_for_test(card, &legend);
            }
        }
        for row in finding["flow_sinks"].as_array_mut().ok_or("flow_sinks")? {
            if let Some(text) = row["text"].as_str() {
                row["text"] = Value::String(expand_terse_string(text, &legend));
            }
        }
    }
    assert_eq!(restored, full["findings"]);

    // The production decoder gives the same document. The literal `E0001` is
    // source text without a legend entry and stays as written; the literal
    // discriminator `E0002` also stays as written even though explanatory
    // guidance uses that code. Removing the legend entry is still refused
    // through the coded explanatory surfaces.
    let mut document = terse.clone();
    restore_terse_document(&mut document)?;
    assert_eq!(document, full);
    let mut dangling = terse.clone();
    dangling[LEGEND_KEY]
        .as_object_mut()
        .ok_or("legend")?
        .remove(code);
    let refusal = restore_terse_document(&mut dangling);
    assert!(
        refusal.as_ref().is_err_and(|error| error.contains(code)),
        "{refusal:?}"
    );
    Ok(())
}
