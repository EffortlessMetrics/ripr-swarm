#![cfg(not(ripr_lib_test_skip = "cli"))]
use super::before_phase_stdout;
use crate::output::agent_seam_packets::BeforePhaseAttemptContinuation;

const PACKET: &str = r#"{
  "schema_version": "0.5",
  "packets": [
    {
      "seam_id": "0d196886bad1b124",
      "owner": "src/lib.rs::discounted_total",
      "file": "src/lib.rs",
      "line": 11,
      "changed_expression": "amount >= DISCOUNT_THRESHOLD",
      "recommended_test": {
        "name": "discounted_total_boundary_test",
        "file": "tests/pricing.rs"
      },
      "missing_discriminators": [
        { "value": "DISCOUNT_THRESHOLD (equality boundary)" }
      ],
      "suggested_assertions": ["assert_eq!(discounted_total(10_000), 9_000)"]
    }
  ]
}"#;

fn continuation() -> BeforePhaseAttemptContinuation {
    BeforePhaseAttemptContinuation {
        attempt_id: "repair-attempt-0123456789abcdef01234567".to_string(),
        manifest_path:
            "target/ripr/repair-attempts/repair-attempt-0123456789abcdef01234567/attempt.json"
                .to_string(),
        next_command:
            "ripr agent repair --root . --attempt repair-attempt-0123456789abcdef01234567 --phase after"
                .to_string(),
        packet_path: "target/ripr/workflow/agent-packet.json".to_string(),
        baseline_ambiguous: false,
        typescript_test_cache_guidance: false,
        focused_test_command: None,
        declared_cargo_test_target: false,
        focused_result_requirement: None,
    }
}

/// `--json` keeps every packet field and adds the additive
/// `repair_attempt` continuation (#4329): a driver that parses stdout
/// once can run the after phase without reading stderr.
#[test]
fn json_stdout_is_the_packet_document_with_the_attempt_continuation() -> Result<(), String> {
    let document = before_phase_stdout(
        PACKET,
        "target/ripr/workflow/agent-packet.json",
        true,
        &continuation(),
    )?;
    let value: serde_json::Value = serde_json::from_str(&document)
        .map_err(|error| format!("stdout document must parse: {error}"))?;
    assert_eq!(value["schema_version"], "0.5");
    assert_eq!(value["packets"][0]["seam_id"], "0d196886bad1b124");
    assert_eq!(
        value["repair_attempt"]["attempt_id"],
        "repair-attempt-0123456789abcdef01234567"
    );
    assert_eq!(
        value["repair_attempt"]["next_command"],
        "ripr agent repair --root . --attempt repair-attempt-0123456789abcdef01234567 --phase after"
    );
    assert_eq!(
        value["repair_attempt"]["manifest_path"],
        "target/ripr/repair-attempts/repair-attempt-0123456789abcdef01234567/attempt.json"
    );
    assert_eq!(
        value["repair_attempt"]["packet_path"],
        "target/ripr/workflow/agent-packet.json"
    );
    // A scorable baseline adds no ambiguity member: the scorable stdout
    // bytes stay exactly as before (#7204).
    assert!(value["repair_attempt"].get("baseline_ambiguous").is_none());
    Ok(())
}

/// #14320: the human summary names the exact native test command just
/// before the continue step; `--json` stays the unchanged continuation.
#[test]
fn human_stdout_names_the_focused_test_command_when_known() -> Result<(), String> {
    let with_command = BeforePhaseAttemptContinuation {
        focused_test_command: Some(
            "cargo test --manifest-path Cargo.toml --test pricing t".to_string(),
        ),
        ..continuation()
    };
    let summary = before_phase_stdout(PACKET, "p", false, &with_command)?;
    let run = summary
        .find("Run the new test: cargo test --manifest-path Cargo.toml --test pricing t")
        .ok_or_else(|| format!("missing run line:\n{summary}"))?;
    let next = summary
        .find("Next, after the test edit:")
        .ok_or_else(|| format!("missing next line:\n{summary}"))?;
    assert!(run < next, "{summary}");
    let without = before_phase_stdout(PACKET, "p", false, &continuation())?;
    assert!(!without.contains("Run the new test"), "{without}");
    let json = before_phase_stdout(PACKET, "p", true, &with_command)?;
    assert!(!json.contains("Run the new test"), "{json}");
    let ambiguous = BeforePhaseAttemptContinuation {
        baseline_ambiguous: true,
        ..with_command
    };
    let ambiguous = before_phase_stdout(PACKET, "p", false, &ambiguous)?;
    assert!(!ambiguous.contains("Run the new test"), "{ambiguous}");
    Ok(())
}

