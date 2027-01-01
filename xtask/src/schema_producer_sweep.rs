//! Sweep of committed producer documents against every published
//! schema (#3920).
//!
//! `check-verification-contracts` now validates committed producer documents
//! through the binding table below (#3919), using the same discovery rules as
//! this sweep on the working tree. This command remains the commit-bound release
//! proof (#3920). It discovers every committed
//! producer document by an explicit binding rule, validates each one with the
//! same validator the gate uses, and reports discovered and validated counts
//! separately so a qualification run can replay it on the frozen candidate.
//!
//! Every byte it validates, schemas included, is read from one explicit commit
//! (`--rev`, default `HEAD`) through `git archive`, never from the working
//! tree, so a dirty or artifact-littered release checkout cannot change the
//! denominator or pass bytes the candidate does not carry.
//!
//! The required Rust gate runs it on the candidate (#9505), feeding the
//! `doctor`, `pr-evidence` and `review-comments` runtime rows from that run's
//! own producer output; the two PR rows are fed in the PR evidence job (#20606). `repair-attempt` and `execution_result` need an agent
//! repair transaction too heavy for that gate; they carry a reviewed narrower
//! authority instead (#9561, pinned by a test below). The binding table below is the
//! reviewed rule for which committed bytes are producer output, which are
//! consumer-input stimulus, and which schemas have no committed producer bytes
//! at all and must be fed live artifacts with `--artifact`.

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::exact_schema_json::Value as ExactValue;
use crate::verification_contracts::{
    exact_schema_values_equal, validate_exact_value_against_schema,
};

const REPORT_PATH: &str = "target/ripr/reports/schema-producer-sweep.json";
const USAGE: &str = "usage: cargo xtask schema-producer-sweep [--rev REV | --worktree] [--live-replay [--ripr BINARY]] [--artifact SCHEMA[#POINTER]=FILE[#POINTER]]...";
/// Every JSON file under this directory is a published schema, the same rule
/// `check-verification-contracts` applies to the working tree.
const SCHEMAS_PREFIX: &str = "schemas/";

