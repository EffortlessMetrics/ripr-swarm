use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::exact_schema_json::Value as ExactValue;
use serde_json::Value;

use crate::schema_pattern::SchemaPattern;

const VERIFICATION_README: &str = "docs/verification/README.md";
const SCHEMA_PRODUCER_AUDIT: &str = "docs/verification/schema-producer-audit.md";
const SCHEMAS_DIRECTORY: &str = "schemas";
const RIPR_SCHEMA_PREFIX: &str = "schemas/ripr/";
/// Every JSON file under `schemas/` is a published schema. Matching the
/// broader extension keeps the `schema_version` rule below over exactly the
/// set it covered before the inventory was derived, and makes a non-schema
/// parked in `schemas/` declare itself in the audit rather than slip past.
const SCHEMA_FILE_SUFFIX: &str = ".json";

const PR_EVIDENCE_INSTALLED_PRODUCER: &str = "crates/ripr/src/app/pr_evidence.rs";
const PR_EVIDENCE_VERSION_PREFIX: &str = "json!({\n        \"schema_version\": \"";

/// One producer that writes a published schema version into its output.
struct VersionProducer {
    source_path: &'static str,
    /// Text immediately preceding each emitted version literal.
    prefix: &'static str,
    occurrences: usize,
}

const fn producer(
    source_path: &'static str,
    prefix: &'static str,
    occurrences: usize,
) -> VersionProducer {
    VersionProducer {
        source_path,
        prefix,
        occurrences,
    }
}

// Each published RIPR schema lists every producer that emits its version.
// Keep this inventory exhaustive: a newly published schema needs an explicit
// owner, and a schema written by more than one producer (for example both the
// installed `ripr` binary and unpublished xtask automation) lists each one so
// no producer can drift unreconciled.
const VERSION_AUTHORITIES: &[(&str, &[VersionProducer])] = &[
    (
        "agent-brief",
        &[producer(
            "crates/ripr/src/output/agent_brief.rs",
            "pub(crate) const AGENT_BRIEF_SCHEMA_VERSION: &str = \"",
            1,
        )],
    ),
    (
        // Input contract: the native DX ingestion consumer owns this version.
        "muse-plugin-eval",
        &[producer(
            "xtask/src/reports/dx_scoreboard/muse_plugin.rs",
            "pub(super) const SCHEMA_VERSION: &str = \"",
            1,
        )],
    ),
    (
        // The `ripr_diff` report of `ripr diff --json`.
        "diff",
        &[producer(
            "crates/ripr/src/output/diff_report.rs",
            "pub(crate) const DIFF_REPORT_SCHEMA_VERSION: &str = \"",
            1,
        )],
    ),
    (
        // The refusal envelope `ripr diff --json` writes when it cannot
        // produce a report. It is keyed with the report's version through
        // its own mirrored constant, so that constant is the producer pinned
        // here.
        "diff-refusal",
        &[producer(
            "crates/ripr/src/cli/commands/diff.rs",
            "const DIFF_REFUSAL_SCHEMA_VERSION: &str = \"",
            1,
        )],
    ),
    (
        // `ripr help --json`, versioned with an integer: the prefix ends at
        // `= ` and the reconciliation reads the value up to its semicolon.
        "help",
        &[producer(
            "crates/ripr/src/cli/help_json.rs",
            "pub(crate) const HELP_JSON_SCHEMA_VERSION: u64 = ",
            1,
        )],
    ),
    (
        // The targeted rerun report of `ripr rerun --json`.
        "rerun",
        &[producer(
            "crates/ripr/src/cli/rerun.rs",
            "const TARGETED_RERUN_SCHEMA_VERSION: &str = \"",
            1,
        )],
    ),
    (
        // The plan-only receipt `cargo xtask readiness-rehearsal --sha <rev>
        // --plan --json` prints. The 1.0 receipt shares the kind and the Rust
        // model but has no published schema, so only the plan version is
        // registered here.
        "readiness-rehearsal-plan",
        &[producer(
            "xtask/src/readiness_snapshot/model.rs",
            "pub(crate) const REHEARSAL_PLAN_SCHEMA_VERSION: &str = \"",
            1,
        )],
    ),
    (
        // The refusal envelope `ripr rerun --json` writes when it cannot
        // produce a targeted rerun report, keyed with that report's version
        // through its own mirrored constant.
        "rerun-refusal",
        &[producer(
            "crates/ripr/src/cli/rerun.rs",
            "const TARGETED_RERUN_REFUSAL_SCHEMA_VERSION: &str = \"",
            1,
        )],
    ),
    (
        // The refusal envelope `ripr agent brief --json` writes when it
        // cannot produce a brief. The brief's own version constant keys it;
        // the brief document itself is not a published schema.
        "agent-brief-refusal",
        &[producer(
            "crates/ripr/src/output/agent_brief.rs",
            "pub(crate) const AGENT_BRIEF_SCHEMA_VERSION: &str = \"",
            1,
        )],
    ),
    (
        // The `ripr context` packet. It pins its version under the top-level
        // `version` key (`schema_compat::VERSION_KEY_OVERRIDES`), not
        // `schema_version`.
        "context",
        &[producer(
            "crates/ripr/src/output/json/context_packet.rs",
            "pub(crate) const CONTEXT_PACKET_VERSION_CONTRACT: &str = \"",
            1,
        )],
    ),
    (
        // `ripr agent packet --seam-id <id> --json`, the one-seam packet
        // document. The `--gap-ledger` document shares the constant and has
        // its own schema, `agent-gap-packet`.
        "agent-packet",
        &[producer(
            "crates/ripr/src/app.rs",
            "pub(crate) const AGENT_SEAM_PACKET_SCHEMA_VERSION: &str = \"",
            1,
        )],
    ),
    (
        // `ripr check --format agent-seam-packets-json`, the repository-wide
        // packet document over the same packet definitions.
        "agent-seam-packets",
        &[producer(
            "crates/ripr/src/app.rs",
            "pub(crate) const AGENT_SEAM_PACKET_SCHEMA_VERSION: &str = \"",
            1,
        )],
    ),
    (
        // `ripr agent packet --gap-ledger <path> --gap-id <id> --json`, the
        // GapRecord-backed packet document.
        "agent-gap-packet",
        &[producer(
            "crates/ripr/src/app.rs",
            "pub(crate) const AGENT_SEAM_PACKET_SCHEMA_VERSION: &str = \"",
            1,
        )],
    ),
    (
        // The refusal envelope `ripr agent packet --json` writes when it
        // cannot produce a seam packet, keyed with the packet's version.
        "agent-packet-refusal",
        &[producer(
            "crates/ripr/src/app.rs",
            "pub(crate) const AGENT_SEAM_PACKET_SCHEMA_VERSION: &str = \"",
            1,
        )],
    ),
    (
        "context-refusal",
        &[producer(
            "crates/ripr/src/output/json/context_packet.rs",
            "pub(crate) const CONTEXT_PACKET_VERSION_CONTRACT: &str = \"",
            1,
        )],
    ),
    (
        // `ripr agent status --json`, the inventory document. The one-attempt
        // document (`--attempt <id>`) has its own constant and is not
        // published here.
        "agent-status",
        &[producer(
            "crates/ripr/src/app/agent_status.rs",
            "pub(crate) const AGENT_STATUS_SCHEMA_VERSION: &str = \"",
            1,
        )],
    ),
    (
        // `ripr pr-ledger record` (`--out` and each `--out-jsonl` line).
        "pr-evidence-ledger",
        &[producer(
            "crates/ripr/src/output/pr_evidence_ledger.rs",
            "const SCHEMA_VERSION: &str = \"",
            1,
        )],
    ),
    (
        // `ripr agent verify --json` stdout and the agent-verify.json the
        // after phase of `ripr agent repair` writes.
        "agent-verify",
        &[producer(
            "crates/ripr/src/output/outcome/mod.rs",
            "pub(crate) const AGENT_VERIFY_SCHEMA_VERSION: &str = \"",
            1,
        )],
    ),
    (
        // `ripr agent receipt --json` and the receipt the after phase of
        // `ripr agent repair` writes to target/ripr/reports/agent-receipt.json.
        "agent-receipt",
        &[producer(
            "crates/ripr/src/output/agent_receipt.rs",
            "pub(crate) const AGENT_RECEIPT_SCHEMA_VERSION: &str = \"",
            1,
        )],
    ),
    (
        // `ripr cache status --json`. This versions the status report, not
        // the on-disk cache layers.
        "cache-status",
        &[producer(
            "crates/ripr/src/cli/commands/cache.rs",
            "const CACHE_STATUS_SCHEMA_VERSION: &str = \"",
            1,
        )],
    ),
    (
        // `ripr check --format repo-exposure-summary-json`, the bounded
        // repository summary, and its refusal form.
        "repo-exposure-summary",
        &[producer(
            "crates/ripr/src/output/repo_exposure.rs",
            "pub(crate) const REPO_EXPOSURE_SUMMARY_SCHEMA_VERSION: &str = \"",
            1,
        )],
    ),
    (
        // The native badge document of `ripr check --format badge-json`,
        // `badge-plus-json`, `repo-badge-json` and `repo-badge-plus-json`.
        // The Shields endpoint formats have their own schema.
        "badge",
        &[producer(
            "crates/ripr/src/output/badge/model.rs",
            "pub const BADGE_SCHEMA_VERSION: &str = \"",
            1,
        )],
    ),
    (
        // `ripr cache export` success stdout. This versions the export report,
        // not the copied cache layers.
        "cache-export",
        &[producer(
            "crates/ripr/src/analysis/seam_cache/export.rs",
            "pub(crate) const CACHE_EXPORT_SCHEMA_VERSION: &str = \"",
            1,
        )],
    ),
    (
        // `ripr capabilities --json` (#5531, #14067). The version constant
        // lives beside the capability table it versions, in the contract
        // crate; `output::language_capabilities` only projects it.
        "capabilities",
        &[producer(
            "crates/ripr-contract/src/domain/language_capability.rs",
            "pub const LANGUAGE_CAPABILITIES_SCHEMA_VERSION: &str = \"",
            1,
        )],
    ),
    (
        "check",
        &[producer(
            "crates/ripr/src/app.rs",
            "const CHECK_OUTPUT_SCHEMA_VERSION: &str = \"",
            1,
        )],
    ),
    (
        // The analysis_timeout refusal of `ripr check` renders at refusal
        // generation 0.3 when a stashed input-context projection exists
        // (RIPR-SPEC-0241 amendment #10796). The 0.2 check envelope keeps its
        // own authority above; this second published schema pins the amended
        // generation so the emitted documents have a schema that accepts
        // them (#3883/#3912: never emit bytes no published schema admits).
        "check-timeout-refusal",
        &[producer(
            "crates/ripr/src/app.rs",
            "pub(crate) const CHECK_REFUSAL_SCHEMA_VERSION: &str = \"",
            1,
        )],
    ),
    (
        // The minimal `cli_refusal` document written for argv usage errors and
        // context selector misses under an explicit JSON request (#11584).
        "cli-refusal",
        &[producer(
            "crates/ripr/src/app.rs",
            "pub(crate) const CLI_REFUSAL_SCHEMA_VERSION: &str = \"",
            1,
        )],
    ),
    (
        "doctor",
        &[producer(
            "crates/ripr/src/output/doctor.rs",
            "pub(crate) const SCHEMA_VERSION: &'static str = \"",
            1,
        )],
    ),
    (
        "executed-control",
        &[producer(
            "crates/ripr-contract/src/domain/executed_control.rs",
            "pub const EXECUTED_CONTROL_SCHEMA_VERSION: &str = \"",
            1,
        )],
    ),
    (
        "gate-decision",
        &[producer(
            "crates/ripr/src/output/gate.rs",
            "const SCHEMA_VERSION: &str = \"",
            1,
        )],
    ),
    (
        "pr-evidence",
        &[
            // Installed `ripr pr-evidence`: success and error packets each
            // pin the public envelope.
            producer(
                PR_EVIDENCE_INSTALLED_PRODUCER,
                PR_EVIDENCE_VERSION_PREFIX,
                2,
            ),
            // Unpublished xtask compatibility producer, same two packets.
            producer(
                "xtask/src/reports/pr_evidence.rs",
                PR_EVIDENCE_VERSION_PREFIX,
                2,
            ),
        ],
    ),
    (
        "repair-assurance",
        &[producer(
            "crates/ripr/src/domain/verification_result.rs",
            "pub const VERIFICATION_EXECUTION_RESULT_SCHEMA_VERSION: &str = \"",
            1,
        )],
    ),
    (
        "repair-attempt",
        &[producer(
            "crates/ripr/src/app/repair_attempt/mod.rs",
            "const REPAIR_ATTEMPT_SCHEMA_VERSION: &str = \"",
            1,
        )],
    ),
    (
        "review-comments",
        &[producer(
            "crates/ripr/src/output/review_comments/mod.rs",
            "const REVIEW_COMMENTS_SCHEMA_VERSION: &str = \"",
            1,
        )],
    ),
    (
        "ripr-agent-capability",
        &[producer(
            "crates/ripr/src/lsp/agent_protocol.rs",
            "const RIPR_AGENT_SCHEMA_VERSION: &str = \"",
            1,
        )],
    ),
    (
        "ripr-agent-error",
        &[producer(
            "crates/ripr/src/lsp/agent_protocol.rs",
            "const RIPR_AGENT_SCHEMA_VERSION: &str = \"",
            1,
        )],
    ),
    (
        "ripr-agent-request",
        &[producer(
            "crates/ripr/src/lsp/agent_protocol.rs",
            "const RIPR_AGENT_SCHEMA_VERSION: &str = \"",
            1,
        )],
    ),
    (
        "ripr-agent-success",
        &[producer(
            "crates/ripr/src/lsp/agent_protocol.rs",
            "const RIPR_AGENT_SCHEMA_VERSION: &str = \"",
            1,
        )],
    ),
    (
        "rust-repair-trust-corpus",
        &[producer(
            "xtask/src/reports/rust_repair_trust.rs",
            "get(\"schema_version\").and_then(Value::as_str) == Some(\"",
            1,
        )],
    ),
    (
        "ripr-intervention-study",
        &[producer(
            "crates/ripr-contract/src/domain/intervention_study.rs",
            "pub const RIPR_INTERVENTION_STUDY_SCHEMA_VERSION: &str = \"",
            1,
        )],
    ),
    (
        // `ripr check --format repo-seams-json`, the repository seam
        // inventory, and its refusal form.
        "repo-seams",
        &[producer(
            "crates/ripr/src/output/repo_seams.rs",
            "pub(crate) const REPO_SEAMS_SCHEMA_VERSION: &str = \"",
            1,
        )],
    ),
    (
        // `ripr check --format repo-exposure-json`, the `repo-exposure.json`
        // that `ripr pilot` writes, and the refusal form.
        "repo-exposure",
        &[producer(
            "crates/ripr/src/output/repo_exposure.rs",
            "pub(crate) const REPO_EXPOSURE_SCHEMA_VERSION: &str = \"",
            1,
        )],
    ),
    (
        // `ripr reports gap-ledger` from records, a repo-exposure ledger or
        // check output, the ledger `ripr first-pr` writes, and the blocked
        // forms.
        "gap-decision-ledger",
        &[producer(
            "crates/ripr/src/output/gap_decision_ledger.rs",
            "const SCHEMA_VERSION: &str = \"",
            1,
        )],
    ),
];

/// Which value inside `fixture_path` a contract validates.
///
/// A published schema is not always the shape of a whole file. Some producer
/// bytes only exist embedded in a larger generated artifact, and validating a
/// hand-written copy of them instead would make the contract self-confirming.
enum ContractSubject {
    /// The whole fixture document.
    Document,
    /// One value selected by JSON pointer.
    Pointer(&'static str),
    /// Every element of the array at `array`, optionally narrowed by `item`.
    EachItem {
        array: &'static str,
        item: Option<&'static str>,
    },
}

struct VerificationContract {
    schema_path: &'static str,
    /// JSON pointer to the subschema that owns the subject, or `None` for the
    /// whole schema document.
    schema_pointer: Option<&'static str>,
    fixture_path: &'static str,
    subject: ContractSubject,
    doc_path: &'static str,
    doc_markers: &'static [&'static str],
}

