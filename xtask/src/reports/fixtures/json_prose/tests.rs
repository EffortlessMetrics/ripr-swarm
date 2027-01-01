use super::super::wording_migrations::{
    GUARD_CATCH_NEW, GUARD_CATCH_OLD, GUARD_ENTERS_NEW, GUARD_ENTERS_OLD, GUARD_EXIT_NEW,
    GUARD_EXIT_OLD, GUARD_THROW_NEW, GUARD_THROW_OLD, RUNNER_LIMIT_NEW, RUNNER_LIMIT_OLD,
};
use super::{JSON_PROSE, JsonProseMigration, matches, matches_with};

fn document(guard: &str, limit: &str) -> String {
    format!(
        r#"{{
  "schema_version": "0.1",
  "summary": {{"findings": 1, "weakly_exposed": 1}},
  "findings": [
    {{
      "id": "probe:a.ts:typescript_preview:53cdf43e",
      "classification": "weakly_exposed",
      "ripr": {{
        "discriminate": {{"state":"weak","confidence":"low","summary":"withdrawn: {guard}"}}
      }},
      "missing": ["The change sits inside `x > 1`: seen \"(1)\". {guard}"],
      "evidence_path": ["reach yes", "discrimination weak: {guard}"],
      "recommended_next_step": "Add a test",
      "typescript_preview_card": {{
        "gap_state": "advisory",
        "limits": ["Syntax-first only.", "{limit}"]
      }}
    }}
  ]
}}
"#
    )
}

#[test]
fn an_old_golden_matches_the_reworded_output() {
    for (old, new) in [
        (GUARD_ENTERS_OLD, GUARD_ENTERS_NEW),
        (GUARD_EXIT_OLD, GUARD_EXIT_NEW),
        (GUARD_CATCH_OLD, GUARD_CATCH_NEW),
        (GUARD_THROW_OLD, GUARD_THROW_NEW),
    ] {
        let golden = document(old, RUNNER_LIMIT_OLD);
        let output = document(new, RUNNER_LIMIT_NEW);
        assert!(matches(&golden, &output), "{old}");
        // The old text coming back is drift, in either part.
        assert!(!matches(&output, &golden), "{old}");
        assert!(!matches(&document(new, RUNNER_LIMIT_OLD), &golden));
    }
}