/// Which committed documents a binding validates.
pub(crate) enum Corpus {
    /// Every document with this file name, anywhere in the repository.
    FileName(&'static str),
    /// Exactly these repository-relative paths.
    Paths(&'static [&'static str]),
    /// Every object under a `command_specs` map in any committed document,
    /// split by whether its role key is `verify`. Several producers embed
    /// these specs (agent packets, repo-exposure, first-useful-action), so a
    /// file-name rule would miss most of them.
    CommandSpecs { verify: bool },
    /// The producer writes only per-run bytes; nothing committed is producer
    /// output. Subjects come only from `--artifact`.
    RuntimeOnly(&'static str),
    /// Like `RuntimeOnly`, but a named in-crate test already validates the
    /// bytes the real producer writes, so a missing `--artifact` is
    /// `authority_only`, not `not_run`. Lookalike detection still applies, so a
    /// committed document with this schema's discriminators is not silently
    /// skipped. The pin test below keeps the named authority alive (#9561).
    Authority(&'static str),
    /// No producer emits this shape, or the producer is pinned by a narrower
    /// in-crate authority this validator cannot replace. Never counted as
    /// validated.
    Exempt(&'static str),
}

pub(crate) struct Binding {
    schema_path: &'static str,
    /// JSON pointer to the subschema the subjects must match, or `None` for
    /// the whole schema.
    pointer: Option<&'static str>,
    corpus: Corpus,
    /// Hand-written edge fixtures, validated and counted apart from producer
    /// bytes so they can never be the only subjects.
    edge_fixtures: &'static [&'static str],
    /// Path prefixes whose matching documents are consumer-input stimulus,
    /// each with the reviewed reason.
    excluded: &'static [(&'static str, &'static str)],
}

pub(crate) const VERIFICATION_CORPUS_BINDINGS: &[Binding] = &[
    Binding {
        schema_path: "schemas/ripr/agent-brief.schema.json",
        pointer: None,
        corpus: Corpus::FileName("agent-brief.json"),
        edge_fixtures: &[],
        excluded: &[],
    },
    Binding {
        schema_path: "schemas/ripr/muse-plugin-eval.schema.json",
        pointer: None,
        corpus: Corpus::Exempt(
            "external canonical evaluation input; no repository agent-run producer emits structured observations (#13120). native_muse_fixture_routes_without_inventing_repair in xtask/src/reports/dx_scoreboard/muse_plugin/tests.rs exercises the native consumer, not empirical plugin qualification",
        ),
        edge_fixtures: &["tests/fixtures/verification/ripr/muse-plugin-eval.valid.json"],
        excluded: &[],
    },
    Binding {
        schema_path: "schemas/badges/shields-endpoint.schema.json",
        pointer: None,
        corpus: Corpus::Paths(&["badges/ripr.json", "badges/ripr-plus.json"]),
        edge_fixtures: &["tests/fixtures/verification/badge/ripr-plus.valid.json"],
        excluded: &[],
    },
    Binding {
        schema_path: "schemas/ripr/check.schema.json",
        pointer: None,
        corpus: Corpus::FileName("check.json"),
        edge_fixtures: &[
            "tests/fixtures/verification/ripr/check-complete.valid.json",
            "tests/fixtures/verification/ripr/check-empty-root-refusal.valid.json",
            "tests/fixtures/verification/ripr/check-incomplete.valid.json",
            "tests/fixtures/verification/ripr/check-limited.valid.json",
            // A bounded partial-scope run (RIPR-PROP-0019): a completed run
            // whose analysis_scope carries run_status limited_partial_scope,
            // captured from `RIPR_PARTIAL_DIFF_FILE_BUDGET=1 ripr check
            // --root fixtures/helper_chain_controls/input --diff
            // fixtures/helper_chain_controls/diff.patch --format json` (#11584).
            "tests/fixtures/verification/ripr/check-partial-scope.valid.json",
            // A `--format check-findings-json` capture (#15376): the check
            // document with its leading `artifact` envelope.
            "tests/fixtures/verification/ripr/check-findings.valid.json",
            // Retained captures of past `ripr check` runs inside real-repo eval
            // fixtures. They validate against the schema, but they are not
            // bytes the candidate's build produced, so they stay edge fixtures.
            "fixtures/evidence-quality-benchmark/regex-word-boundary-empty/static/68770-corrected.json",
            "fixtures/evidence-quality-benchmark/regex-word-boundary-empty/static/68770-original.json",
            "fixtures/evidence-quality-benchmark/regex-word-boundary-empty/static/68770-weak.json",
            "fixtures/python-real-repo-evals/werkzeug-multiple-cookie/evidence/effective-check.json",
            "fixtures/python-real-repo-evals/werkzeug-multiple-cookie/evidence/ineffective-check.json",
            // Retained captures of past `ripr check` runs: the D491 cross-file
            // integer-truthiness rejection receipts preserved with #9795's
            // bounded admission slice. They validate against the schema, but
            // they are not bytes the candidate's build produced, so they stay
            // edge fixtures.
            "fixtures/python_dunder_truthiness_integer/evidence/cross-file-direct.report.json",
            "fixtures/python_dunder_truthiness_integer/evidence/cross-file-generated.report.json",
            "fixtures/python_dunder_truthiness_integer/evidence/cross-file-hidden.report.json",
            "fixtures/python_dunder_truthiness_integer/evidence/cross-file-unicode.report.json",
        ],
        excluded: &[(
            "fixtures/evidence-promotion-honesty-corpus/reports/",
            "hand-written `source_report` stimulus read by check-evidence-promotion-honesty, not `ripr check` output",
        )],
    },
    Binding {
        schema_path: "schemas/ripr/agent-status.schema.json",
        pointer: None,
        corpus: Corpus::Authority(
            "narrower authority: agent_status_json_conforms_at_every_stage_of_a_repair_loop in crates/ripr/tests/agent_status_json_schema.rs validates the real CLI bytes for a fresh workspace, an attempt awaiting its edit, a finished attempt with an issued receipt and a failed attempt, and published_agent_status_schema_rejects_documents_it_forbids is the negative experiment; the document names the host's root, so the committed fixture is a portable capture kept as an edge fixture",
        ),
        edge_fixtures: &["tests/fixtures/verification/ripr/agent-status.valid.json"],
        // The VS Code extension's attempt-inventory stimulus is hand-written
        // and trimmed to the fields `parseAttemptInventory` reads (no
        // artifacts, no baseline or receipt fields), so it is not producer
        // output and does not conform.
        excluded: &[(
            "editors/vscode/test-fixtures/attempt-status/inventory.json",
            "hand-written VS Code extension stimulus for parseAttemptInventory, trimmed to the fields the extension reads; not ripr output",
        )],
    },
    Binding {
        schema_path: "schemas/ripr/agent-verify.schema.json",
        pointer: None,
        corpus: Corpus::Authority(
            "narrower authority: agent_verify_json_conforms_to_the_published_schema in crates/ripr/tests/agent_verify_json_schema.rs validates the real CLI bytes of ripr agent verify across one commit (improved, regressed, unchanged, new and resolved seams), once both snapshots are historical, from a dirty after snapshot before and after it is committed, with an owner opt-out, and over TypeScript check-findings snapshots unbound and bound with --gap-id, grip_classes_match_the_repo_exposure_schema holds the grip vocabulary equal to repo-exposure.schema.json, and published_agent_verify_schema_rejects_documents_it_forbids is the negative experiment; the workflow path target/ripr/workflow/agent-verify.json is gitignored, so the committed captures are edge fixtures",
        ),
        edge_fixtures: &[
            "fixtures/boundary_gap/expected/first-useful-action/unchanged-after-attempt/agent-verify.json",
            "tests/fixtures/verification/ripr/agent-verify-bound-gap.valid.json",
            "tests/fixtures/verification/ripr/agent-verify.valid.json",
        ],
        excluded: &[(
            "fixtures/boundary_gap/expected/editor-agent-loop/agent-verify.json",
            "normalized golden: both content digests are replaced by `<content_sha256>` placeholders, which the published pattern refuses",
        )],
    },
    Binding {
        schema_path: "schemas/ripr/agent-receipt.schema.json",
        pointer: None,
        corpus: Corpus::Authority(
            "narrower authority: issued_agent_receipts_conform_to_the_published_schema in crates/ripr/tests/agent_receipt_json_schema.rs validates real receipts from ripr agent receipt for every seam of a fixture with improved, regressed, unchanged (with a guidance note), new and resolved seams and the complete, incomplete, missing and invalid producer outcomes, and from seam and gap-bound ripr agent repair attempts, and published_receipt_schema_rejects_documents_it_forbids is the negative experiment; receipts name the host's root and carry a wall-clock generated_at, so the committed captures are portable edge fixtures",
        ),
        edge_fixtures: &[
            "tests/fixtures/verification/ripr/agent-receipt.valid.json",
            "tests/fixtures/verification/ripr/agent-receipt-gap-bound.valid.json",
            "tests/fixtures/verification/ripr/agent-receipt-incomplete.valid.json",
            "tests/fixtures/verification/ripr/agent-receipt-invalid.valid.json",
            "tests/fixtures/verification/ripr/agent-receipt-missing-outcome.valid.json",
            "tests/fixtures/verification/ripr/agent-receipt-new-gap.valid.json",
        ],
        excluded: &[
            (
                "fixtures/boundary_gap/expected/assistant-loop-health/regressed/agent-receipt.json",
                "hand-written assistant-loop-health stimulus: it has no `verification.status` or `seam.guidance_note`, a `receipt_movement_regressed` state no producer emits, and placeholder digests and timestamps; not ripr output",
            ),
            (
                "fixtures/boundary_gap/expected/editor-agent-loop/agent-receipt.json",
                "normalized golden: digests, the timestamp and the outcome error are replaced by `<sha256>`, `<generated_at>` and `<analysis_outcome_error>` placeholders, which the published patterns refuse",
            ),
            (
                "fixtures/boundary_gap/expected/first-useful-action/unchanged-after-attempt/agent-receipt.json",
                "normalized golden: the timestamp is replaced by a `<generated_at>` placeholder, which the published pattern refuses",
            ),
        ],
    },
    Binding {
        schema_path: "schemas/ripr/help.schema.json",
        pointer: None,
        corpus: Corpus::Authority(
            "narrower authority: help_json_conforms_and_reaches_every_branch in crates/ripr/tests/help_json_schema.rs validates the real CLI bytes and asserts they reach every exit-contract kind, flag scope and workflow next-route kind, and published_help_schema_rejects_documents_it_forbids is the negative experiment; the document changes with every catalog edit, so the committed fixture is a capture trimmed to ten command rows and one workflow, kept as an edge fixture",
        ),
        edge_fixtures: &["tests/fixtures/verification/ripr/help.valid.json"],
        excluded: &[],
    },
    Binding {
        schema_path: "schemas/ripr/rerun.schema.json",
        pointer: None,
        corpus: Corpus::Authority(
            "narrower authority: rerun_json_conforms_for_every_selector_and_option in crates/ripr/tests/rerun_json_schema.rs validates the real CLI bytes for eighteen runs (one over the TypeScript preview fixture) across both selectors, --before movement and --check-parity, and published_rerun_schema_rejects_documents_it_forbids is the negative experiment; the report carries host paths and input hashes, so the committed fixture is a portable capture kept as an edge fixture",
        ),
        edge_fixtures: &["tests/fixtures/verification/ripr/rerun.valid.json"],
        excluded: &[],
    },
    Binding {
        schema_path: "schemas/ripr/readiness-rehearsal-plan.schema.json",
        pointer: None,
        corpus: Corpus::Authority(
            "narrower authority: rehearsal_plan_producer_output_conforms_to_the_published_schema in xtask/src/readiness_snapshot/tests.rs validates the receipt the plan producer builds, encoded as `cargo xtask readiness-rehearsal --sha <rev> --plan --json` prints it, and is its own negative experiment (an executing profile, a recorded write, a claimed release cut, the 1.0 version and a 1.0 receipt with no plan block are all refused); the command writes only to stdout and the receipt names the host and the planned commit and tree, so the committed plan is illustrative data kept as an edge fixture",
        ),
        edge_fixtures: &["fixtures/readiness-snapshot/rehearsal-receipt.plan.json"],
        excluded: &[],
    },
    Binding {
        schema_path: "schemas/ripr/repo-exposure-summary.schema.json",
        pointer: None,
        corpus: Corpus::Authority(
            "narrower authority: repo_exposure_summary_json_conforms_to_the_published_schema in crates/ripr/tests/repo_exposure_summary_json_schema.rs validates the real CLI bytes of a summary with truncated top files and an owner opt-out, and of the refusal form, and published_repo_exposure_summary_schema_rejects_documents_it_forbids is the negative experiment; the committed report path target/ripr/reports/repo-exposure-summary.json is gitignored and its xtask wrapper can write a different warning shape, so the committed captures are edge fixtures",
        ),
        edge_fixtures: &[
            "tests/fixtures/verification/ripr/repo-exposure-summary-refusal.valid.json",
            "tests/fixtures/verification/ripr/repo-exposure-summary-small.valid.json",
            "tests/fixtures/verification/ripr/repo-exposure-summary.valid.json",
        ],
        excluded: &[],
    },
    Binding {
        schema_path: "schemas/ripr/badge.schema.json",
        pointer: None,
        corpus: Corpus::Authority(
            "narrower authority: badge_json_formats_conform_to_the_published_schema in crates/ripr/tests/badge_json_schema.rs validates the real CLI bytes of badge-json, badge-plus-json, repo-badge-json and repo-badge-plus-json, including the no-analysis-subject, limited, missing test-efficiency, gap-ledger and refusal forms, and published_badge_schema_rejects_documents_it_forbids is the negative experiment; no producer corpus is committed because the repo badges carry a wall-clock generated_at, so the committed captures are edge fixtures",
        ),
        edge_fixtures: &[
            "tests/fixtures/verification/ripr/badge-diff.valid.json",
            "tests/fixtures/verification/ripr/badge-diff-incomplete.valid.json",
            "tests/fixtures/verification/ripr/badge-diff-preview-skipped.valid.json",
            "tests/fixtures/verification/ripr/badge-gap-ledger.valid.json",
            "tests/fixtures/verification/ripr/badge-plus-missing-report.valid.json",
            "tests/fixtures/verification/ripr/badge-refusal.valid.json",
            "tests/fixtures/verification/ripr/badge-repo.valid.json",
        ],
        excluded: &[],
    },
    Binding {
        schema_path: "schemas/ripr/cache-export.schema.json",
        pointer: None,
        corpus: Corpus::Authority(
            "narrower authority: cache_export_json_conforms_and_counts_what_it_copied in crates/ripr/tests/cache_export_json_schema.rs validates the real CLI bytes of an export and holds its counts to the directory it names, cache_export_without_a_cache_writes_no_json pins that a failed export writes no JSON, and published_cache_export_schema_rejects_documents_it_forbids is the negative experiment; the report names a host-absolute directory, so the committed fixture is a portable capture kept as an edge fixture",
        ),
        edge_fixtures: &["tests/fixtures/verification/ripr/cache-export.valid.json"],
        excluded: &[],
    },
    Binding {
        schema_path: "schemas/ripr/cache-status.schema.json",
        pointer: None,
        corpus: Corpus::Authority(
            "narrower authority: cache_status_json_conforms_to_the_published_schema_in_every_portable_state and cache_status_json_through_a_symlink_conforms_and_reports_the_real_directory in crates/ripr/tests/cache_clear_safety.rs validate the real CLI bytes of the not_found, ok, unavailable and aliased states, and published_cache_status_schema_rejects_documents_it_forbids is the negative experiment; the document carries a host-specific cache path, so the committed fixture is hand-written",
        ),
        edge_fixtures: &["tests/fixtures/verification/ripr/cache-status.valid.json"],
        excluded: &[],
    },
    Binding {
        schema_path: "schemas/ripr/capabilities.schema.json",
        pointer: None,
        corpus: Corpus::Authority(
            "narrower authority: capabilities_json_conforms_to_the_published_schema in crates/ripr/tests/capabilities_command.rs validates the real CLI bytes of the whole table and of every --language projection, published_vocabularies_equal_the_emitted_ones holds the schema's closed vocabularies equal to the emitted ones, and published_capabilities_schema_rejects_documents_it_forbids is the negative experiment; `ripr capabilities --json` writes to stdout and adapter_compiled depends on build features, so the committed fixture is a capture kept as an edge fixture",
        ),
        edge_fixtures: &["tests/fixtures/verification/ripr/capabilities.valid.json"],
        excluded: &[],
    },
    Binding {
        schema_path: "schemas/ripr/check-timeout-refusal.schema.json",
        pointer: None,
        corpus: Corpus::Authority(
            "narrower authority: timeout_refusal_with_stashed_context_renders_input_context_at_generation_0_3 in crates/ripr/src/output/limited_check/tests.rs asserts the rendered document's generation, keys, and fact/recovery shapes at the renderer, and check_json_analysis_timeout_retains_requested_echo_and_bounded_recovery in crates/ripr/tests/cli_smoke.rs parses the real CLI bytes of a forced-deadline run; the committed fixture is hand-written (forced-deadline bytes only exist per run), so release replay still passes it with --artifact",
        ),
        edge_fixtures: &["tests/fixtures/verification/ripr/check-timeout-refusal.valid.json"],
        excluded: &[],
    },
    Binding {
        schema_path: "schemas/ripr/cli-refusal.schema.json",
        pointer: None,
        corpus: Corpus::Authority(
            "narrower authority: check_json_argv_usage_errors_emit_cli_refusal and context_selector_miss_emits_cli_refusal_only_for_json_request in crates/ripr/tests/cli_smoke.rs parse the real CLI bytes of usage errors and selector misses, and the output::refusal unit tests pin the renderer; the committed fixture is hand-written",
        ),
        edge_fixtures: &["tests/fixtures/verification/ripr/cli-refusal.valid.json"],
        excluded: &[],
    },
    Binding {
        schema_path: "schemas/ripr/diff.schema.json",
        pointer: None,
        corpus: Corpus::Authority(
            "narrower authority: diff_json_conforms_to_the_published_schema_in_each_completion_state in crates/ripr/tests/diff_json_schema.rs validates the real CLI bytes of a complete diff with a finding, a complete empty diff and an incomplete diff with a preview-language advisory, definitions_shared_with_the_check_schema_are_identical holds the copied definitions equal to check.schema.json, and published_diff_schema_rejects_documents_it_forbids is the negative experiment; `ripr diff --json` writes to stdout from a live git range, so the committed fixture is a capture kept as an edge fixture",
        ),
        edge_fixtures: &["tests/fixtures/verification/ripr/diff.valid.json"],
        excluded: &[],
    },
    Binding {
        schema_path: "schemas/ripr/diff-refusal.schema.json",
        pointer: None,
        corpus: Corpus::Authority(
            "narrower authority: diff_json_refusals_conform_to_the_published_schema in crates/ripr/tests/diff_json_schema.rs validates the real exit-2 CLI bytes for an unresolvable base and an unreadable config, definitions_shared_with_the_check_schema_are_identical holds the copied definitions equal to check.schema.json, and published_diff_refusal_schema_rejects_documents_it_forbids is the negative experiment; the committed fixture is a capture kept as an edge fixture",
        ),
        edge_fixtures: &["tests/fixtures/verification/ripr/diff-refusal.valid.json"],
        excluded: &[],
    },
    Binding {
        schema_path: "schemas/ripr/rerun-refusal.schema.json",
        pointer: None,
        corpus: Corpus::Authority(
            "narrower authority: rerun_json_refusals_conform_to_the_published_schema in crates/ripr/tests/refusal_envelope_schemas.rs validates the real CLI bytes for an unusable root and an unreadable config, refusal_schemas_differ_from_the_diff_refusal_schema_only_where_stated holds the schema equal to diff-refusal.schema.json apart from its version, scope and omitted fields, and published_refusal_schemas_reject_documents_they_forbid is the negative experiment; the committed fixture is a capture kept as an edge fixture",
        ),
        edge_fixtures: &["tests/fixtures/verification/ripr/rerun-refusal.valid.json"],
        excluded: &[],
    },
    Binding {
        schema_path: "schemas/ripr/agent-brief-refusal.schema.json",
        pointer: None,
        corpus: Corpus::Authority(
            "narrower authority: agent_brief_json_refusals_conform_to_the_published_schema in crates/ripr/tests/refusal_envelope_schemas.rs validates the real CLI bytes for an unusable root with an echoed base and an unreadable config, refusal_schemas_differ_from_the_diff_refusal_schema_only_where_stated holds the schema equal to diff-refusal.schema.json apart from its version, scope and omitted fields, and published_refusal_schemas_reject_documents_they_forbid is the negative experiment; the committed fixture is a capture kept as an edge fixture",
        ),
        edge_fixtures: &["tests/fixtures/verification/ripr/agent-brief-refusal.valid.json"],
        // `ripr check` refusals share the agent brief's `0.2` version and the
        // envelope's required fields, so they match this schema's top-level
        // shape. They carry `mode` and a `diff` scope, which this schema
        // rejects, and check.schema.json owns them.
        excluded: &[
            (
                "tests/fixtures/verification/ripr/check-limited.valid.json",
                "a `ripr check` 0.2 refusal envelope (scope `diff`, carries `mode`), owned by check.schema.json",
            ),
            (
                "tests/fixtures/verification/ripr/check-empty-root-refusal.valid.json",
                "explicit empty root on `ripr check`; the diff scope and mode belong to the check 0.2 edge fixture and are outside the agent brief schema",
            ),
        ],
    },
    Binding {
        schema_path: "schemas/ripr/agent-packet.schema.json",
        pointer: None,
        corpus: Corpus::Authority(
            "narrower authority: agent_packet_json_conforms_for_every_fixture_seam in crates/ripr/tests/agent_packet_json_schema.rs validates the real CLI bytes for every seam of a fixture crate and asserts they reach both tasks, concrete, unresolved and absent assertion guidance, a proof obligation and the next-step block, and published_packet_schema_rejects_documents_it_forbids is the negative experiment; the document names the host's root, so the committed fixture is a portable capture kept as an edge fixture",
        ),
        // The boundary_gap editor-agent-loop golden is generated producer
        // output for one seam, so it is held to the schema as well.
        edge_fixtures: &[
            "tests/fixtures/verification/ripr/agent-packet.valid.json",
            "fixtures/boundary_gap/expected/editor-agent-loop/agent-packet.json",
        ],
        excluded: &[
            (
                "tests/fixtures/verification/ripr/agent-seam-packets.valid.json",
                "a `ripr check --format agent-seam-packets-json` document, owned by agent-seam-packets.schema.json",
            ),
            (
                "tests/fixtures/verification/ripr/repair-start.valid.json",
                "a `ripr repair --json` start document with the prepared `next` block and `repair_attempt`, owned by agent-packet.schema.json#/$defs/repair_start",
            ),
        ],
    },
    Binding {
        schema_path: "schemas/ripr/agent-seam-packets.schema.json",
        pointer: None,
        corpus: Corpus::Authority(
            "narrower authority: agent_seam_packets_json_conforms_for_each_document_variant in crates/ripr/tests/agent_packet_json_schema.rs validates the real CLI bytes for a many-packet run, a one-packet run, a run with a diff selector, a refused run and a run with a canonical delta artifact, the_two_packet_schemas_share_their_definitions holds the packet definitions equal to agent-packet.schema.json apart from the canonical-delta fields, and published_seam_packets_schema_rejects_documents_it_forbids is the negative experiment; the document names the host's root in its redirects, so the committed fixture is a portable capture kept as an edge fixture",
        ),
        edge_fixtures: &["tests/fixtures/verification/ripr/agent-seam-packets.valid.json"],
        // Same version and envelope, other command: these are `--seam-id`
        // documents, whose `next` block binds a selected root and adds
        // `analysis_outcome_command`; agent-packet.schema.json owns them.
        excluded: &[
            (
                "tests/fixtures/verification/ripr/agent-packet.valid.json",
                "a `ripr agent packet --seam-id` document, owned by agent-packet.schema.json",
            ),
            (
                "tests/fixtures/verification/ripr/repair-start.valid.json",
                "a `ripr repair --json` start document with the prepared `next` block and `repair_attempt`, owned by agent-packet.schema.json#/$defs/repair_start",
            ),
            (
                "fixtures/boundary_gap/expected/editor-agent-loop/agent-packet.json",
                "a `ripr agent packet --seam-id` document, owned by agent-packet.schema.json",
            ),
        ],
    },
    Binding {
        schema_path: "schemas/ripr/agent-packet.schema.json",
        pointer: Some("/$defs/repair_start"),
        corpus: Corpus::Authority(
            "narrower authority: repair_start_stdout_conforms_for_both_start_routes and saved_start_packets_conform_and_match_the_stdout_without_the_attempt_block in crates/ripr/tests/repair_start_json_schema.rs validate the real CLI bytes of `ripr repair --json`, `ripr agent repair --phase before --json` and both saved agent-packet.json files and assert the run reached the prepared next block and the repair_attempt block, the start definitions live inside agent-packet.schema.json and reference its packet definitions, and published_start_schema_rejects_documents_it_forbids is the negative experiment; the document names the host's root, so the committed fixture is a portable capture kept as an edge fixture",
        ),
        edge_fixtures: &["tests/fixtures/verification/ripr/repair-start.valid.json"],
        excluded: &[],
    },
    Binding {
        schema_path: "schemas/ripr/agent-gap-packet.schema.json",
        pointer: None,
        corpus: Corpus::Authority(
            "narrower authority: agent_gap_packet_json_conforms_for_each_document_variant in crates/ripr/tests/agent_packet_json_schema.rs validates the real CLI bytes for an advisory packet from a live-current repo-exposure ledger, the same with a canonical delta artifact, a records ledger blocked as not evaluated and a dirty checkout blocked as stale, the_gap_packet_schema_shares_the_seam_packet_definitions holds the copied definitions equal to agent-seam-packets.schema.json, and published_gap_packet_schema_rejects_documents_it_forbids is the negative experiment; the document names the host's root in its refresh commands, so the committed fixture is a portable capture kept as an edge fixture",
        ),
        edge_fixtures: &["tests/fixtures/verification/ripr/agent-gap-packet.valid.json"],
        excluded: &[],
    },
    Binding {
        schema_path: "schemas/ripr/agent-packet-refusal.schema.json",
        pointer: None,
        corpus: Corpus::Authority(
            "narrower authority: agent_packet_json_refusals_conform_to_the_published_schema in crates/ripr/tests/refusal_envelope_schemas.rs validates the real CLI bytes for an unknown seam (exit 3), an unusable root and an unreadable config, refusal_schemas_differ_from_the_diff_refusal_schema_only_where_stated holds the schema equal to diff-refusal.schema.json apart from its version, scope and omitted fields, and published_refusal_schemas_reject_documents_they_forbid is the negative experiment; the committed fixture is a capture kept as an edge fixture",
        ),
        edge_fixtures: &["tests/fixtures/verification/ripr/agent-packet-refusal.valid.json"],
        excluded: &[],
    },
    Binding {
        schema_path: "schemas/ripr/context-refusal.schema.json",
        pointer: None,
        corpus: Corpus::Authority(
            "narrower authority: context_json_refusals_conform_to_the_published_schema in crates/ripr/tests/refusal_envelope_schemas.rs validates real pretty and compact CLI refusals, and published_refusal_schemas_reject_documents_they_forbid exercises invalid variants; the edge fixture captures an unusable root",
        ),
        edge_fixtures: &["tests/fixtures/verification/ripr/context-refusal.valid.json"],
        excluded: &[],
    },
    Binding {
        schema_path: "schemas/ripr/context.schema.json",
        pointer: None,
        corpus: Corpus::Authority(
            "narrower authority: context_json_conforms_for_every_finding_of_the_covering_fixtures in crates/ripr/tests/context_json_schema.rs validates the real CLI bytes of every finding's packet over eight committed fixtures and a git fixture (also checking --format json-compact and that each packet's top-level missing_discriminators equal its check finding's), and requires the corpus to reach every classification, both source-currentness states, a null and an exposed witness, preview confidence caps, owner_signature, before_condition, a null and an object top-level flow_sink and each discriminator shape; confidence_basis_is_the_check_finding_definition holds the shared field equal to check.schema.json, and published_context_schema_rejects_documents_it_forbids is the negative experiment; the packet names the host root in witness.explain_command, so the committed fixture is a portable capture kept as an edge fixture",
        ),
        edge_fixtures: &["tests/fixtures/verification/ripr/context.valid.json"],
        excluded: &[],
    },
    Binding {
        schema_path: "schemas/ripr/gate-decision.schema.json",
        pointer: None,
        corpus: Corpus::FileName("gate-decision.json"),
        edge_fixtures: &[
            "tests/fixtures/verification/ripr/gate-decision.valid.json",
            "tests/fixtures/verification/ripr/gate-decision.causal-delta.valid.json",
        ],
        excluded: &[
            (
                "fixtures/boundary_gap/expected/pr-evidence-ledger/",
                "`inputs.gate_decision` stimulus; the consumer reads an untyped subset",
            ),
            (
                "fixtures/boundary_gap/expected/pr-review-front-panel/",
                "`inputs.gate_decision` stimulus; the consumer reads an untyped subset",
            ),
            (
                "fixtures/boundary_gap/expected/report-packet-index/",
                "packet-tree placeholders the index renderer only inventories",
            ),
        ],
    },
    Binding {
        schema_path: "schemas/ripr/pr-evidence-ledger.schema.json",
        pointer: None,
        corpus: Corpus::Authority(
            "narrower authority: recorded_pr_evidence_ledgers_conform_to_the_published_schema in crates/ripr/tests/pr_evidence_ledger_json_schema.rs validates the --out and --out-jsonl records of seven real ripr pr-ledger record runs and checks they reach each status, count source, coverage state and route source, and published_ledger_schema_rejects_documents_it_forbids is the negative experiment; records depend on the supplied inputs, so the committed captures are edge fixtures beside the renderer golden",
        ),
        edge_fixtures: &[
            "tests/fixtures/verification/ripr/pr-evidence-ledger.valid.json",
            "tests/fixtures/verification/ripr/pr-evidence-ledger-gap-ledger.valid.json",
            "tests/fixtures/verification/ripr/pr-evidence-ledger-incomplete.valid.json",
            // The renderer golden `pr_evidence_ledger_matches_fixture_contract`
            // compares byte for byte.
            "fixtures/boundary_gap/expected/pr-evidence-ledger/mixed/pr-evidence-ledger.json",
        ],
        excluded: &[(
            "fixtures/boundary_gap/expected/test-oracle-assistant-loop/canonical/pr-evidence-ledger.json",
            "hand-written test-oracle assistant-loop stimulus: `generated_at: fixture`, a null PR number, a gate pass/fail authority the producer never writes, a history row with null fields and repair receipts without `canonical_gap_id`; not ripr output",
        )],
    },
    Binding {
        schema_path: "schemas/ripr/pr-evidence.schema.json",
        pointer: None,
        corpus: Corpus::RuntimeOnly(
            "`ripr pr-evidence` and `cargo xtask ripr-pr` write target/ripr/pr/repo-exposure.json per run",
        ),
        edge_fixtures: &["tests/fixtures/verification/ripr/pr-evidence.valid.json"],
        excluded: &[],
    },
    Binding {
        schema_path: "schemas/ripr/review-comments.schema.json",
        pointer: None,
        corpus: Corpus::RuntimeOnly(
            "`ripr review-comments` attaches its run receipt per run; committed pr-guidance goldens are renderer bytes without it",
        ),
        edge_fixtures: &[
            "tests/fixtures/verification/ripr/review-comments.valid.json",
            "tests/fixtures/verification/ripr/review-comments.gap-ledger.valid.json",
            "tests/fixtures/verification/ripr/review-comments.capped.valid.json",
        ],
        excluded: &[],
    },
    Binding {
        schema_path: "schemas/ripr/repair-attempt.schema.json",
        pointer: None,
        corpus: Corpus::Authority(
            "narrower authority (#9561): assert_manifest_matches_published_schema in crates/ripr/tests/python_repair_attempt.rs checks the bytes the real `ripr agent repair` before/after phases write; `ripr agent repair` writes target/ripr/repair-attempts/<id>/attempt.json per attempt, so release replay still passes it with --artifact",
        ),
        edge_fixtures: &[],
        excluded: &[],
    },
    Binding {
        schema_path: "schemas/ripr/repair-assurance.schema.json",
        pointer: Some("/$defs/command_spec"),
        corpus: Corpus::CommandSpecs { verify: false },
        edge_fixtures: &[],
        excluded: &[(
            "fixtures/evidence-promotion-honesty-corpus/reports/",
            "hand-written `source_report` stimulus (some carry `command_specs` with null roles) read by check-evidence-promotion-honesty, not producer output",
        )],
    },
    Binding {
        schema_path: "schemas/ripr/repair-assurance.schema.json",
        pointer: Some("/$defs/verification_command_spec"),
        corpus: Corpus::CommandSpecs { verify: true },
        edge_fixtures: &[],
        excluded: &[(
            "fixtures/evidence-promotion-honesty-corpus/reports/",
            "hand-written `source_report` stimulus (some carry `command_specs` with null roles) read by check-evidence-promotion-honesty, not producer output",
        )],
    },
    Binding {
        schema_path: "schemas/ripr/repair-assurance.schema.json",
        pointer: Some("/$defs/execution_result"),
        corpus: Corpus::Authority(
            "narrower authority (#9561): assert_result_matches_published_schema in crates/ripr/tests/cli_smoke.rs checks the result the real `ripr agent verify-execute --result-json` commits per bounded execution; release replay still passes it with --artifact",
        ),
        edge_fixtures: &[],
        excluded: &[],
    },
    Binding {
        schema_path: "schemas/ripr/repair-assurance.schema.json",
        pointer: None,
        corpus: Corpus::Exempt(
            "reserved: `implementation_state` is const `design_only`; no producer emits the envelope (RIPR-SPEC-0135)",
        ),
        edge_fixtures: &[],
        excluded: &[],
    },
    Binding {
        schema_path: "schemas/ripr/rust-repair-trust-corpus.schema.json",
        pointer: None,
        corpus: Corpus::Paths(&["metrics/rust-repair-trust/corpus.json"]),
        edge_fixtures: &[],
        excluded: &[],
    },
    Binding {
        schema_path: "schemas/ripr/ripr-agent-capability.schema.json",
        pointer: None,
        corpus: Corpus::Exempt(
            "narrower authority: capability_output_matches_the_published_schema in crates/ripr/src/lsp/agent_protocol/tests.rs; the schema's cross-file `$ref` is outside this validator",
        ),
        edge_fixtures: &[],
        excluded: &[],
    },
    Binding {
        schema_path: "schemas/config/ripr-toml.schema.json",
        pointer: None,
        corpus: Corpus::Exempt(
            "describes the ripr.toml input, not a producer output; crates/ripr/src/config/schema_parity_tests.rs holds its keys, enums and docs equal to the parser",
        ),
        edge_fixtures: &[],
        excluded: &[],
    },
    Binding {
        schema_path: "schemas/ripr/ripr-agent-error.schema.json",
        pointer: None,
        corpus: Corpus::Exempt("reserved envelope; no live producer (#3009)"),
        edge_fixtures: &[],
        excluded: &[],
    },
    Binding {
        schema_path: "schemas/ripr/ripr-agent-request.schema.json",
        pointer: None,
        corpus: Corpus::Exempt("reserved envelope; no live producer (#3009)"),
        edge_fixtures: &[],
        excluded: &[],
    },
    Binding {
        schema_path: "schemas/ripr/ripr-agent-success.schema.json",
        pointer: None,
        corpus: Corpus::Exempt("reserved envelope; no live producer (#3009)"),
        edge_fixtures: &[],
        excluded: &[],
    },
    Binding {
        schema_path: "schemas/ripr/doctor.schema.json",
        pointer: None,
        corpus: Corpus::RuntimeOnly(
            "`ripr doctor --json` writes host-specific stdout; the retained empty-root capture is an edge fixture",
        ),
        edge_fixtures: &[
            "tests/fixtures/verification/ripr/doctor.valid.json",
            "tests/fixtures/verification/ripr/doctor-empty-root.valid.json",
        ],
        excluded: &[],
    },
    Binding {
        schema_path: "schemas/ripr/executed-control.schema.json",
        pointer: Some("/$defs/packet"),
        corpus: Corpus::Paths(&[
            "fixtures/executed-control-contract/expected/valid-pass-after-repair.json",
        ]),
        edge_fixtures: &["fixtures/executed-control-contract/expected/issue-3858-not_proven.json"],
        excluded: &[],
    },
    Binding {
        schema_path: "schemas/ripr/ripr-intervention-study.schema.json",
        pointer: None,
        corpus: Corpus::Paths(&["fixtures/intervention-study/valid.json"]),
        edge_fixtures: &[],
        excluded: &[],
    },
    Binding {
        schema_path: "schemas/ripr/repo-seams.schema.json",
        pointer: None,
        corpus: Corpus::Authority(
            "narrower authority: repo_seams_json_conforms_to_the_published_schema in crates/ripr/tests/repo_seams_json_schema.rs validates the real CLI bytes of an inventory that reaches every seam kind, a span-less `match` keyword seam, an owner opt-out, a tree outside Git and the refusal forms, and published_repo_seams_schema_rejects_documents_it_forbids is the negative experiment; the report path target/ripr/reports/repo-seams.json is gitignored and names the host root, so the committed captures are edge fixtures",
        ),
        edge_fixtures: &[
            "tests/fixtures/verification/ripr/repo-seams-refusal.valid.json",
            "tests/fixtures/verification/ripr/repo-seams-unavailable-git.valid.json",
            "tests/fixtures/verification/ripr/repo-seams.valid.json",
        ],
        excluded: &[],
    },
    Binding {
        schema_path: "schemas/ripr/repo-exposure.schema.json",
        pointer: None,
        corpus: Corpus::Authority(
            "narrower authority: repo_exposure_json_conforms_to_the_published_schema in crates/ripr/tests/repo_exposure_json_schema.rs validates the real CLI bytes of an inventory with strongly gripped and ungripped seams and an owner opt-out, a seam limit, a declined non-UTF-8 file, a tree outside Git, the refusal and ripr pilot's complete, seam-budget and byte-bound documents, evidence_record_defs_match_the_agent_packet_schema holds the copied evidence record definitions equal to agent-packet.schema.json, and published_repo_exposure_schema_rejects_documents_it_forbids is the negative experiment; the report path target/ripr/reports/repo-exposure.json is gitignored and names the host root, so the committed captures are edge fixtures",
        ),
        edge_fixtures: &[
            "tests/fixtures/verification/ripr/repo-exposure-pilot-byte-bound.valid.json",
            "tests/fixtures/verification/ripr/repo-exposure-refusal.valid.json",
            "tests/fixtures/verification/ripr/repo-exposure-seam-limit.valid.json",
            "tests/fixtures/verification/ripr/repo-exposure.valid.json",
        ],
        excluded: &[
            (
                "fixtures/boundary_gap/expected/first-useful-action/unchanged-after-attempt/",
                "portable-normalized router stimulus captured before the artifact envelope gained `generated_at` (#14230), not current producer bytes",
            ),
            (
                "fixtures/evidence-promotion-honesty-corpus/reports/",
                "hand-written `source_report` stimulus read by check-evidence-promotion-honesty, not `ripr check` output",
            ),
        ],
    },
    Binding {
        schema_path: "schemas/ripr/gap-decision-ledger.schema.json",
        pointer: None,
        corpus: Corpus::Authority(
            "narrower authority: gap_decision_ledger_json_conforms_to_the_published_schema in crates/ripr/tests/gap_decision_ledger_json_schema.rs validates the real CLI bytes of `ripr reports gap-ledger` from check output, a repo-exposure ledger, the records corpus and a records round trip, a nested Python project, the ledger `ripr first-pr` writes, and the blocked forms for an unreadable and a refusing source, command_spec_def_matches_the_repo_exposure_schema holds the copied definition equal to repo-exposure.schema.json, and published_gap_ledger_schema_rejects_documents_it_forbids is the negative experiment; the report path target/ripr/reports/gap-decision-ledger.json is gitignored and names the host root, so the committed captures are edge fixtures",
        ),
        edge_fixtures: &[
            "tests/fixtures/verification/ripr/gap-decision-ledger-blocked.valid.json",
            "tests/fixtures/verification/ripr/gap-decision-ledger-repo-exposure.valid.json",
            "tests/fixtures/verification/ripr/gap-decision-ledger.valid.json",
        ],
        excluded: &[
            (
                "fixtures/boundary_gap/expected/pr-review-front-panel/python-heuristic-only-no-action/",
                "front-panel router stimulus captured before the ledger summary gained `unknown_total`, not current producer bytes",
            ),
            (
                "fixtures/first_successful_pr/",
                "hand-written `ripr first-pr` input stimuli (minimal ledgers without the run envelope, and a capture from before `unknown_total`), not `ripr reports gap-ledger` output",
            ),
        ],
    },
];

/// One `--artifact SCHEMA[#POINTER]=FILE[#POINTER]` input: live producer bytes
/// from a qualification run.
struct Artifact {
    schema_path: String,
    schema_pointer: Option<String>,
    file: PathBuf,
    subject_pointer: Option<String>,
}

pub(crate) fn schema_producer_sweep(args: &[String]) -> Result<(), String> {
    let mut options = parse_args(args)?;
    let root = crate::repo_root()?;
    let tree = if options.worktree {
        load_worktree(&root)?
    } else {
        load_tree(&root, &options.rev)?
    };
    if options.live_replay {
        // Exact-cut replay: run every live producer against the fixture from
        // this commit, then validate their bytes alongside the corpus.
        let ripr = options
            .ripr
            .clone()
            .unwrap_or_else(|| root.join("target/debug/ripr"));
        let specs = crate::schema_cut_replay::produce(&root, &tree.commit, &ripr)?;
        for spec in &specs {
            options.artifacts.push(parse_artifact(spec)?);
        }
    }
    let report = sweep(&tree, VERIFICATION_CORPUS_BINDINGS, &options.artifacts)?;
    let text = serde_json::to_string_pretty(&report.packet)
        .map_err(|error| format!("serialize schema producer sweep: {error}"))?;
    let path = root.join(REPORT_PATH);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("create {}: {error}", parent.display()))?;
    }
    fs::write(&path, format!("{text}\n"))
        .map_err(|error| format!("write {}: {error}", path.display()))?;
    for line in &report.summary {
        println!("{line}");
    }
    println!(
        "Wrote {REPORT_PATH} for commit {} (rows sha256:{})",
        tree.commit, report.digest
    );
    if report.violations.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "schema producer sweep failed:\n{}",
            report
                .violations
                .iter()
                .map(|violation| format!("- {violation}"))
                .collect::<Vec<_>>()
                .join("\n")
        ))
    }
}

