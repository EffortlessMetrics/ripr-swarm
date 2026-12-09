#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "output"))]
use super::*;

#[test]
fn parser_still_returns_empty_for_json_with_no_mutant_records() -> Result<(), String> {
    for json in ["[]", "{}", r#"["hello"]"#, r#"{"outcomes":[]}"#] {
        let records = parse_mutation_outcomes_json(json)?;
        assert!(
            records.is_empty(),
            "shape heuristics must keep returning no records for {json}, got {records:?}"
        );
    }
    Ok(())
}

#[test]
fn record_order_breaks_late_ties_on_run_details_then_span_conflict() {
    use std::cmp::Ordering::{Equal, Greater, Less};
    let base = MutationOutcomeRecord {
        mutant_id: None,
        seam_id: None,
        file: Some("src/a.rs".to_string()),
        line: Some(5),
        span: None,
        span_conflict: false,
        mutation_operator: "replace".to_string(),
        runtime_outcome: "missed".to_string(),
        duration: Some("1s".to_string()),
        test_command: Some("cargo test".to_string()),
    };
    let conflicted = MutationOutcomeRecord {
        span_conflict: true,
        ..base.clone()
    };
    let other_command = MutationOutcomeRecord {
        test_command: Some("cargo nextest".to_string()),
        span_conflict: true,
        ..base.clone()
    };
    let slower = MutationOutcomeRecord {
        duration: Some("2s".to_string()),
        ..base.clone()
    };
    // A later duration with an earlier test_command: only the
    // duration-before-test_command order puts it after `base`.
    let slower_other_command = MutationOutcomeRecord {
        duration: Some("2s".to_string()),
        test_command: Some("cargo nextest".to_string()),
        ..base.clone()
    };
    // Records equal on every earlier field order by span_conflict alone.
    assert_eq!(compare_outcome_records(&base, &conflicted), Less);
    assert_eq!(compare_outcome_records(&conflicted, &base), Greater);
    assert_eq!(compare_outcome_records(&base, &base), Equal);
    // test_command outranks span_conflict, and duration outranks both.
    assert_eq!(compare_outcome_records(&base, &other_command), Greater);
    assert_eq!(compare_outcome_records(&conflicted, &slower), Less);
    assert_eq!(
        compare_outcome_records(&slower_other_command, &base),
        Greater
    );

    let mut records = vec![
        slower.clone(),
        slower_other_command.clone(),
        conflicted.clone(),
        other_command.clone(),
        base.clone(),
    ];
    records.sort_by(compare_outcome_records);
    assert_eq!(
        records,
        vec![
            other_command,
            base,
            conflicted,
            slower_other_command,
            slower
        ]
    );
}

#[test]
fn parses_nested_mutant_location_and_span_shapes() -> Result<(), String> {
    let records = parse_mutation_outcomes_json(
        r#"{
  "mutation_results": [
    {
      "mutant": {
        "id": "m-nested",
        "seamId": "seam-nested",
        "span": {"file_name": "./src/pricing.rs", "start": {"line": 42}},
        "replacement": ">"
      },
      "status": "missed",
      "durationMillis": 17,
      "command": "cargo test pricing"
    },
    {
      "mutation": {
        "mutantId": "m-mutation",
        "probeId": "seam-mutation",
        "filename": "src/cart.rs",
        "startLine": "9",
        "mutator": "replace literal"
      },
      "result": "caught"
    }
  ]
}"#,
    )?;

    assert_eq!(records.len(), 2);
    assert_eq!(records[0].mutant_id.as_deref(), Some("m-mutation"));
    assert_eq!(records[0].seam_id.as_deref(), Some("seam-mutation"));
    assert_eq!(records[0].file.as_deref(), Some("src/cart.rs"));
    assert_eq!(records[0].line, Some(9));
    assert_eq!(records[0].mutation_operator, "replace literal");
    assert_eq!(records[0].runtime_outcome, "caught");

    assert_eq!(records[1].mutant_id.as_deref(), Some("m-nested"));
    assert_eq!(records[1].seam_id.as_deref(), Some("seam-nested"));
    assert_eq!(records[1].file.as_deref(), Some("src/pricing.rs"));
    assert_eq!(records[1].line, Some(42));
    assert_eq!(records[1].mutation_operator, ">");
    assert_eq!(records[1].runtime_outcome, "missed");
    assert_eq!(records[1].duration.as_deref(), Some("17"));
    assert_eq!(
        records[1].test_command.as_deref(),
        Some("cargo test pricing")
    );
    Ok(())
}