const CONTRACTS: &[VerificationContract] = &[
    VerificationContract {
        schema_path: "schemas/ripr/agent-brief.schema.json",
        schema_pointer: None,
        fixture_path: "fixtures/boundary_gap/expected/editor-agent-loop/agent-brief.json",
        subject: ContractSubject::Document,
        doc_path: "docs/OUTPUT_SCHEMA.md",
        doc_markers: &["changed_line_ranges", "agent-brief-line-ranges-v1"],
    },
    VerificationContract {
        schema_path: "schemas/ripr/muse-plugin-eval.schema.json",
        schema_pointer: None,
        fixture_path: "tests/fixtures/verification/ripr/muse-plugin-eval.valid.json",
        subject: ContractSubject::Document,
        doc_path: "docs/verification/muse-plugin-eval.md",
        doc_markers: &[
            "schema_version",
            "observations",
            "run_id",
            "trial_id",
            "recorded_unix_ms",
            "subject",
            "scenario",
            "evidence",
            "setup",
            "static",
            "durable",
            "executions",
            "usage",
        ],
    },
    VerificationContract {
        schema_path: "schemas/badges/shields-endpoint.schema.json",
        schema_pointer: None,
        fixture_path: "tests/fixtures/verification/badge/ripr-plus.valid.json",
        subject: ContractSubject::Document,
        doc_path: "docs/verification/badge-contract.md",
        doc_markers: &["schemaVersion", "label", "message", "color"],
    },
    VerificationContract {
        schema_path: "schemas/ripr/pr-evidence.schema.json",
        schema_pointer: None,
        fixture_path: "tests/fixtures/verification/ripr/pr-evidence.valid.json",
        subject: ContractSubject::Document,
        doc_path: "docs/verification/pr-evidence-contract.md",
        doc_markers: &[
            "schema_version",
            "tool",
            "kind",
            "scope",
            "status",
            "root",
            "base",
            "head",
            "summary",
            "artifacts[]",
            "warnings[]",
            "advisory_limits[]",
            "requires_targeted_mutation",
            "ripr_severe_gap",
            "routing_reason",
        ],
    },
    VerificationContract {
        schema_path: "schemas/ripr/review-comments.schema.json",
        schema_pointer: None,
        fixture_path: "tests/fixtures/verification/ripr/review-comments.valid.json",
        subject: ContractSubject::Document,
        doc_path: "docs/verification/pr-evidence-contract.md",
        doc_markers: &[
            "schema_version",
            "tool",
            "status",
            "root",
            "base",
            "head",
            "mode",
            "rendering_limits",
            "comments[]",
            "summary_only[]",
            "suppressed[]",
            "warnings[]",
            "limits_note",
        ],
    },
    // The `--gap-ledger` route writes the same review-comments artifact but
    // renders an `inputs.gap_ledger` disclosure, eligible gap-record cards,
    // and gap-variant `suppressed[]` items (`gap_id`, nullable `file`/`line`)
    // that the diff-scoped fixture above never carries; the generation-time `--check` in
    // `xtask/src/reports/review_comments.rs` shells `ripr review-comments`
    // without `--gap-ledger`, so nothing consumed this shape before this row
    // while the closed published schema rejected it.
    VerificationContract {
        schema_path: "schemas/ripr/review-comments.schema.json",
        schema_pointer: None,
        fixture_path: "tests/fixtures/verification/ripr/review-comments.gap-ledger.valid.json",
        subject: ContractSubject::Document,
        doc_path: "docs/OUTPUT_SCHEMA.md",
        doc_markers: &[
            "inputs",
            "gap_ledger",
            "gap_record_anchor",
            "comments[].gap_id",
            "gap_repair_card",
        ],
    },
    VerificationContract {
        schema_path: "schemas/ripr/gate-decision.schema.json",
        schema_pointer: None,
        fixture_path: "tests/fixtures/verification/ripr/gate-decision.valid.json",
        subject: ContractSubject::Document,
        doc_path: "docs/OUTPUT_SCHEMA.md",
        doc_markers: &[
            "schema_version",
            "tool",
            "status",
            "mode",
            "root",
            "decisions[]",
            "repair_route",
            "canonical_gap_id",
            "seam_id",
            "gap_state",
            "changed_owner",
            "repair_target",
            "verify_command",
            "receipt_command",
            "inspection_command",
            "authority_boundary",
            "incomplete_repair_route",
        ],
    },
    // `baseline_match_kind` is emitted only when a baseline match succeeded
    // through the legacy path/line/static_class fallback selector (issue
    // #1934, RIPR-SPEC-0014 § Baseline Comparison), so the hand-written
    // fixture above never carries it. This golden does, and it carries a
    // canonical-match decision beside it, so one subject binds both that the
    // schema admits the field and that it does not require it.
    VerificationContract {
        schema_path: "schemas/ripr/gate-decision.schema.json",
        schema_pointer: None,
        fixture_path: concat!(
            "fixtures/gate_baseline_fallback_disclosure/expected/gate-baseline/",
            "mixed-canonical-and-legacy-entries/gate-decision.json"
        ),
        subject: ContractSubject::Document,
        doc_path: "docs/OUTPUT_SCHEMA.md",
        doc_markers: &[
            "decisions[].baseline_match_kind",
            "\"legacy_path_line_class\"",
        ],
    },
    // `causal_comparison` and the per-decision canonical delta fields
    // (`delta_attribution`, `base_state`, `head_state`, `attribution_basis`,
    // `comparison_confidence`) are projected whenever the canonical PR delta
    // artifact loads in the gate path
    // (`crates/ripr/src/app/causal_projection.rs`), and `cargo xtask ripr-pr`
    // writes that artifact deterministically, so the standard workflow emits
    // gate-decision JSON carrying these fields. The hand-written fixture
    // above never carries them, so before this row the closed published
    // schema rejected live gate output whenever the delta artifact existed.
    VerificationContract {
        schema_path: "schemas/ripr/gate-decision.schema.json",
        schema_pointer: None,
        fixture_path: "tests/fixtures/verification/ripr/gate-decision.causal-delta.valid.json",
        subject: ContractSubject::Document,
        doc_path: "docs/OUTPUT_SCHEMA.md",
        doc_markers: &[
            "causal_comparison",
            "delta_attribution",
            "base_state",
            "head_state",
            "attribution_basis",
            "comparison_confidence",
        ],
    },
    VerificationContract {
        schema_path: "schemas/ripr/check.schema.json",
        schema_pointer: None,
        fixture_path: "tests/fixtures/verification/ripr/check-complete.valid.json",
        subject: ContractSubject::Document,
        doc_path: "docs/OUTPUT_SCHEMA.md",
        doc_markers: &[
            "schema_version",
            "tool",
            "mode",
            "root",
            "summary",
            "analysis_outcome",
            "findings",
            "finding_alignment",
            "canonical_next_action",
        ],
    },
    VerificationContract {
        schema_path: "schemas/ripr/check.schema.json",
        schema_pointer: None,
        fixture_path: "tests/fixtures/verification/ripr/check-limited.valid.json",
        subject: ContractSubject::Document,
        doc_path: "docs/OUTPUT_SCHEMA.md",
        doc_markers: &[],
    },
    // A completed bounded partial-scope run (RIPR-PROP-0019) writes an
    // analysis_scope object with run_status `limited_partial_scope` and no
    // refusal block; it must validate and stay free of the #11584 block.
    VerificationContract {
        schema_path: "schemas/ripr/check.schema.json",
        schema_pointer: None,
        fixture_path: "tests/fixtures/verification/ripr/check-partial-scope.valid.json",
        subject: ContractSubject::Document,
        doc_path: "docs/OUTPUT_SCHEMA.md",
        doc_markers: &["limited_partial_scope"],
    },
    // `ripr check --format check-findings-json` is the check document plus a
    // leading `artifact` envelope (#9103). Before #15376 the closed top-level
    // object had no `artifact` property, so every such document failed the
    // published schema. The fixture is a capture of `ripr check --root
    // fixtures/helper_chain_controls/input --diff
    // fixtures/helper_chain_controls/diff.patch --format check-findings-json`
    // with `RIPR_GENERATED_AT` pinned and the checkout root and head
    // replaced by neutral values; its `base_revision` is null (a --diff run).
    VerificationContract {
        schema_path: "schemas/ripr/check.schema.json",
        schema_pointer: None,
        fixture_path: "tests/fixtures/verification/ripr/check-findings.valid.json",
        subject: ContractSubject::Document,
        doc_path: "docs/OUTPUT_SCHEMA.md",
        doc_markers: &["check_findings_artifact"],
    },
    // The analysis_timeout refusal of `ripr check` renders at refusal
    // generation 0.3 with `input_context` (RIPR-SPEC-0241 amendment
    // #10796). Before this row the product emitted 0.3 documents no
    // published schema admitted while the gate stayed green — the exact
    // #3883/#3912 shape. The emission bytes are pinned by
    // `limited_check.rs::timeout_refusal_with_stashed_context_renders_input_context_at_generation_0_3`
    // and the forced-deadline e2e in `cli_smoke.rs`; this row pins the
    // document shape against the published 0.3 schema.
    // The `ripr_diff` report. The fixture is a capture of `ripr diff --json
    // --root . --base HEAD~1` over a two-file change (one Rust predicate, one
    // TypeScript file with the preview adapter not enabled), so it carries a
    // finding, an incomplete `analysis_outcome` and a `preview_languages`
    // entry. It is an edge fixture; `diff_json_schema.rs` is the
    // producer-byte authority.
    VerificationContract {
        schema_path: "schemas/ripr/diff.schema.json",
        schema_pointer: None,
        fixture_path: "tests/fixtures/verification/ripr/diff.valid.json",
        subject: ContractSubject::Document,
        doc_path: "docs/OUTPUT_SCHEMA.md",
        doc_markers: &[
            "ripr_diff",
            "run_status",
            "runtime_status",
            "full_repo_context",
            "changed_files[]",
            "changed_seams[]",
            "preview_languages[]",
            "outcome_hint",
        ],
    },
    // The diff refusal envelope: a capture of `ripr diff --json --root .
    // --base <unresolvable>` (exit 2), kept as an edge fixture.
    VerificationContract {
        schema_path: "schemas/ripr/diff-refusal.schema.json",
        schema_pointer: None,
        fixture_path: "tests/fixtures/verification/ripr/diff-refusal.valid.json",
        subject: ContractSubject::Document,
        doc_path: "docs/OUTPUT_SCHEMA.md",
        doc_markers: &["analysis_scope.scope", "run_limitations"],
    },
    // `ripr help --json`. The fixture is a capture of the real document
    // trimmed to ten command rows and one workflow (the whole document
    // exceeds the validator's evaluation budget); the producer-byte
    // authority is `help_json_schema.rs`, which checks every row.
    VerificationContract {
        schema_path: "schemas/ripr/help.schema.json",
        schema_pointer: None,
        fixture_path: "tests/fixtures/verification/ripr/help.valid.json",
        subject: ContractSubject::Document,
        doc_path: "docs/OUTPUT_SCHEMA.md",
        doc_markers: &["catalog_digest", "flags_scope"],
    },
    // `ripr rerun --json`. The fixture is a capture of a gap-selector run
    // whose ledger carries typed command specs, with host paths made
    // portable; the producer-byte authority is `rerun_json_schema.rs`.
    VerificationContract {
        schema_path: "schemas/ripr/rerun.schema.json",
        schema_pointer: None,
        fixture_path: "tests/fixtures/verification/ripr/rerun.valid.json",
        subject: ContractSubject::Document,
        doc_path: "docs/OUTPUT_SCHEMA.md",
        doc_markers: &["scope_limitations", "receipt_command_conflict"],
    },
    // The refusal envelopes of `ripr rerun --json`, `ripr agent brief --json`
    // and `ripr agent packet --json`: captures of real refusals with the
    // host path replaced by `.`, kept as edge fixtures.
    VerificationContract {
        schema_path: "schemas/ripr/rerun-refusal.schema.json",
        schema_pointer: None,
        fixture_path: "tests/fixtures/verification/ripr/rerun-refusal.valid.json",
        subject: ContractSubject::Document,
        doc_path: "docs/OUTPUT_SCHEMA.md",
        doc_markers: &["ripr-targeted-rerun-v1", "run_limitations"],
    },
    VerificationContract {
        schema_path: "schemas/ripr/agent-brief-refusal.schema.json",
        schema_pointer: None,
        fixture_path: "tests/fixtures/verification/ripr/agent-brief-refusal.valid.json",
        subject: ContractSubject::Document,
        doc_path: "docs/OUTPUT_SCHEMA.md",
        doc_markers: &["--base", "run_limitations"],
    },
    // `ripr context --json`: a capture of the boundary_gap fixture's one
    // packet with the host paths in `witness.explain_command` made
    // portable; the producer-byte authority is `context_json_schema.rs`.
    VerificationContract {
        schema_path: "schemas/ripr/context.schema.json",
        schema_pointer: None,
        fixture_path: "tests/fixtures/verification/ripr/context.valid.json",
        subject: ContractSubject::Document,
        doc_path: "docs/OUTPUT_SCHEMA.md",
        doc_markers: &["related_tests_total", "before_condition"],
    },
    VerificationContract {
        schema_path: "schemas/ripr/agent-packet-refusal.schema.json",
        schema_pointer: None,
        fixture_path: "tests/fixtures/verification/ripr/agent-packet-refusal.valid.json",
        subject: ContractSubject::Document,
        doc_path: "docs/OUTPUT_SCHEMA.md",
        doc_markers: &["seam_id_unknown", "run_limitations"],
    },
    VerificationContract {
        schema_path: "schemas/ripr/context-refusal.schema.json",
        schema_pointer: None,
        fixture_path: "tests/fixtures/verification/ripr/context-refusal.valid.json",
        subject: ContractSubject::Document,
        doc_path: "docs/OUTPUT_SCHEMA.md",
        doc_markers: &["check_artifact_unusable", "run_limitations"],
    },
    // `ripr agent packet --seam-id <id> --json`. The fixture is a capture of
    // a write-targeted-test packet with the host's absolute root made
    // portable; the producer-byte authority is `agent_packet_json_schema.rs`.
    VerificationContract {
        schema_path: "schemas/ripr/agent-packet.schema.json",
        schema_pointer: None,
        fixture_path: "tests/fixtures/verification/ripr/agent-packet.valid.json",
        subject: ContractSubject::Document,
        doc_path: "docs/OUTPUT_SCHEMA.md",
        doc_markers: &["--seam-id", "write_targeted_test"],
    },
    // `ripr repair --json` start stdout. The fixture is a capture with the
    // host's absolute root replaced by `.`; the producer-byte authority is
    // `repair_start_json_schema.rs`.
    VerificationContract {
        schema_path: "schemas/ripr/agent-packet.schema.json",
        schema_pointer: Some("/$defs/repair_start"),
        fixture_path: "tests/fixtures/verification/ripr/repair-start.valid.json",
        subject: ContractSubject::Document,
        doc_path: "docs/OUTPUT_SCHEMA.md",
        doc_markers: &["repair_attempt", "repair_after_command"],
    },
    // `ripr check --format agent-seam-packets-json`. The fixture is a capture
    // of a one-packet run with the host's absolute root made portable; the
    // producer-byte authority is `agent_packet_json_schema.rs`.
    VerificationContract {
        schema_path: "schemas/ripr/agent-seam-packets.schema.json",
        schema_pointer: None,
        fixture_path: "tests/fixtures/verification/ripr/agent-seam-packets.valid.json",
        subject: ContractSubject::Document,
        doc_path: "docs/OUTPUT_SCHEMA.md",
        doc_markers: &["agent-seam-packets-json", "receipt_after_verify"],
    },
    // `ripr agent packet --gap-ledger <path> --gap-id <id> --json`. The
    // fixture is a capture of an advisory packet with the host's absolute
    // root made portable; the producer-byte authority is
    // `agent_packet_json_schema.rs`.
    VerificationContract {
        schema_path: "schemas/ripr/agent-gap-packet.schema.json",
        schema_pointer: None,
        fixture_path: "tests/fixtures/verification/ripr/agent-gap-packet.valid.json",
        subject: ContractSubject::Document,
        doc_path: "docs/OUTPUT_SCHEMA.md",
        doc_markers: &["agent-gap-packet.schema.json", "blocked_candidate"],
    },
    // `ripr agent status --json`. The fixture is a capture of a finished
    // repair loop with the host's absolute root replaced by `.`; the
    // producer-byte authority is `agent_status_json_schema.rs`.
    VerificationContract {
        schema_path: "schemas/ripr/agent-status.schema.json",
        schema_pointer: None,
        fixture_path: "tests/fixtures/verification/ripr/agent-status.valid.json",
        subject: ContractSubject::Document,
        doc_path: "docs/OUTPUT_SCHEMA.md",
        doc_markers: &["repair_attempts", "missing_commands"],
    },
    // PR evidence ledger (#17458). The fixture is a real record over the
    // committed `pr-evidence-ledger/mixed` inputs; the producer-byte
    // authority is `pr_evidence_ledger_json_schema.rs`.
    VerificationContract {
        schema_path: "schemas/ripr/pr-evidence-ledger.schema.json",
        schema_pointer: None,
        fixture_path: "tests/fixtures/verification/ripr/pr-evidence-ledger.valid.json",
        subject: ContractSubject::Document,
        doc_path: "docs/OUTPUT_SCHEMA.md",
        doc_markers: &[
            "movement.count_source",
            "coverage_grip_frontier.status",
            "top_repair_route",
        ],
    },
    // `ripr agent verify --json` (#17458). The fixture is a real capture;
    // the producer-byte authority is `agent_verify_json_schema.rs`.
    VerificationContract {
        schema_path: "schemas/ripr/agent-verify.schema.json",
        schema_pointer: None,
        fixture_path: "tests/fixtures/verification/ripr/agent-verify.valid.json",
        subject: ContractSubject::Document,
        doc_path: "docs/OUTPUT_SCHEMA.md",
        doc_markers: &["artifact_currentness", "changed_seams[].gap_movement"],
    },
    // Agent receipt (#17458). The fixture is a real receipt from a seam
    // repair attempt with the host's absolute root replaced by
    // `/workspace/repo`; the producer-byte authority is
    // `agent_receipt_json_schema.rs`.
    VerificationContract {
        schema_path: "schemas/ripr/agent-receipt.schema.json",
        schema_pointer: None,
        fixture_path: "tests/fixtures/verification/ripr/agent-receipt.valid.json",
        subject: ContractSubject::Document,
        doc_path: "docs/OUTPUT_SCHEMA.md",
        doc_markers: &[
            "edit_cage_verdict",
            "provenance.limits",
            "verification.non_claims",
        ],
    },
    // `ripr cache export` success stdout. The fixture is a capture with the
    // host's absolute export directory replaced by a portable path; the
    // producer-byte authority is `cache_export_json_schema.rs`.
    VerificationContract {
        schema_path: "schemas/ripr/cache-export.schema.json",
        schema_pointer: None,
        fixture_path: "tests/fixtures/verification/ripr/cache-export.valid.json",
        subject: ContractSubject::Document,
        doc_path: "docs/OUTPUT_SCHEMA.md",
        doc_markers: &["classified_entries", "logical_file_bytes"],
    },
    // `ripr check --format repo-exposure-summary-json` (#17458, #17932). The
    // fixture is a real capture over a 30-file package: truncated top files
    // and an owner opt-out disclosure. The producer-byte authority is
    // `repo_exposure_summary_json_schema.rs`.
    VerificationContract {
        schema_path: "schemas/ripr/repo-exposure-summary.schema.json",
        schema_pointer: None,
        fixture_path: "tests/fixtures/verification/ripr/repo-exposure-summary.valid.json",
        subject: ContractSubject::Document,
        doc_path: "docs/OUTPUT_SCHEMA.md",
        doc_markers: &[
            "limits.top_files_truncated",
            "metrics.raw_actionable_seam_records",
        ],
    },
    // Native badge JSON (#17458). The fixture is a real `repo-badge-json`
    // capture; its public projection carries the wall-clock `generated_at`.
    // The producer-byte authority is `badge_json_schema.rs`.
    VerificationContract {
        schema_path: "schemas/ripr/badge.schema.json",
        schema_pointer: None,
        fixture_path: "tests/fixtures/verification/ripr/badge-repo.valid.json",
        subject: ContractSubject::Document,
        doc_path: "docs/OUTPUT_SCHEMA.md",
        doc_markers: &["public_projection", "preview_skipped", "reason_counts"],
    },
    // `ripr cache status --json`. The fixture is hand-written with a portable
    // path. The real document carries a host-specific cache path.
    // The producer-byte authority is `cache_clear_safety.rs`.
    VerificationContract {
        schema_path: "schemas/ripr/cache-status.schema.json",
        schema_pointer: None,
        fixture_path: "tests/fixtures/verification/ripr/cache-status.valid.json",
        subject: ContractSubject::Document,
        doc_path: "docs/OUTPUT_SCHEMA.md",
        doc_markers: &[
            "real_cache_dir",
            "via_symlink",
            "foreign_entry_count",
            "foreign_total_size_bytes",
            "reclaimable_entry_count",
            "reclaimable_size_bytes",
            "not_found",
            "unavailable",
        ],
    },
    // `ripr capabilities --json` (#14067). The fixture is a capture of
    // `ripr capabilities --json --language perl`, kept as an edge fixture:
    // the producer-byte authority is `capabilities_command.rs`, which
    // validates every projection the real binary writes.
    VerificationContract {
        schema_path: "schemas/ripr/capabilities.schema.json",
        schema_pointer: None,
        fixture_path: "tests/fixtures/verification/ripr/capabilities.valid.json",
        subject: ContractSubject::Document,
        doc_path: "docs/OUTPUT_SCHEMA.md",
        doc_markers: &[
            "ripr_language_capabilities",
            "semantic_digest",
            "digest_scope",
            "filtered_by",
            "support_state_vocabulary",
            "absent_cell_meaning",
            "tier_ceiling",
            "proof_refs",
        ],
    },
    // The `cli_refusal` document for argv usage errors and selector misses
    // under an explicit JSON request (#11584, #6834 decision).
    VerificationContract {
        schema_path: "schemas/ripr/cli-refusal.schema.json",
        schema_pointer: None,
        fixture_path: "tests/fixtures/verification/ripr/cli-refusal.valid.json",
        subject: ContractSubject::Document,
        doc_path: "docs/OUTPUT_SCHEMA.md",
        doc_markers: &["cli_refusal", "unknown_argument", "selector_miss"],
    },
    VerificationContract {
        schema_path: "schemas/ripr/check-timeout-refusal.schema.json",
        schema_pointer: None,
        fixture_path: "tests/fixtures/verification/ripr/check-timeout-refusal.valid.json",
        subject: ContractSubject::Document,
        doc_path: "docs/OUTPUT_SCHEMA.md",
        doc_markers: &[
            "input_context",
            "retry_with_larger_budget",
            "save_stdin_diff_to_named_file",
            "published_after_deadline",
        ],
    },
    // The `test_harnesses` projection is checked against a producer golden
    // rather than a hand-written copy, for the reason stated below about the
    // trust corpus: a hand-written instance lets the schema confirm itself
    // while the bytes the product emits drift away. Both hand-written check
    // fixtures above are harness-free, so before this row the published
    // schema rejected real `ripr check --format json` output from any
    // repository with `[analysis.test_harnesses]` registrations and the gate
    // stayed green (#3883).
    VerificationContract {
        schema_path: "schemas/ripr/check.schema.json",
        schema_pointer: None,
        fixture_path: "fixtures/harness_dead_construction_no_exposed_credit/expected/check.json",
        subject: ContractSubject::Document,
        doc_path: "docs/OUTPUT_SCHEMA.md",
        doc_markers: &[
            "test_harnesses",
            "registration_id",
            "harness_kind",
            "adapter",
            "provenance",
            "limitations[]",
        ],
    },
    // Two more producer goldens, for the two shapes the published schema
    // rejected until #3912. The hand-written fixtures above carry neither, so
    // nothing in the contract table consumed them and the gate stayed green
    // while `ripr check --format json` emitted output the schema refused.
    //
    // `flow_sink: null` is the producer's answer when a missing discriminator
    // has no local flow sink to name. 13 goldens carry it and
    // `docs/OUTPUT_SCHEMA.md` documents it, but the schema demanded an object.
    VerificationContract {
        schema_path: "schemas/ripr/check.schema.json",
        schema_pointer: None,
        fixture_path: "fixtures/helper_chain_one_hop/expected/check.json",
        subject: ContractSubject::Document,
        doc_path: "docs/OUTPUT_SCHEMA.md",
        doc_markers: &["flow_sink", "missing_discriminators"],
    },
    // An empty `recommended_next_step` is the producer's "no action to
    // recommend". 40 goldens carry it, but the schema demanded `minLength: 1`.
    VerificationContract {
        schema_path: "schemas/ripr/check.schema.json",
        schema_pointer: None,
        fixture_path: "fixtures/match_arm_positive/expected/check.json",
        subject: ContractSubject::Document,
        doc_path: "docs/OUTPUT_SCHEMA.md",
        doc_markers: &["recommended_next_step", "suggested_next_action"],
    },
    // The trust corpus of record is its own canonical instance. Validating a
    // hand-written copy instead would let the schema confirm itself while the
    // artifact `cargo xtask rust-repair-trust` actually reads drifts away.
    VerificationContract {
        schema_path: "schemas/ripr/rust-repair-trust-corpus.schema.json",
        schema_pointer: None,
        fixture_path: "metrics/rust-repair-trust/corpus.json",
        subject: ContractSubject::Document,
        doc_path: "docs/verification/schema-producer-audit.md",
        doc_markers: &[
            "schema_version",
            "kind",
            "authorization",
            "cases",
            "exclusions",
            "observations",
        ],
    },
    VerificationContract {
        schema_path: "schemas/ripr/doctor.schema.json",
        schema_pointer: None,
        fixture_path: "tests/fixtures/verification/ripr/doctor.valid.json",
        subject: ContractSubject::Document,
        doc_path: "docs/OUTPUT_SCHEMA.md",
        doc_markers: &[
            "schema_version",
            "tool",
            "root",
            "profile",
            "status",
            "checks[].status",
            "runtime_probes[].status",
            "languages",
            "detected_languages[]",
            "unanalyzed_source_languages[]",
            "preview_language_gaps[]",
            "config_defaults",
            "cache",
            "test_surfaces[]",
            "perl_preview",
            "canonical_next_action",
        ],
    },
    VerificationContract {
        schema_path: "schemas/ripr/executed-control.schema.json",
        schema_pointer: Some("/$defs/packet"),
        fixture_path: "fixtures/executed-control-contract/corpus.json",
        subject: ContractSubject::EachItem {
            array: "/cases",
            item: Some("/packet"),
        },
        doc_path: "docs/OUTPUT_SCHEMA.md",
        doc_markers: &[
            "schema_version",
            "kind",
            "obligation_id",
            "offered_evidence_kind",
            "executed_discriminating_control",
            "ordinary_positive_test",
            "not_proven",
        ],
    },
    // `command_specs.verify` in a generated agent packet is producer output
    // from `crate::agent::command_specs`, so the published command-spec
    // contract is checked against bytes the product actually emitted.
    VerificationContract {
        schema_path: "schemas/ripr/repair-assurance.schema.json",
        schema_pointer: Some("/$defs/verification_command_spec"),
        fixture_path: "fixtures/boundary_gap/expected/editor-agent-loop/agent-packet.json",
        subject: ContractSubject::Pointer(
            "/packets/0/evidence_record/canonical_item/command_specs/verify",
        ),
        doc_path: "docs/verification/schema-producer-audit.md",
        doc_markers: &["command_spec", "verification_command_spec"],
    },
    VerificationContract {
        schema_path: "schemas/ripr/repair-assurance.schema.json",
        schema_pointer: Some("/$defs/command_spec"),
        fixture_path: "fixtures/boundary_gap/expected/editor-agent-loop/agent-packet.json",
        subject: ContractSubject::Pointer(
            "/packets/0/evidence_record/canonical_item/command_specs/receipt",
        ),
        doc_path: "docs/verification/schema-producer-audit.md",
        doc_markers: &["authority_boundary", "working_directory"],
    },
    // The `RepairAssuranceV1` envelope has no producer: `implementation_state`
    // is pinned to `design_only`. The design corpus is the narrower authority
    // that the vocabulary spec already claims, so it is registered here rather
    // than left as an unenforced sentence in `fixtures/assurance_vocabulary/`.
    VerificationContract {
        schema_path: "schemas/ripr/repair-assurance.schema.json",
        schema_pointer: None,
        fixture_path: "fixtures/assurance_vocabulary/assurance/corpus.json",
        subject: ContractSubject::EachItem {
            array: "/cases",
            item: Some("/record"),
        },
        doc_path: "docs/verification/schema-producer-audit.md",
        doc_markers: &[
            "implementation_state",
            "static_movement",
            "verification",
            "receipt_state",
            "runtime_mutation",
            "non_claims",
        ],
    },
    VerificationContract {
        schema_path: "schemas/ripr/ripr-intervention-study.schema.json",
        schema_pointer: None,
        fixture_path: "fixtures/intervention-study/valid.json",
        subject: ContractSubject::Document,
        doc_path: "docs/OUTPUT_SCHEMA.md",
        doc_markers: &[
            "schema_version",
            "implementation_state",
            "study_id",
            "assignment",
            "shared_budget",
            "intervention_surface",
            "leakage_controls",
            "outcome_axes",
            "stopping_rule",
            "protocol_digest",
            "non_claims",
        ],
    },
    // `ripr check --format repo-seams-json` (#17458, #17932). The fixture is
    // a real capture with a portable root: every seam kind, span-less `match`
    // keyword seam and an owner opt-out disclosure. The producer-byte authority is
    // `repo_seams_json_schema.rs`.
    VerificationContract {
        schema_path: "schemas/ripr/repo-seams.schema.json",
        schema_pointer: None,
        fixture_path: "tests/fixtures/verification/ripr/repo-seams.valid.json",
        subject: ContractSubject::Document,
        doc_path: "docs/OUTPUT_SCHEMA.md",
        doc_markers: &["required_discriminator.kind", "expected_sink.kind"],
    },
    // `ripr check --format repo-exposure-json` and `ripr pilot`'s
    // `repo-exposure.json` (#17458, #17932). The fixture is a real capture
    // with a portable root; the producer-byte authority is
    // `repo_exposure_json_schema.rs`.
    VerificationContract {
        schema_path: "schemas/ripr/repo-exposure.schema.json",
        schema_pointer: None,
        fixture_path: "tests/fixtures/verification/ripr/repo-exposure.valid.json",
        subject: ContractSubject::Document,
        doc_path: "docs/OUTPUT_SCHEMA.md",
        doc_markers: &["metrics.headline_eligible", "seams[].evidence_record"],
    },
    // `ripr reports gap-ledger` and the ledger `ripr first-pr` writes
    // (#17458). The fixture is a real capture with a portable root; the
    // producer-byte authority is `gap_decision_ledger_json_schema.rs`.
    VerificationContract {
        schema_path: "schemas/ripr/gap-decision-ledger.schema.json",
        schema_pointer: None,
        fixture_path: "tests/fixtures/verification/ripr/gap-decision-ledger.valid.json",
        subject: ContractSubject::Document,
        doc_path: "docs/OUTPUT_SCHEMA.md",
        doc_markers: &["inputs.source_kind", "records[].projection_eligibility"],
    },
];

/// Counts reported by the corpus-derived producer pass (#3919).
pub(crate) struct CorpusGateCounts {
    pub producer_discovered: usize,
    pub producer_validated: usize,
    pub edge_validated: usize,
    pub summary_lines: Vec<String>,
}

pub(crate) fn check_verification_contracts_with_hooks(
    args: &[String],
    corpus_gate: impl FnOnce(&Path) -> Result<CorpusGateCounts, String>,
    corpus_derived_contract: impl Fn(&str, Option<&str>) -> bool,
) -> Result<(), String> {
    if !args.iter().all(|arg| arg == "--check") {
        return Err("usage: cargo xtask check-verification-contracts [--check]".to_string());
    }

    let root = repo_root()?;
    let readme = read_text(root.join(VERIFICATION_README))?;
    let audit = read_text(root.join(SCHEMA_PRODUCER_AUDIT))?;
    let mut violations = Vec::new();

    for required in [
        "badge-contract.md",
        "pr-evidence-contract.md",
        "artifact-layout.md",
        "annotation-policy.md",
        "schema-producer-audit.md",
    ] {
        if !readme.contains(required) {
            violations.push(format!("{VERIFICATION_README} does not link `{required}`"));
        }
    }

    // The published-schema inventory is read from disk rather than listed
    // here. A literal list is a second place to remember, and the schema it
    // forgets is the one no reader ever learns is unaudited: both documents
    // state that they cover every published schema, so a schema missing from
    // either made that claim false while this gate reported success.
    let published_schemas = published_schema_paths(&root)?;
    if published_schemas.is_empty() {
        violations.push(format!(
            "{} contains no published schema, so the audited inventory is empty",
            SCHEMAS_DIRECTORY
        ));
    }
    violations.extend(schema_documentation_violations(
        &published_schemas,
        &readme,
        &audit,
    ));

    let corpus_counts = corpus_gate(&root)?;
    for line in &corpus_counts.summary_lines {
        println!("verification corpus: {line}");
    }

    let mut subjects_checked = 0usize;
    for contract in CONTRACTS {
        let schema = read_json(root.join(contract.schema_path))?;
        validate_schema_document(contract.schema_path, &schema, &mut violations);

        if corpus_derived_contract(contract.schema_path, contract.schema_pointer) {
            let doc = read_text(root.join(contract.doc_path))?;
            for marker in contract.doc_markers {
                if !doc.contains(&format!("`{marker}`")) {
                    violations.push(format!(
                        "{} does not document schema field `{marker}`",
                        contract.doc_path
                    ));
                }
            }
            continue;
        }

        let exact_schema = read_exact_json(root.join(contract.schema_path))?;
        let subschema = match contract.schema_pointer {
            None => Some(&exact_schema),
            Some(pointer) => match exact_schema.pointer(pointer) {
                Some(value) => Some(value),
                None => {
                    violations.push(format!(
                        "{} does not define the registered subschema `{pointer}`",
                        contract.schema_path
                    ));
                    None
                }
            },
        };

        let fixture = read_exact_json(root.join(contract.fixture_path))?;
        if let Some(subschema) = subschema {
            let subjects = contract.exact_subjects(&fixture, &mut violations);
            // A contract that resolves no subject is a gate that did not run.
            if subjects.is_empty() {
                violations.push(format!(
                    "{} registers {} but resolved no subject to validate",
                    contract.schema_path, contract.fixture_path
                ));
            }
            for (location, value) in subjects {
                subjects_checked += 1;
                validate_exact_value_against_schema(
                    value,
                    subschema,
                    &exact_schema,
                    location,
                    &mut violations,
                );
            }
        }

        let doc = read_text(root.join(contract.doc_path))?;
        for marker in contract.doc_markers {
            if !doc.contains(&format!("`{marker}`")) {
                violations.push(format!(
                    "{} does not document schema field `{marker}`",
                    contract.doc_path
                ));
            }
        }
    }

    let registered = version_authority_violations(
        &root,
        &published_schemas,
        &|path| read_text(root.join(path)),
        &mut violations,
    )?;
    // Reverse-direction check: every published RIPR schema declares a pinned
    // version and has exactly one reconciled authority.
    for rel_str in published_schemas
        .iter()
        .filter(|path| path.starts_with(RIPR_SCHEMA_PREFIX))
    {
        let name = rel_str
            .strip_prefix(RIPR_SCHEMA_PREFIX)
            .and_then(|name| name.strip_suffix(".schema.json"));
        if !name.is_some_and(|name| registered.contains(name)) {
            violations.push(format!("{rel_str} has no registered version authority"));
        }
        let schema = read_json(root.join(rel_str))?;
        let props = schema.get("properties").and_then(Value::as_object);
        let Some(props) = props else {
            violations.push(format!("{rel_str} has no properties"));
            continue;
        };
        let key = crate::schema_compat::version_key(rel_str);
        if !props.contains_key(key) {
            violations.push(format!(
                "{rel_str} is missing `{key}` property — every ripr output schema must declare a version (#1720)"
            ));
            continue;
        }
        if let Err(reason) = crate::schema_compat::resolve_outer_version_const(&schema, key) {
            violations.push(format!(
                "{rel_str} {key} must use `const` for a pinned version or a valid `oneOf` compatibility wrapper: {reason} (#1720)"
            ));
        }
    }

    // Stability (#1720): a breaking edit to a published schema needs a
    // version bump relative to the merge base.
    let (compat_violations, compat_summary) =
        crate::schema_compat::check(&root, &published_schemas);
    violations.extend(compat_violations);
    println!("verification contracts: {compat_summary}");

    if violations.is_empty() {
        // The audited count is reported beside the contract count so a run
        // cannot imply coverage of an inventory it never enumerated.
        println!(
            "verification contracts: checked {} supplemental contracts over {subjects_checked} hand-maintained subjects; corpus {} producer subjects discovered, {} validated, {} edge fixture(s); audited {} published schemas",
            CONTRACTS
                .iter()
                .filter(|contract| {
                    !corpus_derived_contract(contract.schema_path, contract.schema_pointer)
                })
                .count(),
            corpus_counts.producer_discovered,
            corpus_counts.producer_validated,
            corpus_counts.edge_validated,
            published_schemas.len()
        );
        Ok(())
    } else {
        Err(format!(
            "verification contract check failed:\n{}",
            violations
                .iter()
                .map(|violation| format!("- {violation}"))
                .collect::<Vec<_>>()
                .join("\n")
        ))
    }
}