/// The sweep's own source and the validators whose behaviour decides its verdict.
const SWEEP_SOURCES: &[&str] = &[
    "xtask/src/schema_producer_sweep.rs",
    "xtask/src/verification_contracts.rs",
    "xtask/src/exact_schema_json.rs",
];

/// The changed path that makes `precommit` run the sweep (#12219): a schema, a
/// committed JSON document (producer goldens and corpora), or the sweep source
/// and validators. Anything else cannot move a sweep verdict.
pub(crate) fn sweep_trigger(changed: &[String]) -> Option<&str> {
    changed.iter().map(String::as_str).find(|path| {
        path.starts_with("schemas/") || path.ends_with(".json") || SWEEP_SOURCES.contains(path)
    })
}

/// Run the committed-document sweep over the working tree when the diff can
/// move its verdict. Hosted gates run it on the exact commit; this closes the
/// gap that let a golden gain a member its schema lacked (#12209 -> #12219).
pub(crate) fn precommit_schema_sweep(changed: &[String]) -> Result<(), String> {
    // `git diff` never lists a new untracked file, yet the worktree snapshot
    // includes it: a fresh invalid golden must trigger the sweep too.
    let mut changed = changed.to_vec();
    changed.extend(untracked_paths(&crate::repo_root()?)?);
    let changed = changed.as_slice();
    let Some(trigger) = sweep_trigger(changed) else {
        println!(
            "schema-producer-sweep: skipped, no schema or JSON document in the selected change set"
        );
        return Ok(());
    };
    println!(
        "schema-producer-sweep: running on the working tree because `{trigger}` is in the selected change set"
    );
    schema_producer_sweep(&["--worktree".to_string()])
}