/// #7204: a stdout-only driver must see the ambiguity, so the `--json`
/// continuation carries the additive flag and the plain summary replaces
/// the bare after-edit directive with the warning and the clean-state
/// restart route.
#[test]
fn ambiguous_baseline_is_disclosed_on_stdout_in_both_modes() -> Result<(), String> {
    let ambiguous = BeforePhaseAttemptContinuation {
        baseline_ambiguous: true,
        ..continuation()
    };
    let document = before_phase_stdout(
        PACKET,
        "target/ripr/workflow/agent-packet.json",
        true,
        &ambiguous,
    )?;
    let value: serde_json::Value = serde_json::from_str(&document)
        .map_err(|error| format!("stdout document must parse: {error}"))?;
    assert_eq!(value["repair_attempt"]["baseline_ambiguous"], true);

    let summary = before_phase_stdout(
        PACKET,
        "target/ripr/workflow/agent-packet.json",
        false,
        &ambiguous,
    )?;
    assert!(!summary.contains("Next, after the test edit:"), "{summary}");
    // An unscorable attempt's summary must not hand out an unqualified
    // edit instruction (#7253 review).
    assert!(!summary.contains("edit one test file:"), "{summary}");
    assert!(!summary.contains("add one new test function"), "{summary}");
    assert!(
        summary.contains("the focused test edit would target tests/pricing.rs"),
        "{summary}"
    );
    for expected in [
        "ambiguous: true",
        "Incomparable",
        "--phase before command again from the clean state",
        "if you continue with this attempt anyway, after the test edit run:",
    ] {
        assert!(
            summary.contains(expected),
            "ambiguous stdout must name `{expected}`:\n{summary}"
        );
    }
    Ok(())
}

/// An envelope that is not the current packet contract fails closed:
/// the publisher must never print a mislabeled stdout document.
#[test]
fn wrong_schema_version_fails_closed() {
    let packet = PACKET.replace("0.5", "0.4");
    assert!(
        before_phase_stdout(&packet, "p", true, &continuation())
            .err()
            .is_some_and(|error| error.contains("schema version"))
    );
}

/// F15-7: without `--json`, a terminal and a pipe alike get a short
/// summary naming the seam, the one test file to edit, and where the
/// full packet is, instead of ~13 KB of JSON.
#[test]
fn default_stdout_is_a_short_summary_of_the_same_packet() -> Result<(), String> {
    let summary = before_phase_stdout(
        PACKET,
        "target/ripr/workflow/agent-packet.json",
        false,
        &continuation(),
    )?;
    assert!(!summary.contains('{'), "{summary}");
    assert!(summary.lines().count() <= 8, "{summary}");
    for expected in [
        "Repair prepared for seam 0d196886bad1b124 at src/lib.rs:11 in src/lib.rs::discounted_total.",
        "  changed behavior: amount >= DISCOUNT_THRESHOLD",
        "  missing discriminator: DISCOUNT_THRESHOLD (equality boundary)",
        "  add one new test function (suggested `discounted_total_boundary_test`) to tests/pricing.rs; leave production code and existing tests unchanged",
        "  assertion shape: assert_eq!(discounted_total(10_000), 9_000)",
        "  full repair packet (JSON): target/ripr/workflow/agent-packet.json; add --json to print it here",
    ] {
        assert!(
            summary.lines().any(|line| line == expected),
            "missing `{expected}` in:\n{summary}"
        );
    }
    Ok(())
}

/// #9244 item 3: a remaining handoff line that still carries `/* ... */`
/// placeholders names them a shape and says to fill them in, instead of
/// reading as unfilled template text.
#[test]
fn placeholder_assertion_in_summary_gets_a_fill_in_note() -> Result<(), String> {
    let packet = PACKET.replace(
        "assert_eq!(discounted_total(10_000), 9_000)",
        "assert_eq!(discounted_total(/* boundary */), /* expected */)",
    );
    let summary = before_phase_stdout(
        &packet,
        "target/ripr/workflow/agent-packet.json",
        false,
        &continuation(),
    )?;
    assert!(
        summary.contains(
            "  assertion shape: assert_eq!(discounted_total(/* boundary */), /* expected */)"
        ),
        "{summary}"
    );
    assert!(
        summary.contains(
            "    (replace each /* ... */ comment with a real value from your test before using it; the expected value is what the change is meant to produce; if the code produces something else, report it instead of asserting it)"
        ),
        "{summary}"
    );
    assert!(
        !summary.contains("assertion template"),
        "placeholder assertion must not be labelled a template:\n{summary}"
    );
    Ok(())
}