/// Reconcile every registered producer with its published schema and the
/// consumer-facing version table, returning the registered schema names.
///
/// Producer sources are read through `read_source` so a test can mutate one
/// producer in isolation and prove the gate notices.
fn version_authority_violations(
    root: &Path,
    published_schemas: &[String],
    read_source: &dyn Fn(&str) -> Result<String, String>,
    violations: &mut Vec<String>,
) -> Result<BTreeSet<&'static str>, String> {
    let version_doc = read_text(root.join("docs/OUTPUT_SCHEMA.md"))?;
    // Audit the disk inventory in both directions, then compare each producer,
    // the published schema, and the consumer-facing version table per row.
    let mut registered = BTreeSet::new();
    for (name, producers) in VERSION_AUTHORITIES {
        if !registered.insert(*name) {
            violations.push(format!("duplicate schema version authority: {name}"));
        }
        let schema_path = format!("schemas/ripr/{name}.schema.json");
        if !published_schemas.contains(&schema_path) {
            violations.push(format!(
                "{schema_path} has an authority but is not published"
            ));
            continue;
        }
        if producers.is_empty() {
            violations.push(format!("{schema_path} has no registered producer"));
            continue;
        }
        let schema = read_json(root.join(&schema_path))?;
        let pinned = pinned_version_at(&schema, crate::schema_compat::version_key(&schema_path));
        for producer in *producers {
            if let Some(violation) = version_type_mismatch(&schema_path, &schema, producer.prefix) {
                violations.push(violation);
            }
            let source = read_source(producer.source_path)?;
            if let Some(violation) = version_mismatch(
                &schema_path,
                pinned.as_deref(),
                producer.source_path,
                &source,
                producer.prefix,
                producer.occurrences,
                &version_doc,
            ) {
                violations.push(violation);
            }
        }
    }
    Ok(registered)
}

/// The schema's pinned `schema_version`: a string const as written, or an
/// unsigned integer const (`ripr help --json` versions with an integer) as
/// its decimal spelling, which is how its producer constant reads.
#[cfg(test)]
fn pinned_version(schema: &Value) -> Option<String> {
    pinned_version_at(schema, "schema_version")
}

/// `pinned_version` for a schema that pins its version under `key` (see
/// `schema_compat::VERSION_KEY_OVERRIDES`).
fn pinned_version_at(schema: &Value, key: &str) -> Option<String> {
    match crate::schema_compat::resolve_outer_version_const(schema, key).ok()? {
        Value::String(version) => Some(version.clone()),
        Value::Number(version) => version.as_u64().map(|version| version.to_string()),
        _ => None,
    }
}

/// `pinned_version` spells an integer const in decimal, so `5` and `"5"`
/// would read alike. The JSON type is part of the contract: a string const
/// pairs only with a string producer constant (a prefix ending in its opening
/// quote) and an integer const only with an integer one.
fn version_type_mismatch(schema_path: &str, schema: &Value, prefix: &str) -> Option<String> {
    let key = crate::schema_compat::version_key(schema_path);
    let schema_is_string =
        match crate::schema_compat::resolve_outer_version_const(schema, key).ok()? {
            Value::String(_) => true,
            Value::Number(_) => false,
            _ => return None,
        };
    let producer_is_string = prefix.ends_with('"');
    (schema_is_string != producer_is_string).then(|| {
        let kind = |string: bool| if string { "a string" } else { "an integer" };
        format!(
            "{schema_path} pins `{key}` as {} but its producer constant `{prefix}` is {}",
            kind(schema_is_string),
            kind(producer_is_string)
        )
    })
}

fn version_mismatch(
    schema_path: &str,
    pinned: Option<&str>,
    source_path: &str,
    source: &str,
    prefix: &str,
    expected_occurrences: usize,
    version_doc: &str,
) -> Option<String> {
    let producers = source
        .split(prefix)
        .skip(1)
        // A string constant ends at its closing quote; an integer constant
        // (a prefix ending in `= `) ends at its semicolon.
        .filter_map(|rest| rest.split_once(['"', ';']).map(|(version, _)| version))
        .collect::<Vec<_>>();
    let doc_row_prefix = format!("| `{schema_path}` | `");
    let documented = version_doc
        .lines()
        .filter_map(|line| {
            line.strip_prefix(&doc_row_prefix)?
                .split_once('`')
                .map(|(version, _)| version)
        })
        .collect::<Vec<_>>();
    if pinned.is_some()
        && producers.len() == expected_occurrences
        && producers.iter().all(|version| Some(*version) == pinned)
        && documented.len() == 1
        && documented[0] == pinned.unwrap_or("")
    {
        None
    } else {
        Some(format!(
            "{schema_path} version mismatch: schema={pinned:?}, {source_path}={producers:?} (expected {expected_occurrences} producer occurrences), docs/OUTPUT_SCHEMA.md={documented:?}"
        ))
    }
}

impl VerificationContract {
    /// Resolve the fixture values this contract validates, reporting a
    /// violation for any registered pointer that does not resolve.
    #[cfg(test)]
    fn subjects<'a>(
        &self,
        fixture: &'a Value,
        violations: &mut Vec<String>,
    ) -> Vec<(String, &'a Value)> {
        match self.subject {
            ContractSubject::Document => vec![(self.fixture_path.to_string(), fixture)],
            ContractSubject::Pointer(pointer) => match fixture.pointer(pointer) {
                Some(value) => vec![(format!("{}{pointer}", self.fixture_path), value)],
                None => {
                    violations.push(format!(
                        "{} does not contain the registered subject `{pointer}`",
                        self.fixture_path
                    ));
                    Vec::new()
                }
            },
            ContractSubject::EachItem { array, item } => {
                let Some(entries) = fixture.pointer(array).and_then(Value::as_array) else {
                    violations.push(format!(
                        "{} does not contain the registered subject array `{array}`",
                        self.fixture_path
                    ));
                    return Vec::new();
                };
                entries
                    .iter()
                    .enumerate()
                    .filter_map(|(index, entry)| {
                        // A case the corpus advertises as invalid is a negative,
                        // not a positive subject. Feeding it here reported it as
                        // a passing subject and inflated the denominator: the
                        // record is schema-valid, because its invalidity is
                        // semantic (root identity, producer-bound command
                        // digest) and enforced by a narrower authority this path
                        // never calls. The advertised negative was therefore
                        // never exercised while the count implied it was.
                        if is_advertised_negative(entry) {
                            return None;
                        }
                        let value = match item {
                            None => Some(entry),
                            Some(item) => entry.pointer(item),
                        };
                        // An entry that does not expose the registered member
                        // is not a subject of this contract; the corpus keeps
                        // patch-shaped negative cases alongside whole records.
                        value.map(|value| {
                            (
                                format!(
                                    "{}{array}/{index}{}",
                                    self.fixture_path,
                                    item.unwrap_or_default()
                                ),
                                value,
                            )
                        })
                    })
                    .collect()
            }
        }
    }

    fn exact_subjects<'a>(
        &self,
        fixture: &'a ExactValue,
        violations: &mut Vec<String>,
    ) -> Vec<(String, &'a ExactValue)> {
        match self.subject {
            ContractSubject::Document => vec![(self.fixture_path.to_string(), fixture)],
            ContractSubject::Pointer(pointer) => match fixture.pointer(pointer) {
                Some(value) => vec![(format!("{}{pointer}", self.fixture_path), value)],
                None => {
                    violations.push(format!(
                        "{} does not contain the registered subject `{pointer}`",
                        self.fixture_path
                    ));
                    Vec::new()
                }
            },
            ContractSubject::EachItem { array, item } => {
                let Some(entries) = fixture.pointer(array).and_then(ExactValue::as_array) else {
                    violations.push(format!(
                        "{} does not contain the registered subject array `{array}`",
                        self.fixture_path
                    ));
                    return Vec::new();
                };
                entries
                    .iter()
                    .enumerate()
                    .filter_map(|(index, entry)| {
                        // A case the corpus advertises as invalid is a negative,
                        // not a positive subject. Feeding it here reported it as
                        // a passing subject and inflated the denominator: the
                        // record is schema-valid, because its invalidity is
                        // semantic (root identity, producer-bound command
                        // digest) and enforced by a narrower authority this path
                        // never calls. The advertised negative was therefore
                        // never exercised while the count implied it was.
                        if is_advertised_negative_exact(entry) {
                            return None;
                        }
                        let value = match item {
                            None => Some(entry),
                            Some(item) => entry.pointer(item),
                        };
                        // An entry that does not expose the registered member
                        // is not a subject of this contract; the corpus keeps
                        // patch-shaped negative cases alongside whole records.
                        value.map(|value| {
                            (
                                format!(
                                    "{}{array}/{index}{}",
                                    self.fixture_path,
                                    item.unwrap_or_default()
                                ),
                                value,
                            )
                        })
                    })
                    .collect()
            }
        }
    }
}

/// Every published schema under `schemas/`, as repository-relative paths with
/// forward slashes, sorted.
///
/// This is the inventory both verification documents claim to cover. Deriving
/// it from disk is what makes that claim checkable: a schema added without a
/// README link or an audit row is reported here instead of sitting unaudited
/// behind a passing gate.
fn published_schema_paths(root: &Path) -> Result<Vec<String>, String> {
    let mut paths = Vec::new();
    collect_published_schemas(root, &root.join(SCHEMAS_DIRECTORY), &mut paths)?;
    paths.sort();
    Ok(paths)
}

fn collect_published_schemas(
    root: &Path,
    directory: &Path,
    paths: &mut Vec<String>,
) -> Result<(), String> {
    if !directory.is_dir() {
        return Ok(());
    }
    let mut entries = fs::read_dir(directory)
        .map_err(|error| format!("failed to read {}: {error}", directory.display()))?
        .map(|entry| {
            entry
                .map(|entry| entry.path())
                .map_err(|error| format!("failed to read a {SCHEMAS_DIRECTORY} entry: {error}"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    entries.sort();
    for path in entries {
        if path.is_dir() {
            collect_published_schemas(root, &path, paths)?;
            continue;
        }
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if !name.ends_with(SCHEMA_FILE_SUFFIX) {
            continue;
        }
        let relative = path
            .strip_prefix(root)
            .map_err(|error| format!("{} is outside the repository: {error}", path.display()))?;
        paths.push(relative.to_string_lossy().replace('\\', "/"));
    }
    Ok(())
}

/// Reports each published schema that one of the two verification documents
/// does not mention.
///
/// The two rules stay separate on purpose. The README says where a schema
/// lives; the audit says which producer emits the bytes it describes and which
/// negative mutation proves that. A schema listed in one and absent from the
/// other is the case that actually occurred, so collapsing them into a single
/// "documented somewhere" test would have reported nothing.
fn schema_documentation_violations(
    published_schemas: &[String],
    readme: &str,
    audit: &str,
) -> Vec<String> {
    let mut violations = Vec::new();
    for schema_path in published_schemas {
        if !lists_schema_in_a_table_row(readme, schema_path) {
            violations.push(format!(
                "{VERIFICATION_README} has no schema-table row linking `{schema_path}`"
            ));
        }
        if !lists_schema_in_a_table_row(audit, schema_path) {
            violations.push(format!(
                "{SCHEMA_PRODUCER_AUDIT} has no audit-table row for `{schema_path}` — every published schema must name its producer and canonical subject, or carry an explicit exemption"
            ));
        }
    }
    violations
}

/// Whether `document` carries `schema_path` as a cell of a Markdown table
/// row, which is how both verification documents list a schema.
///
/// Searching the whole document instead would accept a passing mention
/// anywhere in it — a sentence, a note, a code block — while the violation
/// that silences claims a row exists. That is the same overstated contract
/// this gate exists to close, one level down.
///
/// The cell is matched with its backticks, so a longer path that merely
/// begins with this one, such as a `.bak` copy, cannot stand in for it.
fn lists_schema_in_a_table_row(document: &str, schema_path: &str) -> bool {
    let cell = format!("`{schema_path}`");
    document
        .lines()
        .any(|line| line.trim_start().starts_with('|') && line.contains(&cell))
}

pub(crate) fn validate_json_file_against_schema(
    root: &Path,
    value_path: &str,
    schema_path: &str,
) -> Result<(), String> {
    let schema = read_exact_json(root.join(schema_path))?;
    let value = read_exact_json(root.join(value_path))?;
    let mut violations = Vec::new();
    validate_exact_value_against_schema(
        &value,
        &schema,
        &schema,
        value_path.to_string(),
        &mut violations,
    );
    if violations.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "{value_path} does not match {schema_path}:\n{}",
            violations
                .iter()
                .map(|violation| format!("- {violation}"))
                .collect::<Vec<_>>()
                .join("\n")
        ))
    }
}

fn validate_schema_document(path: &str, schema: &Value, violations: &mut Vec<String>) {
    let Some(object) = schema.as_object() else {
        violations.push(format!("{path} must be a JSON object"));
        return;
    };

    if object.get("$schema").and_then(Value::as_str)
        != Some("https://json-schema.org/draft/2020-12/schema")
    {
        violations.push(format!("{path} must use JSON Schema draft 2020-12"));
    }
    if object.get("$id").and_then(Value::as_str).is_none() {
        violations.push(format!("{path} is missing `$id`"));
    }
    if object.get("type").and_then(Value::as_str) != Some("object") {
        violations.push(format!("{path} top-level type must be object"));
    }

    let required = string_array(object.get("required"));
    if required.is_empty() {
        violations.push(format!("{path} must define at least one required field"));
    }

    let properties = object
        .get("properties")
        .and_then(Value::as_object)
        .map(|properties| {
            properties
                .keys()
                .map(String::as_str)
                .collect::<BTreeSet<_>>()
        })
        .unwrap_or_default();
    if properties.is_empty() {
        violations.push(format!("{path} must define top-level properties"));
    }

    for field in required {
        if !properties.contains(field.as_str()) {
            violations.push(format!(
                "{path} requires `{field}` but does not define it in properties"
            ));
        }
    }
}

// Unsupported numeric input must not be turned into a match by `not`, `if`,
// or another combinator. Check the entire input and all numeric bounds before
// entering the boolean schema evaluation.
fn supported_numeric_input(value: &ExactValue, remaining: &mut usize) -> bool {
    if *remaining == 0 {
        return false;
    }
    *remaining -= 1;
    match value {
        ExactValue::Number(_) => exact_schema_number(value).is_some(),
        ExactValue::Array(values) => values
            .iter()
            .all(|value| supported_numeric_input(value, remaining)),
        ExactValue::Object(values) => values
            .values()
            .all(|value| supported_numeric_input(value, remaining)),
        _ => true,
    }
}

const MAX_SCHEMA_DEPTH: usize = 128;
const MAX_SCHEMA_STEPS: usize = 50_000;
const MAX_INPUT_NODES: usize = crate::exact_schema_json::MAX_JSON_NODES;
/// Evaluation steps allowed per input node once a document outgrows
/// [`MAX_SCHEMA_STEPS`] (#19520). The fixed budget stops a runaway schema; it
/// should not refuse a large valid document. The committed producer corpora
/// and a 2,000-seam `repo-seams` inventory use about 12 steps a node, so 32
/// leaves headroom, and [`MAX_INPUT_NODES`] keeps the total bounded
/// (3.2 million steps at most).
const SCHEMA_STEPS_PER_INPUT_NODE: usize = 32;

/// The evaluation budget for a document of `input_nodes` nodes: the fixed
/// floor for ordinary documents, growing with size for large ones, so a schema
/// that does more than [`SCHEMA_STEPS_PER_INPUT_NODE`] steps a node still runs
/// out on any input.
fn schema_steps_for_input(input_nodes: usize) -> usize {
    MAX_SCHEMA_STEPS.max(input_nodes.saturating_mul(SCHEMA_STEPS_PER_INPUT_NODE))
}

/// Reference state for the numeric-bounds preflight. Recursion that descends
/// into the instance (through `properties`, `items`, `additionalProperties` or
/// `prefixItems`) is ordinary JSON Schema, as in the OASIS SARIF schema's
/// `exception.innerExceptions` or `node.children`: each step consumes a value,
/// so evaluation terminates. A reference cycle that never passes such a
/// descent, such as `{"$ref": "#"}`, never consumes a value and is refused.
///
/// Each reference body is walked once. While walking it, every reference
/// reached without a descent relative to that body is recorded as a
/// value-free edge. The edges depend only on the body, not on the order or
/// context in which it was first reached, so [`RefWalk::has_value_free_cycle`]
/// decides the refusal on the complete graph after the walk. The evaluation
/// budget remains the termination authority for anything else.
#[derive(Default)]
struct RefWalk {
    active: BTreeSet<String>,
    checked: BTreeSet<String>,
    /// Open reference bodies with the descent count at which each opened.
    frames: Vec<(String, usize)>,
    value_free_edges: BTreeMap<String, BTreeSet<String>>,
    descents: usize,
}

impl RefWalk {
    fn record_edge(&mut self, target: &str) {
        if let Some((source, opened_at)) = self.frames.last()
            && *opened_at == self.descents
        {
            self.value_free_edges
                .entry(source.clone())
                .or_default()
                .insert(target.to_string());
        }
    }

    /// Iterative three-colour depth-first search over the value-free edges.
    fn has_value_free_cycle(&self) -> bool {
        let mut finished: BTreeSet<&str> = BTreeSet::new();
        for start in self.value_free_edges.keys() {
            if finished.contains(start.as_str()) {
                continue;
            }
            let mut on_path: BTreeSet<&str> = BTreeSet::from([start.as_str()]);
            let mut stack = vec![(start.as_str(), self.successors(start))];
            while let Some((node, successors)) = stack.last_mut() {
                match successors.next() {
                    Some(next) if on_path.contains(next) => return true,
                    Some(next) if finished.contains(next) => {}
                    Some(next) => {
                        on_path.insert(next);
                        stack.push((next, self.successors(next)));
                    }
                    None => {
                        let node = *node;
                        on_path.remove(node);
                        finished.insert(node);
                        stack.pop();
                    }
                }
            }
        }
        false
    }

    fn successors<'a>(&'a self, node: &str) -> impl Iterator<Item = &'a str> + use<'a> {
        self.value_free_edges
            .get(node)
            .into_iter()
            .flatten()
            .map(String::as_str)
    }
}

fn supported_numeric_bounds(
    schema: &ExactValue,
    root: &ExactValue,
    refs: &mut RefWalk,
    depth: usize,
    remaining: &mut usize,
) -> bool {
    if depth >= MAX_SCHEMA_DEPTH || *remaining == 0 {
        return false;
    }
    *remaining -= 1;
    let Some(object) = schema.as_object() else {
        return true;
    };
    if let Some(reference) = object.get("$ref").and_then(ExactValue::as_str) {
        let cost = 1 + reference.len() / 1024;
        if *remaining < cost {
            return false;
        }
        *remaining -= cost;
        refs.record_edge(reference);
        if !refs.active.contains(reference) && !refs.checked.contains(reference) {
            refs.active.insert(reference.to_string());
            refs.frames.push((reference.to_string(), refs.descents));
            let supported = resolve_ref(root, reference).is_some_and(|target| {
                supported_numeric_bounds(target, root, refs, depth + 1, remaining)
            });
            refs.frames.pop();
            refs.active.remove(reference);
            if !supported {
                return false;
            }
            refs.checked.insert(reference.to_string());
        }
    }
    for (key, value) in object {
        let cost = 1 + key.len() / 1024;
        if *remaining < cost {
            return false;
        }
        *remaining -= cost;
        let descends = matches!(
            key.as_str(),
            "properties" | "items" | "additionalProperties" | "prefixItems"
            // Definitions are not applied to the current value in place, so a
            // reference inside one is not a value-free edge of the enclosing body.
            | "$defs" | "definitions"
        );
        if descends {
            refs.descents += 1;
        }
        let supported = match key.as_str() {
            "minimum" | "maximum" | "const" | "enum" => supported_numeric_input(value, remaining),
            "properties" | "$defs" | "definitions" => value.as_object().is_none_or(|entries| {
                entries
                    .values()
                    .all(|entry| supported_numeric_bounds(entry, root, refs, depth + 1, remaining))
            }),
            "allOf" | "anyOf" | "oneOf" | "prefixItems" => value.as_array().is_none_or(|entries| {
                entries
                    .iter()
                    .all(|entry| supported_numeric_bounds(entry, root, refs, depth + 1, remaining))
            }),
            "not" | "if" | "then" | "else" | "items" | "additionalProperties" => {
                supported_numeric_bounds(value, root, refs, depth + 1, remaining)
            }
            _ => true,
        };
        if descends {
            refs.descents -= 1;
        }
        if !supported {
            return false;
        }
    }
    true
}

struct ValidationBudget {
    remaining: usize,
    depth: usize,
    exhausted: bool,
}

// Typed keys preserve the distinctions between JSON types while normalizing
// numbers mathematically, including nested values. The caller preflights all
// numbers so an unsupported value never becomes a successful comparison.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum SchemaValueKey {
    Null,
    Boolean(bool),
    Number(num_bigint::BigInt, i64),
    String(String),
    Array(Vec<SchemaValueKey>),
    Object(Vec<(String, SchemaValueKey)>),
}

fn charge_validation_work(budget: &mut ValidationBudget, amount: usize) -> bool {
    if budget.exhausted || budget.remaining < amount {
        budget.exhausted = true;
        return false;
    }
    budget.remaining -= amount;
    true
}

fn schema_value_key(value: &ExactValue, budget: &mut ValidationBudget) -> Option<SchemaValueKey> {
    let byte_cost = match value {
        ExactValue::String(text) | ExactValue::Number(text) => text.len() / 1024,
        _ => 0,
    };
    if !charge_validation_work(budget, 1 + byte_cost) {
        return None;
    }
    Some(match value {
        ExactValue::Null => SchemaValueKey::Null,
        ExactValue::Bool(b) => SchemaValueKey::Boolean(*b),
        ExactValue::Number(_) => {
            let (coefficient, scale) = exact_schema_number(value)?
                .normalized()
                .as_bigint_and_exponent();
            SchemaValueKey::Number(coefficient, scale)
        }
        ExactValue::String(s) => SchemaValueKey::String(s.clone()),
        ExactValue::Array(values) => SchemaValueKey::Array(
            values
                .iter()
                .map(|value| schema_value_key(value, budget))
                .collect::<Option<_>>()?,
        ),
        ExactValue::Object(values) => {
            let mut keys = Vec::with_capacity(values.len());
            for (key, value) in values {
                if !charge_validation_work(budget, 1 + key.len() / 1024) {
                    return None;
                }
                keys.push((key.clone(), schema_value_key(value, budget)?));
            }
            keys.sort_unstable_by(|a, b| a.0.cmp(&b.0));
            SchemaValueKey::Object(keys)
        }
    })
}