/// New, non-ignored, untracked paths (NUL-delimited, so exotic names survive).
fn untracked_paths(root: &Path) -> Result<Vec<String>, String> {
    let out = git(root, &["ls-files", "-z", "--others", "--exclude-standard"])?;
    Ok(String::from_utf8_lossy(&out)
        .split('\0')
        .filter(|path| !path.is_empty())
        .map(str::to_string)
        .collect())
}

struct Options {
    rev: String,
    /// Sweep the working tree (tracked plus untracked, not ignored) instead of a
    /// commit, so `precommit` sees an uncommitted schema/golden edit (#12219).
    worktree: bool,
    artifacts: Vec<Artifact>,
    live_replay: bool,
    ripr: Option<PathBuf>,
}

fn parse_args(args: &[String]) -> Result<Options, String> {
    let mut rev = "HEAD".to_string();
    let mut artifacts = Vec::new();
    let mut live_replay = false;
    let mut worktree = false;
    let mut rev_given = false;
    let mut ripr = None;
    let mut remaining = args.iter();
    while let Some(arg) = remaining.next() {
        if arg == "--live-replay" {
            live_replay = true;
            continue;
        }
        if arg == "--worktree" {
            worktree = true;
            continue;
        }
        let value = remaining.next().ok_or_else(|| USAGE.to_string())?;
        match arg.as_str() {
            "--rev" if !value.is_empty() => {
                rev = value.clone();
                rev_given = true;
            }
            "--ripr" if !value.is_empty() => ripr = Some(PathBuf::from(value)),
            "--artifact" => artifacts.push(parse_artifact(value)?),
            _ => return Err(USAGE.to_string()),
        }
    }
    if ripr.is_some() && !live_replay {
        return Err("--ripr only applies with --live-replay".to_string());
    }
    if worktree && (rev_given || live_replay) {
        return Err(
            "--worktree sweeps uncommitted bytes and cannot combine with --rev or --live-replay (replay binds to an exact commit)"
                .to_string(),
        );
    }
    Ok(Options {
        rev,
        worktree,
        artifacts,
        live_replay,
        ripr,
    })
}

fn parse_artifact(spec: &str) -> Result<Artifact, String> {
    let (schema, file) = spec.split_once('=').ok_or_else(|| USAGE.to_string())?;
    let (schema_path, schema_pointer) = split_pointer(schema);
    let (file, subject_pointer) = split_pointer(file);
    if schema_path.is_empty() || file.is_empty() {
        return Err(USAGE.to_string());
    }
    Ok(Artifact {
        schema_path: schema_path.to_string(),
        schema_pointer,
        file: PathBuf::from(file),
        subject_pointer,
    })
}

fn split_pointer(text: &str) -> (&str, Option<String>) {
    match text.split_once('#') {
        Some((head, pointer)) => (head, Some(pointer.to_string())),
        None => (text, None),
    }
}

struct SweepReport {
    packet: Value,
    summary: Vec<String>,
    violations: Vec<String>,
    digest: String,
}

/// Counts for one binding row.
#[derive(Default)]
struct RowCounts {
    discovered: usize,
    validated: usize,
    edge: usize,
    excluded: usize,
    artifacts: usize,
    subjects: Vec<Value>,
}

fn sweep(
    tree: &CandidateTree,
    bindings: &[Binding],
    artifacts: &[Artifact],
) -> Result<SweepReport, String> {
    let mut violations = Vec::new();
    let inventory: Vec<String> = tree
        .files
        .keys()
        .filter(|path| path.starts_with(SCHEMAS_PREFIX))
        .cloned()
        .collect();
    if inventory.is_empty() {
        violations.push(
            "schemas/ holds no published schema, so the sweep has no denominator".to_string(),
        );
    }
    for schema_path in &inventory {
        if !bindings
            .iter()
            .any(|binding| binding.schema_path == schema_path)
        {
            violations.push(format!(
                "{schema_path} has no sweep binding; add a corpus rule, a runtime-only route, or a reviewed exemption"
            ));
        }
    }

    let CommittedDocuments {
        parsed: documents,
        malformed,
    } = committed_documents(tree, bindings);
    let mut schemas = BTreeMap::new();
    let mut exact_schemas = BTreeMap::new();
    for schema_path in &inventory {
        let bytes = &tree.files[schema_path];
        let schema: Value = serde_json::from_slice(bytes)
            .map_err(|error| format!("parse {schema_path} at {}: {error}", tree.commit))?;
        let exact = crate::exact_schema_json::parse(bytes)
            .map_err(|error| format!("parse exact {schema_path} at {}: {error}", tree.commit))?;
        exact_schemas.insert(schema_path.clone(), exact);
        schemas.insert(schema_path.clone(), (schema, sha256(bytes)));
    }

    let mut rows = Vec::new();
    let mut summary = Vec::new();
    for binding in bindings {
        let Some((schema, schema_digest)) = schemas.get(binding.schema_path) else {
            violations.push(format!(
                "binding names {} but no such published schema exists",
                binding.schema_path
            ));
            continue;
        };
        let exact_schema = &exact_schemas[binding.schema_path];
        let exact_subschema = match binding.pointer {
            None => exact_schema,
            Some(pointer) => match exact_schema.pointer(pointer) {
                Some(value) => value,
                None => {
                    violations.push(format!(
                        "{} has no exact subschema `{pointer}`",
                        binding.schema_path
                    ));
                    continue;
                }
            },
        };
        let label = row_label(binding.schema_path, binding.pointer);
        let mut counts = RowCounts::default();

        for (path, (digest, error)) in &malformed {
            if !corpus_binds_path(&binding.corpus, path)
                || binding
                    .excluded
                    .iter()
                    .any(|(prefix, _)| path.starts_with(prefix))
            {
                continue;
            }
            counts.discovered += 1;
            counts
                .subjects
                .push(json!({ "path": path, "sha256": digest, "role": "producer" }));
            violations.push(format!(
                "parse bound producer {path} at {}: {error}",
                tree.commit
            ));
        }

        for (path, (value, digest)) in &documents {
            let subjects = corpus_subjects(&binding.corpus, path, value);
            // This cheap shape filter deliberately ignores numeric and compound
            // constants. Their equality is decided from original bytes below.
            let possible_lookalike =
                subjects.is_empty() && possible_lookalike(binding, schema, path, value);
            if subjects.is_empty() && !possible_lookalike {
                continue;
            }
            let exclusion = binding
                .excluded
                .iter()
                .find(|(prefix, _)| path.starts_with(prefix));
            // Bound subjects remain excluded without needing to parse them.
            // Possible unbound lookalikes must first actually match.
            if !possible_lookalike && let Some((_, reason)) = exclusion {
                counts.excluded += 1;
                counts.subjects.push(
                    json!({ "path": path, "sha256": digest, "role": "excluded", "reason": reason }),
                );
                continue;
            }
            let exact_document = match crate::exact_schema_json::parse(&tree.files[path]) {
                Ok(value) => value,
                Err(error) => {
                    violations.push(format!("parse exact {path}: {error}"));
                    continue;
                }
            };
            if possible_lookalike {
                match exact_lookalike(exact_schema, &exact_document) {
                    Ok(true) => {
                        if let Some((_, reason)) = exclusion {
                            counts.excluded += 1;
                            counts.subjects.push(json!({ "path": path, "sha256": digest, "role": "excluded", "reason": reason }));
                        } else {
                            violations.push(format!("{path} looks like {label} output but no binding claims it; bind it or add a reviewed exclusion"));
                        }
                    }
                    Ok(false) => {}
                    Err(error) => violations
                        .push(format!("{path}: cannot determine exact lookalike: {error}")),
                }
                continue;
            }
            let exact_subjects = corpus_subjects_exact(&binding.corpus, path, &exact_document);
            if exact_subjects
                .iter()
                .map(|(location, _)| location)
                .ne(subjects.iter().map(|(location, _)| location))
            {
                violations.push(format!(
                    "{path}: exact and ordinary subject selection disagree"
                ));
                continue;
            }
            for (location, subject) in exact_subjects {
                counts.discovered += 1;
                let before = violations.len();
                validate_exact_value_against_schema(
                    subject,
                    exact_subschema,
                    exact_schema,
                    location,
                    &mut violations,
                );
                if violations.len() == before {
                    counts.validated += 1;
                }
            }
            counts
                .subjects
                .push(json!({ "path": path, "sha256": digest, "role": "producer" }));
        }

        for edge in binding.edge_fixtures {
            let Some((_value, digest)) = documents.get(*edge) else {
                violations.push(format!(
                    "{label} names edge fixture {edge}, which does not exist"
                ));
                continue;
            };
            let exact_value = match crate::exact_schema_json::parse(&tree.files[*edge]) {
                Ok(value) => value,
                Err(error) => {
                    violations.push(format!("parse exact {edge}: {error}"));
                    continue;
                }
            };
            let before = violations.len();
            validate_exact_value_against_schema(
                &exact_value,
                exact_subschema,
                exact_schema,
                (*edge).to_string(),
                &mut violations,
            );
            if violations.len() == before {
                counts.edge += 1;
            }
            counts
                .subjects
                .push(json!({ "path": edge, "sha256": digest, "role": "edge_fixture" }));
        }

        for artifact in artifacts.iter().filter(|artifact| {
            artifact.schema_path == binding.schema_path
                && artifact.schema_pointer.as_deref() == binding.pointer
        }) {
            let bytes = fs::read(&artifact.file)
                .map_err(|error| format!("read {}: {error}", artifact.file.display()))?;
            let value = crate::exact_schema_json::parse(&bytes)
                .map_err(|error| format!("parse {}: {error}", artifact.file.display()))?;
            let location = format!(
                "{}{}",
                artifact.file.display(),
                artifact.subject_pointer.as_deref().unwrap_or_default()
            );
            let subject = match artifact.subject_pointer.as_deref() {
                None => Some(&value),
                Some(pointer) => value.pointer(pointer),
            };
            let Some(subject) = subject else {
                violations.push(format!("{location} does not resolve to a subject"));
                continue;
            };
            let before = violations.len();
            validate_exact_value_against_schema(
                subject,
                exact_subschema,
                exact_schema,
                location.clone(),
                &mut violations,
            );
            if violations.len() == before {
                counts.artifacts += 1;
            }
            counts
                .subjects
                .push(json!({ "path": location, "sha256": sha256(&bytes), "role": "artifact" }));
        }

        let disposition = match &binding.corpus {
            Corpus::Exempt(reason) => {
                summary.push(format!("{label}: exempt ({reason})"));
                json!({ "state": "exempt", "reason": reason })
            }
            Corpus::Authority(authority) => {
                let state = if counts.artifacts > 0 {
                    "artifact_validated"
                } else {
                    "authority_only"
                };
                summary.push(format!(
                    "{label}: {state}, {} live artifact(s) validated ({authority})",
                    counts.artifacts
                ));
                json!({ "state": state, "authority": authority })
            }
            Corpus::RuntimeOnly(route) => {
                let state = if counts.artifacts > 0 {
                    "artifact_validated"
                } else {
                    "not_run"
                };
                summary.push(format!(
                    "{label}: runtime-only, {} live artifact(s) validated{}",
                    counts.artifacts,
                    if counts.artifacts == 0 {
                        " (not_run: pass --artifact from a live run)"
                    } else {
                        ""
                    }
                ));
                json!({ "state": state, "route": route })
            }
            Corpus::FileName(_) | Corpus::Paths(_) | Corpus::CommandSpecs { .. } => {
                // A corpus rule that binds nothing is a sweep that did not run.
                if counts.discovered == 0 {
                    violations.push(format!("{label} bound no committed producer subject"));
                }
                summary.push(format!(
                    "{label}: {}/{} producer subjects valid, {} edge fixture(s), {} excluded stimulus, {} live artifact(s)",
                    counts.validated, counts.discovered, counts.edge, counts.excluded, counts.artifacts
                ));
                json!({ "state": if counts.discovered > 0 && counts.validated == counts.discovered { "corpus_validated" } else { "failed" } })
            }
        };
        rows.push(json!({
            "schema": binding.schema_path,
            "subschema": binding.pointer,
            "schema_sha256": schema_digest,
            "disposition": disposition,
            "producer_subjects_discovered": counts.discovered,
            "producer_subjects_valid": counts.validated,
            "edge_fixtures_valid": counts.edge,
            "excluded_stimulus": counts.excluded,
            "live_artifacts_valid": counts.artifacts,
            "subjects": counts.subjects,
        }));
    }

    // An artifact no row claims would otherwise be dropped without a trace,
    // and a mistyped schema path would read as a clean run.
    for artifact in artifacts {
        let claimed = bindings.iter().any(|binding| {
            artifact.schema_path == binding.schema_path
                && artifact.schema_pointer.as_deref() == binding.pointer
        });
        if !claimed {
            violations.push(format!(
                "--artifact {} names {}{}, which no sweep row validates",
                artifact.file.display(),
                artifact.schema_path,
                artifact
                    .schema_pointer
                    .as_deref()
                    .map(|pointer| format!("#{pointer}"))
                    .unwrap_or_default()
            ));
        }
    }

    let rows = Value::Array(rows);
    let digest = sha256(rows.to_string().as_bytes());
    let packet = json!({
        "schema_version": "0.1",
        "kind": "schema_producer_sweep",
        "commit": tree.commit,
        "validator": "xtask/src/verification_contracts.rs validate_value_against_schema",
        "published_schemas": inventory,
        "rows": rows,
        "rows_sha256": digest,
        "status": if violations.is_empty() { "pass" } else { "fail" },
        "violations": violations,
    });
    Ok(SweepReport {
        packet,
        summary,
        violations,
        digest,
    })
}