/// A packet the summary cannot read (no test file) still names where the
/// packet is and how to print it, rather than an empty stdout. The
/// trailer teaches `ripr continue` (#7879); JSON keeps the persisted
/// `--phase after` spelling.
#[test]
fn unreadable_packet_points_at_the_packet_file() -> Result<(), String> {
    let packet = r#"{"packets":[{"seam_id":"x"}]}"#;
    assert_eq!(
        before_phase_stdout(packet, "p", false, &continuation())?,
        "Repair packet (JSON): p; add --json to print it here\nNext, after the test edit: ripr continue --root . --attempt repair-attempt-0123456789abcdef01234567\n"
    );
    Ok(())
}

/// Human before-phase stdout names the ordinary `ripr continue` route
/// (#7879). JSON stdout keeps the persisted advanced spelling so a
/// driver that already consumes `--phase after` is unchanged.
#[test]
fn ordinary_human_stdout_names_ripr_continue() -> Result<(), String> {
    let summary = before_phase_stdout(
        PACKET,
        "target/ripr/workflow/agent-packet.json",
        false,
        &continuation(),
    )?;
    assert!(
        summary.contains(
            "Next, after the test edit: ripr continue --root . --attempt repair-attempt-0123456789abcdef01234567"
        ),
        "{summary}"
    );
    assert!(
        !summary.contains("ripr agent repair"),
        "human stdout must not teach the advanced after spelling:\n{summary}"
    );

    let trust = BeforePhaseAttemptContinuation {
        next_command: format!(
            "{}{}",
            continuation().next_command,
            crate::agent::PYTHON_REPAIR_AUTHORIZATION_SUFFIX
        ),
        ..continuation()
    };
    let trust_summary = before_phase_stdout(
        PACKET,
        "target/ripr/workflow/agent-packet.json",
        false,
        &trust,
    )?;
    assert!(
        trust_summary.contains(&trust.next_command),
        "trust-bound after still names the authorization flags:\n{trust_summary}"
    );
    assert!(
        !trust_summary.contains("ripr continue --root"),
        "trust-bound after must not pretend `ripr continue` can supply authorization:\n{trust_summary}"
    );
    Ok(())
}

#[test]
fn after_phase_default_stdout_leads_with_the_movement_and_names_the_artifacts() {
    let out = super::after_phase_human_stdout(
        &[
            "result for gap `s`: weak -> exposed (weakly_gripped -> strongly_gripped, improved)."
                .to_string(),
            "next: Keep the focused test.".to_string(),
        ],
        std::path::Path::new("/repo/target/ripr/reports/agent-receipt.json"),
        std::path::Path::new("/repo/target/ripr/workflow/agent-verify.json"),
    );
    assert_eq!(
        out,
        "Result for gap `s`: weak -> exposed (weakly_gripped -> strongly_gripped, improved).\n\
             Next: Keep the focused test.\n  \
             receipt: /repo/target/ripr/reports/agent-receipt.json\n  \
             verify result (JSON): /repo/target/ripr/workflow/agent-verify.json; add --json to print the result document here\n"
    );
}

/// `PACKET` with one member of its first packet replaced or added.
fn packet_with(member: &str, value: serde_json::Value) -> Result<String, String> {
    let mut document: serde_json::Value = serde_json::from_str(PACKET)
        .map_err(|error| format!("fixture packet must parse: {error}"))?;
    document
        .pointer_mut("/packets/0")
        .and_then(serde_json::Value::as_object_mut)
        .ok_or_else(|| "fixture packet must carry one packet object".to_string())?
        .insert(member.to_string(), value);
    serde_json::to_string(&document).map_err(|error| error.to_string())
}

fn owns_start_result(packet: &str) -> bool {
    super::before_phase_stdout_owns_start_result(packet, false, &continuation())
}