#[test]
fn ignores_objects_without_runtime_signal_and_keeps_detail_only_records() -> Result<(), String> {
    let records = parse_mutation_outcomes_json(
        r#"[
  {"id": "identity-only", "file": "src/lib.rs", "line": 1},
  {"line": 2, "duration_ms": 5},
  {"location": {"path": "./src/nested.rs", "line_start": 3}, "state": "timeout"}
]"#,
    )?;

    assert_eq!(records.len(), 2);
    let timeout = records
        .iter()
        .find(|record| record.runtime_outcome == "timeout")
        .ok_or_else(|| "timeout record should be retained".to_string())?;
    assert_eq!(timeout.file.as_deref(), Some("src/nested.rs"));
    assert_eq!(timeout.line, Some(3));

    let duration_only = records
        .iter()
        .find(|record| record.duration.as_deref() == Some("5"))
        .ok_or_else(|| "duration-only record should be retained".to_string())?;
    assert_eq!(duration_only.line, Some(2));
    assert_eq!(duration_only.runtime_outcome, "unknown");
    Ok(())
}
#[test]
fn reads_mutant_span_columns_and_drops_malformed_ends() -> Result<(), String> {
    let records = parse_mutation_outcomes_json(
        r#"[
  {"name": "src/a.rs:3:7: replace > with < in f", "file": "src/a.rs", "genre": "BinaryOperator",
   "function": {"span": {"start": {"line": 1, "column": 1}, "end": {"line": 9, "column": 2}}},
   "span": {"start": {"line": 3, "column": 7}, "end": {"line": 3, "column": 8}}, "summary": "MissedMutant"},
  {"name": "src/a.rs:4:7: replace > with < in f", "file": "src/a.rs", "genre": "BinaryOperator",
   "span": {"start": {"line": 4, "column": 7}, "end": {"line": 4, "column": 2}}, "summary": "MissedMutant"},
  {"name": "src/a.rs:5:7: replace > with < in f", "file": "src/a.rs", "genre": "BinaryOperator",
   "span": {"start": {"line": 5, "column": 7}, "end": {"line": 5}}, "summary": "MissedMutant"},
  {"name": "src/a.rs:6:7: replace > with < in f", "file": "src/a.rs", "genre": "BinaryOperator",
   "span": {"start": {"line": 6, "column": 7}}, "summary": "MissedMutant"},
  {"name": "src/a.rs:7:1: replace > with < in f", "file": "src/a.rs", "genre": "BinaryOperator",
   "span": {"start": {"line": 7, "column": 0}, "end": {"line": 7, "column": 4}}, "summary": "MissedMutant"},
  {"name": "src/a.rs:8:9: replace match guard with true in f", "file": "src/a.rs", "genre": "MatchArmGuard",
   "span": {"start": {"line": 8, "column": 9}, "end": {"line": 10, "column": 3}}, "summary": "MissedMutant"}
]"#,
    )?;

    let span_of = |line| {
        records
            .iter()
            .find(|record| record.line == Some(line))
            .map(|record| record.span)
    };
    assert_eq!(
        span_of(3),
        Some(Some(RuntimeSpan {
            start: (3, 7),
            end: (3, 8),
        })),
        "the mutant span, not function.span"
    );
    assert_eq!(span_of(4), Some(None), "an inverted end drops the span");
    assert_eq!(span_of(5), Some(None), "a partial end drops the span");
    assert_eq!(span_of(6), Some(None), "a start-only span is not a span");
    assert_eq!(span_of(7), Some(None), "a zero column drops the span");
    assert_eq!(
        span_of(8),
        Some(Some(RuntimeSpan {
            start: (8, 9),
            end: (10, 3),
        })),
        "a multiline span keeps its character columns"
    );
    Ok(())
}

