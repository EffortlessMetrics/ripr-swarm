#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "output"))]
use super::*;
use crate::output::test_support::{read_file, repo_root};

#[test]
fn assistant_loop_health_matches_fixture_corpus() -> Result<(), String> {
    let repo_root = repo_root()?;
    let corpus_path =
        repo_root.join("fixtures/boundary_gap/expected/assistant-loop-health/corpus.json");
    let corpus: Value = serde_json::from_str(&read_file(&corpus_path)?)
        .map_err(|err| format!("parse corpus failed: {err}"))?;
    let cases = corpus
        .get("cases")
        .and_then(Value::as_array)
        .ok_or_else(|| "corpus cases missing".to_string())?;

    for case in cases {
        let case_id = match string_path(case, &["id"]) {
            Some(case_id) => case_id,
            None => "unknown".to_string(),
        };
        let proofs = case
            .get("proofs")
            .and_then(Value::as_array)
            .ok_or_else(|| format!("{case_id} proofs missing"))?
            .iter()
            .map(|proof| {
                let path = proof
                    .as_str()
                    .ok_or_else(|| format!("{case_id} proof path is not a string"))?;
                let proof_path = repo_root.join(path);
                Ok(AssistantLoopHealthProofInput {
                    source_artifact: path.to_string(),
                    proof_json: Ok(read_file(&proof_path)?),
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        let report = build_assistant_loop_health_report(AssistantLoopHealthInput {
            root: ".".to_string(),
            generated_at: "2026-05-09T12:00:00Z".to_string(),
            proofs,
        });

        let expected_json_path = repo_root.join(
            string_path(case, &["expected_report"])
                .ok_or_else(|| format!("{case_id} expected_report missing"))?,
        );
        let expected_md_path = repo_root.join(
            string_path(case, &["expected_markdown"])
                .ok_or_else(|| format!("{case_id} expected_markdown missing"))?,
        );

        assert_eq!(
            render_assistant_loop_health_json(&report)?,
            read_file(&expected_json_path)?.trim_end(),
            "{case_id} JSON fixture drifted"
        );
        assert_eq!(
            render_assistant_loop_health_markdown(&report),
            read_file(&expected_md_path)?,
            "{case_id} Markdown fixture drifted"
        );
    }
    Ok(())
}

#[test]
fn assistant_loop_health_reports_unreadable_proof_as_incomplete() -> Result<(), String> {
    let report = build_assistant_loop_health_report(AssistantLoopHealthInput {
        root: ".".to_string(),
        generated_at: "2026-05-09T12:00:00Z".to_string(),
        proofs: vec![AssistantLoopHealthProofInput {
            source_artifact: "missing.json".to_string(),
            proof_json: Err("not found".to_string()),
        }],
    });

    let rendered = render_assistant_loop_health_json(&report)?;
    assert!(rendered.contains("\"status\": \"incomplete\""));
    assert!(rendered.contains("\"proof_state\": \"missing_required_input\""));
    assert!(rendered.contains("Proof input is unreadable"));
    Ok(())
}

#[test]
fn assistant_loop_health_classifies_malformed_and_unsupported_proofs() -> Result<(), String> {
    let unsupported_schema = serde_json::json!({
        "schema_version": "99.0",
        "kind": PROOF_KIND
    })
    .to_string();
    let unsupported_kind = serde_json::json!({
        "schema_version": SCHEMA_VERSION,
        "kind": "other_report"
    })
    .to_string();
    let report = build_assistant_loop_health_report(AssistantLoopHealthInput {
        root: ".".to_string(),
        generated_at: "2026-05-09T12:00:00Z".to_string(),
        proofs: vec![
            AssistantLoopHealthProofInput {
                source_artifact: "malformed-proof.json".to_string(),
                proof_json: Ok("{".to_string()),
            },
            AssistantLoopHealthProofInput {
                source_artifact: "unsupported-schema.json".to_string(),
                proof_json: Ok(unsupported_schema),
            },
            AssistantLoopHealthProofInput {
                source_artifact: "unsupported-kind.json".to_string(),
                proof_json: Ok(unsupported_kind),
            },
        ],
    });

    let rendered = render_assistant_loop_health_json(&report)?;
    assert!(rendered.contains("\"status\": \"incomplete\""));
    assert!(rendered.contains("\"missing_required_input\": 3"));
    assert!(rendered.contains("Proof input is malformed"));
    assert!(rendered.contains("unsupported schema version"));
    assert!(rendered.contains("unsupported kind"));
    Ok(())
}

#[test]
fn assistant_loop_health_keeps_receipt_fallback_and_warning_repairs_visible() -> Result<(), String>
{
    let proof = serde_json::json!({
        "schema_version": SCHEMA_VERSION,
        "tool": "ripr",
        "kind": PROOF_KIND,
        "status": "advisory",
        "root": ".",
        "inputs": {
            "receipt": "target/ripr/workflow/agent-receipt.json"
        },
        "seam": {
            "seam_id": "seam-warning",
            "seam_kind": "predicate_boundary",
            "path": "src/lib.rs",
            "line": 7,
            "grip_class": "weakly_gripped",
            "missing_discriminator": "amount == threshold"
        },
        "recommendation": null,
        "handoff": null,
        "evidence_movement": {
            "state": "unchanged",
            "before_class": "weakly_gripped",
            "after_class": "weakly_gripped",
            "source": "agent_receipt",
            "artifact": null
        },
        "warnings": [
            "Required proof input is missing selected seam context.",
            "Agent receipt is missing."
        ]
    })
    .to_string();
    let unknown_proof = serde_json::json!({
        "schema_version": SCHEMA_VERSION,
        "tool": "ripr",
        "kind": PROOF_KIND,
        "status": "advisory",
        "root": ".",
        "inputs": {},
        "seam": {
            "seam_id": "seam-unknown",
            "seam_kind": "predicate_boundary",
            "path": "src/unknown.rs",
            "line": 11,
            "grip_class": "weakly_gripped"
        },
        "recommendation": {
            "placement": "summary_only",
            "related_test": null,
            "suggested_test": "Add one focused test.",
            "verify_command": null
        },
        "handoff": {
            "artifact": "target/ripr/workflow/agent-brief.json",
            "agent_command": "ripr agent start --root repo-root --seam-id seam-unknown --out target/ripr/workflow"
        },
        "evidence_movement": {
            "state": "unknown",
            "before_class": null,
            "after_class": null,
            "source": "missing_receipt",
            "artifact": null
        },
        "warnings": [
            "Unknown movement from optional artifact.",
            "An unusual advisory warning."
        ]
    })
    .to_string();
    let report = build_assistant_loop_health_report(AssistantLoopHealthInput {
        root: ".".to_string(),
        generated_at: "2026-05-09T12:00:00Z".to_string(),
        proofs: vec![
            AssistantLoopHealthProofInput {
                source_artifact: "warning-proof.json".to_string(),
                proof_json: Ok(proof),
            },
            AssistantLoopHealthProofInput {
                source_artifact: "unknown-proof.json".to_string(),
                proof_json: Ok(unknown_proof),
            },
        ],
    });

    let rendered = render_assistant_loop_health_json(&report)?;
    assert!(rendered.contains("\"receipt\": {\n        \"artifact\": \"target/ripr/workflow/agent-receipt.json\",\n        \"status\": \"present\""));
    assert!(rendered.contains("\"proof_state\": \"partial\""));
    assert!(rendered.contains("\"kind\": \"missing_required_input\""));
    assert!(rendered.contains("\"kind\": \"missing_receipt\""));
    assert!(rendered.contains("\"kind\": \"unknown_movement\""));
    assert!(rendered.contains("\"kind\": \"other\""));
    assert!(rendered.contains("\"repair_kind\": \"regenerate_proof\""));
    assert!(rendered.contains("\"repair_kind\": \"attach_receipt\""));

    let markdown = render_assistant_loop_health_markdown(&report);
    assert!(markdown.contains("regenerate proof: Proof input is missing selected seam"));
    assert!(markdown.contains("src/lib.rs:7 - missing receipt"));
    Ok(())
}

/// #4000: since #3948 the handoff's agent command names the checkout
/// root, quoted when it holds a space. Splitting it on whitespace handed
/// back `'/work/my` and every repair command carried an unbalanced quote.
/// The extracted root re-renders in the host's quoting form (#7729).
#[test]
fn repair_commands_keep_a_quoted_root_whole() {
    assert_eq!(
        root_from_agent_command(
            "ripr agent brief --root '/work/my repo' --seam-id abc --json > target/ripr/workflow/agent-brief.json"
        )
        .as_deref(),
        Some(crate::agent::loop_commands::shell_arg("/work/my repo").as_str())
    );
    assert_eq!(
        root_from_agent_command("ripr agent start --root repo-root --seam-id s").as_deref(),
        Some("repo-root")
    );
    // Every form `shell_arg` renders round-trips as the same word, including
    // metacharacters, the `$(printf ...)` escape for control characters,
    // and a `$`/backtick value (#8152 review): the renderer keeps the
    // single-quote form for it on Windows, which no console expands, so
    // extraction round-trips it on both hosts — the handcrafted
    // expansion forms below still refuse.
    for root in ["/w/a&b", "/w/$HOME", "/w/it's", "/w/a\u{1}b", "/w/a b;c"] {
        let quoted = crate::agent::loop_commands::shell_arg(root);
        let command = format!("ripr agent start --root {quoted} --seam-id s");
        let extracted = root_from_agent_command(&command);
        assert_eq!(extracted.as_deref(), Some(quoted.as_str()), "{command}");
    }
    assert_eq!(
        root_from_agent_command("ripr agent start --seam-id s"),
        None
    );
    // The proof is caller-supplied: an expansion is never carried into a
    // repair command, quoted or not.
    for hostile in [
        "ripr agent start --root \"$(touch /tmp/pwn)\" --seam-id s",
        "ripr agent start --root $(id) --seam-id s",
        "ripr agent start --root `id` --seam-id s",
        "ripr agent start --root \"$HOME\" --seam-id s",
        "ripr agent start --root '/w'\"$(printf 'x')\" --seam-id s",
    ] {
        assert_eq!(root_from_agent_command(hostile), None, "{hostile}");
    }
    // #8152 review: the Windows renderer's double-quoted form decodes
    // exactly as well — a backslash is a literal separator for every
    // character that can follow it in a real path, and the doubled
    // trailing separator run the renderer adds before the closing quote
    // collapses back to one. The fail-closed `.` fallback stays
    // unreachable for every path shape this form exists to quote.
    for root in [
        format!("C:{}my repo{}work", '\\', '\\'),
        format!("C:{}my repo{}work{}", '\\', '\\', '\\'),
        format!("D:{}a b{}c d{}e.json", '\\', '\\', '\\'),
    ] {
        let quoted = crate::agent::loop_commands::shell_arg(&root);
        let command = format!("ripr agent start --root {quoted} --seam-id s");
        assert_eq!(
            root_from_agent_command(&command).as_deref(),
            Some(quoted.as_str()),
            "{command}"
        );
    }
    // An unbalanced quote is not a root to repeat.
    assert_eq!(
        root_from_agent_command("ripr agent start --root '/work/my"),
        None
    );
}

/// An empty single-quoted root (`--root ''`) is a literal empty word:
/// it must decode without panicking on the empty slice range.
#[test]
fn repair_commands_survive_an_empty_quoted_root() {
    assert_eq!(
        root_from_agent_command("ripr agent start --root '' --seam-id s").as_deref(),
        Some(crate::agent::loop_commands::shell_arg("").as_str())
    );
    assert_eq!(decode_shell_word("''").as_deref(), Some(""));
}