fn schema_values_equal(
    left: &ExactValue,
    right: &ExactValue,
    budget: &mut ValidationBudget,
) -> bool {
    match (
        schema_value_key(left, budget),
        schema_value_key(right, budget),
    ) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

// Sweep lookalike selection must use the same mathematical equality as
// validation, and must report unsupported comparisons rather than skipping.
pub(crate) fn exact_schema_values_equal(
    left: &ExactValue,
    right: &ExactValue,
) -> Result<bool, String> {
    let mut remaining = MAX_INPUT_NODES;
    if !supported_numeric_input(left, &mut remaining)
        || !supported_numeric_input(right, &mut remaining)
    {
        return Err("unsupported numeric precision or comparison size".into());
    }
    let mut budget = ValidationBudget {
        remaining: MAX_SCHEMA_STEPS,
        depth: 0,
        exhausted: false,
    };
    let equal = schema_values_equal(left, right, &mut budget);
    if budget.exhausted {
        return Err("schema equality resource limit exceeded".into());
    }
    Ok(equal)
}

pub(crate) fn validate_exact_value_against_schema(
    value: &ExactValue,
    schema: &ExactValue,
    root_schema: &ExactValue,
    location: String,
    violations: &mut Vec<String>,
) {
    let mut refs = RefWalk::default();
    let mut preflight_remaining = MAX_SCHEMA_STEPS;
    let mut input_remaining = MAX_INPUT_NODES;
    if !supported_numeric_input(value, &mut input_remaining)
        || !supported_numeric_bounds(
            root_schema,
            root_schema,
            &mut refs,
            0,
            &mut preflight_remaining,
        )
        || !supported_numeric_bounds(schema, root_schema, &mut refs, 0, &mut preflight_remaining)
        || refs.has_value_free_cycle()
    {
        violations.push(format!("{location}: unsupported numeric precision or invalid, recursive, or excessively deep schema reference"));
        return;
    }
    let mut budget = ValidationBudget {
        remaining: schema_steps_for_input(MAX_INPUT_NODES - input_remaining),
        depth: 0,
        exhausted: false,
    };
    validate_value_against_schema_inner(
        value,
        schema,
        root_schema,
        location.clone(),
        violations,
        &mut budget,
    );
    if budget.exhausted {
        violations.push(format!(
            "{location}: schema evaluation resource limit exceeded"
        ));
    }
}

fn validate_value_against_schema_inner(
    value: &ExactValue,
    schema: &ExactValue,
    root_schema: &ExactValue,
    location: String,
    violations: &mut Vec<String>,
    budget: &mut ValidationBudget,
) {
    if budget.exhausted
        || budget.depth >= MAX_SCHEMA_DEPTH
        || !charge_validation_work(budget, 1 + location.len() / 1024)
    {
        budget.exhausted = true;
        return;
    }
    budget.depth += 1;
    match schema.as_bool() {
        Some(false) => violations.push(format!("{location}: false schema rejects value")),
        Some(true) => {}
        None => {
            validate_value_against_schema_impl(
                value,
                schema,
                root_schema,
                location,
                violations,
                budget,
            );
        }
    }
    budget.depth -= 1;
}

fn validate_value_against_schema_impl(
    value: &ExactValue,
    schema: &ExactValue,
    root_schema: &ExactValue,
    location: String,
    violations: &mut Vec<String>,
    budget: &mut ValidationBudget,
) {
    // `$ref` does not suppress its siblings. A schema may write
    // `{"$ref": "...", "minItems": 1}`, and returning here would silently drop
    // every sibling keyword — an empty array passed `minItems: 1` because this
    // path never reached the array checks. Validate the referenced schema, then
    // fall through so the sibling keywords on this schema object are evaluated
    // too.
    if let Some(reference) = schema.get("$ref").and_then(ExactValue::as_str) {
        if !charge_validation_work(budget, 1 + reference.len() / 1024) {
            return;
        }
        match resolve_ref(root_schema, reference) {
            Some(resolved) => validate_value_against_schema_inner(
                value,
                resolved,
                root_schema,
                location.clone(),
                violations,
                budget,
            ),
            None => violations.push(format!(
                "{location}: unresolved schema reference {reference}"
            )),
        }
    }

    if budget.exhausted {
        return;
    }

    if let Some(all_of) = schema.get("allOf").and_then(ExactValue::as_array) {
        for (index, subschema) in all_of.iter().enumerate() {
            if budget.exhausted {
                return;
            }
            validate_value_against_schema_inner(
                value,
                subschema,
                root_schema,
                format!("{location}/allOf[{index}]"),
                violations,
                budget,
            );
        }
    }

    if budget.exhausted {
        return;
    }

    if let Some(any_of) = schema.get("anyOf").and_then(ExactValue::as_array) {
        let mut matched = false;
        let mut messages = Vec::new();
        for subschema in any_of {
            if budget.exhausted {
                return;
            }
            let mut nested = Vec::new();
            validate_value_against_schema_inner(
                value,
                subschema,
                root_schema,
                location.clone(),
                &mut nested,
                budget,
            );
            if nested.is_empty() {
                matched = true;
                break;
            }
            messages.extend(nested);
        }
        if !matched {
            let bytes = messages.iter().fold(location.len(), |total, message| {
                total.saturating_add(message.len())
            });
            if !charge_validation_work(budget, 1 + bytes / 1024) {
                return;
            }
            violations.push(format!(
                "{location}: did not match any allowed schema ({})",
                messages.join("; ")
            ));
        }
    }

    if budget.exhausted {
        return;
    }

    if let Some(one_of) = schema.get("oneOf").and_then(ExactValue::as_array) {
        let mut messages = Vec::new();
        let mut matches = 0;
        for subschema in one_of {
            if budget.exhausted {
                return;
            }
            let mut nested = Vec::new();
            validate_value_against_schema_inner(
                value,
                subschema,
                root_schema,
                location.clone(),
                &mut nested,
                budget,
            );
            if budget.exhausted {
                return;
            }
            if nested.is_empty() {
                matches += 1;
            }
            messages.extend(nested);
        }
        if matches != 1 {
            let bytes = messages.iter().fold(location.len(), |total, message| {
                total.saturating_add(message.len())
            });
            if !charge_validation_work(budget, 1 + bytes / 1024) {
                return;
            }
            violations.push(format!(
                "{location}: matched {matches} of {} mutually exclusive schemas ({})",
                one_of.len(),
                messages.join("; ")
            ));
        }
    }

    // `if`/`then`/`else` carry the conditional field requirements that make a
    // state vocabulary closed — a validator that skipped them would accept a
    // state paired with evidence the schema forbids.
    if budget.exhausted {
        return;
    }

    if let Some(condition) = schema.get("if") {
        let mut condition_violations = Vec::new();
        validate_value_against_schema_inner(
            value,
            condition,
            root_schema,
            location.clone(),
            &mut condition_violations,
            budget,
        );
        if budget.exhausted {
            return;
        }
        let branch = if condition_violations.is_empty() {
            schema.get("then")
        } else {
            schema.get("else")
        };
        if let Some(branch) = branch {
            validate_value_against_schema_inner(
                value,
                branch,
                root_schema,
                location.clone(),
                violations,
                budget,
            );
        }
    }

    if budget.exhausted {
        return;
    }

    if let Some(negated) = schema.get("not") {
        let mut nested = Vec::new();
        validate_value_against_schema_inner(
            value,
            negated,
            root_schema,
            location.clone(),
            &mut nested,
            budget,
        );
        if budget.exhausted {
            return;
        }
        if nested.is_empty() {
            violations.push(format!("{location}: matched a forbidden schema"));
        }
    }

    if budget.exhausted {
        return;
    }

    if let Some(expected) = schema.get("const") {
        let matched = schema_values_equal(value, expected, budget);
        if budget.exhausted {
            return;
        }
        if !matched {
            violations.push(format!(
                "{location}: expected const {}, got {}",
                compact_exact_json(expected),
                compact_exact_json(value)
            ));
        }
    }

    if let Some(allowed) = schema.get("enum").and_then(ExactValue::as_array) {
        let mut matched = false;
        for candidate in allowed {
            if budget.exhausted {
                return;
            }
            if schema_values_equal(candidate, value, budget) {
                matched = true;
                break;
            }
        }
        if budget.exhausted {
            return;
        }
        if !matched {
            violations.push(format!(
                "{location}: value {} is not in enum",
                compact_exact_json(value)
            ));
        }
    }

    if budget.exhausted {
        return;
    }

    if let Some(schema_type) = schema.get("type") {
        validate_type(value, schema_type, &location, violations, budget);
    }
    if budget.exhausted {
        return;
    }

    if value.is_object() {
        validate_object(value, schema, root_schema, &location, violations, budget);
    }
    if value.is_array() {
        validate_array(value, schema, root_schema, &location, violations, budget);
    }
    if let Some(text) = value.as_str() {
        validate_string(text, schema, &location, violations, budget);
    }
    if value.is_number() {
        validate_number(value, schema, &location, violations);
    }
}

fn validate_object(
    value: &ExactValue,
    schema: &ExactValue,
    root_schema: &ExactValue,
    location: &str,
    violations: &mut Vec<String>,
    budget: &mut ValidationBudget,
) {
    let Some(object) = value.as_object() else {
        return;
    };

    // `required` is independent of `properties`. A conditional `then` branch is
    // routinely written as `{"required": ["duplicate_of"]}` with no
    // `properties` at all, and returning early on a missing `properties` made
    // every such branch unenforceable — the malformed value was accepted with
    // zero violations.
    if let Some(required) = schema.get("required").and_then(ExactValue::as_array) {
        for entry in required {
            let cost = 1 + entry.as_str().map_or(0, |field| field.len() / 1024);
            if !charge_validation_work(budget, cost) {
                return;
            }
            let Some(field) = entry.as_str() else {
                continue;
            };
            if !object.contains_key(field) {
                if !charge_validation_work(budget, 1 + location.len() / 1024 + field.len() / 1024) {
                    return;
                }
                violations.push(format!("{location}: missing required field `{field}`"));
            }
        }
    }

    if let Some(min_properties) = schema.get("minProperties").and_then(ExactValue::as_u64)
        && (object.len() as u64) < min_properties
    {
        if !charge_validation_work(budget, 1 + location.len() / 1024) {
            return;
        }
        violations.push(format!(
            "{location}: object has fewer than minProperties {min_properties}"
        ));
    }

    // `dependentRequired`: a present trigger field requires each listed
    // field. Published schemas pair fields this way (a refusal's
    // `run_status` with its `limitations`), so ignoring the keyword let a
    // capture that dropped one half pass (#17458).
    if let Some(dependencies) = schema
        .get("dependentRequired")
        .and_then(ExactValue::as_object)
    {
        for (trigger, needed) in dependencies {
            if !charge_validation_work(budget, 1 + trigger.len() / 1024) {
                return;
            }
            if !object.contains_key(trigger) {
                continue;
            }
            let Some(needed) = needed.as_array() else {
                continue;
            };
            for entry in needed {
                let Some(field) = entry.as_str() else {
                    continue;
                };
                if !charge_validation_work(budget, 1 + field.len() / 1024) {
                    return;
                }
                if !object.contains_key(field) {
                    if !charge_validation_work(
                        budget,
                        1 + location.len() / 1024 + trigger.len() / 1024 + field.len() / 1024,
                    ) {
                        return;
                    }
                    violations.push(format!(
                        "{location}: field `{trigger}` requires field `{field}`"
                    ));
                }
            }
        }
    }

    let properties = schema.get("properties").and_then(ExactValue::as_object);

    if let Some(additional) = schema.get("additionalProperties")
        && (additional.as_bool() == Some(false) || additional.is_object())
    {
        for (field, field_value) in object {
            if !charge_validation_work(budget, 1 + field.len() / 1024) {
                return;
            }
            if properties.is_some_and(|declared| declared.contains_key(field)) {
                continue;
            }
            if additional.as_bool() == Some(false) {
                if !charge_validation_work(budget, 1 + location.len() / 1024 + field.len() / 1024) {
                    return;
                }
                violations.push(format!("{location}: unexpected field `{field}`"));
            } else {
                if !charge_validation_work(budget, 1 + location.len() / 1024) {
                    return;
                }
                validate_value_against_schema_inner(
                    field_value,
                    additional,
                    root_schema,
                    format!("{location}.{field}"),
                    violations,
                    budget,
                );
            }
        }
    }

    let Some(properties) = properties else {
        return;
    };
    for (field, field_schema) in properties {
        if !charge_validation_work(budget, 1 + field.len() / 1024) {
            return;
        }
        if let Some(field_value) = object.get(field) {
            if !charge_validation_work(budget, 1 + location.len() / 1024) {
                return;
            }
            validate_value_against_schema_inner(
                field_value,
                field_schema,
                root_schema,
                format!("{location}.{field}"),
                violations,
                budget,
            );
        }
    }
}

fn validate_array(
    value: &ExactValue,
    schema: &ExactValue,
    root_schema: &ExactValue,
    location: &str,
    violations: &mut Vec<String>,
    budget: &mut ValidationBudget,
) {
    let Some(items) = value.as_array() else {
        return;
    };

    if let Some(min_items) = schema.get("minItems").and_then(ExactValue::as_u64)
        && (items.len() as u64) < min_items
    {
        violations.push(format!(
            "{location}: array shorter than minItems {min_items}"
        ));
    }
    if let Some(max_items) = schema.get("maxItems").and_then(ExactValue::as_u64)
        && (items.len() as u64) > max_items
    {
        violations.push(format!(
            "{location}: array longer than maxItems {max_items}"
        ));
    }
    if schema.get("uniqueItems").and_then(ExactValue::as_bool) == Some(true) {
        let mut seen = BTreeSet::new();
        for item in items {
            let Some(key) = schema_value_key(item, budget) else {
                violations.push(format!("{location}: unsupported numeric precision"));
                return;
            };
            if !seen.insert(key) {
                if !charge_validation_work(budget, 1 + location.len() / 1024) {
                    return;
                }
                violations.push(format!(
                    "{location}: uniqueItems violated by duplicate {}",
                    compact_exact_json(item)
                ));
            }
        }
    }

    // Draft 2020-12: `prefixItems` binds a schema to each leading position,
    // and `items` then applies only to the positions after the prefix. A
    // `prefixItems` that is not an array is reported, never skipped.
    let prefix = match schema.get("prefixItems") {
        None => &[][..],
        Some(prefix) => match prefix.as_array() {
            Some(prefix) => prefix.as_slice(),
            None => {
                violations.push(format!("{location}: unsupported prefixItems value"));
                return;
            }
        },
    };
    for (index, (item, item_schema)) in items.iter().zip(prefix).enumerate() {
        if !charge_validation_work(budget, 1 + location.len() / 1024) {
            return;
        }
        validate_value_against_schema_inner(
            item,
            item_schema,
            root_schema,
            format!("{location}[{index}]"),
            violations,
            budget,
        );
    }

    let Some(items_schema) = schema.get("items") else {
        return;
    };
    for (index, item) in items.iter().enumerate().skip(prefix.len()) {
        if !charge_validation_work(budget, 1 + location.len() / 1024) {
            return;
        }
        validate_value_against_schema_inner(
            item,
            items_schema,
            root_schema,
            format!("{location}[{index}]"),
            violations,
            budget,
        );
    }
}

fn validate_string(
    text: &str,
    schema: &ExactValue,
    location: &str,
    violations: &mut Vec<String>,
    budget: &mut ValidationBudget,
) {
    let constraints = ["minLength", "maxLength", "pattern"]
        .iter()
        .filter(|key| schema.get(key).is_some())
        .count();
    if constraints != 0
        && !charge_validation_work(budget, constraints.saturating_mul(1 + text.len() / 1024))
    {
        return;
    }
    if let Some(min_length) = schema.get("minLength").and_then(ExactValue::as_u64)
        && text.chars().count() < min_length as usize
    {
        violations.push(format!(
            "{location}: string shorter than minLength {min_length}"
        ));
    }
    if let Some(max_length) = schema.get("maxLength").and_then(ExactValue::as_u64)
        && text.chars().count() > max_length as usize
    {
        violations.push(format!(
            "{location}: string longer than maxLength {max_length}"
        ));
    }
    // `pattern` carries the identity commitments — commit SHAs, `sha256:`
    // digests, relative working directories. Compilation is fail-closed, so an
    // uninterpretable pattern is reported rather than assumed satisfied.
    if let Some(pattern) = schema.get("pattern").and_then(ExactValue::as_str) {
        if !charge_validation_work(budget, 1 + pattern.len() / 1024) {
            return;
        }
        match SchemaPattern::compile(pattern) {
            Ok(compiled) => {
                if !compiled.is_match(text) {
                    violations.push(format!(
                        "{location}: string does not match pattern {pattern}"
                    ));
                }
            }
            Err(error) => violations.push(format!("{location}: {error}")),
        }
    }
}

// Limit the exact decimal work performed on a single JSON number. Parsed JSON
// outside these limits is rejected when integer or numeric bounds are checked.
fn exact_schema_number(value: &ExactValue) -> Option<bigdecimal::BigDecimal> {
    let number = value.as_number()?;
    let text = number.to_string();
    if text.len() > 256 {
        return None;
    }
    let decimal: bigdecimal::BigDecimal = text.parse().ok()?;
    let (_, scale) = decimal.as_bigint_and_exponent();
    if !(-256..=256).contains(&scale) {
        return None;
    }
    Some(decimal)
}

fn validate_number(
    value: &ExactValue,
    schema: &ExactValue,
    location: &str,
    violations: &mut Vec<String>,
) {
    for (keyword, below) in [("minimum", true), ("maximum", false)] {
        let Some(bound) = schema.get(keyword).filter(|v| v.is_number()) else {
            continue;
        };
        match (exact_schema_number(value), exact_schema_number(bound)) {
            (Some(actual), Some(limit)) => {
                if (below && actual < limit) || (!below && actual > limit) {
                    let direction = if below { "below" } else { "above" };
                    violations.push(format!("{location}: number {direction} {keyword} {bound}"));
                }
            }
            _ => violations.push(format!(
                "{location}: unsupported numeric precision for {keyword}"
            )),
        }
    }
}

fn validate_type(
    value: &ExactValue,
    schema_type: &ExactValue,
    location: &str,
    violations: &mut Vec<String>,
    budget: &mut ValidationBudget,
) {
    let mut allowed = Vec::new();
    match schema_type {
        ExactValue::String(text) => {
            if !charge_validation_work(budget, 1 + text.len() / 1024) {
                return;
            }
            allowed.push(text.as_str());
        }
        ExactValue::Array(values) => {
            for entry in values {
                let cost = 1 + entry.as_str().map_or(0, |text| text.len() / 1024);
                if !charge_validation_work(budget, cost) {
                    return;
                }
                if let Some(text) = entry.as_str() {
                    allowed.push(text);
                }
            }
        }
        _ => {
            violations.push(format!("{location}: schema type must be string or array"));
            return;
        }
    }
    if !allowed
        .iter()
        .any(|allowed_type| value_matches_type(value, allowed_type))
    {
        violations.push(format!(
            "{location}: expected type {}, got {}",
            allowed.join("|"),
            value_type(value)
        ));
    }
}

fn value_matches_type(value: &ExactValue, expected_type: &str) -> bool {
    match expected_type {
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => value.is_string(),
        "number" => value.is_number(),
        "integer" => json_number_is_integer(value),
        "boolean" => value.is_boolean(),
        "null" => value.is_null(),
        _ => false,
    }
}

/// Check the exact source decimal represented by the validator-local value,
/// within the documented limits.
fn json_number_is_integer(value: &ExactValue) -> bool {
    exact_schema_number(value)
        .is_some_and(|number| number.normalized().as_bigint_and_exponent().1 <= 0)
}

fn value_type(value: &ExactValue) -> &'static str {
    match value {
        ExactValue::Null => "null",
        ExactValue::Bool(_) => "boolean",
        ExactValue::Number(_) => "number",
        ExactValue::String(_) => "string",
        ExactValue::Array(_) => "array",
        ExactValue::Object(_) => "object",
    }
}

fn resolve_ref<'a>(root_schema: &'a ExactValue, reference: &str) -> Option<&'a ExactValue> {
    let pointer = reference.strip_prefix('#')?;
    root_schema.pointer(pointer)
}

fn compact_exact_json(value: &ExactValue) -> String {
    value.to_string()
}

// This compatibility route validates the represented Value; it cannot recover
// source precision discarded before the caller supplied the Value.
#[cfg(test)]
pub(crate) fn validate_value_against_schema(
    value: &Value,
    schema: &Value,
    root_schema: &Value,
    location: String,
    violations: &mut Vec<String>,
) {
    let convert = |v: &Value| -> Result<ExactValue, String> {
        let bytes = serde_json::to_vec(v).map_err(|e| e.to_string())?;
        crate::exact_schema_json::parse(&bytes)
    };
    match (convert(value), convert(schema), convert(root_schema)) {
        (Ok(value), Ok(schema), Ok(root)) => {
            validate_exact_value_against_schema(&value, &schema, &root, location, violations)
        }
        _ => violations.push(format!(
            "{location}: could not convert JSON value for schema validation"
        )),
    }
}

/// A corpus case the fixture advertises as invalid is a negative, never a
/// positive contract subject. Shared by the subject selector and its test so
/// the test asserts the retained selection rule rather than restating it.
/// Fail closed on type drift. Matching `as_bool == Some(true)` would let
/// `"invalid": "true"` or `"invalid": 1` fall through as a positive subject —
/// the advertised negative would silently re-enter the passing count, which is
/// the defect this predicate exists to prevent. Any present `invalid` that is
/// not literally `false` is treated as a negative; `assurance_corpus_marks_invalid_with_a_boolean`
/// rejects the non-boolean shape outright so the corpus cannot drift there
/// unnoticed.
#[cfg(test)]
fn is_advertised_negative(entry: &Value) -> bool {
    match entry.get("invalid") {
        None => false,
        Some(Value::Bool(flag)) => *flag,
        Some(_) => true,
    }
}

fn string_array(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(ToString::to_string)
        .collect()
}

fn is_advertised_negative_exact(entry: &ExactValue) -> bool {
    match entry.get("invalid") {
        None => false,
        Some(ExactValue::Bool(flag)) => *flag,
        Some(_) => true,
    }
}

fn read_exact_json(path: PathBuf) -> Result<ExactValue, String> {
    let bytes = fs::read(&path).map_err(|err| format!("read {}: {err}", path.display()))?;
    crate::exact_schema_json::parse(&bytes)
        .map_err(|err| format!("parse {}: {err}", path.display()))
}

fn read_json(path: PathBuf) -> Result<Value, String> {
    let text = read_text(&path)?;
    serde_json::from_str(&text).map_err(|err| format!("parse {}: {err}", path.display()))
}

fn read_text(path: impl AsRef<Path>) -> Result<String, String> {
    let path = path.as_ref();
    fs::read_to_string(path).map_err(|err| format!("read {}: {err}", path.display()))
}

fn repo_root() -> Result<PathBuf, String> {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    manifest_dir.parent().map(Path::to_path_buf).ok_or_else(|| {
        format!(
            "failed to resolve repo root from {}",
            manifest_dir.display()
        )
    })
}

#[cfg(test)]
fn compact_json(value: &Value) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| value.to_string())
}