/// Shapes copied from a cargo-mutants 27.1.0 `mutants.out` (rust-hex),
/// combined the way `ripr calibrate --mutants-json <dir>` combines
/// `outcomes.json` and `mutants.json`.
#[test]
fn parses_cargo_mutants_out_directory_shapes() -> Result<(), String> {
    let records = parse_mutation_outcomes_json(
        r#"[
  {
    "outcomes": [
      {"scenario": "Baseline", "summary": "Success"},
      {
        "scenario": {"Mutant": {
          "name": "src/lib.rs:101:9: replace next -> Option<Self::Item> with None",
          "package": "hex",
          "file": "src/lib.rs",
          "function": {"function_name": "next", "span": {"start": {"line": 99, "column": 5}, "end": {"line": 109, "column": 6}}},
          "span": {"start": {"line": 101, "column": 9}, "end": {"line": 108, "column": 10}},
          "replacement": "None",
          "genre": "FnValue"
        }},
        "summary": "CaughtMutant"
      },
      {
        "scenario": {"Mutant": {
          "name": "src/lib.rs:104:43: replace >> with << in next",
          "package": "hex",
          "file": "src/lib.rs",
          "span": {"start": {"line": 104, "column": 43}, "end": {"line": 104, "column": 45}},
          "replacement": "<<",
          "genre": "BinaryOperator"
        }},
        "summary": "MissedMutant"
      }
    ],
    "total_mutants": 2,
    "caught": 1,
    "missed": 1
  },
  [
    {
      "name": "src/lib.rs:101:9: replace next -> Option<Self::Item> with None",
      "package": "hex",
      "file": "src/lib.rs",
      "span": {"start": {"line": 101, "column": 9}, "end": {"line": 108, "column": 10}},
      "replacement": "None",
      "genre": "FnValue"
    },
    {
      "name": "src/lib.rs:104:43: replace >> with << in next",
      "package": "hex",
      "file": "src/lib.rs",
      "span": {"start": {"line": 104, "column": 43}, "end": {"line": 104, "column": 45}},
      "replacement": "<<",
      "genre": "BinaryOperator"
    }
  ]
]"#,
    )?;

    assert_eq!(
        records.len(),
        2,
        "one merged record per mutant: {records:?}"
    );
    let caught = records
        .iter()
        .find(|record| record.line == Some(101))
        .ok_or_else(|| "line 101 mutant should be imported".to_string())?;
    assert_eq!(caught.file.as_deref(), Some("src/lib.rs"));
    assert_eq!(caught.runtime_outcome, "caught");
    assert_eq!(caught.mutation_operator, "FnValue");
    let missed = records
        .iter()
        .find(|record| record.line == Some(104))
        .ok_or_else(|| "line 104 mutant should be imported".to_string())?;
    assert_eq!(missed.runtime_outcome, "missed");
    assert_eq!(missed.mutation_operator, "BinaryOperator");
    assert_eq!(
        missed.mutant_id.as_deref(),
        Some("src/lib.rs:104:43: replace >> with << in next")
    );
    Ok(())
}

#[test]
fn maps_cargo_mutants_timeout_and_unviable_summaries() -> Result<(), String> {
    let records = parse_mutation_outcomes_json(
        r#"{
  "outcomes": [
    {
      "scenario": {"Mutant": {
        "name": "src/a.rs:1:1: replace timeout_mutant with ()",
        "file": "src/a.rs",
        "span": {"start": {"line": 1, "column": 1}, "end": {"line": 1, "column": 2}},
        "replacement": "()",
        "genre": "FnValue"
      }},
      "summary": "Timeout"
    },
    {
      "scenario": {"Mutant": {
        "name": "src/a.rs:2:1: replace unviable_mutant with ()",
        "file": "src/a.rs",
        "span": {"start": {"line": 2, "column": 1}, "end": {"line": 2, "column": 2}},
        "replacement": "()",
        "genre": "FnValue"
      }},
      "summary": "Unviable"
    }
  ]
}"#,
    )?;

    assert_eq!(records.len(), 2, "{records:?}");
    let timeout = records
        .iter()
        .find(|record| record.line == Some(1))
        .ok_or_else(|| "timeout mutant should be imported".to_string())?;
    assert_eq!(timeout.runtime_outcome, "timeout");
    let unviable = records
        .iter()
        .find(|record| record.line == Some(2))
        .ok_or_else(|| "unviable mutant should be imported".to_string())?;
    assert_eq!(unviable.runtime_outcome, "unviable");
    Ok(())
}