fn row_label(schema_path: &str, pointer: Option<&str>) -> String {
    match pointer {
        None => schema_path.to_string(),
        Some(pointer) => format!("{schema_path}#{pointer}"),
    }
}

/// Summary counts from the required-gate corpus pass (#3919).
pub(crate) struct VerificationCorpusGateSummary {
    pub summary_lines: Vec<String>,
    pub producer_discovered: usize,
    pub producer_validated: usize,
    pub edge_validated: usize,
}

/// Whether a hand-maintained contract row's subjects are owned by the corpus
/// binding table rather than a per-row fixture path.
pub(crate) fn contract_subjects_owned_by_corpus_gate(
    schema_path: &str,
    schema_pointer: Option<&str>,
) -> bool {
    if schema_path == "schemas/ripr/executed-control.schema.json"
        && schema_pointer == Some("/$defs/packet")
    {
        // The binding row covers committed producer goldens; the design corpus
        // in `fixtures/executed-control-contract/corpus.json` stays on the
        // supplemental CONTRACT table until it is derived by rule (#3919).
        return false;
    }
    VERIFICATION_CORPUS_BINDINGS.iter().any(|binding| {
        binding.schema_path == schema_path
            && binding.pointer == schema_pointer
            && matches!(
                binding.corpus,
                Corpus::FileName(_) | Corpus::Paths(_) | Corpus::CommandSpecs { .. }
            )
    })
}

/// Validate every committed producer document the binding table claims on the
/// working tree, using the same rules as `schema-producer-sweep --worktree`.
pub(crate) fn verification_corpus_gate_check(
    root: &Path,
) -> Result<VerificationCorpusGateSummary, String> {
    let tree = load_worktree(root)?;
    let report = sweep(&tree, VERIFICATION_CORPUS_BINDINGS, &[])?;
    let rows = report
        .packet
        .get("rows")
        .and_then(Value::as_array)
        .ok_or("corpus gate report missing rows")?;
    let mut producer_discovered = 0usize;
    let mut producer_validated = 0usize;
    let mut edge_validated = 0usize;
    for row in rows {
        producer_discovered += row
            .get("producer_subjects_discovered")
            .and_then(Value::as_u64)
            .unwrap_or(0) as usize;
        producer_validated += row
            .get("producer_subjects_valid")
            .and_then(Value::as_u64)
            .unwrap_or(0) as usize;
        edge_validated += row
            .get("edge_fixtures_valid")
            .and_then(Value::as_u64)
            .unwrap_or(0) as usize;
    }
    if report.violations.is_empty() {
        Ok(VerificationCorpusGateSummary {
            summary_lines: report.summary,
            producer_discovered,
            producer_validated,
            edge_validated,
        })
    } else {
        Err(format!(
            "verification corpus gate failed:\n{}",
            report
                .violations
                .iter()
                .map(|violation| format!("- {violation}"))
                .collect::<Vec<_>>()
                .join("\n")
        ))
    }
}

/// The subjects `corpus` binds in one committed document, with locations.
fn corpus_subjects<'a>(corpus: &Corpus, path: &str, value: &'a Value) -> Vec<(String, &'a Value)> {
    match corpus {
        Corpus::FileName(name) if file_name(path) == *name => vec![(path.to_string(), value)],
        Corpus::Paths(paths) if paths.contains(&path) => vec![(path.to_string(), value)],
        Corpus::CommandSpecs { verify } => {
            let mut subjects = Vec::new();
            collect_command_specs(value, path.to_string(), *verify, &mut subjects);
            subjects
        }
        _ => Vec::new(),
    }
}

fn collect_command_specs<'a>(
    value: &'a Value,
    location: String,
    verify: bool,
    subjects: &mut Vec<(String, &'a Value)>,
) {
    match value {
        Value::Object(object) => {
            for (key, child) in object {
                let child_location = format!("{location}/{key}");
                if key == "command_specs"
                    && let Some(specs) = child.as_object()
                {
                    for (role, spec) in specs {
                        // A null role is a role not offered: the evidence
                        // record writes `null` for a non-actionable item
                        // (#14385). A GapRecord carries each role as a
                        // non-empty list of specs (it omits an empty one), so
                        // every listed spec is a subject. An empty list, like
                        // any other non-object, is one subject and fails.
                        if (role == "verify") != verify || spec.is_null() {
                            continue;
                        }
                        match spec.as_array().filter(|listed| !listed.is_empty()) {
                            Some(listed) => {
                                subjects.extend(listed.iter().enumerate().map(|(index, item)| {
                                    (format!("{child_location}/{role}/{index}"), item)
                                }))
                            }
                            None => subjects.push((format!("{child_location}/{role}"), spec)),
                        }
                    }
                    continue;
                }
                collect_command_specs(child, child_location, verify, subjects);
            }
        }
        Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                collect_command_specs(item, format!("{location}/{index}"), verify, subjects);
            }
        }
        _ => {}
    }
}

fn corpus_subjects_exact<'a>(
    corpus: &Corpus,
    path: &str,
    value: &'a ExactValue,
) -> Vec<(String, &'a ExactValue)> {
    match corpus {
        Corpus::FileName(name) if file_name(path) == *name => vec![(path.to_string(), value)],
        Corpus::Paths(paths) if paths.contains(&path) => vec![(path.to_string(), value)],
        Corpus::CommandSpecs { verify } => {
            let mut subjects = Vec::new();
            collect_command_specs_exact(value, path.to_string(), *verify, &mut subjects);
            subjects
        }
        _ => Vec::new(),
    }
}

fn collect_command_specs_exact<'a>(
    value: &'a ExactValue,
    location: String,
    verify: bool,
    subjects: &mut Vec<(String, &'a ExactValue)>,
) {
    match value {
        ExactValue::Object(object) => {
            for (key, child) in object {
                let child_location = format!("{location}/{key}");
                if key == "command_specs"
                    && let Some(specs) = child.as_object()
                {
                    for (role, spec) in specs {
                        if (role == "verify") != verify || matches!(spec, ExactValue::Null) {
                            continue;
                        }
                        match spec {
                            ExactValue::Array(listed) if !listed.is_empty() => {
                                subjects.extend(listed.iter().enumerate().map(|(index, item)| {
                                    (format!("{child_location}/{role}/{index}"), item)
                                }))
                            }
                            _ => subjects.push((format!("{child_location}/{role}"), spec)),
                        }
                    }
                    continue;
                }
                collect_command_specs_exact(child, child_location, verify, subjects);
            }
        }
        ExactValue::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                collect_command_specs_exact(item, format!("{location}/{index}"), verify, subjects);
            }
        }
        _ => {}
    }
}

/// Cheap shape filter for a possible unbound producer. Numeric and compound
/// constants are deliberately deferred to exact_lookalike, which uses the
/// original bytes and fails closed when equality cannot be established.
fn possible_lookalike(binding: &Binding, schema: &Value, path: &str, value: &Value) -> bool {
    if binding.pointer.is_some()
        || matches!(binding.corpus, Corpus::Exempt(_))
        || binding.edge_fixtures.contains(&path)
    {
        return false;
    }
    let (Some(object), Some(properties)) = (
        value.as_object(),
        schema.get("properties").and_then(Value::as_object),
    ) else {
        return false;
    };
    let constants_match = properties
        .iter()
        .all(|(key, property)| match property.get("const") {
            Some(expected)
                if expected.is_number() || expected.is_object() || expected.is_array() =>
            {
                true
            }
            Some(expected) => object.get(key) == Some(expected),
            None => true,
        });
    let required_present = schema
        .get("required")
        .and_then(Value::as_array)
        .is_some_and(|required| {
            required
                .iter()
                .filter_map(Value::as_str)
                .all(|key| object.contains_key(key))
        });
    constants_match && required_present
}

fn exact_lookalike(schema: &ExactValue, value: &ExactValue) -> Result<bool, String> {
    let (Some(object), Some(properties)) = (
        value.as_object(),
        schema.get("properties").and_then(ExactValue::as_object),
    ) else {
        return Ok(false);
    };
    for (key, property) in properties {
        if let Some(expected) = property.get("const") {
            let Some(actual) = object.get(key) else {
                return Ok(false);
            };
            if !exact_schema_values_equal(actual, expected)? {
                return Ok(false);
            }
        }
    }
    Ok(schema
        .get("required")
        .and_then(ExactValue::as_array)
        .is_some_and(|required| {
            required
                .iter()
                .filter_map(ExactValue::as_str)
                .all(|key| object.contains_key(key))
        }))
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// The `.json` blobs of one commit: the sweep's only input besides
/// `--artifact` files.
struct CandidateTree {
    commit: String,
    files: BTreeMap<String, Vec<u8>>,
}

/// Read every `.json` blob of `rev` in `root` through one `git archive`, so
/// nothing untracked or uncommitted can reach the sweep.
fn load_tree(root: &Path, rev: &str) -> Result<CandidateTree, String> {
    let commit = git(
        root,
        &["rev-parse", "--verify", &format!("{rev}^{{commit}}")],
    )?;
    let commit = String::from_utf8_lossy(&commit).trim().to_string();
    archive_json_blobs(root, &commit, commit.clone())
}

/// Snapshot the working tree (HEAD plus every uncommitted, non-ignored change)
/// into a tree object through a private index, so the user's index is never
/// touched, then read it through the same `git archive` path as a commit.
fn load_worktree(root: &Path) -> Result<CandidateTree, String> {
    let index = root.join("target/ripr/schema-sweep-worktree.index");
    if let Some(parent) = index.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("create {}: {error}", parent.display()))?;
    }
    let _ = fs::remove_file(&index);
    let index_text = index.to_string_lossy().into_owned();
    let envs = [("GIT_INDEX_FILE", index_text.as_str())];
    let run = |args: &[&str]| -> Result<Vec<u8>, String> {
        let args: Vec<String> = args.iter().map(|arg| (*arg).to_string()).collect();
        crate::run::capture_process_output_in("git", &args, Some(root), &[], &[], &envs)
            .map_err(|error| error.message)
    };
    let snapshot = (|| {
        run(&["read-tree", "HEAD"])?;
        run(&["add", "-A", "--", "."])?;
        run(&["write-tree"])
    })();
    let _ = fs::remove_file(&index);
    let tree = String::from_utf8_lossy(&snapshot?).trim().to_string();
    archive_json_blobs(root, &tree, format!("worktree-tree:{tree}"))
}