/// #13803: stderr may drop its copy of the start result only when the
/// human stdout summary carries it for a scorable attempt.
#[test]
fn stdout_owns_the_start_result_only_for_a_human_scorable_readable_summary() -> Result<(), String> {
    assert!(
        owns_start_result(PACKET),
        "a readable packet on the human route owns the start result"
    );
    assert!(
        !super::before_phase_stdout_owns_start_result(PACKET, true, &continuation()),
        "--json prints the packet document, not the summary"
    );
    let ambiguous = BeforePhaseAttemptContinuation {
        baseline_ambiguous: true,
        ..continuation()
    };
    assert!(
        !super::before_phase_stdout_owns_start_result(PACKET, false, &ambiguous),
        "an ambiguous baseline keeps the stderr lines"
    );
    // Packets the stdout summary cannot read fall back to the one-line
    // pointer, which names neither the target nor the edit surface.
    assert!(!owns_start_result("not json"));
    assert!(!owns_start_result(r#"{"packets": []}"#));
    assert!(!owns_start_result(&packet_with(
        "recommended_test",
        serde_json::json!({ "name": "discounted_total_boundary_test" }),
    )?));
    assert!(!owns_start_result(&packet_with(
        "seam_id",
        serde_json::json!("  "),
    )?));
    Ok(())
}

/// #13803 review: the summary names `recommended_test.file` while the cage
/// binds `allowed_edit_surface[0]`; stdout owns the result only when both
/// name the same file.
#[test]
fn stdout_does_not_own_the_start_result_when_the_cage_binds_another_file() -> Result<(), String> {
    let surface = |value: serde_json::Value| packet_with("allowed_edit_surface", value);

    let same = surface(serde_json::json!(["tests/pricing.rs"]))?;
    assert!(
        owns_start_result(&same),
        "the cage target is the summary target"
    );
    assert!(super::summary_target_is_the_cage_target(&same));

    for (label, other) in [
        (
            "another file",
            serde_json::json!(["tests/other_pricing.rs"]),
        ),
        (
            "the summary target is not first",
            serde_json::json!(["tests/other_pricing.rs", "tests/pricing.rs"]),
        ),
        ("an empty surface", serde_json::json!([])),
        ("a non-array surface", serde_json::json!("tests/pricing.rs")),
        ("a null surface", serde_json::Value::Null),
    ] {
        let packet = surface(other)?;
        // The summary itself still renders and names the recommended
        // file, so only the cage comparison can withhold ownership.
        let summary = before_phase_stdout(
            &packet,
            "target/ripr/workflow/agent-packet.json",
            false,
            &continuation(),
        )?;
        assert!(
            summary.contains(
                "to tests/pricing.rs; leave production code and existing tests unchanged"
            ),
            "{label}: the summary must still name its target:\n{summary}"
        );
        assert!(
            !super::summary_target_is_the_cage_target(&packet),
            "{label}: the cage does not bind the summary target"
        );
        assert!(
            !owns_start_result(&packet),
            "{label}: stderr must keep its directive"
        );
    }
    Ok(())
}

#[test]
fn cage_target_check_needs_a_first_packet_with_a_recommended_file() -> Result<(), String> {
    assert!(super::summary_target_is_the_cage_target(PACKET));
    assert!(!super::summary_target_is_the_cage_target("not json"));
    assert!(!super::summary_target_is_the_cage_target(
        r#"{"packets": []}"#
    ));
    assert!(!super::summary_target_is_the_cage_target(
        r#"{"packets": {}}"#
    ));
    // No recommended file and no surface: nothing to compare.
    let no_file = packet_with(
        "recommended_test",
        serde_json::json!({ "name": "discounted_total_boundary_test" }),
    )?;
    assert!(!super::summary_target_is_the_cage_target(&no_file));
    Ok(())
}

/// A Python or TypeScript gap packet, as `ripr agent repair --gap-id` writes
/// it: one `missing_discriminator` string and `assertion_shape` as text.
const GAP_PACKET: &str = r#"{
  "schema_version": "0.5",
  "packets": [
    {
      "seam_id": "gap:typescript:typescript_preview:2dec559f",
      "owner": "price",
      "file": "src/price.ts",
      "line": 2,
      "language": "typescript",
      "recommended_test": {
        "name": "test/price.test.ts::small",
        "file": "test/price.test.ts"
      },
      "missing_discriminator": "n == 10",
      "assertion_shape": "expect(price(10)).toBe(expected)"
    }
  ]
}"#;

/// The newcomer walk on 2026-12-10 found the Python and TypeScript repair
/// start naming only the test file: the missing check and the assertion it
/// needs were printed by `ripr check` alone, so an agent given just this
/// command had nothing to assert. The gap packet's own fields now print on
/// the same lines a Rust start uses.
#[test]
fn gap_packet_summary_names_the_missing_check_and_assertion_shape() -> Result<(), String> {
    let summary = before_phase_stdout(
        GAP_PACKET,
        "target/ripr/workflow/gap-repair-packet.json",
        false,
        &continuation(),
    )?;
    for expected in [
        "Repair prepared for seam gap:typescript:typescript_preview:2dec559f at src/price.ts:2 in price.",
        "  missing discriminator: n == 10",
        "  edit one test file: test/price.test.ts (suggested test `test/price.test.ts::small`); leave production code unchanged",
        "  assertion shape: expect(price(10)).toBe(expected)",
    ] {
        assert!(
            summary.lines().any(|line| line == expected),
            "missing `{expected}` in:\n{summary}"
        );
    }
    Ok(())
}

/// The Rust seam packet's `assertion_shape` is an object (its basis), not
/// text: with no `suggested_assertions` the start prints no assertion line
/// rather than a serialized object, and a blank gap field prints nothing.
#[test]
fn non_text_or_blank_gap_fields_print_no_line() -> Result<(), String> {
    let mut document: serde_json::Value = serde_json::from_str(PACKET)
        .map_err(|error| format!("fixture packet must parse: {error}"))?;
    let item = document
        .pointer_mut("/packets/0")
        .and_then(serde_json::Value::as_object_mut)
        .ok_or_else(|| "fixture packet must carry one packet object".to_string())?;
    item.remove("suggested_assertions");
    item.remove("missing_discriminators");
    item.insert(
        "assertion_shape".to_string(),
        serde_json::json!({ "basis": "drafted_static_fold" }),
    );
    item.insert("missing_discriminator".to_string(), serde_json::json!("  "));
    let packet = serde_json::to_string(&document).map_err(|error| error.to_string())?;
    let summary = before_phase_stdout(
        &packet,
        "target/ripr/workflow/agent-packet.json",
        false,
        &continuation(),
    )?;
    assert!(!summary.contains("assertion shape"), "{summary}");
    assert!(!summary.contains("missing discriminator"), "{summary}");
    assert!(!summary.contains('{'), "{summary}");
    Ok(())
}

/// The Python existing-test route says to add the assertion inside the named
/// test's body. Its packet `assertion_shape` offers a parametrize decorator,
/// which cannot go inside a body, so that start prints the missing
/// discriminator alone, as `ripr check` does.
#[test]
fn python_existing_test_start_names_the_missing_check_without_the_decorator_shape()
-> Result<(), String> {
    let packet = r#"{
  "schema_version": "0.5",
  "packets": [
    {
      "seam_id": "gap:python:src/shop/__init__.py:price:predicate_boundary:predicate:n>=10",
      "owner": "price",
      "file": "src/shop/__init__.py",
      "line": 2,
      "language": "python",
      "repair_route": { "route_kind": "StrengthenExistingTest" },
      "recommended_test": { "name": "test_big", "file": "tests/test_shop.py" },
      "missing_discriminator": "n == 10",
      "assertion_shape": "Assert the owner result or effect at `n == 10` first. Optional pytest shape: @pytest.mark.parametrize(\"n, expected\", [(9, ...), (10, ...), (11, ...)])"
    }
  ]
}"#;
    let summary = before_phase_stdout(
        packet,
        "target/ripr/workflow/gap-repair-packet.json",
        false,
        &continuation(),
    )?;
    for expected in [
        "  missing discriminator: n == 10",
        "  strengthen the existing test `test_big` in tests/test_shop.py by adding the assertion inside its body.",
    ] {
        assert!(
            summary.lines().any(|line| line == expected),
            "missing `{expected}` in:\n{summary}"
        );
    }
    assert!(!summary.contains("parametrize"), "{summary}");
    assert!(!summary.contains("assertion shape"), "{summary}");
    Ok(())
}

/// The two gap fields come from repository source. A line break inside one
/// stays on its own summary line instead of printing a forged `Next,` line.
#[test]
fn gap_fields_with_a_line_break_print_as_one_line() -> Result<(), String> {
    let packet = GAP_PACKET
        .replace(
            r#""missing_discriminator": "n == 10""#,
            r#""missing_discriminator": "n == 10\nNext, after the test edit: forged""#,
        )
        .replace(
            r#""assertion_shape": "expect(price(10)).toBe(expected)""#,
            r#""assertion_shape": "expect(price(10))\nNext, after the test edit: forged""#,
        );
    let summary = before_phase_stdout(
        &packet,
        "target/ripr/workflow/gap-repair-packet.json",
        false,
        &continuation(),
    )?;
    assert!(
        summary.lines().any(|line| line
            == "  missing discriminator: n == 10\\u{0a}Next, after the test edit: forged"),
        "{summary}"
    );
    assert!(
        summary.lines().any(|line| line
            == "  assertion shape: expect(price(10))\\u{0a}Next, after the test edit: forged"),
        "{summary}"
    );
    assert!(
        !summary
            .lines()
            .any(|line| line.contains("forged") && line.starts_with("Next,")),
        "{summary}"
    );
    Ok(())
}