#[test]
fn cargo_mutants_genre_wins_over_replacement_including_empty_delete() -> Result<(), String> {
    let records = parse_mutation_outcomes_json(
        r#"[
  {
    "name": "src/lib.rs:101:9: replace next -> Option<Self::Item> with None",
    "file": "src/lib.rs",
    "span": {"start": {"line": 101, "column": 9}, "end": {"line": 108, "column": 10}},
    "replacement": "None",
    "genre": "FnValue",
    "summary": "MissedMutant"
  },
  {
    "name": "src/lib.rs:78:79: delete ! in f",
    "file": "src/lib.rs",
    "span": {"start": {"line": 78, "column": 79}, "end": {"line": 78, "column": 80}},
    "replacement": "",
    "genre": "UnaryOperator",
    "summary": "MissedMutant"
  }
]"#,
    )?;

    assert_eq!(records.len(), 2, "{records:?}");
    let replace_with_none = records
        .iter()
        .find(|record| record.line == Some(101))
        .ok_or_else(|| "replace-with-None mutant should be imported".to_string())?;
    assert_eq!(replace_with_none.mutation_operator, "FnValue");
    assert_ne!(
        replace_with_none.mutation_operator, "None",
        "replacement must not be the operator when genre is present"
    );
    let delete = records
        .iter()
        .find(|record| record.line == Some(78))
        .ok_or_else(|| "delete mutant should be imported".to_string())?;
    assert_eq!(delete.mutation_operator, "UnaryOperator");
    assert_ne!(
        delete.mutation_operator, "unknown",
        "empty replacement must not swallow genre"
    );
    Ok(())
}

#[test]
fn explicit_operator_still_wins_over_genre_and_replacement() -> Result<(), String> {
    let records = parse_mutation_outcomes_json(
        r#"[
  {
    "id": "explicit-operator",
    "file": "src/lib.rs",
    "line": 3,
    "operator": "replace >= with >",
    "genre": "BinaryOperator",
    "replacement": ">",
    "outcome": "missed"
  },
  {
    "id": "mutator-only",
    "file": "src/lib.rs",
    "line": 4,
    "mutator": "replace literal",
    "genre": "FnValue",
    "replacement": "None",
    "outcome": "caught"
  },
  {
    "id": "replacement-only",
    "file": "src/lib.rs",
    "line": 5,
    "replacement": "()",
    "outcome": "timeout"
  }
]"#,
    )?;

    assert_eq!(records.len(), 3, "{records:?}");
    let operator = records
        .iter()
        .find(|record| record.mutant_id.as_deref() == Some("explicit-operator"))
        .ok_or_else(|| "explicit operator record should be imported".to_string())?;
    assert_eq!(operator.mutation_operator, "replace >= with >");
    let mutator = records
        .iter()
        .find(|record| record.mutant_id.as_deref() == Some("mutator-only"))
        .ok_or_else(|| "mutator record should be imported".to_string())?;
    assert_eq!(mutator.mutation_operator, "replace literal");
    let replacement_only = records
        .iter()
        .find(|record| record.mutant_id.as_deref() == Some("replacement-only"))
        .ok_or_else(|| "replacement-only record should be imported".to_string())?;
    assert_eq!(replacement_only.mutation_operator, "()");
    Ok(())
}

#[test]
fn nested_operator_wins_over_envelope_genre() -> Result<(), String> {
    let records = parse_mutation_outcomes_json(
        r#"{
  "genre": "FnValue",
  "mutant": {
    "id": "m1",
    "file": "src/lib.rs",
    "line": 3,
    "operator": "replace >= with >"
  },
  "outcome": "missed"
}"#,
    )?;

    assert_eq!(records.len(), 1, "{records:?}");
    assert_eq!(records[0].mutant_id.as_deref(), Some("m1"));
    assert_eq!(records[0].mutation_operator, "replace >= with >");
    assert_ne!(
        records[0].mutation_operator, "FnValue",
        "envelope genre must not outrank a nested operator"
    );
    Ok(())
}