#[cfg(test)]
mod large_document_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn check_verification_contracts(args: &[String]) -> Result<(), String> {
        check_verification_contracts_with_hooks(
            args,
            |root| {
                let summary = crate::schema_producer_sweep::verification_corpus_gate_check(root)?;
                Ok(CorpusGateCounts {
                    producer_discovered: summary.producer_discovered,
                    producer_validated: summary.producer_validated,
                    edge_validated: summary.edge_validated,
                    summary_lines: summary.summary_lines,
                })
            },
            crate::schema_producer_sweep::contract_subjects_owned_by_corpus_gate,
        )
    }

    fn parse_exact_text(text: &str) -> Result<ExactValue, String> {
        crate::exact_schema_json::parse(text.as_bytes())
    }

    /// The registered repo-exposure summary captures pass the exact
    /// validator, and lose that once a `minProperties` or
    /// `dependentRequired` rule is broken (CodeRabbit on #18288).
    #[test]
    fn registered_summary_captures_fail_once_a_keyword_rule_breaks() -> Result<(), String> {
        let root = crate::repo_root()?;
        let schema = read_exact_json(root.join("schemas/ripr/repo-exposure-summary.schema.json"))?;
        let violations_of = |document: &Value| -> Result<Vec<String>, String> {
            let text = serde_json::to_string(document).map_err(|error| error.to_string())?;
            let value = parse_exact_text(&text)?;
            let mut violations = Vec::new();
            validate_exact_value_against_schema(
                &value,
                &schema,
                &schema,
                "summary".into(),
                &mut violations,
            );
            Ok(violations)
        };
        let summary = read_json(
            root.join("tests/fixtures/verification/ripr/repo-exposure-summary.valid.json"),
        )?;
        let refusal = read_json(
            root.join("tests/fixtures/verification/ripr/repo-exposure-summary-refusal.valid.json"),
        )?;
        assert_eq!(violations_of(&summary)?, Vec::<String>::new());
        assert_eq!(violations_of(&refusal)?, Vec::<String>::new());

        let mut empty_grip = summary.clone();
        empty_grip["top_files"][0]["reason_breakdown"]["grip_class"] = serde_json::json!({});
        assert_eq!(
            violations_of(&empty_grip)?,
            vec![
                "summary.top_files[0].reason_breakdown.grip_class: object has fewer than minProperties 1"
                    .to_string()
            ]
        );

        let mut no_limitations = refusal.clone();
        if let Some(object) = no_limitations.as_object_mut() {
            object.remove("limitations");
        }
        assert_eq!(
            violations_of(&no_limitations)?,
            vec!["summary: field `run_status` requires field `limitations`".to_string()]
        );
        Ok(())
    }

    #[test]
    fn exact_validator_enforces_min_properties_and_dependent_required() -> Result<(), String> {
        let schema = parse_exact_text(
            r#"{"type":"object","properties":{"run_status":{},"limitations":{},"counts":{"type":"object","minProperties":1}},"dependentRequired":{"run_status":["limitations"],"limitations":["run_status"]}}"#,
        )?;
        let check = |text: &str| -> Result<Vec<String>, String> {
            let value = parse_exact_text(text)?;
            let mut violations = Vec::new();
            validate_exact_value_against_schema(
                &value,
                &schema,
                &schema,
                "value".into(),
                &mut violations,
            );
            Ok(violations)
        };
        assert_eq!(check(r#"{"counts":{"a":1}}"#)?, Vec::<String>::new());
        assert_eq!(
            check(r#"{"run_status":"refused","limitations":[],"counts":{"a":1}}"#)?,
            Vec::<String>::new()
        );
        assert_eq!(
            check(r#"{"counts":{}}"#)?,
            vec!["value.counts: object has fewer than minProperties 1".to_string()]
        );
        assert_eq!(
            check(r#"{"run_status":"refused"}"#)?,
            vec!["value: field `run_status` requires field `limitations`".to_string()]
        );
        assert_eq!(
            check(r#"{"limitations":[]}"#)?,
            vec!["value: field `limitations` requires field `run_status`".to_string()]
        );
        Ok(())
    }

    #[test]
    fn agent_brief_schema_profiles_reject_mixed_missing_and_unknown_forms() -> Result<(), String> {
        let root = crate::repo_root()?;
        let schema = read_json(root.join("schemas/ripr/agent-brief.schema.json"))?;
        let full = read_json(
            root.join("fixtures/boundary_gap/expected/editor-agent-loop/agent-brief.json"),
        )?;
        let mut profile = full.clone();
        profile["rendering_profile"] = serde_json::json!("agent-brief-line-ranges-v1");
        let working = profile["working_set"]
            .as_object_mut()
            .ok_or("working set")?;
        working.remove("changed_lines");
        working.insert(
            "changed_line_ranges".to_string(),
            serde_json::json!([{"file":"雪.rs","ranges":[[1,2],[2,2],[0,0]]}]),
        );
        for value in [&full, &profile] {
            let mut errors = Vec::new();
            validate_value_against_schema(value, &schema, &schema, "$".to_string(), &mut errors);
            assert!(errors.is_empty(), "{errors:?}");
        }
        let mut bad = Vec::new();
        let mut mixed = profile.clone();
        mixed["working_set"]["changed_lines"] = serde_json::json!([]);
        bad.push(mixed);
        let mut missing_marker = profile.clone();
        missing_marker
            .as_object_mut()
            .ok_or("object")?
            .remove("rendering_profile");
        bad.push(missing_marker);
        let mut unknown = profile.clone();
        unknown["rendering_profile"] = serde_json::json!("unknown");
        bad.push(unknown);
        let mut full_with_marker = full.clone();
        full_with_marker["rendering_profile"] = serde_json::json!("agent-brief-line-ranges-v1");
        bad.push(full_with_marker);
        let mut missing = full.clone();
        missing["working_set"]
            .as_object_mut()
            .ok_or("working set")?
            .remove("changed_lines");
        bad.push(missing);
        for pair in [
            serde_json::json!([1]),
            serde_json::json!([1, 2, 3]),
            serde_json::json!([-1, 2]),
            serde_json::json!([1.5, 2]),
        ] {
            let mut invalid = profile.clone();
            invalid["working_set"]["changed_line_ranges"][0]["ranges"][0] = pair;
            bad.push(invalid);
        }
        for value in bad {
            let mut errors = Vec::new();
            validate_value_against_schema(&value, &schema, &schema, "$".to_string(), &mut errors);
            assert!(!errors.is_empty(), "invalid profile accepted: {value}");
        }
        Ok(())
    }

    #[test]
    fn boolean_schemas_validate_direct_and_composed_values() -> Result<(), String> {
        let value = parse_exact_text(r#"{"extra":9}"#)?;
        for (schema, expected_valid) in [
            ("true", true),
            ("false", false),
            (r#"{"allOf":[true]}"#, true),
            (r#"{"allOf":[false]}"#, false),
            (r#"{"allOf":[true,false]}"#, false),
            (r#"{"anyOf":[false]}"#, false),
            (r#"{"anyOf":[false,true]}"#, true),
            (r#"{"oneOf":[false]}"#, false),
            (r#"{"oneOf":[true,false]}"#, true),
            (r#"{"oneOf":[true,true]}"#, false),
            (r##"{"$defs":{"deny":false},"$ref":"#/$defs/deny"}"##, false),
            (r##"{"$defs":{"allow":true},"$ref":"#/$defs/allow"}"##, true),
            (r#"{"not":false}"#, true),
            (r#"{"not":true}"#, false),
            (r#"{"if":true,"then":false,"else":true}"#, false),
            (r#"{"if":false,"then":false,"else":true}"#, true),
            (r#"{"additionalProperties":true}"#, true),
            (r#"{"additionalProperties":false}"#, false),
            (r#"{"additionalProperties":{"allOf":[true]}}"#, true),
            (r#"{"additionalProperties":{"allOf":[false]}}"#, false),
            (
                r##"{"$defs":{"deny":false},"additionalProperties":{"$ref":"#/$defs/deny"}}"##,
                false,
            ),
            (
                r##"{"$defs":{"allow":true},"additionalProperties":{"$ref":"#/$defs/allow"}}"##,
                true,
            ),
            (r#"{"additionalProperties":{"not":false}}"#, true),
            (r#"{"additionalProperties":{"not":true}}"#, false),
            (r#"{"properties":{"extra":false}}"#, false),
            (r#"{"properties":{"extra":{"not":false}}}"#, true),
        ] {
            let parsed = parse_exact_text(schema)?;
            let mut violations = Vec::new();
            validate_exact_value_against_schema(
                &value,
                &parsed,
                &parsed,
                "$".to_string(),
                &mut violations,
            );
            assert_eq!(
                violations.is_empty(),
                expected_valid,
                "{schema}: {violations:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn boolean_schema_entry_keeps_work_and_depth_charging() -> Result<(), String> {
        let value = parse_exact_text("9")?;
        for allowed in [false, true] {
            let schema = ExactValue::Bool(allowed);
            for (remaining, depth, expected_exhausted) in
                [(1, 0, false), (0, 0, true), (1, MAX_SCHEMA_DEPTH, true)]
            {
                let mut budget = ValidationBudget {
                    remaining,
                    depth,
                    exhausted: false,
                };
                let mut violations = Vec::new();
                validate_value_against_schema_inner(
                    &value,
                    &schema,
                    &schema,
                    "$".to_string(),
                    &mut violations,
                    &mut budget,
                );
                assert_eq!(budget.exhausted, expected_exhausted);
                assert_eq!(budget.depth, depth);
                if expected_exhausted {
                    assert!(violations.is_empty());
                    assert_eq!(budget.remaining, remaining);
                } else {
                    assert_eq!(budget.remaining, 0);
                    assert_eq!(violations.is_empty(), allowed);
                }
            }
        }
        Ok(())
    }

    #[test]
    fn schema_valued_additional_properties_validate_undeclared_fields() -> Result<(), String> {
        for (schema, document, expected) in [
            (
                r#"{"type":"object","additionalProperties":{"type":"string","minLength":2}}"#,
                r#"{"E0001":"雪雪"}"#,
                None,
            ),
            (
                r#"{"type":"object","additionalProperties":{"type":"string","minLength":2}}"#,
                r#"{"E0001":"雪"}"#,
                Some("$.E0001: string shorter than minLength 2"),
            ),
            (
                r#"{"properties":{"known":{"type":"integer"}},"additionalProperties":{"type":"string"}}"#,
                r#"{"known":7,"extra":"kept"}"#,
                None,
            ),
            (
                r#"{"properties":{"known":{"type":"integer"}},"additionalProperties":{"type":"string"}}"#,
                r#"{"known":7,"extra":9}"#,
                Some("$.extra: expected type string, got number"),
            ),
            (
                r#"{"additionalProperties":false}"#,
                r#"{"extra":9}"#,
                Some("$: unexpected field `extra`"),
            ),
            (r#"{"additionalProperties":true}"#, r#"{"extra":9}"#, None),
        ] {
            let schema = parse_exact_text(schema)?;
            let value = parse_exact_text(document)?;
            let mut violations = Vec::new();
            validate_exact_value_against_schema(
                &value,
                &schema,
                &schema,
                "$".to_string(),
                &mut violations,
            );
            if let Some(expected) = expected {
                assert!(
                    violations.iter().any(|actual| actual == expected),
                    "expected {expected:?}, got {violations:?}"
                );
            } else {
                assert!(violations.is_empty(), "{violations:?}");
            }
        }
        // Admission must walk the additional-value schema before boolean
        // evaluation: otherwise `not` turns a nested numeric refusal into a
        // successful match. The refusal must come from the root preflight.
        for schema in [
            r#"{"additionalProperties":{"minimum":1e300}}"#,
            r#"{"additionalProperties":{"not":{"minimum":1e300}}}"#,
        ] {
            let schema = parse_exact_text(schema)?;
            let value = parse_exact_text(r#"{"extra":0}"#)?;
            let mut violations = Vec::new();
            validate_exact_value_against_schema(
                &value,
                &schema,
                &schema,
                "$".to_string(),
                &mut violations,
            );
            assert!(
                violations
                    .iter()
                    .any(|text| text.starts_with("$: unsupported numeric")),
                "{violations:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn integer_schema_rejects_decimal_rounded_to_integer() -> Result<(), String> {
        let schema: ExactValue =
            parse_exact_text(r#"{"type":"integer"}"#).map_err(|e| e.to_string())?;
        let value: ExactValue =
            parse_exact_text("1.00000000000000001").map_err(|e| e.to_string())?;
        let mut violations = Vec::new();
        validate_exact_value_against_schema(
            &value,
            &schema,
            &schema,
            "value".to_string(),
            &mut violations,
        );
        assert!(
            !violations.is_empty(),
            "fraction must not be accepted as an integer"
        );
        Ok(())
    }

    #[test]
    fn exact_integer_and_bounds_controls() -> Result<(), String> {
        let integer: ExactValue =
            parse_exact_text(r#"{"type":"integer"}"#).map_err(|e| e.to_string())?;
        let bounded: ExactValue = parse_exact_text(
            r#"{"type":"integer","minimum":9007199254740993,"maximum":9007199254740995}"#,
        )
        .map_err(|e| e.to_string())?;
        let validate = |text: &str, schema: &ExactValue| -> Result<Vec<String>, String> {
            let value: ExactValue = parse_exact_text(text).map_err(|e| e.to_string())?;
            let mut violations = Vec::new();
            validate_exact_value_against_schema(
                &value,
                schema,
                schema,
                "value".into(),
                &mut violations,
            );
            Ok(violations)
        };
        for text in [
            "1.0",
            "1e0",
            "-0.0",
            "100e-2",
            "18446744073709551615",
            "1e256",
        ] {
            assert!(validate(text, &integer)?.is_empty(), "{text}");
        }
        for text in [
            "1.00000000000000001",
            "0.0000000000000000001",
            "1.5",
            "1e-1",
            "1e300",
            "1e-257",
        ] {
            assert!(!validate(text, &integer)?.is_empty(), "{text}");
        }
        for text in ["9007199254740993", "9007199254740994.0", "9007199254740995"] {
            assert!(validate(text, &bounded)?.is_empty(), "{text}");
        }
        for text in ["9007199254740992", "9007199254740996", "1e300"] {
            assert!(!validate(text, &bounded)?.is_empty(), "{text}");
        }
        Ok(())
    }

    #[test]
    fn unsupported_numbers_cannot_be_inverted_by_schema_combinators() -> Result<(), String> {
        for schema_text in [
            r#"{"not":{"type":"integer"}}"#,
            r#"{"if":{"minimum":0},"then":false,"else":{}}"#,
            r#"{"not":{"properties":{"n":{"type":"integer"}}}}"#,
            r#"{"not":{"minimum":1e300}}"#,
        ] {
            let schema: ExactValue = parse_exact_text(schema_text).map_err(|e| e.to_string())?;
            let input = if schema_text.contains("properties") {
                r#"{"n":1e300}"#
            } else if schema_text.contains("minimum\":1e300") {
                "1"
            } else {
                "1e300"
            };
            let value: ExactValue = parse_exact_text(input).map_err(|e| e.to_string())?;
            let mut violations = Vec::new();
            validate_exact_value_against_schema(
                &value,
                &schema,
                &schema,
                "value".into(),
                &mut violations,
            );
            assert!(!violations.is_empty(), "{schema_text}");
        }
        Ok(())
    }

    #[test]
    fn referenced_unsupported_bound_cannot_be_inverted() -> Result<(), String> {
        let schema = parse_exact_text(r##"{"not":{"$ref":"#/x"},"x":{"minimum":1e300}}"##)?;
        let value = parse_exact_text("1")?;
        let mut violations = Vec::new();
        validate_exact_value_against_schema(
            &value,
            &schema,
            &schema,
            "value".into(),
            &mut violations,
        );
        assert!(
            !violations.is_empty(),
            "unsupported bound through $ref cannot become a match"
        );
        Ok(())
    }

    #[test]
    fn reference_preflight_preserves_valid_not_and_rejects_cycles() -> Result<(), String> {
        let value = parse_exact_text("1")?;
        for (schema_text, valid) in [
            (r##"{"not":{"$ref":"#/x"},"x":{"minimum":2}}"##, true),
            (r##"{"not":{"$ref":"#/missing"}}"##, false),
            (r##"{"$ref":"#"}"##, false),
        ] {
            let schema = parse_exact_text(schema_text)?;
            let mut violations = Vec::new();
            validate_exact_value_against_schema(
                &value,
                &schema,
                &schema,
                "value".into(),
                &mut violations,
            );
            assert_eq!(
                violations.is_empty(),
                valid,
                "{schema_text}: {violations:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn reference_preflight_admits_recursion_through_the_instance() -> Result<(), String> {
        let recursive = r##"{"type":"object","properties":{"child":{"$ref":"#"},"items":{"type":"array","items":{"$ref":"#/definitions/node"}}},"definitions":{"node":{"type":"object","properties":{"n":{"minimum":1}},"additionalProperties":{"$ref":"#/definitions/node"}}}}"##;
        for (schema_text, value_text, valid) in [
            (recursive, r#"{"child":{"child":{}}}"#, true),
            (recursive, r#"{"child":{"child":1}}"#, false),
            (recursive, r#"{"items":[{"deeper":{"n":2}}]}"#, true),
            (recursive, r#"{"items":[{"deeper":{"n":0}}]}"#, false),
            // A reference inside `definitions` is not applied in place, so
            // walking a body that holds definitions adds no value-free edge.
            (
                r##"{"properties":{"x":{"$ref":"#"}},"definitions":{"d":{"allOf":[{"$ref":"#"}]}}}"##,
                r#"{"x":{"x":{}}}"#,
                true,
            ),
        ] {
            let schema = parse_exact_text(schema_text)?;
            let value = parse_exact_text(value_text)?;
            let mut violations = Vec::new();
            validate_exact_value_against_schema(
                &value,
                &schema,
                &schema,
                "value".into(),
                &mut violations,
            );
            assert_eq!(
                violations.is_empty(),
                valid,
                "{schema_text} / {value_text}: {violations:?}"
            );
        }
        // Cycles that never consume a value are refused by the preflight
        // itself, never left to the evaluation budget.
        for schema_text in [
            r##"{"definitions":{"a":{"allOf":[{"$ref":"#/definitions/a"}]}},"$ref":"#/definitions/a"}"##,
            r##"{"properties":{"x":{"$ref":"#/definitions/a"}},"definitions":{"a":{"anyOf":[{"$ref":"#/definitions/b"}]},"b":{"not":{"$ref":"#/definitions/a"}}}}"##,
            // Review of #17136: `additionalProperties` sorts before `allOf`, so
            // `s` is first reached through a descent and cached before the
            // value-free `r -> s -> r` cycle is walked.
            r##"{"$ref":"#/definitions/r","definitions":{"r":{"additionalProperties":{"$ref":"#/definitions/s"},"allOf":[{"$ref":"#/definitions/s"}]},"s":{"allOf":[{"$ref":"#/definitions/r"}]}}}"##,
        ] {
            let schema = parse_exact_text(schema_text)?;
            let value = parse_exact_text("{}")?;
            let mut violations = Vec::new();
            validate_exact_value_against_schema(
                &value,
                &schema,
                &schema,
                "value".into(),
                &mut violations,
            );
            assert_eq!(
                violations,
                vec!["value: unsupported numeric precision or invalid, recursive, or excessively deep schema reference".to_string()],
                "{schema_text}"
            );
        }
        Ok(())
    }

    #[test]
    fn excessively_deep_reference_chain_fails_closed() -> Result<(), String> {
        let links = (0..129)
            .map(|index| format!(r##""n{index}":{{"$ref":"#/n{}"}}"##, index + 1))
            .collect::<Vec<_>>()
            .join(",");
        let schema = parse_exact_text(&format!(r##"{{"$ref":"#/n0",{links},"n129":{{}}}}"##))?;
        let value = parse_exact_text("1")?;
        let mut violations = Vec::new();
        validate_exact_value_against_schema(
            &value,
            &schema,
            &schema,
            "value".into(),
            &mut violations,
        );
        assert!(
            !violations.is_empty(),
            "long reference chain must fail closed"
        );
        Ok(())
    }

    #[test]
    fn cached_short_references_cannot_bypass_depth_limit() -> Result<(), String> {
        let links = (1..=129)
            .map(|index| format!(r##""n{index:04}":{{"$ref":"#/$defs/n{:04}"}}"##, index - 1))
            .collect::<Vec<_>>()
            .join(",");
        let schema = parse_exact_text(&format!(
            r##"{{"$defs":{{"n0000":{{}},{links}}},"allOf":[{{"$ref":"#/$defs/n0129"}}]}}"##
        ))?;
        let value = parse_exact_text("1")?;
        let mut violations = Vec::new();
        validate_exact_value_against_schema(
            &value,
            &schema,
            &schema,
            "value".into(),
            &mut violations,
        );
        assert!(
            !violations.is_empty(),
            "cached references must not hide excessive depth"
        );
        Ok(())
    }

    #[test]
    fn mixed_inline_and_reference_depth_is_bounded() -> Result<(), String> {
        let wrap = |mut node: String| {
            for _ in 0..60 {
                node = format!(r#"{{"allOf":[{node}]}}"#);
            }
            node
        };
        let n0 = wrap(r##"{"$ref":"#/$defs/n1"}"##.to_string());
        let n1 = wrap(r##"{"$ref":"#/$defs/n2"}"##.to_string());
        let n2 = wrap("{}".to_string());
        let schema = parse_exact_text(&format!(
            r##"{{"$ref":"#/$defs/n0","$defs":{{"n0":{n0},"n1":{n1},"n2":{n2}}}}}"##
        ))?;
        let value = parse_exact_text("1")?;
        let mut violations = Vec::new();
        validate_exact_value_against_schema(
            &value,
            &schema,
            &schema,
            "value".into(),
            &mut violations,
        );
        assert!(
            !violations.is_empty(),
            "mixed traversal must fail closed at its depth limit"
        );
        Ok(())
    }

    #[test]
    fn branching_reference_graph_is_bounded() -> Result<(), String> {
        let links = (1..=16).map(|index| format!(r##""n{index}":{{"allOf":[{{"$ref":"#/$defs/n{}"}},{{"$ref":"#/$defs/n{}"}}]}}"##, index - 1, index - 1)).collect::<Vec<_>>().join(",");
        let schema = parse_exact_text(&format!(
            r##"{{"$ref":"#/$defs/n16","$defs":{{"n0":{{}},{links}}}}}"##
        ))?;
        let value = parse_exact_text("1")?;
        let mut violations = Vec::new();
        validate_exact_value_against_schema(
            &value,
            &schema,
            &schema,
            "value".into(),
            &mut violations,
        );
        assert!(
            !violations.is_empty(),
            "branching traversal must fail closed at its work limit"
        );
        Ok(())
    }

    #[test]
    fn evaluation_budget_exhaustion_cannot_be_inverted() -> Result<(), String> {
        // #19520: the budget grows with the input, so the schema does more
        // than `SCHEMA_STEPS_PER_INPUT_NODE` steps for every item.
        let schema = parse_exact_text(&format!(
            r#"{{"not":{{"items":{{"allOf":[{}{{}}]}}}}}}"#,
            "{},".repeat(2 * SCHEMA_STEPS_PER_INPUT_NODE)
        ))?;
        let input = format!("[{}1]", "1,".repeat(MAX_SCHEMA_STEPS));
        let value = parse_exact_text(&input)?;
        let mut violations = Vec::new();
        validate_exact_value_against_schema(
            &value,
            &schema,
            &schema,
            "value".into(),
            &mut violations,
        );
        assert!(
            violations
                .iter()
                .any(|v| v.contains("evaluation resource limit")),
            "{violations:?}"
        );
        Ok(())
    }

    #[test]
    fn repeated_large_equality_checks_exhaust_work_budget() -> Result<(), String> {
        let schema = parse_exact_text(&format!(
            r#"{{"allOf":[{}{{"const":""}}]}}"#,
            r#"{"const":""},"#.repeat(800)
        ))?;
        let value = parse_exact_text(&format!("\"{}\"", "x".repeat(65_536)))?;
        let mut violations = Vec::new();
        validate_exact_value_against_schema(
            &value,
            &schema,
            &schema,
            "value".into(),
            &mut violations,
        );
        assert!(
            violations
                .iter()
                .any(|v| v.contains("evaluation resource limit")),
            "expected work limit"
        );
        Ok(())
    }

    #[test]
    fn repeated_string_scans_consume_work_budget() -> Result<(), String> {
        let schema = parse_exact_text(&format!(
            r#"{{"allOf":[{}{{"minLength":1}}]}}"#,
            r#"{"minLength":1},"#.repeat(800)
        ))?;
        let value = parse_exact_text(&format!("\"{}\"", "x".repeat(65_536)))?;
        let mut violations = Vec::new();
        validate_exact_value_against_schema(
            &value,
            &schema,
            &schema,
            "value".into(),
            &mut violations,
        );
        assert!(
            violations.iter().any(|v| v.contains("resource limit")),
            "string work should exhaust budget"
        );
        Ok(())
    }

    #[test]
    fn repeated_required_fields_consume_work_budget() -> Result<(), String> {
        let names = (0..100)
            .map(|n| format!("\"k{n}\""))
            .collect::<Vec<_>>()
            .join(",");
        let fields = (0..100)
            .map(|n| format!("\"k{n}\":0"))
            .collect::<Vec<_>>()
            .join(",");
        let references = r##"{"$ref":"#/$defs/x"},"##.repeat(600);
        let schema = parse_exact_text(&format!(
            r##"{{"$defs":{{"x":{{"required":[{names}]}}}},"allOf":[{references}{{}}]}}"##
        ))?;
        let value = parse_exact_text(&format!("{{{fields}}}"))?;
        let mut violations = Vec::new();
        validate_exact_value_against_schema(
            &value,
            &schema,
            &schema,
            "value".into(),
            &mut violations,
        );
        assert!(
            violations.iter().any(|v| v.contains("resource limit")),
            "required work should exhaust budget"
        );
        Ok(())
    }

    #[test]
    fn repeated_long_reference_consumes_preflight_budget() -> Result<(), String> {
        let long = "x".repeat(65_536);
        let references = r##"{"$ref":"#/$defs/w"},"##.repeat(800);
        let schema = parse_exact_text(&format!(
            r##"{{"$defs":{{"{long}":{{}},"w":{{"$ref":"#/$defs/{long}"}}}},"allOf":[{references}{{}}]}}"##
        ))?;
        let value = parse_exact_text("1")?;
        let mut violations = Vec::new();
        validate_exact_value_against_schema(
            &value,
            &schema,
            &schema,
            "value".into(),
            &mut violations,
        );
        assert!(
            !violations.is_empty(),
            "reference scanning should exhaust budget"
        );
        Ok(())
    }

    #[test]
    fn non_string_required_entries_consume_work_budget() -> Result<(), String> {
        let entries = "null,".repeat(100);
        let refs = r##"{"$ref":"#/$defs/x"},"##.repeat(600);
        let schema = parse_exact_text(&format!(
            r##"{{"$defs":{{"x":{{"required":[{entries}null]}}}},"allOf":[{refs}{{}}]}}"##
        ))?;
        let value = parse_exact_text("{}")?;
        let mut violations = Vec::new();
        validate_exact_value_against_schema(
            &value,
            &schema,
            &schema,
            "value".into(),
            &mut violations,
        );
        assert!(
            violations.iter().any(|v| v.contains("resource limit")),
            "non-string entries must consume budget"
        );
        Ok(())
    }

    #[test]
    fn repeated_runtime_references_consume_work_budget() -> Result<(), String> {
        let long = "x".repeat(65_536);
        let schema = parse_exact_text(&format!(
            r##"{{"$defs":{{"{long}":{{}}}},"items":{{"$ref":"#/$defs/{long}"}}}}"##
        ))?;
        let value = parse_exact_text(&format!("[{}1]", "1,".repeat(800)))?;
        let mut violations = Vec::new();
        validate_exact_value_against_schema(
            &value,
            &schema,
            &schema,
            "value".into(),
            &mut violations,
        );
        assert!(
            violations
                .iter()
                .any(|v| v.contains("evaluation resource limit")),
            "runtime reference lookup must consume budget"
        );
        Ok(())
    }

    #[test]
    fn repeated_long_locations_consume_work_budget() -> Result<(), String> {
        let key = "x".repeat(65_536);
        let schema = parse_exact_text(&format!(
            r#"{{"properties":{{"{key}":{{"items":{{"type":"string"}}}}}}}}"#
        ))?;
        let value = parse_exact_text(&format!("{{\"{key}\":[{}1]}}", "1,".repeat(800)))?;
        let mut violations = Vec::new();
        validate_exact_value_against_schema(
            &value,
            &schema,
            &schema,
            "value".into(),
            &mut violations,
        );
        assert!(
            violations
                .iter()
                .any(|v| v.contains("evaluation resource limit")),
            "long location formatting must consume budget"
        );
        Ok(())
    }

    #[test]
    fn repeated_type_entries_consume_work_budget() -> Result<(), String> {
        let entries = "null,".repeat(100);
        let refs = r##"{"$ref":"#/$defs/x"},"##.repeat(600);
        let schema = parse_exact_text(&format!(
            r##"{{"$defs":{{"x":{{"type":[{entries}"object"]}}}},"allOf":[{refs}{{}}]}}"##
        ))?;
        let value = parse_exact_text("{}")?;
        let mut violations = Vec::new();
        validate_exact_value_against_schema(
            &value,
            &schema,
            &schema,
            "value".into(),
            &mut violations,
        );
        assert!(
            violations.iter().any(|v| v.contains("resource limit")),
            "type entries must consume budget"
        );
        Ok(())
    }

    #[test]
    fn repeated_diagnostics_under_long_location_consume_budget() -> Result<(), String> {
        let key = "x".repeat(65_536);
        let names = (0..800)
            .map(|n| format!("\"k{n}\""))
            .collect::<Vec<_>>()
            .join(",");
        let fields = (0..800)
            .map(|n| format!("\"k{n}\":0"))
            .collect::<Vec<_>>()
            .join(",");
        for (inner_schema, inner_value) in [
            (format!(r#"{{"required":[{names}]}}"#), "{}".to_string()),
            (
                r#"{"properties":{},"additionalProperties":false}"#.to_string(),
                format!("{{{fields}}}"),
            ),
            (
                r#"{"uniqueItems":true}"#.to_string(),
                format!("[{}1]", "1,".repeat(800)),
            ),
        ] {
            let schema =
                parse_exact_text(&format!(r#"{{"properties":{{"{key}":{inner_schema}}}}}"#))?;
            let value = parse_exact_text(&format!(r#"{{"{key}":{inner_value}}}"#))?;
            let mut violations = Vec::new();
            validate_exact_value_against_schema(
                &value,
                &schema,
                &schema,
                "value".into(),
                &mut violations,
            );
            assert!(
                violations
                    .iter()
                    .any(|v| v.contains("evaluation resource limit")),
                "repeated long diagnostics must consume budget"
            );
        }
        Ok(())
    }

    #[test]
    fn exhausted_comparison_stops_later_schema_work() -> Result<(), String> {
        let schema = parse_exact_text(&format!(
            r#"{{"const":"{}","pattern":"("}}"#,
            "x".repeat(65_536)
        ))?;
        let value = parse_exact_text(r#""x""#)?;
        let mut budget = ValidationBudget {
            remaining: 10,
            depth: 0,
            exhausted: false,
        };
        let mut violations = Vec::new();
        validate_value_against_schema_inner(
            &value,
            &schema,
            &schema,
            "value".into(),
            &mut violations,
            &mut budget,
        );
        assert!(budget.exhausted);
        assert!(
            violations.is_empty(),
            "no later diagnostics or pattern work after exhaustion"
        );
        Ok(())
    }

    #[test]
    fn exhausted_type_check_stops_array_validation() -> Result<(), String> {
        let schema = parse_exact_text(&format!(
            r#"{{"type":[{}"array"],"minItems":1}}"#,
            "null,".repeat(20)
        ))?;
        let value = parse_exact_text("[]")?;
        let mut budget = ValidationBudget {
            remaining: 5,
            depth: 0,
            exhausted: false,
        };
        let mut violations = Vec::new();
        validate_value_against_schema_inner(
            &value,
            &schema,
            &schema,
            "value".into(),
            &mut violations,
            &mut budget,
        );
        assert!(budget.exhausted);
        assert!(
            violations.is_empty(),
            "array validation must not run after type exhaustion"
        );
        Ok(())
    }

    #[test]
    fn schema_numeric_equality_handles_equivalent_representations() -> Result<(), String> {
        let check = |schema_text: &str, value_text: &str| -> Result<bool, String> {
            let schema: ExactValue = parse_exact_text(schema_text).map_err(|e| e.to_string())?;
            let value: ExactValue = parse_exact_text(value_text).map_err(|e| e.to_string())?;
            let mut violations = Vec::new();
            validate_exact_value_against_schema(
                &value,
                &schema,
                &schema,
                "value".into(),
                &mut violations,
            );
            Ok(violations.is_empty())
        };
        assert!(check(
            r#"{"const":{"n":[1.0,0.0]}}"#,
            r#"{"n":[1e0,-0.0]}"#
        )?);
        assert!(check(r#"{"enum":[1.0]}"#, "1e0")?);
        assert!(!check(
            r#"{"uniqueItems":true}"#,
            r#"[{"n":1.0},{"n":1e0}]"#
        )?);
        assert!(check(
            r#"{"uniqueItems":true}"#,
            r#"[1.0,"1.0",true,1.00000000000000001]"#
        )?);
        Ok(())
    }

    #[test]
    fn json_number_marker_object_is_not_a_number() -> Result<(), String> {
        let value: ExactValue = parse_exact_text(r#"{"$serde_json::private::Number":"42"}"#)
            .map_err(|e| e.to_string())?;
        let schema: ExactValue =
            parse_exact_text(r#"{"type":"integer"}"#).map_err(|e| e.to_string())?;
        let mut violations = Vec::new();
        validate_exact_value_against_schema(
            &value,
            &schema,
            &schema,
            "value".into(),
            &mut violations,
        );
        assert!(value.is_object());
        assert!(!violations.is_empty());
        Ok(())
    }

    #[test]
    fn example_data_is_not_treated_as_a_numeric_bound() -> Result<(), String> {
        let value: ExactValue = parse_exact_text(r#""ok""#).map_err(|e| e.to_string())?;
        let schema: ExactValue =
            parse_exact_text(r#"{"type":"string","examples":[{"minimum":1e300}]}"#)
                .map_err(|e| e.to_string())?;
        let mut violations = Vec::new();
        validate_exact_value_against_schema(
            &value,
            &schema,
            &schema,
            "value".into(),
            &mut violations,
        );
        assert!(violations.is_empty(), "{violations:?}");
        Ok(())
    }

    #[test]
    fn file_validator_checks_original_decimal_bytes() -> Result<(), String> {
        let root = crate::tests::temp_dir("schema-exact-file");
        crate::tests::write(&root.join("schema.json"), r#"{"type":"integer"}"#);
        crate::tests::write(&root.join("value.json"), "1.0");
        let positive = validate_json_file_against_schema(&root, "value.json", "schema.json");
        crate::tests::write(&root.join("value.json"), "1.00000000000000001");
        let negative = validate_json_file_against_schema(&root, "value.json", "schema.json");
        let _ = fs::remove_dir_all(&root);
        positive?;
        if negative.is_ok() {
            return Err("fractional source bytes must fail".into());
        }
        Ok(())
    }

    #[test]
    fn integer_type_follows_json_schema_numeric_semantics() -> Result<(), String> {
        let accepts = |text: &str| -> Result<bool, String> {
            let value: ExactValue =
                parse_exact_text(text).map_err(|err| format!("parse {text}: {err}"))?;
            Ok(value_matches_type(&value, "integer"))
        };
        for accepted in [
            "0",
            "1",
            "-1",
            "1.0",
            "-1.0",
            "1e0",
            "1E2",
            "100e-2",
            "9223372036854775807",
            "-9223372036854775808",
            "9223372036854775808",
            "18446744073709551615",
            "9007199254740992.0",
            "9007199254740994.0",
            "18446744073709551616",
        ] {
            assert!(accepts(accepted)?, "{accepted} is a JSON Schema integer");
        }
        for rejected in [
            "1.5",
            "-0.5",
            "1e-1",
            "0.1",
            "1e300",
            "1.00000000000000001",
            "\"1\"",
            "true",
            "null",
            "[1]",
        ] {
            assert!(!accepts(rejected)?, "{rejected} is not a supported integer");
        }
        // `number` keeps accepting every numeric form.
        let fractional: ExactValue =
            parse_exact_text("1.5").map_err(|err| format!("parse 1.5: {err}"))?;
        assert!(value_matches_type(&fractional, "number"));
        Ok(())
    }

    #[test]
    fn schema_version_reconciliation_rejects_each_drift_and_missing_rows() {
        let path = "schemas/ripr/example.schema.json";
        let source_path = "producer.rs";
        let prefix = "const VERSION: &str = \"";
        let source = "const VERSION: &str = \"0.1\";";
        let doc = "| `schemas/ripr/example.schema.json` | `0.1` | producer |";
        let check = |pinned: Option<&str>, source: &str, doc: &str| {
            version_mismatch(path, pinned, source_path, source, prefix, 1, doc)
        };

        assert!(check(Some("0.1"), source, doc).is_none());
        assert_eq!(
            check(Some("0.2"), source, doc).as_deref(),
            Some(
                "schemas/ripr/example.schema.json version mismatch: schema=Some(\"0.2\"), producer.rs=[\"0.1\"] (expected 1 producer occurrences), docs/OUTPUT_SCHEMA.md=[\"0.1\"]"
            )
        );
        assert!(check(Some("0.1"), "const VERSION: &str = \"0.2\";", doc).is_some());
        assert!(
            check(
                Some("0.1"),
                source,
                "| `schemas/ripr/example.schema.json` | `0.2` | producer |"
            )
            .is_some()
        );
        assert!(check(Some("0.1"), source, "").is_some());
        assert!(check(Some("0.1"), source, &format!("{doc}\n{doc}")).is_some());
        assert!(check(None, source, doc).is_some());
        assert!(check(Some("0.1"), &format!("{source}\n{source}"), doc).is_some());
        assert!(
            version_mismatch(
                path,
                Some("0.1"),
                source_path,
                &format!("{source}\nconst VERSION: &str = \"0.2\";"),
                prefix,
                2,
                doc,
            )
            .is_some()
        );
    }

    /// An integer `schema_version` (`ripr help --json`) reconciles through
    /// the same row: the schema's integer const, the producer's integer
    /// constant read up to its semicolon, and the documented decimal.
    #[test]
    fn integer_schema_versions_reconcile_and_drift_is_rejected() {
        let path = "schemas/ripr/example.schema.json";
        let prefix = "const VERSION: u64 = ";
        let source = "const VERSION: u64 = 5;";
        let doc = "| `schemas/ripr/example.schema.json` | `5` | producer |";
        let pinned =
            pinned_version(&serde_json::json!({"properties": {"schema_version": {"const": 5}}}));
        assert_eq!(pinned.as_deref(), Some("5"));
        let check = |pinned: Option<&str>, source: &str, doc: &str| {
            version_mismatch(path, pinned, "producer.rs", source, prefix, 1, doc)
        };
        assert!(check(pinned.as_deref(), source, doc).is_none());
        assert!(check(Some("6"), source, doc).is_some());
        assert!(check(pinned.as_deref(), "const VERSION: u64 = 6;", doc).is_some());
        assert!(
            check(
                pinned.as_deref(),
                source,
                "| `schemas/ripr/example.schema.json` | `6` | producer |"
            )
            .is_some()
        );
        assert_eq!(
            pinned_version(&serde_json::json!({"properties": {"schema_version": {"const": -1}}})),
            None
        );
        assert_eq!(
            pinned_version(&serde_json::json!({"properties": {"schema_version": {"const": true}}})),
            None
        );
    }

    /// The decimal spelling hides the JSON type, so the gate also compares
    /// the schema const's type with the producer constant's.
    #[test]
    fn version_type_mismatch_rejects_a_string_const_for_an_integer_producer() {
        let path = "schemas/ripr/example.schema.json";
        let integer = serde_json::json!({"properties": {"schema_version": {"const": 5}}});
        let string = serde_json::json!({"properties": {"schema_version": {"const": "5"}}});
        let integer_prefix = "const VERSION: u64 = ";
        let string_prefix = "const VERSION: &str = \"";
        assert!(version_type_mismatch(path, &integer, integer_prefix).is_none());
        assert!(version_type_mismatch(path, &string, string_prefix).is_none());
        assert!(version_type_mismatch(path, &string, integer_prefix).is_some());
        assert!(version_type_mismatch(path, &integer, string_prefix).is_some());
    }

    /// Mutate only the installed `ripr pr-evidence` producer and require the
    /// real inventory to reject it, so the unpublished xtask copy cannot stand
    /// in for the binary users actually run.
    #[test]
    fn installed_pr_evidence_producer_drift_fails_the_gate() -> Result<(), String> {
        let root = repo_root()?;
        let published = published_schema_paths(&root)?;
        let reconcile = |mutate: bool| -> Result<Vec<String>, String> {
            let read_source = |path: &str| -> Result<String, String> {
                let source = read_text(root.join(path))?;
                if !mutate || path != PR_EVIDENCE_INSTALLED_PRODUCER {
                    return Ok(source);
                }
                let current = format!("{PR_EVIDENCE_VERSION_PREFIX}0.1\"");
                if source.matches(&current).count() != 2 {
                    return Err(format!("{path} no longer emits two `0.1` packets"));
                }
                Ok(source.replacen(&current, &format!("{PR_EVIDENCE_VERSION_PREFIX}9.9\""), 1))
            };
            let mut violations = Vec::new();
            version_authority_violations(&root, &published, &read_source, &mut violations)?;
            Ok(violations)
        };

        let clean = reconcile(false)?;
        if !clean.is_empty() {
            return Err(format!("the unmutated tree must reconcile: {clean:?}"));
        }
        let drifted = reconcile(true)?;
        let expected = format!(
            "schemas/ripr/pr-evidence.schema.json version mismatch: schema=Some(\"0.1\"), {PR_EVIDENCE_INSTALLED_PRODUCER}=[\"9.9\", \"0.1\"] (expected 2 producer occurrences), docs/OUTPUT_SCHEMA.md=[\"0.1\"]"
        );
        if drifted != [expected.clone()] {
            return Err(format!("expected only `{expected}`, got {drifted:?}"));
        }
        Ok(())
    }

    #[test]
    fn published_schema_inventory_is_read_from_disk() -> Result<(), String> {
        let inventory = published_schema_paths(&repo_root()?)?;
        // Both published directories must be reached, or the inventory would
        // silently exclude a whole tree instead of one file.
        for expected in [
            "schemas/badges/shields-endpoint.schema.json",
            "schemas/ripr/check.schema.json",
            "schemas/ripr/repair-attempt.schema.json",
        ] {
            if !inventory.iter().any(|path| path == expected) {
                return Err(format!("the inventory omits `{expected}`: {inventory:?}"));
            }
        }
        for path in &inventory {
            if !path.ends_with(SCHEMA_FILE_SUFFIX) {
                return Err(format!("`{path}` is not a published schema"));
            }
        }
        Ok(())
    }

    const EXAMPLE_SCHEMA: &str = "schemas/ripr/example.schema.json";

    /// The shape both verification documents actually use: a Markdown table
    /// row whose first cell is the backticked repository-relative path.
    fn readme_row(path: &str) -> String {
        format!("| [`{path}`](../../{path}) | An example. |")
    }

    fn audit_row(path: &str) -> String {
        format!("| `{path}` | `0.1` | a producer | live |")
    }

    #[test]
    fn documentation_coverage_is_silent_when_both_documents_carry_the_inventory() {
        let inventory = vec![EXAMPLE_SCHEMA.to_string()];
        let violations = schema_documentation_violations(
            &inventory,
            &readme_row(EXAMPLE_SCHEMA),
            &audit_row(EXAMPLE_SCHEMA),
        );
        assert!(
            violations.is_empty(),
            "a documented schema was reported: {violations:?}"
        );
    }

    #[test]
    fn documentation_coverage_reports_a_schema_missing_only_from_the_audit() {
        // The case that actually occurred: the schema was reachable from the
        // repository but no row named its producer. The README rule must stay
        // silent here, or one omission would report as two and neither
        // message would say which document to repair.
        let inventory = vec![EXAMPLE_SCHEMA.to_string()];
        let violations = schema_documentation_violations(
            &inventory,
            &readme_row(EXAMPLE_SCHEMA),
            &audit_row("schemas/ripr/other.schema.json"),
        );
        assert_eq!(
            violations.len(),
            1,
            "expected exactly the audit violation: {violations:?}"
        );
        assert!(
            violations[0].starts_with(SCHEMA_PRODUCER_AUDIT),
            "the violation does not name the audit document: {violations:?}"
        );
        assert!(
            violations[0].contains(EXAMPLE_SCHEMA),
            "the violation does not name the schema: {violations:?}"
        );
    }

    #[test]
    fn documentation_coverage_reports_a_schema_missing_only_from_the_readme() {
        let inventory = vec![EXAMPLE_SCHEMA.to_string()];
        let violations = schema_documentation_violations(
            &inventory,
            &readme_row("schemas/ripr/other.schema.json"),
            &audit_row(EXAMPLE_SCHEMA),
        );
        assert_eq!(
            violations.len(),
            1,
            "expected exactly the README violation: {violations:?}"
        );
        assert!(
            violations[0].starts_with(VERIFICATION_README),
            "the violation does not name the README: {violations:?}"
        );
    }

    #[test]
    fn documentation_coverage_reports_a_schema_missing_from_both_documents() {
        let inventory = vec![EXAMPLE_SCHEMA.to_string()];
        let violations =
            schema_documentation_violations(&inventory, "no rows here", "no rows here");
        assert_eq!(
            violations.len(),
            2,
            "an undocumented schema must be reported by both rules: {violations:?}"
        );
    }

    #[test]
    fn a_mention_outside_a_table_row_is_not_a_row() {
        // The violation says a row is missing, so a passing mention in prose
        // or a code block must not silence it. Searching the whole document
        // would have accepted every line below.
        let inventory = vec![EXAMPLE_SCHEMA.to_string()];
        let prose = format!(
            "The audit covers `{EXAMPLE_SCHEMA}` and more.\n\n```text\n{EXAMPLE_SCHEMA}\n```\n"
        );
        let violations = schema_documentation_violations(&inventory, &prose, &prose);
        assert_eq!(
            violations.len(),
            2,
            "a schema mentioned only outside a table row must still be reported: {violations:?}"
        );
    }

    #[test]
    fn a_longer_path_beginning_with_the_schema_path_is_not_that_schema() {
        // `contains` on the bare path would accept a row for a neighbouring
        // file whose name merely starts with this one.
        let inventory = vec![EXAMPLE_SCHEMA.to_string()];
        let decoy = format!("{EXAMPLE_SCHEMA}.bak");
        let violations =
            schema_documentation_violations(&inventory, &readme_row(&decoy), &audit_row(&decoy));
        assert_eq!(
            violations.len(),
            2,
            "a row for `{decoy}` must not document `{EXAMPLE_SCHEMA}`: {violations:?}"
        );
    }

    #[test]
    fn command_accepts_default_and_check_modes() -> Result<(), String> {
        check_verification_contracts(&[])?;
        check_verification_contracts(&["--check".to_string()])
    }

    #[test]
    fn command_rejects_unknown_args() {
        let err = match check_verification_contracts(&["--write".to_string()]) {
            Ok(()) => "unexpected args should fail".to_string(),
            Err(err) => err,
        };
        assert!(err.contains("usage: cargo xtask check-verification-contracts"));
    }

    #[test]
    fn check_verification_contracts_surfaces_corpus_gate_failures() {
        let err = match check_verification_contracts_with_hooks(
            &["--check".to_string()],
            |_| Err("verification corpus gate failed: fixture".to_string()),
            |_, _| false,
        ) {
            Ok(()) => "corpus gate errors must fail the required command".to_string(),
            Err(err) => err,
        };
        assert!(err.contains("verification corpus gate failed"), "{err}");
    }

    #[test]
    fn valid_badge_fixture_matches_shields_schema() -> Result<(), String> {
        let root = repo_root()?;
        let schema = read_json(root.join("schemas/badges/shields-endpoint.schema.json"))?;
        let fixture =
            read_json(root.join("tests/fixtures/verification/badge/ripr-plus.valid.json"))?;
        let mut violations = Vec::new();

        validate_value_against_schema(
            &fixture,
            &schema,
            &schema,
            "badge fixture".to_string(),
            &mut violations,
        );

        assert!(violations.is_empty(), "{violations:#?}");
        Ok(())
    }

    #[test]
    fn valid_pr_evidence_fixture_matches_schema() -> Result<(), String> {
        let root = repo_root()?;
        let schema = read_json(root.join("schemas/ripr/pr-evidence.schema.json"))?;
        let fixture =
            read_json(root.join("tests/fixtures/verification/ripr/pr-evidence.valid.json"))?;
        let mut violations = Vec::new();

        validate_value_against_schema(
            &fixture,
            &schema,
            &schema,
            "pr evidence fixture".to_string(),
            &mut violations,
        );

        assert!(violations.is_empty(), "{violations:#?}");
        Ok(())
    }

    #[test]
    fn valid_review_comments_fixture_matches_schema() -> Result<(), String> {
        let root = repo_root()?;
        let schema = read_json(root.join("schemas/ripr/review-comments.schema.json"))?;
        let fixture =
            read_json(root.join("tests/fixtures/verification/ripr/review-comments.valid.json"))?;
        let mut violations = Vec::new();

        validate_value_against_schema(
            &fixture,
            &schema,
            &schema,
            "review comments fixture".to_string(),
            &mut violations,
        );

        assert!(violations.is_empty(), "{violations:#?}");
        Ok(())
    }

    #[test]
    fn review_comments_receipt_identity_is_a_nonempty_string_or_null() -> Result<(), String> {
        // #19023: a run whose files are not the head commit offers no reusable
        // identity, so `run_receipt.reusable_cache_identity` may be `null`.
        // It is still required, and never empty or another type.
        let root = repo_root()?;
        let schema = read_json(root.join("schemas/ripr/review-comments.schema.json"))?;
        let fixture =
            read_json(root.join("tests/fixtures/verification/ripr/review-comments.valid.json"))?;
        assert!(fixture["run_receipt"]["reusable_cache_identity"].is_string());
        let check = |value: &Value| {
            let mut violations = Vec::new();
            validate_value_against_schema(
                value,
                &schema,
                &schema,
                "review comments receipt identity".to_string(),
                &mut violations,
            );
            violations
        };
        assert!(check(&fixture).is_empty(), "{:#?}", check(&fixture));
        let mut unbound = fixture.clone();
        unbound["run_receipt"]["reusable_cache_identity"] = Value::Null;
        unbound["run_receipt"]["limitations"] = serde_json::json!([{
            "category": "worktree_differs_from_head",
            "repair_route": "check out the head commit, then rerun review-comments",
        }]);
        assert!(check(&unbound).is_empty(), "{:#?}", check(&unbound));
        for bad in [serde_json::json!(""), serde_json::json!(5)] {
            let mut broken = fixture.clone();
            broken["run_receipt"]["reusable_cache_identity"] = bad;
            assert!(!check(&broken).is_empty());
        }
        let mut missing = fixture.clone();
        if let Some(receipt) = missing["run_receipt"].as_object_mut() {
            receipt.remove("reusable_cache_identity");
        }
        assert!(!check(&missing).is_empty());
        Ok(())
    }

    #[test]
    fn capped_review_comments_fixture_matches_schema() -> Result<(), String> {
        // A document with brief-cap and policy omissions carries
        // `analysis_scope.cap_omitted_seams` / `omitted_by_policy` (#9301); it
        // must validate, and a negative or non-integer count must not.
        let root = repo_root()?;
        let schema = read_json(root.join("schemas/ripr/review-comments.schema.json"))?;
        let fixture = read_json(
            root.join("tests/fixtures/verification/ripr/review-comments.capped.valid.json"),
        )?;
        assert_eq!(fixture["analysis_scope"]["cap_omitted_seams"], 2);
        let check = |value: &Value| {
            let mut violations = Vec::new();
            validate_value_against_schema(
                value,
                &schema,
                &schema,
                "capped review comments".to_string(),
                &mut violations,
            );
            violations
        };
        assert!(check(&fixture).is_empty(), "{:#?}", check(&fixture));
        for bad in [serde_json::json!(-1), serde_json::json!("2")] {
            let mut broken = fixture.clone();
            broken["analysis_scope"]["cap_omitted_seams"] = bad;
            assert!(!check(&broken).is_empty());
        }
        Ok(())
    }

    #[test]
    fn review_comments_gap_ledger_card_has_its_own_schema_branch() -> Result<(), String> {
        let root = repo_root()?;
        let schema = read_json(root.join("schemas/ripr/review-comments.schema.json"))?;
        // The fixture carries an eligible card shaped by
        // output::review_comments::gap_record_recommendation_json, as well as
        // suppressed records whose anchor can be absent.
        let packet = read_json(
            root.join("tests/fixtures/verification/ripr/review-comments.gap-ledger.valid.json"),
        )?;
        let check = |value: &Value| {
            let mut violations = Vec::new();
            validate_value_against_schema(
                value,
                &schema,
                &schema,
                "gap-ledger review comments".to_string(),
                &mut violations,
            );
            violations
        };
        assert_eq!(packet["summary"]["comments"], 1);
        assert!(check(&packet).is_empty(), "{:#?}", check(&packet));

        let mut missing_identity = packet.clone();
        missing_identity["comments"][0]
            .as_object_mut()
            .ok_or("missing fixture comment")?
            .remove("gap_id");
        assert!(!check(&missing_identity).is_empty());

        // The eligible card exists to carry the repair card; a gap-ledger
        // card without one is not a valid review recommendation.
        let mut missing_repair_card = packet.clone();
        missing_repair_card["comments"][0]
            .as_object_mut()
            .ok_or("missing fixture comment")?
            .remove("repair_card");
        assert!(!check(&missing_repair_card).is_empty());

        // Key presence alone is not a repair card: `null`, an empty object,
        // and a card without verification commands carry no repair guidance.
        for (label, card) in [
            ("null", Value::Null),
            ("empty object", serde_json::json!({})),
        ] {
            let mut hollow = packet.clone();
            hollow["comments"][0]["repair_card"] = card;
            assert!(!check(&hollow).is_empty(), "{label} repair_card accepted");
        }
        let mut no_commands = packet.clone();
        no_commands["comments"][0]["repair_card"]["verification_commands"] = serde_json::json!([]);
        assert!(!check(&no_commands).is_empty());

        // An eligible GapRecord needs no related test or target file.
        // gap_record_comment_json then projects null test-navigation fields,
        // which the gap-ledger card must admit.
        let mut no_related_test = packet.clone();
        {
            let suggested = &mut no_related_test["comments"][0]["suggested_test"];
            suggested["recommended_name"] = Value::Null;
            suggested["near_test"] = Value::Null;
            suggested["related_test"] = Value::Null;
        }
        no_related_test["comments"][0]["repair_card"]["repair_route"]
            .as_object_mut()
            .ok_or("missing fixture repair route")?
            .remove("related_test");
        assert!(
            check(&no_related_test).is_empty(),
            "{:#?}",
            check(&no_related_test)
        );
        let mut no_test_location = no_related_test.clone();
        no_test_location["comments"][0]["suggested_test"]["recommended_file"] = Value::Null;
        no_test_location["comments"][0]["repair_card"]["repair_route"]
            .as_object_mut()
            .ok_or("missing fixture repair route")?
            .remove("target_file");
        assert!(
            check(&no_test_location).is_empty(),
            "{:#?}",
            check(&no_test_location)
        );

        let mut wrong_placement = packet.clone();
        wrong_placement["comments"][0]["placement"]["mode"] =
            Value::String("exact_seam_line".to_string());
        assert!(!check(&wrong_placement).is_empty());

        // A gap-record card is keyed by its GapRecord; seam identity is
        // optional there (#4524) but stays required on working-set cards.
        let mut seamless = packet.clone();
        seamless["comments"][0]
            .as_object_mut()
            .ok_or("missing fixture comment")?
            .remove("seam_id");
        assert!(check(&seamless).is_empty(), "{:#?}", check(&seamless));

        let mut default_packet =
            read_json(root.join("tests/fixtures/verification/ripr/review-comments.valid.json"))?;
        assert!(
            !default_packet["comments"]
                .as_array()
                .ok_or("missing default comments")?
                .is_empty()
        );
        assert!(
            check(&default_packet).is_empty(),
            "{:#?}",
            check(&default_packet)
        );
        // Working-set cards keep their string test-navigation contract.
        for field in ["recommended_file", "recommended_name"] {
            let mut null_navigation = default_packet.clone();
            null_navigation["comments"][0]["suggested_test"][field] = Value::Null;
            assert!(
                !check(&null_navigation).is_empty(),
                "working-set null {field} accepted"
            );
        }
        let mut seamless_default = default_packet.clone();
        seamless_default["comments"][0]
            .as_object_mut()
            .ok_or("missing default comment")?
            .remove("seam_id");
        assert!(
            !check(&seamless_default).is_empty(),
            "working-set card without seam_id accepted"
        );
        default_packet["comments"][0]["placement"]["mode"] =
            Value::String("gap_record_anchor".to_string());
        assert!(!check(&default_packet).is_empty());
        Ok(())
    }

    /// Turning on `if`/`then` evaluation in this validator made the
    /// review-comments conditionals enforceable for the first time, and they
    /// immediately rejected an honest producer packet.
    ///
    /// `error_review_comments_packet` (`xtask/src/reports/review_comments.rs`)
    /// emits `status: "error"` and deliberately retains the producer's
    /// `analysis_outcome` — `error_packet_retains_check_output_analysis_outcome`
    /// pins that on purpose, so a failed run can still say what the analysis
    /// found. Both branches keyed on `analysis_complete` pinned `status` to a
    /// single `const`, so an error packet was rejected whichever outcome it
    /// carried. Observed on this PR's own CI as
    /// `allOf[1].status: expected const "incomplete", got "error"`.
    ///
    /// The relaxation must not degrade into "any status is fine anywhere": the
    /// complete/incomplete split is why these branches exist, so each is
    /// asserted in both directions.
    #[test]
    fn review_comments_schema_admits_error_without_losing_the_completeness_split()
    -> Result<(), String> {
        let root = repo_root()?;
        let schema = read_json(root.join("schemas/ripr/review-comments.schema.json"))?;
        let base =
            read_json(root.join("tests/fixtures/verification/ripr/review-comments.valid.json"))?;

        // Both outcomes come from real `ripr check` producer fixtures rather
        // than hand-shaped stubs. `analysis_outcome_projection` requires
        // `outcome` beside `analysis_complete` and forbids extra properties, so
        // a synthesized stub would fail for reasons unrelated to `status` and
        // would prove nothing about the branches under test.
        let outcome_for = |complete: bool| -> Result<Value, String> {
            let fixture = if complete {
                "tests/fixtures/verification/ripr/check-complete.valid.json"
            } else {
                "tests/fixtures/verification/ripr/check-incomplete.valid.json"
            };
            let producer = read_json(root.join(fixture))?;
            producer
                .get("analysis_outcome")
                .filter(|outcome| !outcome.is_null())
                .cloned()
                .ok_or_else(|| format!("{fixture} has no analysis_outcome to project"))
        };
        let complete_outcome = outcome_for(true)?;
        let incomplete_outcome = outcome_for(false)?;
        assert_eq!(
            complete_outcome["analysis_complete"],
            serde_json::json!(true),
            "check-complete fixture must actually carry a completed analysis"
        );
        assert_eq!(
            incomplete_outcome["analysis_complete"],
            serde_json::json!(false),
            "check-incomplete fixture must actually carry an incomplete analysis"
        );

        let with = |complete: bool, status: &str| {
            let mut value = base.clone();
            value["status"] = serde_json::json!(status);
            value["analysis_outcome"] = if complete {
                complete_outcome.clone()
            } else {
                incomplete_outcome.clone()
            };
            let mut violations = Vec::new();
            validate_value_against_schema(
                &value,
                &schema,
                &schema,
                format!("review comments {status}/{complete}"),
                &mut violations,
            );
            violations
        };

        assert!(
            with(true, "error").is_empty(),
            "an error packet retaining a completed analysis_outcome must validate: {:#?}",
            with(true, "error")
        );

        // The incomplete case is asserted only at the level this change owns:
        // the `status` branch must stop rejecting it. It is deliberately not
        // asserted fully valid, because a separate divergence still rejects it
        // — `check.schema.json` allows any non-empty `claim_boundary` while this
        // schema pins it to one `const`, so a real incomplete outcome never
        // projects cleanly. That is tracked on its own and is not silently
        // absorbed here.
        let incomplete_error = with(false, "error");
        assert!(
            !incomplete_error
                .iter()
                .any(|violation| violation.contains(".status:")),
            "no status violation may remain for an error packet retaining an \
             incomplete analysis_outcome: {incomplete_error:#?}"
        );

        // The discrimination that must survive the relaxation.
        assert!(
            !with(false, "advisory").is_empty(),
            "advisory guidance must still be rejected when analysis did not complete"
        );
        assert!(
            !with(true, "incomplete").is_empty(),
            "an incomplete status must still be rejected when analysis completed"
        );
        Ok(())
    }

    /// A conditional `then` branch is routinely written as bare `required`
    /// with no `properties`. `validate_object` used to return early when
    /// `properties` was absent, which made every such branch unenforceable:
    /// the malformed value was accepted with zero violations, so the
    /// conditional looked like a passing check while checking nothing.
    #[test]
    fn required_is_enforced_without_a_properties_sibling() {
        let schema = serde_json::json!({
            "type": "object",
            "allOf": [{
                "if": {
                    "properties": { "classification": { "const": "duplicate_observation" } },
                    "required": ["classification"]
                },
                "then": { "required": ["duplicate_of"] }
            }]
        });

        let missing = serde_json::json!({ "classification": "duplicate_observation" });
        let mut violations = Vec::new();
        validate_value_against_schema(
            &missing,
            &schema,
            &schema,
            "observation".to_string(),
            &mut violations,
        );
        assert!(
            violations
                .iter()
                .any(|violation| violation.contains("missing required field `duplicate_of`")),
            "a required-only conditional branch must be enforced: {violations:#?}"
        );

        let present = serde_json::json!({
            "classification": "duplicate_observation",
            "duplicate_of": "obs-1"
        });
        let mut violations = Vec::new();
        validate_value_against_schema(
            &present,
            &schema,
            &schema,
            "observation".to_string(),
            &mut violations,
        );
        assert!(
            violations.is_empty(),
            "a satisfied conditional must not report violations: {violations:#?}"
        );
    }

    /// `prefixItems` binds each leading position to its own schema, and
    /// `items` then covers only the positions after the prefix (draft
    /// 2020-12). Before this was evaluated, a positional contract such as the
    /// agent status artifact order was silently unchecked.
    #[test]
    fn prefix_items_bind_positions_and_items_covers_the_rest() {
        let schema = serde_json::json!({
            "type": "array",
            "prefixItems": [{ "const": "first" }, { "const": "second" }],
            "items": { "type": "integer" }
        });
        let violations_for = |value: serde_json::Value| {
            let mut violations = Vec::new();
            validate_value_against_schema(
                &value,
                &schema,
                &schema,
                "list".to_string(),
                &mut violations,
            );
            violations
        };
        assert_eq!(
            violations_for(serde_json::json!(["first", "second", 3])),
            Vec::<String>::new()
        );
        let swapped = violations_for(serde_json::json!(["second", "first"]));
        assert!(
            swapped
                .iter()
                .any(|violation| violation.starts_with("list[0]"))
                && swapped
                    .iter()
                    .any(|violation| violation.starts_with("list[1]")),
            "swapped positions must be rejected: {swapped:#?}"
        );
        let trailing = violations_for(serde_json::json!(["first", "second", "third"]));
        assert!(
            trailing
                .iter()
                .any(|violation| violation.starts_with("list[2]")),
            "items must apply after the prefix: {trailing:#?}"
        );
        let malformed = serde_json::json!({ "prefixItems": { "const": 1 } });
        let mut violations = Vec::new();
        validate_value_against_schema(
            &serde_json::json!([1]),
            &malformed,
            &malformed,
            "list".to_string(),
            &mut violations,
        );
        assert!(
            violations
                .iter()
                .any(|violation| violation.contains("unsupported prefixItems")),
            "a non-array prefixItems must be reported: {violations:#?}"
        );
    }

    /// `$ref` does not suppress its siblings. The validator used to return
    /// immediately after resolving a reference, so a schema written as
    /// `{"$ref": ..., "minItems": 1}` silently accepted an empty array — the
    /// sibling constraint was never reached.
    #[test]
    fn keywords_beside_a_ref_are_still_evaluated() {
        let schema = serde_json::json!({
            "$defs": { "paths": { "type": "array", "items": { "type": "string" } } },
            "type": "object",
            "properties": {
                "source_refs": { "$ref": "#/$defs/paths", "minItems": 1 }
            }
        });

        let empty = serde_json::json!({ "source_refs": [] });
        let mut violations = Vec::new();
        validate_value_against_schema(
            &empty,
            &schema,
            &schema,
            "attempt".to_string(),
            &mut violations,
        );
        assert!(
            violations
                .iter()
                .any(|violation| violation.contains("minItems")),
            "a minItems sibling of $ref must be evaluated: {violations:#?}"
        );

        // The referenced schema must still be applied, so a type error inside
        // it is reported rather than lost to the sibling handling.
        let wrong_type = serde_json::json!({ "source_refs": [7] });
        let mut violations = Vec::new();
        validate_value_against_schema(
            &wrong_type,
            &schema,
            &schema,
            "attempt".to_string(),
            &mut violations,
        );
        assert!(
            !violations.is_empty(),
            "the referenced schema must still be applied: {violations:#?}"
        );

        let populated = serde_json::json!({ "source_refs": ["src/lib.rs"] });
        let mut violations = Vec::new();
        validate_value_against_schema(
            &populated,
            &schema,
            &schema,
            "attempt".to_string(),
            &mut violations,
        );
        assert!(
            violations.is_empty(),
            "a satisfied ref-plus-sibling schema must not report violations: {violations:#?}"
        );
    }

    #[test]
    fn complete_check_fixture_matches_schema() -> Result<(), String> {
        let root = repo_root()?;
        let schema = read_json(root.join("schemas/ripr/check.schema.json"))?;
        let fixture =
            read_json(root.join("tests/fixtures/verification/ripr/check-complete.valid.json"))?;
        let mut violations = Vec::new();

        validate_value_against_schema(
            &fixture,
            &schema,
            &schema,
            "complete check fixture".to_string(),
            &mut violations,
        );

        assert!(violations.is_empty(), "{violations:#?}");
        Ok(())
    }

    /// #5531: the optional finding-level `analysis_scope` accepts only `repo`;
    /// absence (diff) stays valid and `additionalProperties: false` is kept.
    #[test]
    fn finding_analysis_scope_is_closed_to_repo() -> Result<(), String> {
        let root = repo_root()?;
        let schema = read_json(root.join("schemas/ripr/check.schema.json"))?;
        let fixture =
            read_json(root.join("tests/fixtures/verification/ripr/check-complete.valid.json"))?;
        assert!(
            fixture["findings"]
                .as_array()
                .is_some_and(|f| !f.is_empty())
        );
        let violations_for = |edit: &dyn Fn(&mut Value)| {
            let mut doc = fixture.clone();
            edit(&mut doc["findings"][0]);
            let mut violations = Vec::new();
            validate_value_against_schema(
                &doc,
                &schema,
                &schema,
                "doc".to_string(),
                &mut violations,
            );
            violations
        };
        assert!(violations_for(&|_| {}).is_empty(), "missing field accepted");
        assert!(
            violations_for(&|f| f["analysis_scope"] = Value::from("repo")).is_empty(),
            "repo accepted"
        );
        for bad in [
            Value::from("diff"),
            Value::from("unknown"),
            Value::Bool(true),
            Value::Null,
        ] {
            assert!(
                !violations_for(&|f| f["analysis_scope"] = bad.clone()).is_empty(),
                "{bad} must be rejected"
            );
        }
        assert!(
            !violations_for(&|f| f["unrelated_finding_property"] = Value::from("x")).is_empty(),
            "additionalProperties:false must stay"
        );
        // The checks must discriminate: against broadened variants of the
        // real schema, the same invalid inputs are accepted, so the negatives
        // above cannot pass by broadening the published schema.
        let accepted_by = |schema: &Value, edit: &dyn Fn(&mut Value)| {
            let mut doc = fixture.clone();
            edit(&mut doc["findings"][0]);
            let mut violations = Vec::new();
            validate_value_against_schema(&doc, schema, schema, "doc".to_string(), &mut violations);
            violations.is_empty()
        };
        let mut loose_scope = schema.clone();
        loose_scope["$defs"]["finding"]["properties"]["analysis_scope"] =
            serde_json::json!({ "type": "string" });
        assert!(accepted_by(&loose_scope, &|f| f["analysis_scope"] = Value::from("diff")));
        assert!(accepted_by(&loose_scope, &|f| f["analysis_scope"] =
            Value::from("unknown")));
        let mut loose_props = schema.clone();
        loose_props["$defs"]["finding"]["additionalProperties"] = Value::Bool(true);
        assert!(accepted_by(
            &loose_props,
            &|f| f["unrelated_finding_property"] = Value::from("x")
        ));
        assert_eq!(
            schema["$defs"]["finding"]["properties"]["analysis_scope"],
            serde_json::json!({ "const": "repo" })
        );
        assert_eq!(
            schema["$defs"]["finding"]["additionalProperties"],
            Value::Bool(false)
        );
        Ok(())
    }

    #[test]
    fn incomplete_check_fixture_matches_schema_without_becoming_complete() -> Result<(), String> {
        let root = repo_root()?;
        let schema = read_json(root.join("schemas/ripr/check.schema.json"))?;
        let fixture =
            read_json(root.join("tests/fixtures/verification/ripr/check-incomplete.valid.json"))?;
        let mut violations = Vec::new();

        validate_value_against_schema(
            &fixture,
            &schema,
            &schema,
            "incomplete check fixture".to_string(),
            &mut violations,
        );

        assert!(violations.is_empty(), "{violations:#?}");
        assert_eq!(fixture["analysis_outcome"]["analysis_complete"], false);
        assert_eq!(fixture["findings"].as_array().map(Vec::len), Some(0));
        Ok(())
    }

    #[test]
    fn limited_check_fixture_matches_schema_without_becoming_consumable() -> Result<(), String> {
        let root = repo_root()?;
        let schema = read_json(root.join("schemas/ripr/check.schema.json"))?;
        let fixture =
            read_json(root.join("tests/fixtures/verification/ripr/check-limited.valid.json"))?;
        let mut violations = Vec::new();

        validate_value_against_schema(
            &fixture,
            &schema,
            &schema,
            "limited check fixture".to_string(),
            &mut violations,
        );

        assert!(violations.is_empty(), "{violations:#?}");
        assert_eq!(fixture["analysis_scope"]["downstream_consumable"], false);
        assert_eq!(
            fixture["run_limitations"][0]["downstream_consumable"],
            false
        );
        Ok(())
    }

    /// #11584: the refusal block appears exactly on refusal documents. The
    /// published schemas keep `status`/`error` optional (adding the pairing as
    /// a schema rule is a breaking change that needs a schema_version bump), so
    /// this pins the producer-captured fixtures instead: each validates, the
    /// refusal carries the block, and completed runs, including a bounded
    /// partial-scope run, do not. The schema still rejects a malformed block.
    #[test]
    fn check_refusal_block_tracks_refusal_not_partial_scope() -> Result<(), String> {
        let root = repo_root()?;
        let schema = read_json(root.join("schemas/ripr/check.schema.json"))?;
        let fixture = |name: &str| {
            read_json(root.join(format!(
                "tests/fixtures/verification/ripr/{name}.valid.json"
            )))
        };
        let violations_of = |value: &Value| {
            let mut violations = Vec::new();
            validate_value_against_schema(
                value,
                &schema,
                &schema,
                "check fixture".to_string(),
                &mut violations,
            );
            violations
        };
        let has_block =
            |value: &Value| value.get("status").is_some() || value.get("error").is_some();

        let partial = fixture("check-partial-scope")?;
        assert_eq!(
            partial["analysis_scope"]["run_status"], "limited_partial_scope",
            "partial-scope fixture must carry the partial run_status"
        );
        assert!(
            partial["findings"]
                .as_array()
                .is_some_and(|findings| !findings.is_empty()),
            "partial-scope fixture must be a completed run with findings"
        );
        let found = violations_of(&partial);
        assert!(found.is_empty(), "{found:#?}");
        assert!(
            !has_block(&partial),
            "a completed partial-scope run must not carry the refusal block"
        );

        let limited = fixture("check-limited")?;
        let found = violations_of(&limited);
        assert!(found.is_empty(), "{found:#?}");
        assert_eq!(
            limited["status"], "refused",
            "a refusal document must carry `status`"
        );
        assert!(
            limited["error"]["code"].is_string(),
            "a refusal document must carry `error`"
        );

        let complete = fixture("check-complete")?;
        let found = violations_of(&complete);
        assert!(found.is_empty(), "{found:#?}");
        assert!(
            !has_block(&complete),
            "a completed run must not carry the refusal block"
        );

        let mut malformed = limited.clone();
        malformed["error"] = serde_json::json!({"code": "x"});
        assert!(
            !violations_of(&malformed).is_empty(),
            "the schema must reject a refusal block missing `message`/`next`"
        );
        Ok(())
    }

    /// #15376: the check-findings capture validates, a plain check document
    /// without `artifact` still validates, and each envelope drift a consumer
    /// relies on is rejected. The nullable `base_revision` and the
    /// `unavailable` clock disclosure are admitted because the producer
    /// emits them.
    #[test]
    fn check_schema_admits_and_closes_the_check_findings_artifact() -> Result<(), String> {
        type Mutation = fn(&mut Value);
        let root = repo_root()?;
        let schema = read_json(root.join("schemas/ripr/check.schema.json"))?;
        let fixture =
            read_json(root.join("tests/fixtures/verification/ripr/check-findings.valid.json"))?;
        let violations_of = |value: &Value| {
            let mut violations = Vec::new();
            validate_value_against_schema(
                value,
                &schema,
                &schema,
                "check-findings fixture".to_string(),
                &mut violations,
            );
            violations
        };
        assert_eq!(
            fixture["artifact"]["kind"], "check_findings",
            "premise: the fixture is a check-findings document"
        );
        assert_eq!(
            fixture["artifact"]["analysis"]["base_revision"],
            Value::Null,
            "premise: the capture carries the null base revision of a --diff run"
        );
        let found = violations_of(&fixture);
        assert!(found.is_empty(), "{found:#?}");

        let mut plain = fixture.clone();
        if let Some(object) = plain.as_object_mut() {
            object.remove("artifact");
        }
        let found = violations_of(&plain);
        assert!(found.is_empty(), "plain check document: {found:#?}");

        let admitted: [(&str, Mutation); 2] = [
            ("string base revision", |doc| {
                doc["artifact"]["analysis"]["base_revision"] = Value::from("origin/main")
            }),
            ("unavailable clock", |doc| {
                doc["artifact"]["generated_at"] = Value::from("unavailable")
            }),
        ];
        for (label, mutate) in admitted {
            let mut document = fixture.clone();
            mutate(&mut document);
            let found = violations_of(&document);
            assert!(found.is_empty(), "{label}: {found:#?}");
        }

        let rejected: [(&str, Mutation); 7] = [
            ("repo-exposure kind", |doc| {
                doc["artifact"]["kind"] = Value::from("repo_exposure")
            }),
            ("unknown envelope field", |doc| {
                doc["artifact"]["verdict"] = Value::Bool(true)
            }),
            ("malformed content digest", |doc| {
                doc["artifact"]["content_sha256"] = Value::from("sha256:nope")
            }),
            ("numeric generated_at", |doc| {
                doc["artifact"]["generated_at"] = Value::from(123)
            }),
            ("another analysis format", |doc| {
                doc["artifact"]["analysis"]["format"] = Value::from("json")
            }),
            ("undisclosed worktree state", |doc| {
                doc["artifact"]["analysis"]["worktree"] = Value::from("unknown")
            }),
            ("missing snapshot identity", |doc| {
                if let Some(object) = doc["artifact"].as_object_mut() {
                    object.remove("snapshot_identity");
                }
            }),
        ];
        for (label, mutate) in rejected {
            let mut document = fixture.clone();
            mutate(&mut document);
            assert_ne!(document, fixture, "{label}: the mutation changed nothing");
            assert!(
                !violations_of(&document).is_empty(),
                "the check schema accepted a forbidden check-findings document: {label}"
            );
        }
        Ok(())
    }

    #[test]
    fn empty_check_root_requires_a_typed_refusal() -> Result<(), String> {
        let root = repo_root()?;
        let schema = read_json(root.join("schemas/ripr/check.schema.json"))?;
        let directory = root.join("tests/fixtures/verification/ripr");
        let check = |doc: &Value, expected: bool, label: &str| -> Result<(), String> {
            let mut violations = Vec::new();
            validate_value_against_schema(doc, &schema, &schema, label.into(), &mut violations);
            if expected != violations.is_empty() {
                return Err(format!(
                    "{label}: expected valid={expected}, got {violations:?}"
                ));
            }
            Ok(())
        };
        let genuine = read_json(directory.join("check-empty-root-refusal.valid.json"))?;
        check(&genuine, true, "unusable root refusal")?;
        let mut terse = genuine.clone();
        terse["rendering"] = serde_json::json!("terse");
        check(&terse, true, "terse unusable root refusal")?;
        terse["rendering"] = serde_json::json!("full");
        check(&terse, false, "unknown rendering on unusable root refusal")?;
        for name in [
            "check-complete.valid.json",
            "check-partial-scope.valid.json",
            "check-limited.valid.json",
            "check-findings.valid.json",
        ] {
            let mut doc = read_json(directory.join(name))?;
            check(&doc, true, name)?;
            for (key, value) in doc.as_object().ok_or("expected report object")? {
                if !matches!(key.as_str(), "base" | "rendering") && genuine.get(key).is_none() {
                    let mut mixed = genuine.clone();
                    mixed[key] = value.clone();
                    check(&mixed, false, key)?;
                }
            }
            doc["root"] = serde_json::json!("");
            check(&doc, false, name)?;
            doc["status"] = genuine["status"].clone();
            doc["error"] = genuine["error"].clone();
            check(&doc, false, "borrowed refusal fields")?;
        }
        for key in [
            "status",
            "error",
            "analysis_scope",
            "run_limitations",
            "root",
        ] {
            let mut without = genuine.clone();
            without
                .as_object_mut()
                .ok_or("expected object")?
                .remove(key);
            check(&without, false, key)?;
        }
        let completed = read_json(directory.join("check-complete.valid.json"))?;
        for (path, value) in [
            ("/root", serde_json::json!(false)),
            ("/error/code", serde_json::json!("diff_scope_oversized")),
            ("/findings", completed["findings"].clone()),
            ("/summary/probes", serde_json::json!(1)),
            (
                "/analysis_scope/downstream_consumable",
                serde_json::json!(true),
            ),
            ("/run_limitations/0/category", serde_json::json!("other")),
            ("/run_limitations", serde_json::json!([])),
        ] {
            let mut inconsistent = genuine.clone();
            *inconsistent
                .pointer_mut(path)
                .ok_or_else(|| format!("missing {path}"))? = value;
            check(&inconsistent, false, path)?;
        }
        Ok(())
    }

    #[test]
    fn check_schema_rejects_unknown_top_level_field() -> Result<(), String> {
        let root = repo_root()?;
        let schema = read_json(root.join("schemas/ripr/check.schema.json"))?;
        let mut fixture =
            read_json(root.join("tests/fixtures/verification/ripr/check-complete.valid.json"))?;
        fixture["unexpected_release_field"] = Value::Bool(true);
        let mut violations = Vec::new();

        validate_value_against_schema(
            &fixture,
            &schema,
            &schema,
            "drifted check fixture".to_string(),
            &mut violations,
        );

        assert!(
            violations
                .iter()
                .any(|violation| violation.contains("unexpected field `unexpected_release_field`")),
            "expected top-level schema drift rejection, got {violations:#?}"
        );
        Ok(())
    }

    /// Negative control for the `source_currentness` property added with
    /// #3883. The producer emits this field on every finding from a closed
    /// enum, so the schema states the enum rather than `type: string`; a
    /// disposition outside it must be rejected rather than silently admitted.
    /// Negative control for the `flow_sink` relaxation added with #3912. The
    /// producer emits `null` when a missing discriminator has no local flow
    /// sink to name, so the schema admits `null` — but not any other
    /// non-object, and not an absent key.
    #[test]
    fn check_schema_admits_a_null_flow_sink_without_admitting_anything_else() -> Result<(), String>
    {
        let root = repo_root()?;
        let schema = read_json(root.join("schemas/ripr/check.schema.json"))?;
        // A golden whose missing discriminator carries a `null` flow sink.
        // `helper_chain_one_hop` no longer names one since #6796 made its
        // computed helper-hop boundary unresolved rather than missing, and
        // `rust_async_fn_owner` no longer names one since #6781 resolved its
        // tail `if`/`else` propagation sink.
        let golden = read_json(root.join("fixtures/ts_no_verify_command/expected/check.json"))?;
        // The first finding that names a missing discriminator.
        let finding = golden["findings"]
            .as_array()
            .ok_or("the golden should carry a findings array")?
            .iter()
            .position(|finding| {
                finding["missing_discriminators"]
                    .as_array()
                    .is_some_and(|missing| !missing.is_empty())
            })
            .ok_or("the golden should carry a finding with a missing discriminator")?;
        if !golden["findings"][finding]["missing_discriminators"][0]["flow_sink"].is_null() {
            return Err("the golden's missing discriminator should carry a null flow sink".into());
        }

        let mut wrong_type = golden.clone();
        wrong_type["findings"][finding]["missing_discriminators"][0]["flow_sink"] =
            Value::String("error_variant".to_string());
        let violations = document_violations(&wrong_type, &schema, "wrong flow sink type");
        if !violations
            .iter()
            .any(|violation| violation.contains("expected type object|null, got string"))
        {
            return Err(format!(
                "a string flow sink was not rejected as the wrong type: {violations:#?}"
            ));
        }

        let mut absent = golden;
        absent["findings"][finding]["missing_discriminators"][0]
            .as_object_mut()
            .ok_or("the golden's first missing discriminator should be an object")?
            .remove("flow_sink");
        let violations = document_violations(&absent, &schema, "absent flow sink");
        if !violations
            .iter()
            .any(|violation| violation.contains("missing required field `flow_sink`"))
        {
            return Err(format!(
                "admitting `null` must not make the key optional: {violations:#?}"
            ));
        }
        Ok(())
    }

    /// Negative control for the next-step relaxation added with #3912. The
    /// producer emits `""` for "no action to recommend", so the schema drops
    /// `minLength` — but the fields stay required strings.
    #[test]
    fn check_schema_admits_an_empty_next_step_without_admitting_a_non_string() -> Result<(), String>
    {
        let root = repo_root()?;
        let schema = read_json(root.join("schemas/ripr/check.schema.json"))?;
        let golden = read_json(root.join("fixtures/match_arm_positive/expected/check.json"))?;

        let mut wrong_type = golden.clone();
        wrong_type["findings"][0]["recommended_next_step"] = Value::from(0);
        let violations = document_violations(&wrong_type, &schema, "non-string next step");
        if !violations
            .iter()
            .any(|violation| violation.contains("expected type string, got number"))
        {
            return Err(format!(
                "a numeric next step was not rejected: {violations:#?}"
            ));
        }

        let mut absent = golden;
        absent["findings"][0]
            .as_object_mut()
            .ok_or("the golden's first finding should be an object")?
            .remove("suggested_next_action");
        let violations = document_violations(&absent, &schema, "absent next action");
        if !violations
            .iter()
            .any(|violation| violation.contains("missing required field `suggested_next_action`"))
        {
            return Err(format!(
                "dropping minLength must not make the field optional: {violations:#?}"
            ));
        }
        Ok(())
    }

    #[test]
    fn check_schema_rejects_an_unknown_source_currentness() -> Result<(), String> {
        let root = repo_root()?;
        let schema = read_json(root.join("schemas/ripr/check.schema.json"))?;
        let mut fixture =
            read_json(root.join("tests/fixtures/verification/ripr/check-complete.valid.json"))?;
        fixture["findings"][0]["source_currentness"] = Value::String("probably_fine".to_string());
        let mut violations = Vec::new();

        validate_value_against_schema(
            &fixture,
            &schema,
            &schema,
            "unknown source currentness fixture".to_string(),
            &mut violations,
        );

        assert!(
            violations
                .iter()
                .any(|violation| violation.contains("is not in enum")),
            "expected an enum rejection for the disposition itself, got {violations:#?}"
        );
        assert!(
            !violations
                .iter()
                .any(|violation| violation.contains("unexpected field `source_currentness`")),
            "the schema must know the field, so the rejection is about its value and not \
             about the key: {violations:#?}"
        );
        Ok(())
    }

    /// Negative control for the `test_harness` definition added with #3883.
    /// The producer always emits `limitations`, as `[]` when there are none,
    /// so an entry without the key is producer drift and not an absent
    /// optional.
    #[test]
    fn check_schema_rejects_a_harness_projection_without_limitations() -> Result<(), String> {
        let root = repo_root()?;
        let schema = read_json(root.join("schemas/ripr/check.schema.json"))?;
        let mut fixture = read_json(
            root.join("fixtures/harness_dead_construction_no_exposed_credit/expected/check.json"),
        )?;
        let entry = fixture["test_harnesses"][0]
            .as_object_mut()
            .ok_or("the golden's first harness projection should be an object")?;
        entry
            .remove("limitations")
            .ok_or("the golden's first harness projection should carry limitations")?;
        let mut violations = Vec::new();

        validate_value_against_schema(
            &fixture,
            &schema,
            &schema,
            // Deliberately neutral: an earlier draft named this location
            // "harness projection without limitations", and the assertion
            // below then matched the label rather than the validator, so the
            // control passed against a schema that knew nothing about the
            // field at all.
            "harness golden".to_string(),
            &mut violations,
        );

        assert!(
            violations
                .iter()
                .any(|violation| violation.contains("missing required field `limitations`")),
            "expected a missing-limitations rejection, got {violations:#?}"
        );
        Ok(())
    }

    #[test]
    fn check_schema_rejects_negative_fractional_confidence() -> Result<(), String> {
        let root = repo_root()?;
        let schema = read_json(root.join("schemas/ripr/check.schema.json"))?;
        let mut fixture =
            read_json(root.join("tests/fixtures/verification/ripr/check-complete.valid.json"))?;
        fixture["findings"][0]["confidence"] = serde_json::json!(-0.5);
        let mut violations = Vec::new();

        validate_value_against_schema(
            &fixture,
            &schema,
            &schema,
            "fractional confidence fixture".to_string(),
            &mut violations,
        );

        assert!(
            violations
                .iter()
                .any(|violation| violation.contains("number below minimum")),
            "expected fractional minimum rejection, got {violations:#?}"
        );
        Ok(())
    }

    /// Negative control for the generation-0.3 timeout-refusal schema
    /// (#10796). The amendment splits the refusal vocabulary by
    /// `schema_version`, so the 0.3 schema must refuse a 0.2-spelled
    /// document, refuse a 0.3 document without `input_context` (the whole
    /// point of the amendment), and keep the top-level key set closed.
    #[test]
    fn check_timeout_refusal_schema_rejects_drift() -> Result<(), String> {
        let root = repo_root()?;
        let schema = read_json(root.join("schemas/ripr/check-timeout-refusal.schema.json"))?;
        let fixture_path = "tests/fixtures/verification/ripr/check-timeout-refusal.valid.json";

        let reject = |label: &str, drift: &Value| {
            let mut violations = Vec::new();
            validate_value_against_schema(
                drift,
                &schema,
                &schema,
                label.to_string(),
                &mut violations,
            );
            violations
        };

        // A 0.2-spelled refusal is check.schema.json's subject, never this
        // schema's: the const pins the generation.
        let mut stale = read_json(root.join(fixture_path))?;
        stale["schema_version"] = Value::String("0.2".to_string());
        let violations = reject("0.2-spelled timeout refusal", &stale);
        assert!(
            violations
                .iter()
                .any(|violation| violation.contains("schema_version")),
            "a 0.2-spelled document must not validate at generation 0.3: {violations:#?}"
        );

        // Dropping `input_context` re-blesses the pre-amendment key set.
        let mut missing = read_json(root.join(fixture_path))?;
        missing
            .as_object_mut()
            .ok_or("fixture must be an object")?
            .remove("input_context");
        let violations = reject("timeout refusal without input context", &missing);
        assert!(
            violations
                .iter()
                .any(|violation| violation.contains("input_context")),
            "a 0.3 refusal without input_context must be rejected: {violations:#?}"
        );

        // The top-level key set stays closed at 0.3 as at 0.2.
        let mut drifted = read_json(root.join(fixture_path))?;
        drifted["unexpected_recovery_field"] = Value::Bool(true);
        let violations = reject("drifted timeout refusal", &drifted);
        assert!(
            violations
                .iter()
                .any(|violation| violation.contains("unexpected field `unexpected_recovery_field`")),
            "unknown top-level fields must stay rejected: {violations:#?}"
        );
        Ok(())
    }

    #[test]
    fn assertion_guidance_schema_rejects_invalid_state_shapes() -> Result<(), String> {
        let root = repo_root()?;
        let schema = read_json(root.join("schemas/ripr/review-comments.schema.json"))?;
        let guidance_schema = schema
            .pointer("/$defs/suggested_test/properties/assertion_guidance")
            .ok_or_else(|| "assertion guidance schema is missing".to_string())?;

        let validate = |value: Value| {
            let mut violations = Vec::new();
            validate_value_against_schema(
                &value,
                guidance_schema,
                &schema,
                "assertion guidance".to_string(),
                &mut violations,
            );
            violations
        };

        let valid_concrete = serde_json::json!({
            "state": "concrete",
            "example": "assert_eq!(value, expected)",
            "kind": "exact_return_value",
            "basis": "seam_required_discriminator",
            "observer_kind": null,
            "reason": null,
            "recovery": null
        });
        assert!(validate(valid_concrete).is_empty());

        let invalid_concrete = serde_json::json!({
            "state": "concrete",
            "example": null,
            "kind": "exact_return_value",
            "basis": "seam_required_discriminator",
            "observer_kind": null,
            "reason": null,
            "recovery": null
        });
        assert!(!validate(invalid_concrete).is_empty());

        let invalid_non_concrete = serde_json::json!({
            "state": "stale",
            "example": "assert_eq!(value, expected)",
            "kind": null,
            "basis": null,
            "observer_kind": null,
            "reason": "snapshot_stale",
            "recovery": "refresh_analysis"
        });
        assert!(!validate(invalid_non_concrete).is_empty());

        let invalid_observer_setup = serde_json::json!({
            "state": "requires_observer_setup",
            "example": null,
            "kind": null,
            "basis": null,
            "observer_kind": null,
            "reason": "observer_not_statically_visible",
            "recovery": null
        });
        assert!(!validate(invalid_observer_setup).is_empty());
        Ok(())
    }

    const TRUST_CORPUS: &str = "metrics/rust-repair-trust/corpus.json";
    const TRUST_CORPUS_SCHEMA: &str = "schemas/ripr/rust-repair-trust-corpus.schema.json";
    const ASSURANCE_SCHEMA: &str = "schemas/ripr/repair-assurance.schema.json";
    const ASSURANCE_CORPUS: &str = "fixtures/assurance_vocabulary/assurance/corpus.json";
    const AGENT_PACKET_GOLDEN: &str =
        "fixtures/boundary_gap/expected/editor-agent-loop/agent-packet.json";
    const GATE_BASELINE_FALLBACK_GOLDEN: &str = concat!(
        "fixtures/gate_baseline_fallback_disclosure/expected/gate-baseline/",
        "mixed-canonical-and-legacy-entries/gate-decision.json"
    );
    /// Mirrors `BASELINE_MATCH_KIND_LEGACY_PATH_LINE_CLASS`, which is private
    /// to the gate renderer. Stated here as the value the published schema is
    /// expected to admit; the contract row is what binds it to real bytes.
    const LEGACY_MATCH_KIND: &str = "legacy_path_line_class";

    /// Negative control for the `baseline_match_kind` property added with
    /// #3912. The producer emits exactly one value, from a constant
    /// (`BASELINE_MATCH_KIND_LEGACY_PATH_LINE_CLASS`), and emits the key only
    /// on fallback-only baseline matches. So the schema states the closed set
    /// rather than `type: string`, and leaves the property optional. Both
    /// halves are pinned here: an unrecognised match kind is rejected, and the
    /// canonical-match decision beside it, which carries no such key, is not.
    #[test]
    fn gate_decision_schema_admits_only_the_disclosed_baseline_match_kind() -> Result<(), String> {
        let root = repo_root()?;
        let schema = read_json(root.join("schemas/ripr/gate-decision.schema.json"))?;
        let golden = read_json(root.join(GATE_BASELINE_FALLBACK_GOLDEN))?;

        // Assert the subject before claiming anything from it: this golden is
        // useful only because it holds both shapes at once.
        if golden["decisions"][0]["baseline_match_kind"] != Value::String(LEGACY_MATCH_KIND.into())
        {
            return Err(format!(
                "the golden's first decision should disclose `{LEGACY_MATCH_KIND}`, got {}",
                compact_json(&golden["decisions"][0]["baseline_match_kind"])
            ));
        }
        if golden["decisions"][1].get("baseline_match_kind").is_some() {
            return Err(
                "the golden's second decision should be a canonical match carrying no \
                 `baseline_match_kind`, so the optionality half of this control is real"
                    .to_string(),
            );
        }

        let mut drifted = golden;
        drifted["decisions"][0]["baseline_match_kind"] =
            Value::String("path_line_class".to_string());
        let mut violations = Vec::new();
        validate_value_against_schema(
            &drifted,
            &schema,
            &schema,
            "drifted gate decision".to_string(),
            &mut violations,
        );

        if !violations
            .iter()
            .any(|violation| violation.contains("value \"path_line_class\" is not in enum"))
        {
            return Err(format!(
                "an unrecognised baseline match kind was not rejected: {violations:#?}"
            ));
        }
        Ok(())
    }

    /// Every violation one whole document raises against one whole schema.
    fn document_violations(value: &Value, schema: &Value, location: &str) -> Vec<String> {
        let mut violations = Vec::new();
        validate_value_against_schema(value, schema, schema, location.to_string(), &mut violations);
        violations
    }

    fn violations_for(value: &Value, subschema: &Value, root_schema: &Value) -> Vec<String> {
        let mut violations = Vec::new();
        validate_value_against_schema(
            value,
            subschema,
            root_schema,
            "subject".to_string(),
            &mut violations,
        );
        violations
    }

    fn subschema<'a>(schema: &'a Value, pointer: &str) -> Result<&'a Value, String> {
        schema
            .pointer(pointer)
            .ok_or_else(|| format!("schema must define {pointer}"))
    }

    /// The corpus of record — the exact bytes `cargo xtask rust-repair-trust`
    /// reads — must satisfy its published schema. Validating a hand-written
    /// copy instead would let the schema confirm itself.
    #[test]
    fn live_rust_repair_trust_corpus_matches_its_schema() -> Result<(), String> {
        let root = repo_root()?;
        let schema = read_json(root.join(TRUST_CORPUS_SCHEMA))?;
        let corpus = read_json(root.join(TRUST_CORPUS))?;

        assert!(
            violations_for(&corpus, &schema, &schema).is_empty(),
            "{:#?}",
            violations_for(&corpus, &schema, &schema)
        );
        // Which member arrays carry live data decides what this contract
        // actually exercises. `cases` is empty today, so the attempt
        // subschema is registered but unexercised; that must stay visible
        // rather than be read as coverage.
        assert_eq!(corpus["cases"].as_array().map(Vec::len), Some(0));
        assert!(
            corpus["exclusions"]
                .as_array()
                .is_some_and(|entries| !entries.is_empty())
        );
        assert!(
            corpus["observations"]
                .as_array()
                .is_some_and(|entries| !entries.is_empty())
        );
        Ok(())
    }

    /// An entry that cannot be attributed to an exact revision is the corpus
    /// failure that matters: `analyzed_head_sha` is what makes a receipt-backed
    /// observation checkable at all.
    #[test]
    fn rust_repair_trust_corpus_rejects_a_non_sha_analyzed_head() -> Result<(), String> {
        let root = repo_root()?;
        let schema = read_json(root.join(TRUST_CORPUS_SCHEMA))?;
        let mut corpus = read_json(root.join(TRUST_CORPUS))?;
        corpus["exclusions"][0]["analyzed_head_sha"] = Value::String("main".to_string());

        let violations = violations_for(&corpus, &schema, &schema);
        assert!(
            violations
                .iter()
                .any(|violation| violation.contains("does not match pattern")),
            "expected a head-SHA pattern rejection, got {violations:#?}"
        );
        Ok(())
    }

    /// The generated agent packet carries real `CommandSpec` bytes from
    /// `crate::agent::command_specs`, so the published command-spec contract is
    /// checked against output the product actually emitted.
    #[test]
    fn producer_command_specs_match_the_published_contract() -> Result<(), String> {
        let root = repo_root()?;
        let schema = read_json(root.join(ASSURANCE_SCHEMA))?;
        let packet = read_json(root.join(AGENT_PACKET_GOLDEN))?;
        let specs = packet
            .pointer("/packets/0/evidence_record/canonical_item/command_specs")
            .ok_or("the golden packet must carry producer command specs")?;

        let verify = specs.get("verify").ok_or("missing verify spec")?;
        let receipt = specs.get("receipt").ok_or("missing receipt spec")?;
        assert!(
            violations_for(
                verify,
                subschema(&schema, "/$defs/verification_command_spec")?,
                &schema
            )
            .is_empty()
        );
        assert!(
            violations_for(receipt, subschema(&schema, "/$defs/command_spec")?, &schema).is_empty()
        );
        Ok(())
    }

    /// A command spec that names an absolute working directory escapes the
    /// declared root. The schema's `pattern` is the only place that constraint
    /// is expressed, so the contract must reject it.
    #[test]
    fn command_spec_contract_rejects_an_absolute_working_directory() -> Result<(), String> {
        let root = repo_root()?;
        let schema = read_json(root.join(ASSURANCE_SCHEMA))?;
        let packet = read_json(root.join(AGENT_PACKET_GOLDEN))?;
        let mut receipt = packet
            .pointer("/packets/0/evidence_record/canonical_item/command_specs/receipt")
            .ok_or("the golden packet must carry a receipt command spec")?
            .clone();
        receipt["working_directory"] = Value::String(r"drive-letter:\workspace".to_string());

        let violations = violations_for(
            &receipt,
            subschema(&schema, "/$defs/command_spec")?,
            &schema,
        );
        assert!(
            violations
                .iter()
                .any(|violation| violation.contains("does not match pattern")),
            "expected a working-directory rejection, got {violations:#?}"
        );
        Ok(())
    }

    /// The verify subschema exists to stop a receipt route from being executed
    /// through the verification authority boundary.
    #[test]
    fn verification_command_spec_contract_rejects_a_receipt_route() -> Result<(), String> {
        let root = repo_root()?;
        let schema = read_json(root.join(ASSURANCE_SCHEMA))?;
        let packet = read_json(root.join(AGENT_PACKET_GOLDEN))?;
        let mut verify = packet
            .pointer("/packets/0/evidence_record/canonical_item/command_specs/verify")
            .ok_or("the golden packet must carry a verify command spec")?
            .clone();
        verify["role"] = Value::String("receipt".to_string());

        let violations = violations_for(
            &verify,
            subschema(&schema, "/$defs/verification_command_spec")?,
            &schema,
        );
        assert!(
            violations
                .iter()
                .any(|violation| violation.contains("expected const \"verify\"")),
            "expected a verify-role rejection, got {violations:#?}"
        );
        Ok(())
    }

    /// Every design-corpus case must expose a subject the contract can reach,
    /// so a case cannot be silently skipped by the registered pointer.
    #[test]
    fn assurance_corpus_cases_all_expose_a_contract_subject() -> Result<(), String> {
        let root = repo_root()?;
        let corpus = read_json(root.join(ASSURANCE_CORPUS))?;
        let cases = corpus["cases"]
            .as_array()
            .ok_or("the assurance corpus must declare cases")?;
        assert!(!cases.is_empty());
        for case in cases {
            assert!(
                case.get("record").is_some() || case.get("record_patch").is_some(),
                "case {:?} exposes neither a record nor a record patch",
                case.get("id")
            );
        }
        Ok(())
    }

    /// Every case the corpus advertises as invalid must say why, and must not
    /// be counted as a passing positive subject.
    ///
    /// `wrong_root` and `fabricated_result` are schema-valid: their invalidity
    /// is semantic — root identity and producer-bound command-spec digest — and
    /// is enforced by `VerificationExecutionResultV1::validate_against`, which
    /// the contract walk never calls. Feeding them as positive subjects reported
    /// them as passing, so the corpus claimed negative coverage it did not
    /// deliver.
    ///
    /// This pins the honest boundary: an invalid case is excluded from positive
    /// subjects, and it must declare either a schema-expressible negative
    /// (`record_patch`, exercised by the test below) or an `expected_failure`
    /// token naming the narrower authority that rejects it. Silence is not an
    /// option, because silence is what let this pass.
    #[test]
    fn assurance_corpus_invalid_cases_declare_their_authority() -> Result<(), String> {
        let root = repo_root()?;
        let corpus = read_json(root.join(ASSURANCE_CORPUS))?;
        let cases = corpus["cases"]
            .as_array()
            .ok_or("the assurance corpus must declare cases")?;

        let invalid = cases
            .iter()
            .filter(|case| case.get("invalid").and_then(Value::as_bool) == Some(true))
            .collect::<Vec<_>>();
        assert!(
            !invalid.is_empty(),
            "the corpus must retain advertised negative cases"
        );

        for case in &invalid {
            let id = case
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("<unnamed>");
            let schema_expressible = case.get("record_patch").is_some();
            let declares_authority = case
                .get("expected_failure")
                .and_then(Value::as_str)
                .is_some_and(|token| !token.is_empty());
            assert!(
                schema_expressible || declares_authority,
                "invalid case `{id}` declares neither a record_patch the schema can reject \
                 nor an expected_failure naming the authority that rejects it"
            );
        }

        // Exercise the real selector, not the predicate. Asserting
        // `is_advertised_negative` here would restate the rule and pass even if
        // the selector stopped applying it.
        let contract = CONTRACTS
            .iter()
            .find(|contract| contract.fixture_path == ASSURANCE_CORPUS)
            .ok_or("the assurance corpus must be a registered contract")?;
        let mut violations = Vec::new();
        let subjects = contract.subjects(&corpus, &mut violations);
        assert!(
            violations.is_empty(),
            "subject selection reported violations: {violations:#?}"
        );
        assert!(
            !subjects.is_empty(),
            "the corpus must still yield positive subjects"
        );

        let invalid_records = invalid
            .iter()
            .filter_map(|case| case.get("record"))
            .collect::<Vec<_>>();
        for record in &invalid_records {
            assert!(
                !subjects.iter().any(|(_, value)| *value == *record),
                "an advertised negative reached positive subject selection"
            );
        }
        // A case without `/record` (patch-shaped) was already excluded by the
        // missing-pointer filter, so the expected count is the cases that both
        // carry a record and are not advertised negatives.
        let expected = cases
            .iter()
            .filter(|case| !is_advertised_negative(case) && case.get("record").is_some())
            .count();
        assert_eq!(
            subjects.len(),
            expected,
            "positive subject count must be exactly the valid record-carrying cases"
        );
        Ok(())
    }

    /// The `invalid` marker decides whether a case is excluded from positive
    /// subjects, so its type is load-bearing. A drift to `"invalid": "true"`
    /// must be rejected outright rather than silently reinterpreted, and
    /// `is_advertised_negative` must fail closed on any non-boolean it does see.
    #[test]
    fn assurance_corpus_marks_invalid_with_a_boolean() -> Result<(), String> {
        let root = repo_root()?;
        let corpus = read_json(root.join(ASSURANCE_CORPUS))?;
        let cases = corpus["cases"]
            .as_array()
            .ok_or("the assurance corpus must declare cases")?;

        for case in cases {
            if let Some(marker) = case.get("invalid") {
                let id = case
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("<unnamed>");
                assert!(
                    marker.is_boolean(),
                    "case `{id}` declares a non-boolean `invalid` marker {marker};                      the exclusion rule is only meaningful for a boolean"
                );
            }
        }

        // The predicate itself must not reopen the hole the corpus check closes.
        for drifted in [
            serde_json::json!({ "invalid": "true" }),
            serde_json::json!({ "invalid": 1 }),
            serde_json::json!({ "invalid": serde_json::Value::Null }),
        ] {
            assert!(
                is_advertised_negative(&drifted),
                "a non-boolean `invalid` marker must fail closed: {drifted}"
            );
        }
        assert!(!is_advertised_negative(&serde_json::json!({
            "invalid": false
        })));
        assert!(!is_advertised_negative(&serde_json::json!({})));
        Ok(())
    }

    /// The corpus declares its own negative: an absolute working directory in a
    /// command spec. Applying the declared patch must fail the envelope schema,
    /// or the design-only contract enforces nothing.
    #[test]
    fn assurance_corpus_rejects_an_absolute_command_working_directory() -> Result<(), String> {
        let root = repo_root()?;
        let schema = read_json(root.join(ASSURANCE_SCHEMA))?;
        let corpus = read_json(root.join(ASSURANCE_CORPUS))?;
        let cases = corpus["cases"]
            .as_array()
            .ok_or("the assurance corpus must declare cases")?;
        let patch = cases
            .iter()
            .find(|case| case.get("id").and_then(Value::as_str) == Some("malformed_command_spec"))
            .and_then(|case| case.get("record_patch"))
            .ok_or("the corpus must declare the malformed command spec case")?;
        let mut record = cases
            .iter()
            .find(|case| case.get("id").and_then(Value::as_str) == Some("unchanged_pass"))
            .and_then(|case| case.get("record"))
            .ok_or("the corpus must declare a valid baseline record")?
            .clone();
        assert!(violations_for(&record, &schema, &schema).is_empty());

        let patch = patch
            .as_object()
            .ok_or("the record patch must be an object")?;
        for (field, value) in patch {
            record[field] = value.clone();
        }

        let violations = violations_for(&record, &schema, &schema);
        assert!(
            violations
                .iter()
                .any(|violation| violation.contains("does not match pattern")),
            "expected the declared malformed spec to be rejected, got {violations:#?}"
        );
        Ok(())
    }

    /// `if`/`then` carries the closure of the assurance state vocabulary. A
    /// validator that skipped it would accept `verification_not_run` paired
    /// with the command spec and result that state forbids.
    #[test]
    fn assurance_schema_rejects_evidence_its_state_forbids() -> Result<(), String> {
        let root = repo_root()?;
        let schema = read_json(root.join(ASSURANCE_SCHEMA))?;
        let corpus = read_json(root.join(ASSURANCE_CORPUS))?;
        let cases = corpus["cases"]
            .as_array()
            .ok_or("the assurance corpus must declare cases")?;
        let mut record = cases
            .iter()
            .find(|case| case.get("id").and_then(Value::as_str) == Some("unchanged_pass"))
            .and_then(|case| case.get("record"))
            .ok_or("the corpus must declare a valid executed-pass record")?
            .clone();
        record["verification"]["state"] = Value::String("verification_not_run".to_string());

        let violations = violations_for(&record, &schema, &schema);
        assert!(
            !violations.is_empty(),
            "a not-run state carrying an execution result must be rejected"
        );
        Ok(())
    }

    /// A registered contract that resolves no subject is a gate that did not
    /// run, not a gate that passed.
    #[test]
    fn a_contract_pointer_that_resolves_nothing_is_a_violation() {
        let contract = VerificationContract {
            schema_path: ASSURANCE_SCHEMA,
            schema_pointer: None,
            fixture_path: ASSURANCE_CORPUS,
            subject: ContractSubject::Pointer("/cases/9999/record"),
            doc_path: "docs/verification/schema-producer-audit.md",
            doc_markers: &[],
        };
        let mut violations = Vec::new();
        let fixture = serde_json::json!({"cases": []});
        let subjects = contract.subjects(&fixture, &mut violations);

        assert!(subjects.is_empty());
        assert!(
            violations
                .iter()
                .any(|violation| violation.contains("does not contain the registered subject")),
            "{violations:#?}"
        );
    }

    #[test]
    fn invalid_type_reports_actionable_path() -> Result<(), String> {
        let root = repo_root()?;
        let schema = read_json(root.join("schemas/badges/shields-endpoint.schema.json"))?;
        let fixture = serde_json::json!({
            "schemaVersion": 1,
            "label": "ripr+",
            "message": 0,
            "color": "brightgreen"
        });
        let mut violations = Vec::new();

        validate_value_against_schema(
            &fixture,
            &schema,
            &schema,
            "badge fixture".to_string(),
            &mut violations,
        );

        assert!(
            violations
                .iter()
                .any(|violation| violation.contains("badge fixture.message")),
            "{violations:#?}"
        );
        Ok(())
    }

    /// #3920: a multi-version `oneOf` compatibility wrapper must expose an
    /// unambiguous current producer pin via `#/$defs/current` while keeping
    /// historical payloads valid under their legacy branch and refusing
    /// wrong/ambiguous outer version authorities.
    #[test]
    fn multi_version_one_of_wrapper_outer_version_authority_and_negatives() {
        let wrapper = serde_json::json!({
            "type": "object",
            "required": ["schema_version"],
            "properties": {
                "schema_version": { "enum": ["0.1", "0.2"] }
            },
            "oneOf": [
                { "$ref": "#/$defs/legacy" },
                { "$ref": "#/$defs/current" }
            ],
            "$defs": {
                "legacy": {
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["schema_version", "line"],
                    "properties": {
                        "schema_version": { "const": "0.1" },
                        "line": { "type": "integer" },
                        "source": { "type": "string" }
                    }
                },
                "current": {
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["schema_version", "line"],
                    "properties": {
                        "schema_version": { "const": "0.2" },
                        "line": { "type": "integer" }
                    }
                }
            }
        });

        assert_eq!(pinned_version(&wrapper).as_deref(), Some("0.2"));
        assert!(
            version_type_mismatch(
                "schemas/ripr/review-comments.schema.json",
                &wrapper,
                "const REVIEW_COMMENTS_SCHEMA_VERSION: &str = \""
            )
            .is_none()
        );
        assert!(
            version_type_mismatch(
                "schemas/ripr/review-comments.schema.json",
                &wrapper,
                "const REVIEW_COMMENTS_SCHEMA_VERSION: u32 = "
            )
            .is_some()
        );

        let doc = "| `schemas/ripr/review-comments.schema.json` | `0.2` | review report |\n";
        let current_src = "const REVIEW_COMMENTS_SCHEMA_VERSION: &str = \"0.2\";\n";
        let stale_src = "const REVIEW_COMMENTS_SCHEMA_VERSION: &str = \"0.1\";\n";
        assert!(
            version_mismatch(
                "schemas/ripr/review-comments.schema.json",
                pinned_version(&wrapper).as_deref(),
                "crates/ripr/src/output/review_comments/mod.rs",
                current_src,
                "const REVIEW_COMMENTS_SCHEMA_VERSION: &str = \"",
                1,
                doc,
            )
            .is_none()
        );
        assert!(
            version_mismatch(
                "schemas/ripr/review-comments.schema.json",
                pinned_version(&wrapper).as_deref(),
                "crates/ripr/src/output/review_comments/mod.rs",
                stale_src,
                "const REVIEW_COMMENTS_SCHEMA_VERSION: &str = \"",
                1,
                doc,
            )
            .is_some()
        );

        // Compatibility check treats 0.1 -> oneOf(legacy=0.1, current=0.2) as a version bump.
        let legacy_only = serde_json::json!({
            "type": "object",
            "required": ["schema_version", "line"],
            "properties": {
                "schema_version": { "const": "0.1" },
                "line": { "type": "integer" },
                "source": { "type": "string" }
            }
        });
        assert!(matches!(
            crate::schema_compat::assess(&legacy_only, &wrapper),
            crate::schema_compat::Compat::Compatible { bumped: true, .. }
        ));

        // Payload validation: historical member accepted at 0.1, rejected at 0.2;
        // invalid placement rejected in both; missing/unknown version rejected.
        for (label, payload, expect_valid) in [
            (
                "legacy_with_historical_member",
                serde_json::json!({"schema_version": "0.1", "line": 10, "source": "historical"}),
                true,
            ),
            (
                "current_canonical",
                serde_json::json!({"schema_version": "0.2", "line": 10}),
                true,
            ),
            (
                "current_rejects_historical_member",
                serde_json::json!({"schema_version": "0.2", "line": 10, "source": "historical"}),
                false,
            ),
            (
                "legacy_rejects_invalid_placement",
                serde_json::json!({"schema_version": "0.1", "line": "not-a-line"}),
                false,
            ),
            (
                "current_rejects_invalid_placement",
                serde_json::json!({"schema_version": "0.2", "line": "not-a-line"}),
                false,
            ),
            (
                "rejects_unknown_version",
                serde_json::json!({"schema_version": "0.3", "line": 10}),
                false,
            ),
            (
                "rejects_missing_version",
                serde_json::json!({"line": 10}),
                false,
            ),
        ] {
            let mut violations = Vec::new();
            validate_value_against_schema(
                &payload,
                &wrapper,
                &wrapper,
                label.to_string(),
                &mut violations,
            );
            assert_eq!(
                violations.is_empty(),
                expect_valid,
                "{label}: violations={violations:#?}"
            );
        }

        // Negative controls for wrong/ambiguous outer version authorities.
        let mut no_one_of = wrapper.clone();
        if let Some(obj) = no_one_of.as_object_mut() {
            obj.remove("oneOf");
        }
        assert!(
            crate::schema_compat::resolve_outer_version_const(&no_one_of, "schema_version")
                .err()
                .is_some()
        );

        let no_current = serde_json::json!({
            "properties": { "schema_version": { "enum": ["0.1", "0.2"] } },
            "oneOf": [{ "$ref": "#/$defs/v1" }, { "$ref": "#/$defs/v2" }],
            "$defs": {
                "v1": { "properties": { "schema_version": { "const": "0.1" } } },
                "v2": { "properties": { "schema_version": { "const": "0.2" } } }
            }
        });
        assert!(
            crate::schema_compat::resolve_outer_version_const(&no_current, "schema_version")
                .err()
                .is_some()
        );

        let duplicate_const = serde_json::json!({
            "properties": { "schema_version": { "enum": ["0.1", "0.2"] } },
            "oneOf": [{ "$ref": "#/$defs/legacy" }, { "$ref": "#/$defs/current" }],
            "$defs": {
                "legacy": { "properties": { "schema_version": { "const": "0.2" } } },
                "current": { "properties": { "schema_version": { "const": "0.2" } } }
            }
        });
        assert!(
            crate::schema_compat::resolve_outer_version_const(&duplicate_const, "schema_version")
                .err()
                .is_some()
        );

        let mismatched_enum = serde_json::json!({
            "properties": { "schema_version": { "enum": ["0.1", "0.3"] } },
            "oneOf": [{ "$ref": "#/$defs/legacy" }, { "$ref": "#/$defs/current" }],
            "$defs": {
                "legacy": { "properties": { "schema_version": { "const": "0.1" } } },
                "current": { "properties": { "schema_version": { "const": "0.2" } } }
            }
        });
        assert!(
            crate::schema_compat::resolve_outer_version_const(&mismatched_enum, "schema_version")
                .err()
                .is_some()
        );
    }
}
