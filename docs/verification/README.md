# Verification Contracts

This directory defines the portable verification contract for Rust repositories
that adopt RIPR-backed badges and PR evidence.

The contract keeps public repo state and pull-request evidence separate:

```text
Badges summarize repo state.
PR evidence routes work.
Neither impersonates the other.
```

Badges are the public front panel. They are repo-scoped, generated, and small
enough to be true. PR evidence is the instrument cluster. It is diff-scoped,
artifact-backed, and detailed enough to route review, agent work, and expensive
verification.

## Contract Map

| Contract | Owns |
| --- | --- |
| [Badge contract](badge-contract.md) | Public Shields endpoint JSON, repo-scope boundary, and badge claim limits. |
| [PR evidence contract](pr-evidence-contract.md) | Diff-scoped evidence summary, review guidance fields, and routing signal. |
| [Artifact layout](artifact-layout.md) | Standard paths for committed badge endpoints and generated CI artifacts. |
| [Annotation policy](annotation-policy.md) | Non-blocking annotation rules and the inline-comment opt-in boundary. |
| [Muse plugin evaluation input](muse-plugin-eval.md) | Canonical Muse record, optional structured observations, and DX ingestion limits. |

Machine-readable schemas live under `schemas/`:

| Schema | Validates |
| --- | --- |
| [`schemas/ripr/muse-plugin-eval.schema.json`](../../schemas/ripr/muse-plugin-eval.schema.json) | Canonical Muse evaluation record; synthetic consumer fixture, not measured plugin proof. |
| [`schemas/badges/shields-endpoint.schema.json`](../../schemas/badges/shields-endpoint.schema.json) | Public committed badge endpoint JSON. |
| [`schemas/config/ripr-toml.schema.json`](../../schemas/config/ripr-toml.schema.json) | Repository `ripr.toml` input, for editor validation and completion (not a ripr output). |
| [`schemas/ripr/pr-evidence-ledger.schema.json`](../../schemas/ripr/pr-evidence-ledger.schema.json) | `ripr pr-ledger record` record (`--out` and each `--out-jsonl` line): PR identity, input paths, gap movement and its count source, gate summary, waivers, suppressions, repair receipts, the coverage/grip frontier, the top repair route and history. |
| [`schemas/ripr/pr-evidence.schema.json`](../../schemas/ripr/pr-evidence.schema.json) | Canonical PR evidence summary packet. |
| [`schemas/ripr/review-comments.schema.json`](../../schemas/ripr/review-comments.schema.json) | `ripr review-comments` guidance output. |
| [`schemas/ripr/agent-verify.schema.json`](../../schemas/ripr/agent-verify.schema.json) | `ripr agent verify --json` and the `agent-verify.json` the after phase of `ripr agent repair` writes: snapshot digests, pair currentness, movement counts, changed and unchanged seams with stage deltas, new and resolved seams, owner opt-outs and the `--gap-id` binding. |
| [`schemas/ripr/agent-receipt.schema.json`](../../schemas/ripr/agent-receipt.schema.json) | `ripr agent receipt --json` and the receipt the after phase of `ripr agent repair` writes: the producer outcome state, the selected seam and its static movement, before/after provenance, the static-only verification axis, and the optional repair-attempt and bound-gap members. |
| [`schemas/ripr/agent-status.schema.json`](../../schemas/ripr/agent-status.schema.json) | `ripr agent status --json` inventory: the seven agent-loop artifacts, recorded repair attempts with their receipt readings, and the next command status selects. |
| [`schemas/ripr/help.schema.json`](../../schemas/ripr/help.schema.json) | `ripr help --json` command and workflow discovery: catalog commands with effects, flags and typed exit contracts, workflows with their steps, and the catalog digest. |
| [`schemas/ripr/readiness-rehearsal-plan.schema.json`](../../schemas/ripr/readiness-rehearsal-plan.schema.json) | `cargo xtask readiness-rehearsal --sha <rev> --plan --json` plan-only rehearsal receipt (schema 1.1): the planned source tree and host, the read and tool inventory, empty write and cache inventories and components that are all `not_run`. Shape only: it establishes no execution and no readiness. |
| [`schemas/ripr/rerun.schema.json`](../../schemas/ripr/rerun.schema.json) | `ripr rerun --json` targeted rerun report: the seams a changed test or gap ledger selects, the file-fact cache work, and the optional `--before` movement, `--check-parity` comparison and ledger route. |
| [`schemas/ripr/repo-exposure-summary.schema.json`](../../schemas/ripr/repo-exposure-summary.schema.json) | `ripr check --format repo-exposure-summary-json` bounded repository summary: aggregate seam and canonical gap counts, reason breakdowns, and at most 25 top files; also its refusal form. |
| [`schemas/ripr/badge.schema.json`](../../schemas/ripr/badge.schema.json) | Native badge document of `ripr check --format badge-json`, `badge-plus-json`, `repo-badge-json` and `repo-badge-plus-json`: kind, scope, basis, headline, counts, policy, the typed diff outcome and the repo public projection. |
| [`schemas/ripr/cache-export.schema.json`](../../schemas/ripr/cache-export.schema.json) | `ripr cache export` success report: the export directory and the entry, file and byte counts it copied. |
| [`schemas/ripr/cache-status.schema.json`](../../schemas/ripr/cache-status.schema.json) | `ripr cache status --json` report: cache location, readability, and owned versus foreign file counts. |
| [`schemas/ripr/capabilities.schema.json`](../../schemas/ripr/capabilities.schema.json) | `ripr capabilities --json` language capability registry: build availability per language and the support cells per language, framework and mode. |
| [`schemas/ripr/cli-refusal.schema.json`](../../schemas/ripr/cli-refusal.schema.json) | Minimal `cli_refusal` document for argv usage errors and selector misses under an explicit JSON request (#11584). |
| [`schemas/ripr/diff.schema.json`](../../schemas/ripr/diff.schema.json) | `ripr diff --json` `ripr_diff` report: changed files, changed seams, completion state, and the full-repository-context limitation. |
| [`schemas/ripr/diff-refusal.schema.json`](../../schemas/ripr/diff-refusal.schema.json) | The refusal envelope `ripr diff --json` writes with exit code 2 when it cannot produce a report. |
| [`schemas/ripr/rerun-refusal.schema.json`](../../schemas/ripr/rerun-refusal.schema.json) | The refusal envelope `ripr rerun --json` writes with exit code 2 when it cannot produce a targeted rerun report. |
| [`schemas/ripr/agent-brief-refusal.schema.json`](../../schemas/ripr/agent-brief-refusal.schema.json) | The refusal envelope `ripr agent brief --json` writes with exit code 2 when it cannot produce a brief. |
| [`schemas/ripr/context.schema.json`](../../schemas/ripr/context.schema.json) | `ripr context --json` one-finding packet: the verdict, probe, RIPR stage states, related tests, observed values and the producer-owned witness. |
| [`schemas/ripr/agent-packet.schema.json`](../../schemas/ripr/agent-packet.schema.json) | `ripr agent packet --seam-id <id> --json` one-seam packet: the task, the recommended test and its edit surface, the evidence record and canonical item, and the next commands for a write task. |
| [`schemas/ripr/agent-seam-packets.schema.json`](../../schemas/ripr/agent-seam-packets.schema.json) | `ripr check --format agent-seam-packets-json` repository-wide packets over the same packet definitions, the analysis-outcome projection, and the format's refusal shape. |
| [`schemas/ripr/agent-gap-packet.schema.json`](../../schemas/ripr/agent-gap-packet.schema.json) | `ripr agent packet --gap-ledger <path> --gap-id <id> --json` GapRecord-backed packets: one live-current advisory packet, or a blocked, review-only candidate with its refresh route. |
| [`schemas/ripr/agent-packet.schema.json#/$defs/repair_start`](../../schemas/ripr/agent-packet.schema.json) | `ripr repair --json` and `ripr agent repair --seam-id <id> --phase before --json` start stdout (the gap-bound `--gap-id` start is `agent-gap-packet.schema.json#/$defs/gap_repair_start`) (packet envelope, prepared `next`, `repair_attempt`) and, as `#/$defs/repair_saved_packet`, the saved `agent-packet.json`. Bound to real bytes by `repair_start_json_schema` (#17038). |
| [`schemas/ripr/agent-gap-packet.schema.json#/$defs/gap_repair_start`](../../schemas/ripr/agent-gap-packet.schema.json) | `ripr agent repair --gap-id <id> --phase before --json` start stdout (GapRecord packet envelope with `seam_id`, `repair_attempt` naming `gap-repair-packet.json`). Bound to real bytes by `repair_start_gap_json_schema` (#17044). |
| [`schemas/ripr/agent-packet-refusal.schema.json`](../../schemas/ripr/agent-packet-refusal.schema.json) | The refusal envelope `ripr agent packet --json` writes when it cannot produce a seam packet: exit code 3 for an unknown seam, exit code 2 otherwise. |
| [`schemas/ripr/context-refusal.schema.json`](../../schemas/ripr/context-refusal.schema.json) | The operational refusal from `ripr context` in pretty or compact JSON, with exit code 2. |
| [`schemas/ripr/gate-decision.schema.json`](../../schemas/ripr/gate-decision.schema.json) | `ripr gate evaluate` decision output and its structured repair route. |
| [`schemas/ripr/check.schema.json`](../../schemas/ripr/check.schema.json) | `ripr check --json` primary findings and typed analysis-outcome output. |
| [`schemas/ripr/check-timeout-refusal.schema.json`](../../schemas/ripr/check-timeout-refusal.schema.json) | `ripr check --json` `analysis_timeout` refusal with input context (refusal generation 0.3, RIPR-SPEC-0241 amendment #10796). |
| [`schemas/ripr/agent-brief.schema.json`](../../schemas/ripr/agent-brief.schema.json) | Agent brief full and opt-in lossless range profiles. |
| [`schemas/ripr/doctor.schema.json`](../../schemas/ripr/doctor.schema.json) | `ripr doctor --json` environment report: detected languages, unanalyzed source, preview-language gaps, config defaults, cache, test surfaces, and the Perl preview. |
| [`schemas/ripr/repo-seams.schema.json`](../../schemas/ripr/repo-seams.schema.json) | `ripr check --format repo-seams-json` repository seam inventory: the producer identity envelope and the Rust production seams it recorded, each with its kind, location, owner, required discriminator and expected sink; also its refusal form. |
| [`schemas/ripr/repo-exposure.schema.json`](../../schemas/ripr/repo-exposure.schema.json) | `ripr check --format repo-exposure-json` and `ripr pilot` `repo-exposure.json`: the classified seam inventory with grip classes, stage evidence, related tests and the Lane 1 evidence record per seam, run status and limitations, and the refusal form. |
| [`schemas/ripr/gap-decision-ledger.schema.json`](../../schemas/ripr/gap-decision-ledger.schema.json) | `ripr reports gap-ledger` and the ledger `ripr first-pr` writes: GapRecord rows with evidence, repair route, verification commands and projection eligibility, the run summary and warnings, and the `blocked` form for an unreadable or refusing source. |
| [`schemas/ripr/repair-assurance.schema.json`](../../schemas/ripr/repair-assurance.schema.json) | Design-only `RepairAssuranceV1` envelope and the producer-owned command-spec and execution-result shapes. |
| [`schemas/ripr/rust-repair-trust-corpus.schema.json`](../../schemas/ripr/rust-repair-trust-corpus.schema.json) | Authorized Rust repair attempt corpus of record. |
| [`schemas/ripr/ripr-intervention-study.schema.json`](../../schemas/ripr/ripr-intervention-study.schema.json) | Preregistration-only matched RIPR intervention-study protocol. |
| [`schemas/ripr/repair-attempt.schema.json`](../../schemas/ripr/repair-attempt.schema.json) | Durable `ripr agent repair` attempt manifest and its terminal edit-cage verdict. |
| [`schemas/ripr/ripr-agent-capability.schema.json`](../../schemas/ripr/ripr-agent-capability.schema.json) | experimental/private riprAgent capability; live VS Code–bounded producer only. |
| [`schemas/ripr/ripr-agent-request.schema.json`](../../schemas/ripr/ripr-agent-request.schema.json) | experimental/private riprAgent request envelope; fixture vocabulary only. |
| [`schemas/ripr/ripr-agent-success.schema.json`](../../schemas/ripr/ripr-agent-success.schema.json) | experimental/private riprAgent success envelope; not emitted by the live handler. |
| [`schemas/ripr/ripr-agent-error.schema.json`](../../schemas/ripr/ripr-agent-error.schema.json) | experimental/private riprAgent error envelope; not emitted by the live handler. |
| [`schemas/ripr/executed-control.schema.json`](../../schemas/ripr/executed-control.schema.json) | Executed-control obligation, result, and packet vocabulary. |

The schema set and valid fixture packets are checked by:

```text
cargo xtask check-verification-contracts
cargo xtask check-verification-contracts --check
```

[Schema producer audit](schema-producer-audit.md) records, for every published
schema, which producer emits the bytes it describes, which canonical subject and
negative mutation prove that, and which schemas carry an explicit exemption.

Both tables cover every `schemas/**/*.schema.json` file in the repository, and
`cargo xtask check-verification-contracts --check` enforces that from the
directory listing rather than from a list kept in the checker. A schema added
without a row here and in the audit fails the gate.

## Adoption Boundary

An adopted repository should expose the same command and path shape:

```text
cargo xtask badges
cargo xtask badges --check
cargo xtask ripr-pr
cargo xtask ripr-pr --check
cargo xtask ripr-review-comments
cargo xtask ripr-review-comments --check
cargo xtask ripr-pr-summary
cargo xtask ripr-pr-summary --check
cargo xtask ripr-annotations
cargo xtask ripr-annotations --check
cargo xtask impacted-evidence
cargo xtask impacted-evidence --check
```

The command set can be implemented in local `xtask` code, copied from a
template, or wrapped around public `ripr` commands. The contract is the stable
part: command names, output paths, schema shapes, and advisory defaults should
not drift across repos.

## Non-Goals

This contract does not:

- make RIPR findings blocking by default;
- publish inline PR comments by default;
- turn a badge into coverage, mutation proof, correctness proof, or release
  proof;
- require full mutation testing on every pull request;
- define a fleet dashboard;
- require a public helper crate.

## Relationship To Existing Docs

[`docs/VERIFICATION.md`](../VERIFICATION.md) is the short repo-local guide for
readers. These files are the portable implementation contract. Existing RIPR
workflow docs still own their detailed surfaces:

- [`docs/FIRST_PR_WORKFLOW.md`](../FIRST_PR_WORKFLOW.md) for the first outside
  user path from start-here to one repair receipt and the surface ownership
  table;
- [`docs/BADGE_POLICY.md`](../BADGE_POLICY.md) for RIPR badge counting policy;
- [`docs/PR_REVIEW_GUIDANCE.md`](../PR_REVIEW_GUIDANCE.md) for
  `ripr review-comments`;
- [`docs/PR_EVIDENCE_LEDGER_WORKFLOW.md`](../PR_EVIDENCE_LEDGER_WORKFLOW.md)
  for PR movement ledgers;
- [`docs/CI.md`](../CI.md) for generated GitHub workflow projection.

## Internal Kani observations

The [Kani observation journal](kani-observation.md) documents the internal
`cargo xtask kani` JSON/Markdown producer, run identity, failure publication,
retention bounds, qualification commands and remaining custody limitations.
Its [schema](kani-observation-v1.schema.json) and
[synthetic example](kani-observation-v1.example.json) describe internal
observations, not a portable product assurance contract or native proof receipt.
The owning process tests compare actual output fields and JSON/Markdown identity;
schema conformance alone cannot grant registered assurance.