fn archive_json_blobs(root: &Path, tree_ish: &str, label: String) -> Result<CandidateTree, String> {
    let commit = label;
    let archive = git(
        root,
        &[
            "archive",
            "--format=tar",
            tree_ish,
            "--",
            ":(glob)**/*.json",
        ],
    )?;
    let mut files = BTreeMap::new();
    let mut entries = tar::Archive::new(archive.as_slice());
    for entry in entries
        .entries()
        .map_err(|error| format!("read git archive of {commit}: {error}"))?
    {
        let mut entry = entry.map_err(|error| format!("read git archive of {commit}: {error}"))?;
        if !entry.header().entry_type().is_file() {
            continue;
        }
        let path = entry
            .path()
            .map_err(|error| format!("read git archive path: {error}"))?
            .to_string_lossy()
            .replace('\\', "/");
        let mut bytes = Vec::new();
        entry
            .read_to_end(&mut bytes)
            .map_err(|error| format!("read {path} from {commit}: {error}"))?;
        files.insert(path, bytes);
    }
    Ok(CandidateTree { commit, files })
}

fn git(root: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let args: Vec<String> = args.iter().map(|arg| (*arg).to_string()).collect();
    crate::run::capture_process_output_in("git", &args, Some(root), &[], &[], &[])
        .map_err(|error| error.message)
}

/// Parse committed documents outside `schemas/`. A malformed file selected by
/// a path or filename binding is a failed producer, not a missing subject.
/// Other files rejected by serde_json (including JSONC stimulus and numbers
/// outside its finite range) cannot be classified as unbound lookalikes.
struct CommittedDocuments {
    parsed: BTreeMap<String, (Value, String)>,
    malformed: BTreeMap<String, (String, String)>,
}

fn committed_documents(tree: &CandidateTree, bindings: &[Binding]) -> CommittedDocuments {
    let mut documents = BTreeMap::new();
    let mut malformed = BTreeMap::new();
    for (path, bytes) in tree
        .files
        .iter()
        .filter(|(path, _)| !path.starts_with(SCHEMAS_PREFIX))
    {
        match serde_json::from_slice::<Value>(bytes) {
            Ok(value) => {
                documents.insert(path.clone(), (value, sha256(bytes)));
            }
            Err(error)
                if bindings.iter().any(|binding| {
                    corpus_binds_path(&binding.corpus, path)
                        && !binding
                            .excluded
                            .iter()
                            .any(|(prefix, _)| path.starts_with(prefix))
                }) =>
            {
                malformed.insert(path.clone(), (sha256(bytes), error.to_string()));
            }
            Err(_) => {}
        }
    }
    CommittedDocuments {
        parsed: documents,
        malformed,
    }
}

fn corpus_binds_path(corpus: &Corpus, path: &str) -> bool {
    match corpus {
        Corpus::FileName(name) => file_name(path) == *name,
        Corpus::Paths(paths) => paths.contains(&path),
        _ => false,
    }
}

fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{temp_dir, write};

    const EXAMPLE_SCHEMA: &str = "schemas/ripr/example.schema.json";

    /// A closed schema with the two things the sweep keys on: a `const`
    /// discriminator and required fields.
    fn example_root() -> PathBuf {
        let root = temp_dir("schema-producer-sweep");
        write(
            &root.join(EXAMPLE_SCHEMA),
            r#"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "$id": "https://example.invalid/example.schema.json",
  "type": "object",
  "additionalProperties": false,
  "required": ["schema_version", "status"],
  "properties": {
    "schema_version": { "const": "0.1" },
    "status": { "enum": ["pass", "fail"] }
  }
}"#,
        );
        root
    }

    fn binding(corpus: Corpus, excluded: &'static [(&'static str, &'static str)]) -> Binding {
        Binding {
            schema_path: EXAMPLE_SCHEMA,
            pointer: None,
            corpus,
            edge_fixtures: &[],
            excluded,
        }
    }

    /// Commit everything under `root` except `live.json`, which stands for a
    /// per-run artifact outside the candidate.
    fn commit(root: &Path) -> Result<(), String> {
        for args in [
            vec!["init", "-q"],
            vec!["add", "-A", "--", ".", ":(exclude)live.json"],
            vec![
                "-c",
                "user.name=sweep",
                "-c",
                "user.email=sweep@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "candidate",
            ],
        ] {
            git(root, &args)?;
        }
        Ok(())
    }

    fn sweep_committed(
        root: &Path,
        bindings: &[Binding],
        artifacts: &[Artifact],
    ) -> Result<SweepReport, String> {
        commit(root)?;
        sweep(&load_tree(root, "HEAD")?, bindings, artifacts)
    }

    fn run(
        root: &Path,
        bindings: &[Binding],
        artifacts: &[Artifact],
    ) -> Result<SweepReport, String> {
        let report = sweep_committed(root, bindings, artifacts);
        let _ = fs::remove_dir_all(root);
        report
    }

    #[test]
    fn unbound_numeric_const_lookalikes_use_exact_values() -> Result<(), String> {
        for (number, expect_lookalike) in [
            ("1", true),
            ("1.0", true),
            ("1e0", true),
            ("1.5", false),
            ("1.00000000000000001", false),
            ("\"1\"", false),
        ] {
            let schema =
                include_bytes!("../../schemas/badges/shields-endpoint.schema.json").to_vec();
            let tree = CandidateTree {
                commit: "fixture".into(),
                files: BTreeMap::from([
                    (EXAMPLE_SCHEMA.into(), schema),
                    ("bound.json".into(), br#"{"schemaVersion":1,"label":"x","message":"x","color":"blue"}"#.to_vec()),
                    ("unbound.json".into(), format!(r#"{{"schemaVersion":{number},"label":"x","message":"x","color":"blue"}}"#).into_bytes()),
                ]),
            };
            let report = sweep(&tree, &[binding(Corpus::Paths(&["bound.json"]), &[])], &[])?;
            assert_eq!(
                report
                    .violations
                    .iter()
                    .any(|item| item.contains("unbound.json looks like")),
                expect_lookalike,
                "{number}: {:?}",
                report.violations
            );
        }
        Ok(())
    }

    #[test]
    fn unbound_lookalike_comparison_fails_closed_on_unsupported_numbers() -> Result<(), String> {
        let schema = include_bytes!("../../schemas/badges/shields-endpoint.schema.json").to_vec();
        let tree = CandidateTree {
            commit: "fixture".into(),
            files: BTreeMap::from([
                (EXAMPLE_SCHEMA.into(), schema),
                (
                    "bound.json".into(),
                    br#"{"schemaVersion":1,"label":"x","message":"x","color":"blue"}"#.to_vec(),
                ),
                (
                    "unbound.json".into(),
                    br#"{"schemaVersion":1e300,"label":"x","message":"x","color":"blue"}"#.to_vec(),
                ),
            ]),
        };
        let report = sweep(&tree, &[binding(Corpus::Paths(&["bound.json"]), &[])], &[])?;
        assert!(
            report
                .violations
                .iter()
                .any(|item| item.contains("cannot determine exact lookalike")),
            "{:?}",
            report.violations
        );
        Ok(())
    }

    #[test]
    fn exclusions_count_only_matching_lookalikes_and_bound_subjects() -> Result<(), String> {
        let schema = include_bytes!("../../schemas/badges/shields-endpoint.schema.json").to_vec();
        let tree = CandidateTree {
            commit: "fixture".into(),
            files: BTreeMap::from([
                (EXAMPLE_SCHEMA.into(), schema),
                (
                    "bound.json".into(),
                    br#"{"schemaVersion":1,"label":"x","message":"x","color":"blue"}"#.to_vec(),
                ),
                (
                    "excluded/bound.json".into(),
                    br#"{"schemaVersion":1.5,"label":"x","message":"x","color":"blue"}"#.to_vec(),
                ),
                (
                    "excluded/match.json".into(),
                    br#"{"schemaVersion":1.0,"label":"x","message":"x","color":"blue"}"#.to_vec(),
                ),
                (
                    "excluded/mismatch.json".into(),
                    br#"{"schemaVersion":1.5,"label":"x","message":"x","color":"blue"}"#.to_vec(),
                ),
            ]),
        };
        let report = sweep(
            &tree,
            &[binding(
                Corpus::Paths(&["bound.json", "excluded/bound.json"]),
                &[("excluded/", "stimulus")],
            )],
            &[],
        )?;
        assert!(report.violations.is_empty(), "{:?}", report.violations);
        assert_eq!(report.packet["rows"][0]["excluded_stimulus"], 2);
        Ok(())
    }

    #[test]
    fn serde_rejected_unbound_documents_cannot_be_classified() {
        let bytes = br#"{"schemaVersion":1e400,"label":"x","message":"x","color":"blue"}"#;
        let tree = CandidateTree {
            commit: "fixture".into(),
            files: BTreeMap::from([
                ("bound.json".into(), bytes.to_vec()),
                ("unbound.json".into(), bytes.to_vec()),
            ]),
        };
        let documents = committed_documents(&tree, &[binding(Corpus::Paths(&["bound.json"]), &[])]);
        assert!(documents.malformed.contains_key("bound.json"));
        assert!(!documents.parsed.contains_key("unbound.json"));
        assert!(!documents.malformed.contains_key("unbound.json"));
    }

    #[test]
    fn nested_numeric_constants_have_mathematical_lookalike_equality() -> Result<(), String> {
        let schema = crate::exact_schema_json::parse(
            br#"{"required":["k"],"properties":{"k":{"const":{"v":[1,0]}}}}"#,
        )?;
        for (input, expected) in [
            (r#"{"k":{"v":[1.0,-0.0]}}"#, true),
            (r#"{"k":{"v":[1.00000000000000001,0]}}"#, false),
            (r#"{"k":{"v":["1",0]}}"#, false),
        ] {
            let value = crate::exact_schema_json::parse(input.as_bytes())?;
            assert_eq!(exact_lookalike(&schema, &value)?, expected, "{input}");
        }
        Ok(())
    }

    #[test]
    fn sweep_validates_original_decimal_bytes() -> Result<(), String> {
        for (number, valid) in [("1.0", true), ("1.00000000000000001", false)] {
            let tree = CandidateTree {
                commit: "fixture".into(),
                files: BTreeMap::from([
                    (EXAMPLE_SCHEMA.into(), br#"{"type":"integer"}"#.to_vec()),
                    ("fixtures/example.json".into(), number.as_bytes().to_vec()),
                ]),
            };
            let report = sweep(
                &tree,
                &[binding(Corpus::FileName("example.json"), &[])],
                &[],
            )?;
            assert_eq!(
                report.violations.is_empty(),
                valid,
                "{number}: {:?}",
                report.violations
            );
        }
        Ok(())
    }

    #[test]
    fn sweep_selects_exact_nested_producer_and_artifact_values() -> Result<(), String> {
        let root = temp_dir("schema-exact-artifact");
        let artifact = root.join("live.json");
        let tree = CandidateTree {
            commit: "fixture".into(),
            files: BTreeMap::from([
                (EXAMPLE_SCHEMA.into(), br#"{"type":"integer"}"#.to_vec()),
                (
                    "producer.json".into(),
                    br#"{"command_specs":{"verify":1.00000000000000001}}"#.to_vec(),
                ),
            ]),
        };
        let bindings = [binding(Corpus::CommandSpecs { verify: true }, &[])];
        write(&artifact, r#"{"a/b":[1.00000000000000001]}"#);
        let artifacts = [Artifact {
            schema_path: EXAMPLE_SCHEMA.into(),
            schema_pointer: None,
            file: artifact,
            subject_pointer: Some("/a~1b/0".into()),
        }];
        let report = sweep(&tree, &bindings, &artifacts)?;
        let _ = fs::remove_dir_all(root);
        assert_eq!(
            report
                .violations
                .iter()
                .filter(|item| item.contains("expected type integer"))
                .count(),
            2,
            "{:?}",
            report.violations
        );
        Ok(())
    }

    #[test]
    fn a_valid_bound_producer_document_is_counted_as_validated() -> Result<(), String> {
        let root = example_root();
        write(
            &root.join("fixtures/a/expected/example.json"),
            r#"{"schema_version":"0.1","status":"pass"}"#,
        );
        let report = run(
            &root,
            &[binding(Corpus::FileName("example.json"), &[])],
            &[],
        )?;
        if !report.violations.is_empty() {
            return Err(format!("unexpected violations: {:?}", report.violations));
        }
        let row = &report.packet["rows"][0];
        if row["producer_subjects_discovered"] != 1 || row["producer_subjects_valid"] != 1 {
            return Err(format!("expected one validated subject: {row}"));
        }
        if row["disposition"]["state"] != "corpus_validated" {
            return Err(format!("expected corpus_validated: {row}"));
        }
        Ok(())
    }

    #[test]
    fn a_bound_document_missing_a_required_field_fails_even_though_it_no_longer_looks_alike()
    -> Result<(), String> {
        // Binding is by file name, not by shape, so a producer that drops a
        // required field cannot make its own golden fall out of the sweep.
        let root = example_root();
        write(
            &root.join("fixtures/a/expected/example.json"),
            r#"{"schema_version":"0.1"}"#,
        );
        let report = run(
            &root,
            &[binding(Corpus::FileName("example.json"), &[])],
            &[],
        )?;
        if !report
            .violations
            .iter()
            .any(|violation| violation.contains("status"))
        {
            return Err(format!(
                "the missing required field was not reported: {:?}",
                report.violations
            ));
        }
        if report.packet["rows"][0]["disposition"]["state"] != "failed" {
            return Err("a failed subject must not leave the row corpus_validated".to_string());
        }
        Ok(())
    }

    #[test]
    fn malformed_bound_producer_json_fails_with_its_committed_path() -> Result<(), String> {
        for corpus in [
            Corpus::FileName("example.json"),
            Corpus::Paths(&["fixtures/a/expected/example.json"]),
        ] {
            let root = example_root();
            write(
                &root.join("fixtures/a/expected/example.json"),
                r#"{"schema_version":"0.1","status":"pass""#,
            );
            let report = run(&root, &[binding(corpus, &[])], &[])?;
            let row = &report.packet["rows"][0];
            if row["disposition"]["state"] != "failed"
                || row["producer_subjects_discovered"] != 1
                || row["producer_subjects_valid"] != 0
                || !report.violations.iter().any(|violation| {
                    violation.contains("fixtures/a/expected/example.json")
                        && violation.contains("parse")
                })
            {
                return Err(format!(
                    "malformed bound producer escaped the sweep: {row}; {:?}",
                    report.violations
                ));
            }
        }
        Ok(())
    }

    #[test]
    fn null_command_spec_roles_are_roles_not_offered() -> Result<(), String> {
        for (role, verify) in [("verify", true), ("receipt", false)] {
            let root = example_root();
            write(
                &root.join("fixtures/a/expected/packet.json"),
                &format!(r#"{{"command_specs":{{"{role}":null}}}}"#),
            );
            let report = run(&root, &[binding(Corpus::CommandSpecs { verify }, &[])], &[])?;
            let row = &report.packet["rows"][0];
            if row["producer_subjects_discovered"] != 0
                || report
                    .violations
                    .iter()
                    .any(|violation| violation.contains("packet.json/command_specs"))
            {
                return Err(format!(
                    "null {role} role was validated as a spec: {row}; {:?}",
                    report.violations
                ));
            }
        }
        Ok(())
    }

    /// A GapRecord lists each role's specs (`{"verify": [spec, ...]}`): each
    /// listed spec is a subject of its own, so a bad entry fails at its index.
    /// An empty list is never written by a GapRecord and still fails.
    #[test]
    fn listed_command_spec_roles_are_validated_per_entry() -> Result<(), String> {
        for (role, verify) in [("verify", true), ("receipt", false)] {
            let root = example_root();
            write(
                &root.join("fixtures/a/expected/packet.json"),
                &format!(r#"{{"command_specs":{{"{role}":["x","y"]}}}}"#),
            );
            let report = run(&root, &[binding(Corpus::CommandSpecs { verify }, &[])], &[])?;
            let row = &report.packet["rows"][0];
            let at_entry = |index: usize| {
                report.violations.iter().any(|violation| {
                    violation.contains(&format!("packet.json/command_specs/{role}/{index}"))
                })
            };
            if row["producer_subjects_discovered"] != 2 || !at_entry(0) || !at_entry(1) {
                return Err(format!(
                    "listed {role} specs were not validated per entry: {row}; {:?}",
                    report.violations
                ));
            }
            let root = example_root();
            write(
                &root.join("fixtures/a/expected/packet.json"),
                &format!(r#"{{"command_specs":{{"{role}":[]}}}}"#),
            );
            let report = run(&root, &[binding(Corpus::CommandSpecs { verify }, &[])], &[])?;
            let row = &report.packet["rows"][0];
            if row["producer_subjects_discovered"] != 1
                || !report.violations.iter().any(|violation| {
                    violation.contains(&format!("packet.json/command_specs/{role}"))
                })
            {
                return Err(format!(
                    "an empty {role} list escaped the sweep: {row}; {:?}",
                    report.violations
                ));
            }
        }
        Ok(())
    }

    #[test]
    fn non_object_command_spec_roles_fail_in_both_binding_rows() -> Result<(), String> {
        for (role, verify) in [("verify", true), ("build", false)] {
            let root = example_root();
            write(
                &root.join("fixtures/a/expected/packet.json"),
                &format!(r#"{{"command_specs":{{"{role}":"x"}}}}"#),
            );
            let report = run(&root, &[binding(Corpus::CommandSpecs { verify }, &[])], &[])?;
            let row = &report.packet["rows"][0];
            if row["disposition"]["state"] != "failed"
                || row["producer_subjects_discovered"] != 1
                || row["producer_subjects_valid"] != 0
                || !report.violations.iter().any(|violation| {
                    violation.contains(&format!("packet.json/command_specs/{role}"))
                })
            {
                return Err(format!(
                    "non-object {role} spec escaped the sweep: {row}; {:?}",
                    report.violations
                ));
            }
        }
        Ok(())
    }

    #[test]
    fn an_unbound_lookalike_fails_until_bound_or_excluded() -> Result<(), String> {
        let root = example_root();
        write(
            &root.join("fixtures/a/expected/example.json"),
            r#"{"schema_version":"0.1","status":"pass"}"#,
        );
        write(
            &root.join("fixtures/a/inputs/renamed.json"),
            r#"{"schema_version":"0.1","status":"pass"}"#,
        );
        let unbound = sweep_committed(
            &root,
            &[binding(Corpus::FileName("example.json"), &[])],
            &[],
        )?;
        if !unbound
            .violations
            .iter()
            .any(|violation| violation.contains("fixtures/a/inputs/renamed.json"))
        {
            let _ = fs::remove_dir_all(&root);
            return Err(format!(
                "the renamed lookalike was not reported: {:?}",
                unbound.violations
            ));
        }
        let excluded = run(
            &root,
            &[binding(
                Corpus::FileName("example.json"),
                &[("fixtures/a/inputs/", "stimulus")],
            )],
            &[],
        )?;
        if !excluded.violations.is_empty() || excluded.packet["rows"][0]["excluded_stimulus"] != 1 {
            return Err(format!(
                "a reviewed exclusion must count, not fail: {}",
                excluded.packet
            ));
        }
        Ok(())
    }

    #[test]
    fn a_corpus_rule_that_binds_nothing_is_a_sweep_that_did_not_run() -> Result<(), String> {
        let root = example_root();
        let report = run(
            &root,
            &[binding(Corpus::FileName("example.json"), &[])],
            &[],
        )?;
        if !report
            .violations
            .iter()
            .any(|violation| violation.contains("bound no committed producer subject"))
        {
            return Err(format!("zero subjects passed: {:?}", report.violations));
        }
        Ok(())
    }

    #[test]
    fn a_published_schema_without_a_binding_fails() -> Result<(), String> {
        let root = example_root();
        let report = run(&root, &[], &[])?;
        if !report
            .violations
            .iter()
            .any(|violation| violation.contains("has no sweep binding"))
        {
            return Err(format!("an unbound schema passed: {:?}", report.violations));
        }
        Ok(())
    }

    #[test]
    fn runtime_only_rows_validate_supplied_artifacts_and_report_not_run_without_them()
    -> Result<(), String> {
        let root = example_root();
        let artifact = root.join("live.json");
        write(
            &artifact,
            r#"{"result":{"schema_version":"0.1","status":"maybe"}}"#,
        );
        let runtime = || binding(Corpus::RuntimeOnly("per-run bytes"), &[]);

        let not_run = sweep_committed(&root, &[runtime()], &[])?;
        if !not_run.violations.is_empty()
            || not_run.packet["rows"][0]["disposition"]["state"] != "not_run"
        {
            let _ = fs::remove_dir_all(&root);
            return Err(format!(
                "a runtime-only row without artifacts must be not_run: {}",
                not_run.packet
            ));
        }

        let supplied = run(
            &root,
            &[runtime()],
            &[Artifact {
                schema_path: EXAMPLE_SCHEMA.to_string(),
                schema_pointer: None,
                file: artifact.clone(),
                subject_pointer: Some("/result".to_string()),
            }],
        )?;
        if !supplied
            .violations
            .iter()
            .any(|violation| violation.contains("live.json/result"))
        {
            return Err(format!(
                "an invalid live artifact passed: {:?}",
                supplied.violations
            ));
        }
        Ok(())
    }

    #[test]
    fn authority_rows_report_artifact_validated_or_authority_only_and_fail_bad_artifacts()
    -> Result<(), String> {
        let root = example_root();
        let good = root.join("live.json");
        write(&good, r#"{"schema_version":"0.1","status":"pass"}"#);
        let authority = || binding(Corpus::Authority("named test"), &[]);
        let artifact = |file: &Path| Artifact {
            schema_path: EXAMPLE_SCHEMA.to_string(),
            schema_pointer: None,
            file: file.to_path_buf(),
            subject_pointer: None,
        };

        let none = sweep_committed(&root, &[authority()], &[])?;
        let state = |report: &SweepReport| report.packet["rows"][0]["disposition"]["state"].clone();
        if !none.violations.is_empty() || state(&none) != "authority_only" {
            let _ = fs::remove_dir_all(&root);
            return Err(format!(
                "no artifact must be authority_only: {}",
                none.packet
            ));
        }
        let ok = sweep_committed(&root, &[authority()], &[artifact(&good)])?;
        if !ok.violations.is_empty() || state(&ok) != "artifact_validated" {
            let _ = fs::remove_dir_all(&root);
            return Err(format!("a good artifact must validate: {}", ok.packet));
        }
        write(&good, r#"{"schema_version":"0.1","status":"maybe"}"#);
        let bad = run(&root, &[authority()], &[artifact(&good)])?;
        if bad.violations.is_empty() {
            return Err("a bad artifact on an authority row passed".to_string());
        }
        Ok(())
    }

    #[test]
    fn a_committed_lookalike_of_an_authority_row_fails_until_bound_or_excluded()
    -> Result<(), String> {
        let root = example_root();
        write(
            &root.join("fixtures/x/attempt.json"),
            r#"{"schema_version":"0.1","status":"maybe"}"#,
        );
        let report = run(&root, &[binding(Corpus::Authority("named test"), &[])], &[])?;
        if !report
            .violations
            .iter()
            .any(|violation| violation.contains("fixtures/x/attempt.json"))
        {
            return Err(format!(
                "a committed lookalike was silently skipped: {:?}",
                report.violations
            ));
        }
        Ok(())
    }

    #[test]
    fn the_sweep_reads_the_commit_not_the_working_tree() -> Result<(), String> {
        let root = example_root();
        let golden = root.join("fixtures/a/expected/example.json");
        write(&golden, r#"{"schema_version":"0.1","status":"pass"}"#);
        commit(&root)?;
        // After the commit: the tracked golden is broken in the working tree
        // and an untracked lookalike appears. Neither is candidate bytes.
        write(&golden, r#"{"schema_version":"0.1"}"#);
        write(
            &root.join("rc.json"),
            r#"{"schema_version":"0.1","status":"pass"}"#,
        );
        let tree = load_tree(&root, "HEAD");
        let _ = fs::remove_dir_all(&root);
        let tree = tree?;
        let report = sweep(
            &tree,
            &[binding(Corpus::FileName("example.json"), &[])],
            &[],
        )?;
        if !report.violations.is_empty() || report.packet["commit"] != tree.commit.as_str() {
            return Err(format!(
                "working-tree bytes reached the sweep: {:?}",
                report.violations
            ));
        }
        if tree.files.contains_key("rc.json") {
            return Err("an untracked file was read as candidate bytes".to_string());
        }
        Ok(())
    }

    #[test]
    fn the_worktree_snapshot_sees_uncommitted_edits_and_new_files() -> Result<(), String> {
        let root = example_root();
        let golden = root.join("fixtures/a/expected/example.json");
        write(&golden, r#"{"schema_version":"0.1","status":"pass"}"#);
        commit(&root)?;
        // Positive: the committed tree is clean.
        let clean = load_worktree(&root).and_then(|tree| {
            sweep(
                &tree,
                &[binding(Corpus::FileName("example.json"), &[])],
                &[],
            )
        });
        // Negative experiment (#12219): an uncommitted golden gains a member
        // the schema forbids, and a new untracked golden carries the same one.
        write(
            &golden,
            r#"{"schema_version":"0.1","status":"pass","conflicting_expressions":1}"#,
        );
        write(
            &root.join("fixtures/b/expected/example.json"),
            r#"{"schema_version":"0.1","status":"pass","extra":true}"#,
        );
        let tree = load_worktree(&root);
        let dirty = tree
            .as_ref()
            .map_err(Clone::clone)
            .and_then(|tree| sweep(tree, &[binding(Corpus::FileName("example.json"), &[])], &[]));
        let index_left_behind = root
            .join("target/ripr/schema-sweep-worktree.index")
            .exists();
        let _ = fs::remove_dir_all(&root);
        let clean = clean?;
        if !clean.violations.is_empty() {
            return Err(format!("clean worktree failed: {:?}", clean.violations));
        }
        let dirty = dirty?;
        let mentions = |needle: &str| dirty.violations.iter().any(|v| v.contains(needle));
        if !mentions("fixtures/a/expected/example.json")
            || !mentions("fixtures/b/expected/example.json")
        {
            return Err(format!(
                "uncommitted or untracked drift passed the worktree sweep: {:?}",
                dirty.violations
            ));
        }
        if index_left_behind {
            return Err("the private index was not removed".to_string());
        }
        Ok(())
    }

    #[test]
    fn an_untracked_json_file_is_in_the_trigger_inventory() -> Result<(), String> {
        let root = example_root();
        commit(&root)?;
        write(&root.join("fixtures/new/expected/check.json"), "{}");
        write(&root.join("target/ignored.json"), "{}");
        let untracked = untracked_paths(&root);
        let _ = fs::remove_dir_all(&root);
        let untracked = untracked?;
        if sweep_trigger(&untracked) != Some("fixtures/new/expected/check.json") {
            return Err(format!(
                "untracked golden missed the trigger: {untracked:?}"
            ));
        }
        Ok(())
    }

    #[test]
    fn worktree_flag_parses_and_refuses_commit_bound_modes() -> Result<(), String> {
        let ok = parse_args(&["--worktree".to_string()])?;
        if !ok.worktree {
            return Err("--worktree did not parse".to_string());
        }
        for args in [
            vec!["--worktree", "--rev", "HEAD"],
            vec!["--worktree", "--live-replay"],
        ] {
            let args: Vec<String> = args.into_iter().map(String::from).collect();
            if parse_args(&args).is_ok() {
                return Err(format!("{args:?} must be refused"));
            }
        }
        Ok(())
    }

    #[test]
    fn sweep_trigger_fires_for_schemas_json_and_the_sweep_source_only() {
        let hit = |p: &str| sweep_trigger(&[p.to_string()]).is_some();
        assert!(hit("schemas/ripr/check.schema.json"));
        assert!(hit("fixtures/x/expected/check.json"));
        assert!(hit("xtask/src/schema_producer_sweep.rs"));
        assert!(hit("xtask/src/verification_contracts.rs"));
        assert!(hit("xtask/src/exact_schema_json.rs"));
        assert!(!hit("crates/ripr/src/lib.rs"));
        assert!(!hit("docs/README.md"));
    }

    #[test]
    fn an_artifact_no_row_claims_fails_instead_of_being_dropped() -> Result<(), String> {
        let root = example_root();
        let artifact = root.join("live.json");
        write(&artifact, r#"{"schema_version":"0.1","status":"pass"}"#);
        let report = run(
            &root,
            &[binding(Corpus::RuntimeOnly("per-run bytes"), &[])],
            &[Artifact {
                schema_path: "schemas/ripr/exmaple.schema.json".to_string(),
                schema_pointer: None,
                file: artifact,
                subject_pointer: None,
            }],
        )?;
        if !report
            .violations
            .iter()
            .any(|violation| violation.contains("no sweep row validates"))
        {
            return Err(format!(
                "a mistyped artifact schema passed: {:?}",
                report.violations
            ));
        }
        Ok(())
    }

    #[test]
    fn artifact_arguments_parse_schema_and_subject_pointers() -> Result<(), String> {
        let parsed = parse_args(&[
            "--artifact".to_string(),
            "schemas/ripr/repair-assurance.schema.json#/$defs/execution_result=out.json#/result"
                .to_string(),
        ])?;
        if parsed.rev != "HEAD" {
            return Err(format!("--rev must default to HEAD, got {}", parsed.rev));
        }
        let [artifact] = parsed.artifacts.as_slice() else {
            return Err("expected one artifact".to_string());
        };
        if artifact.schema_pointer.as_deref() != Some("/$defs/execution_result")
            || artifact.subject_pointer.as_deref() != Some("/result")
            || artifact.file != Path::new("out.json")
        {
            return Err("pointers were not split from the paths".to_string());
        }
        for malformed in [
            vec!["--artifact"],
            vec!["--check"],
            vec!["--artifact", "no-separator"],
        ] {
            let args: Vec<String> = malformed.iter().map(|arg| (*arg).to_string()).collect();
            match parse_args(&args) {
                Err(error) if error == USAGE => {}
                Err(error) => {
                    return Err(format!(
                        "{malformed:?} failed with `{error}`, not the usage text"
                    ));
                }
                Ok(_) => return Err(format!("{malformed:?} was accepted")),
            }
        }
        Ok(())
    }

    /// The binding table and the published inventory must name the same set,
    /// so a new schema cannot ship without a sweep disposition and a renamed
    /// one cannot leave a binding that silently resolves nothing. This test
    /// deliberately stops at the table: validating the whole committed corpus
    /// is also enforced by `check-verification-contracts` on the working tree
    /// (#3919).
    #[test]
    fn the_binding_table_covers_exactly_the_published_inventory() -> Result<(), String> {
        let tree = load_tree(&crate::repo_root()?, "HEAD")?;
        let inventory: Vec<&String> = tree
            .files
            .keys()
            .filter(|path| path.starts_with(SCHEMAS_PREFIX))
            .collect();
        for schema_path in &inventory {
            if !VERIFICATION_CORPUS_BINDINGS
                .iter()
                .any(|binding| binding.schema_path == schema_path.as_str())
            {
                return Err(format!("{schema_path} has no sweep binding"));
            }
        }
        for binding in VERIFICATION_CORPUS_BINDINGS {
            if !inventory
                .iter()
                .any(|schema_path| schema_path.as_str() == binding.schema_path)
            {
                return Err(format!("binding names unpublished {}", binding.schema_path));
            }
        }
        Ok(())
    }

    #[test]
    fn native_muse_schema_sweep_keeps_synthetic_input_as_edge_only() -> Result<(), String> {
        let schema_path = "schemas/ripr/muse-plugin-eval.schema.json";
        let fixture_path = "tests/fixtures/verification/ripr/muse-plugin-eval.valid.json";
        let binding = VERIFICATION_CORPUS_BINDINGS
            .iter()
            .find(|binding| binding.schema_path == schema_path)
            .ok_or("Muse input schema has no sweep binding")?;
        assert!(matches!(binding.corpus, Corpus::Exempt(_)));
        assert_eq!(binding.edge_fixtures, &[fixture_path]);
        let tree = CandidateTree {
            commit: "synthetic-contract-test".to_string(),
            files: BTreeMap::from([
                (
                    schema_path.to_string(),
                    include_bytes!("../../schemas/ripr/muse-plugin-eval.schema.json").to_vec(),
                ),
                (
                    fixture_path.to_string(),
                    include_bytes!(
                        "../../tests/fixtures/verification/ripr/muse-plugin-eval.valid.json"
                    )
                    .to_vec(),
                ),
            ]),
        };
        let report = sweep(&tree, std::slice::from_ref(binding), &[])?;
        assert!(report.violations.is_empty(), "{:?}", report.violations);
        let row = &report.packet["rows"][0];
        assert_eq!(row["producer_subjects_discovered"], 0);
        assert_eq!(row["producer_subjects_valid"], 0);
        assert_eq!(row["edge_fixtures_valid"], 1);
        assert_eq!(row["disposition"]["state"], "exempt");
        assert_eq!(row["subjects"][0]["role"], "edge_fixture");
        assert!(!contract_subjects_owned_by_corpus_gate(schema_path, None));
        Ok(())
    }

    /// Exempt rows are only as good as the authority they name. Each named
    /// test or helper must still exist in its file and be cited by a binding's
    /// exemption reason, so deleting an authority fails here instead of
    /// leaving an exemption that points at nothing (#9561).
    #[test]
    fn exempt_rows_name_authorities_that_still_exist() -> Result<(), String> {
        // (name, is_test_fn, source). A helper must be defined and called; a
        // test fn must sit directly under `#[test]`.
        let pins: [(&str, bool, &str); 7] = [
            (
                "rehearsal_plan_producer_output_conforms_to_the_published_schema",
                true,
                include_str!("readiness_snapshot/tests.rs"),
            ),
            (
                "native_muse_fixture_routes_without_inventing_repair",
                true,
                include_str!("reports/dx_scoreboard/muse_plugin/tests.rs"),
            ),
            (
                "timeout_refusal_with_stashed_context_renders_input_context_at_generation_0_3",
                true,
                include_str!("../../crates/ripr/src/output/limited_check/tests.rs"),
            ),
            (
                "check_json_analysis_timeout_retains_requested_echo_and_bounded_recovery",
                true,
                include_str!("../../crates/ripr/tests/cli_smoke.rs"),
            ),
            (
                "assert_manifest_matches_published_schema",
                false,
                include_str!("../../crates/ripr/tests/python_repair_attempt.rs"),
            ),
            (
                "assert_result_matches_published_schema",
                false,
                include_str!("../../crates/ripr/tests/cli_smoke.rs"),
            ),
            (
                "capability_output_matches_the_published_schema",
                true,
                include_str!("../../crates/ripr/src/lsp/agent_protocol/tests.rs"),
            ),
        ];
        for (name, is_test, source) in pins {
            let defined = source.contains(&format!("fn {name}("));
            let live = if is_test {
                source
                    .lines()
                    .zip(source.lines().skip(1))
                    .any(|(attr, def)| {
                        attr.trim() == "#[test]"
                            && def.trim_start().starts_with(&format!("fn {name}("))
                    })
            } else {
                // Definition plus at least one call site.
                source.matches(&format!("{name}(")).count() >= 2
            };
            if !defined || !live {
                return Err(format!(
                    "named authority `{name}` no longer exists or is never run"
                ));
            }
            if !VERIFICATION_CORPUS_BINDINGS
                .iter()
                .any(|binding| match &binding.corpus {
                    Corpus::Exempt(reason) | Corpus::Authority(reason) => reason.contains(name),
                    _ => false,
                })
            {
                return Err(format!("no exempt binding cites authority `{name}`"));
            }
        }
        Ok(())
    }

    fn authority_binding_row_id(schema_path: &str, pointer: Option<&str>) -> String {
        match pointer {
            Some(pointer) => format!("{schema_path}#{pointer}"),
            None => schema_path.to_string(),
        }
    }

    #[test]
    fn every_authority_row_is_live_replayed_or_named_in_the_audit_doc() -> Result<(), String> {
        use std::collections::BTreeSet;

        use crate::schema_cut_replay::LIVE_REPLAY_AUTHORITY_BINDING_IDS;

        let audit = include_str!("../../docs/verification/schema-producer-audit.md");
        let section = audit
            .split("<!-- live-replay-authority-integration-only:start -->")
            .nth(1)
            .and_then(|rest| {
                rest.split("<!-- live-replay-authority-integration-only:end -->")
                    .next()
            })
            .ok_or(
                "docs/verification/schema-producer-audit.md is missing the \
                 live-replay-authority-integration-only markers",
            )?;
        let live: BTreeSet<&str> = LIVE_REPLAY_AUTHORITY_BINDING_IDS.iter().copied().collect();
        let mut integration_only = BTreeSet::new();
        for line in section.lines() {
            let line = line.trim();
            if !line.starts_with('|') || line.starts_with("| ---") {
                continue;
            }
            let cells: Vec<_> = line
                .split('|')
                .map(str::trim)
                .filter(|cell| !cell.is_empty())
                .collect();
            if cells.first().is_some_and(|cell| *cell == "schema binding") {
                continue;
            }
            let Some(binding) = cells.first() else {
                continue;
            };
            let binding = binding.trim_matches('`');
            if binding.is_empty() {
                continue;
            }
            integration_only.insert(binding);
        }
        for binding in VERIFICATION_CORPUS_BINDINGS {
            let Corpus::Authority(_) = &binding.corpus else {
                continue;
            };
            let id = authority_binding_row_id(binding.schema_path, binding.pointer);
            if live.contains(id.as_str()) {
                continue;
            }
            if integration_only.contains(id.as_str()) {
                continue;
            }
            return Err(format!(
                "authority row `{id}` has no --live-replay producer and is not listed under \
                 live-replay-authority-integration-only in docs/verification/schema-producer-audit.md"
            ));
        }
        for id in integration_only {
            if live.contains(id) {
                return Err(format!(
                    "`{id}` is both live-replayed and listed as integration-test-only"
                ));
            }
            let listed = VERIFICATION_CORPUS_BINDINGS.iter().any(|binding| {
                matches!(&binding.corpus, Corpus::Authority(_))
                    && authority_binding_row_id(binding.schema_path, binding.pointer) == id
            });
            if !listed {
                return Err(format!(
                    "audit lists integration-only authority `{id}` that is not a \
                     Corpus::Authority binding"
                ));
            }
        }
        Ok(())
    }

    #[test]
    fn live_replay_flags_parse_and_ripr_requires_replay() -> Result<(), String> {
        let args = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let parsed = parse_args(&args(&[
            "--live-replay",
            "--ripr",
            "bin/ripr",
            "--rev",
            "abc",
        ]))?;
        assert!(parsed.live_replay);
        assert_eq!(parsed.ripr, Some(PathBuf::from("bin/ripr")));
        assert_eq!(parsed.rev, "abc");
        assert!(parse_args(&args(&["--ripr", "bin/ripr"])).is_err());
        assert!(parse_args(&args(&["--live-replay", "--bogus", "x"])).is_err());
        Ok(())
    }

    /// The sweep is only a control if the required gate runs it. Pin the
    /// wiring: the step exists and feeds every runtime row the gate can
    /// produce, so deleting the step or an `--artifact` fails here (#9505).
    #[test]
    fn the_required_rust_gate_runs_the_sweep_with_live_producer_artifacts() -> Result<(), String> {
        let workflow = include_str!("../../.github/workflows/rust-gates.yml");
        let (gates, evidence) = workflow
            .split_once("\n  rust-gates:\n")
            .and_then(|(_, jobs)| jobs.split_once("\n  pr-evidence:\n"))
            .ok_or("rust-gates.yml has no gates job followed by a PR evidence job")?;
        // The PR rows read bytes the PR evidence step writes, so they are fed in
        // that step's job (#20606); the doctor row needs no PR and stays.
        for (job, name, schemas) in [
            (gates, "Schema producer sweep", &["doctor"][..]),
            (
                evidence,
                "Schema producer sweep of PR evidence",
                &["pr-evidence", "review-comments"][..],
            ),
        ] {
            let mut steps = job
                .split("\n      - ")
                .filter(|step| step.lines().next() == Some(&format!("name: {name}")));
            let step = steps
                .next()
                .ok_or_else(|| format!("rust-gates.yml has no `{name}` step in its job"))?;
            assert!(steps.next().is_none(), "`{name}` must be one step");
            assert!(step.contains("cargo xtask schema-producer-sweep"));
            assert!(
                !step.lines().any(|line| line.starts_with("        if:")),
                "`{name}` must not be skippable"
            );
            for schema in schemas {
                assert!(
                    step.contains(&format!("--artifact schemas/ripr/{schema}.schema.json=")),
                    "`{name}` does not feed the {schema} runtime row"
                );
            }
        }
        let (producer, consumer) = evidence
            .split_once("      - name: Schema producer sweep of PR evidence\n")
            .ok_or("missing PR schema sweep")?;
        assert!(
            producer.contains("      - name: PR evidence\n")
                && !consumer.contains("      - name: PR evidence\n"),
            "the PR rows must be fed after the PR evidence step writes them"
        );
        Ok(())
    }

    /// A schema tightened to reject a shape a committed producer golden carries
    /// must fail the corpus gate (#3919 acceptance 5).
    #[test]
    fn tightened_schema_rejects_a_committed_producer_golden() -> Result<(), String> {
        let root = example_root();
        write(
            &root.join("fixtures/a/expected/example.json"),
            r#"{"schema_version":"0.1","status":"pass","note":"producer"}"#,
        );
        write(
            &root.join(EXAMPLE_SCHEMA),
            r#"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "$id": "https://example.invalid/example.schema.json",
  "type": "object",
  "additionalProperties": false,
  "required": ["schema_version", "status"],
  "properties": {
    "schema_version": { "const": "0.1" },
    "status": { "enum": ["pass", "fail"] }
  }
}"#,
        );
        let report = run(
            &root,
            &[binding(Corpus::FileName("example.json"), &[])],
            &[],
        )?;
        if report.violations.is_empty() {
            return Err(
                "expected a violation when the schema rejects a producer field".to_string(),
            );
        }
        Ok(())
    }
}