/// Each case changes one thing beside the listed rewording, so the golden
/// matches without it and must fail with it.
#[test]
fn everything_else_in_the_document_still_fails() {
    let golden = document(GUARD_ENTERS_OLD, RUNNER_LIMIT_OLD);
    let output = document(GUARD_ENTERS_NEW, RUNNER_LIMIT_NEW);
    assert!(matches(&golden, &output));
    for (what, from, to) in [
        (
            "verdict",
            r#""classification": "weakly_exposed""#,
            r#""classification": "exposed""#,
        ),
        ("stage state", r#""state":"weak""#, r#""state":"yes""#),
        (
            "confidence",
            r#""confidence":"low""#,
            r#""confidence":"high""#,
        ),
        ("gap state", r#""advisory""#, r#""actionable""#),
        ("finding id", "53cdf43e\"", "53cdf43f\""),
        ("count", r#""findings": 1"#, r#""findings": 2"#),
        (
            "missing field",
            "      \"recommended_next_step\": \"Add a test\",\n",
            "",
        ),
        (
            "added field",
            r#""gap_state": "advisory","#,
            r#""gap_state": "advisory", "canonical_gap_id": "gap:x","#,
        ),
        ("renamed field", r#""missing": ["#, r#""absent": ["#),
        ("unlisted text", r#""Add a test""#, r#""Add a better test""#),
        ("unlisted limit", "Syntax-first only.", "Syntax only."),
        (
            "extra list entry",
            r#""reach yes","#,
            r#""reach yes", "reach yes","#,
        ),
        ("text around the sentence", "`x > 1`", "`x > 2`"),
        ("formatting", "  \"findings\": [\n", "  \"findings\":  [\n"),
    ] {
        let changed = output.replacen(from, to, 1);
        assert_ne!(changed, output, "{what}: the case changes nothing");
        assert!(!matches(&golden, &changed), "{what}");
    }
}

#[test]
fn a_listed_text_in_another_field_is_drift() {
    let golden = document(GUARD_ENTERS_OLD, RUNNER_LIMIT_OLD);
    for (from, old, new) in [
        ("Add a test\"", GUARD_ENTERS_OLD, GUARD_ENTERS_NEW),
        ("Add a test\"", RUNNER_LIMIT_OLD, RUNNER_LIMIT_NEW),
    ] {
        let expected = golden.replacen(from, &format!("{old}\""), 1);
        let actual =
            document(GUARD_ENTERS_NEW, RUNNER_LIMIT_NEW).replacen(from, &format!("{new}\""), 1);
        assert_ne!(expected, golden);
        assert!(!matches(&expected, &actual));
    }
    // The guard sentence is not a limit, and a limit must be the whole value.
    let as_limit = document("x", GUARD_ENTERS_OLD);
    assert!(!matches(&as_limit, &document("x", GUARD_ENTERS_NEW)));
    let longer = |limit: &str| document("x", &format!("{limit} And more."));
    assert!(!matches(
        &longer(RUNNER_LIMIT_OLD),
        &longer(RUNNER_LIMIT_NEW)
    ));
}

#[test]
fn a_key_with_a_listed_text_or_a_broken_document_never_matches() {
    let old = r#"{"findings":[{"missing":{"OLD TEXT":"x"}}]}"#;
    let rules = &[JsonProseMigration {
        issue: 1,
        fields: &["findings[].missing[]", "findings[].missing"],
        old: "OLD TEXT",
        new: "NEW TEXT",
        whole: true,
    }];
    assert!(!matches_with(rules, old, &old.replace("OLD", "NEW")));
    let list = r#"{"findings":[{"missing":["OLD TEXT"]}]}"#;
    assert!(matches_with(rules, list, &list.replace("OLD", "NEW")));
    let cut = &list[..list.len() - 1];
    assert!(!matches_with(rules, cut, &cut.replace("OLD", "NEW")));
    let unnamed = &[JsonProseMigration {
        issue: 0,
        fields: &["findings[].missing[]"],
        old: "OLD TEXT",
        new: "NEW TEXT",
        whole: true,
    }];
    assert!(!matches_with(unnamed, list, &list.replace("OLD", "NEW")));
}

/// #20835: an old complete-packet note is accepted in the two next-step
/// fields only, and only when the rest of the sentence is unchanged.
#[test]
fn the_packet_start_note_migrates_in_the_next_step_fields_only() {
    use super::super::wording_migrations::{PACKET_START_NEW, PACKET_START_OLD};
    let finding = |field: &str, note: &str| {
        format!(
            r#"{{"findings":[{{"id":"a","{field}":"Add a check; the repair packet is complete (advisory: `ripr context --at <finding-id>` {note}."}}]}}"#
        )
    };
    for field in ["recommended_next_step", "suggested_next_action"] {
        let old = finding(field, PACKET_START_OLD);
        assert!(matches(&old, &finding(field, PACKET_START_NEW)));
        // Output that keeps the old note (a Perl finding) matches as written.
        assert!(matches(&old, &old));
        // A reworded head beside the listed note is still drift.
        let other_head = finding(field, PACKET_START_NEW).replace("Add a check", "Add a test");
        assert!(!matches(&old, &other_head));
    }
    let elsewhere = finding("summary", PACKET_START_OLD);
    assert!(!matches(&elsewhere, &finding("summary", PACKET_START_NEW)));
}

/// The list names prose fields only, and no entry could rewrite a token.
#[test]
fn the_active_list_is_narrow() {
    const ALLOWED: [&str; 6] = [
        "findings[].recommended_next_step",
        "findings[].suggested_next_action",
        "findings[].typescript_preview_card.limits[]",
        "findings[].missing[]",
        "findings[].evidence_path[]",
        "findings[].ripr.discriminate.summary",
    ];
    for rule in JSON_PROSE {
        assert_ne!(rule.issue, 0);
        assert!(rule.old.len() >= 24 && rule.old.contains(' '));
        assert!(!rule.new.contains(rule.old) && rule.old != rule.new);
        assert!(!rule.old.contains(['"', '\\']) && !rule.new.contains(['"', '\\']));
        assert!(rule.fields.iter().all(|field| ALLOWED.contains(field)));
    }
}
