# RIPR-SPEC-0060: Source-of-truth Stack

Status: accepted

Owner: repo-infra / source-of-truth

Created: 2026-05-21

Linked proposal:

- [RIPR-PROP-0015: Source-of-truth Control Plane](../proposals/RIPR-PROP-0015-source-of-truth-control-plane.md)

Linked ADRs:

- None.

Linked plan:

- [Source-of-truth control plane implementation plan](../../plans/source-of-truth/implementation-plan.md)

Support-tier impact:

- The existing `Source-of-truth artifact graph` support-tier row maps the
  accepted source-of-truth claim to proof commands. This closeout does not
  promote a stronger tier.

Policy impact:

- `policy/doc-artifacts.toml` registers this spec, its proposal, the
  implementation plan, and the closeout. This closeout does not change CI lane,
  lint, file, package, no-panic, release, or branch-protection policy.

Amendment (2026-10, #1706 PR D): the active-goal provisions of this spec are
retired. The `.ripr/goals/` scheduler and `cargo xtask check-goals` were
deleted in #1701 PR 3, so the active-goal manifest rows, the active-goal
shape/parsing validation requirements, and the `check-goals` evidence line
below are a historical record of the accepted 2026 contract, not current
behavior. Live work selection now comes from GitHub issues, PRs, checks, and
the local worktree, and the selected-work/portfolio-basis contract lives in
RIPR-SPEC-0244. The document-artifact and support-tier provisions remain live.

Required evidence:

- `cargo xtask check-doc-artifacts`
- `cargo xtask check-goals` (retired with the `.ripr/goals/` scheduler in
  #1701; retained here as the historical evidence list only)
- `cargo xtask check-support-tiers`
- `cargo xtask repo-contract-report`
- `cargo xtask check-doc-index`
- `cargo xtask markdown-links`
- `cargo xtask check-static-language`
- `cargo xtask check-pr`
- `git diff --check`

Claim boundary:

- This accepted spec defines the repo-local behavior contract for the
  source-of-truth stack. The landed validators and reports prove the registered
  artifact graph, active-goal shape, and support-tier proof-command references
  in their documented scope. They do not infer support-tier or policy impact,
  promote advisory CI to blocking, prove analyzer correctness, or replace
  future tokmd productization work.

Rollback:

- Revert this spec and index links for the documentation slice.
- Revert the local `check-fast` support-tier routing slice to restore its prior
  applicability; the standalone validator remains available.

## Problem

The repo has durable artifacts for why, what, decisions, PR sequencing, current
execution, support claims, policy exceptions, and closeouts. Those artifacts are
useful only when their links are explicit enough for humans, agents, and CI to
verify mechanically.

Without a behavior contract for the stack:

- accepted specs can drift away from their proposals;
- active work items can point at missing plans or missing proof commands;
- support-tier claims can outgrow their proof;
- policy exceptions can lack owner, reason, or review posture;
- closeouts can omit remaining work or claim boundaries;
- agents can invent commands, fields, policies, or merge rules;
- CI can run expensive lanes without a visible proof obligation.

The source-of-truth stack must make the repo answer:

```text
Why does this work exist?
What exact behavior must be true?
What architecture decision governs it?
What PR-sized step comes next?
What proof command validates it?
What product claim may we make after it lands?
What policy ledger changed?
What did the last agent do?
What should the next agent do?
```

## Behavior

The repo maintains a linked source-of-truth stack with distinct artifact roles:

| Layer | Artifact | Behavior |
| --- | --- | --- |
| Direction | Roadmap | Names product direction and milestones. |
| Why | Proposal | Explains problem, users, alternatives, risks, success criteria, and exit criteria. |
| What | Spec | Defines behavior contract, evidence requirements, acceptance examples, and non-goals. |
| Decision | ADR | Records durable architecture or product decisions when needed. |
| Sequence | Implementation plan | Breaks work into PR-sized items with proof commands, rollback, dependencies, and claim boundary. |
| Now | Active goal manifest | Names the currently executing goal and work items in machine-readable form. |
| Claim | Support tiers | Maps user-facing claims to proof commands and maturity tiers. |
| Policy | Ledgers | Records governed exceptions, owners, reasons, review posture, and policy obligations. |
| Proof | CI and commands | Runs the named commands and reports pass, fail, skipped, or advisory state. |
| History | Closeout | Records what landed, what proof ran, what changed, what remains, and the next recommended goal. |

Each artifact may link to adjacent layers, but it must not absorb their truth:

- proposals do not define output schemas or PR order;
- specs do not own support-tier claims, CI lane policy, or campaign queues;
- ADRs do not replace specs or plans;
- plans do not redefine behavior contracts;
- active goal manifests do not invent repo policy;
- support tiers do not redefine specs;
- policy ledgers do not carry product rationale;
- closeouts do not create new behavior contracts.

## Required Evidence

Validators and reports added under this spec should provide cheap mechanical
evidence for the graph:

- document artifact ledger parses;
- artifact IDs are unique;
- artifact files exist;
- artifact IDs appear in their files;
- artifact kind matches its path;
- artifact status is valid for its kind;
- linked proposal, spec, ADR, plan, support-tier, policy, and closeout IDs
  resolve where declared;
- superseded artifacts point to valid replacements;
- accepted specs link to a proposal or record a standalone reason;
- active plans link to at least one proposal or spec;
- active goal manifests parse;
- goal and work-item statuses are valid;
- ready, active, and done work items have proof commands or receipt references;
- blocked work items name blockers;
- active goal work items reference real proposals, specs, and plans;
- unsupported active-goal policy fields are rejected unless the schema defines
  them;
- stable and stabilizing support-tier claims name proof commands;
- README or release stable claims are represented in support tiers once claim
  scanning is mature;
- policy exceptions include owner, reason, scope, and review posture.

Validators should report actionable file paths and fields. Advisory rollout
should precede blocking CI promotion.

### Local Rust gate selection roots

Public `check-fast`, `ci-fast`, `precommit`, `shape`, `fix-pr`, `check-pr` and
`ci-full` calls require the RIPR workspace root. They resolve the caller's
Cargo workspace, verify its `ripr` and `xtask` members and compare canonical
directories. A missing or misplaced member fails the check. From a member
or documentation directory they report both paths. Refusal precedes
formatting, allowlist edits, gate reports and creation of the `check-pr`
temporary directory. The caller's working directory stays intact.

The existing local fast gate is discoverable through `cargo xtask help --all`,
`cargo xtask help check-fast`, and the command catalog. Detailed help names its
committed-diff selection, live-worktree execution, local reports, compilation
cost, and boundary against broader validation. It remains local-only and is
not marked CI-enforced.

`check-fast` records the local `origin/main` commit, `HEAD` commit, effective
merge-base and selected path count before executing gates and in its report.
The path inventory is computed from those captured commits. Strict receipt
validation rejects identity or path changes during the run, and rejects a
gate report with a missing, duplicate or different selector identity even when
the before/after snapshots agree. Reconcile the selected basis and retry after
such a refusal; unrelated main movement does not require rebasing a candidate.

Local remote-ref freshness is not checked. If the recorded basis is unexpected,
fetch `origin main` and retry. Offline, detached, behind/diverged, net-empty,
staged, unstaged and untracked authoring remain supported. This binds the
committed selector, not the source bytes consumed by gates: gates inspect the
live worktree and this receipt does not qualify an immutable candidate.

`cargo xtask check-fast` selects its Rust gates (workspace Clippy and
test-source policy) from the same committed `origin/main...HEAD` selector. A
changed path selects them when it is `Cargo.lock`, `Cargo.toml`, any
`*/Cargo.toml`, or a `.rs` file under the anchored package roots `crates/ripr/`,
`xtask/` or `tools/repo-policy/`. This includes integration tests, examples and
build scripts under those roots. Roots are anchored prefixes: fixture
lookalikes such as `fixtures/**/crates/ripr/*.rs` and near-prefixes such as
`xtask-extra/` keep their existing categories and do not select Rust gates.
Strict receipt validation requires the complete Rust receipts when these paths
are selected.

Controls in `xtask/src/main.rs` and `xtask/src/check_fast_strict.rs`:

- `workspace_rust_targets_select_existing_rust_gates`;
- `non_workspace_rust_and_near_prefixes_keep_existing_categories`;
- `committed_workspace_test_changes_select_rust_gates`;
- `workspace_rust_targets_require_complete_rust_receipts`.

Selector identity controls additionally cover
`selector_ref_drift_with_unchanged_paths_is_refused`,
`stable_selector_refuses_missing_duplicate_or_other_report_identity` and
`native_selection_preserves_divergence_detached_dirty_and_empty_workflows`
in `xtask/src/check_fast_strict.rs` and `xtask/src/check_fast_selector.rs`.

### Early local support-tier validation

`cargo xtask check-fast` runs the existing `check-support-tiers` leaf once when
its established committed `origin/main...HEAD` selector includes any of:

- Markdown below `docs/specs/`;
- `docs/status/SUPPORT_TIERS.md` or root `README.md`;
- `metrics/rust-repair-trust/corpus.json`;
- source below `xtask/src/` (validator and proof-command catalog owners);
- paths below `.github/workflows/` or `scripts/` (referenced proof paths).

It runs after the existing cheap floor and before compilation-bearing Rust
checks and workspace Clippy. The leaf predicates, diagnostic reason codes,
`support-tiers.md` report and native failure status remain unchanged. The
aggregate retains its existing failure and selector reports. On success its
`Ran` section names `check-support-tiers`; strict receipt validation requires
that entry for applicable paths. For unrelated or zero-path selectors, the
aggregate records `check-support-tiers (not applicable)` in `Skipped` and does
not run the leaf.

The declaration `- None. No product support claim changes.` does not meet the
existing no-impact grammar and must fail without a support-tier reference.
Canonical `- None.` followed by a separate explanation passes. This local
routing does not widen the selector to uncommitted or untracked changes; use
`cargo xtask check-support-tiers` explicitly while authoring those changes.
Other applicable spec/document gates remain necessary. The precommit gate
table, required hosted policy, advisory source-of-truth workflow and support
claims are unchanged.

### Release-note CLI inputs to the scoped docs gate

The revision-bound docs gate compares committed release-note command paths and
flags using the public guide contract's parser. Changed lines containing a ripr command prefix
and their shell continuations also require the candidate CLI contract, including
bare commands and bracketed examples outside the flag parser. Surrounding prose
can change without widening this check. A changed-list invocation lacks the two
committed inputs and widens for release notes. The protected docs gate runs the
full precommit table and its Markdown tests.

### Gemini context pointer parity

The root `GEMINI.md` is a regular file containing only the relative import
`@./AGENTS.md`, terminated by LF or CRLF. `check-agent-skills` requires that
pointer, refuses a workspace `.gemini/settings.json` or `.gemini/skills` path,
and retains the existing validation of the shared `.agents/skills` inventory.
The policy preflight receipt binds the exact pointer bytes and the presence of
the competing paths. An empty competing skill directory changes that identity,
as does switching the otherwise valid pointer between LF and CRLF.

This is a checkout-level structural check. Gemini CLI activation and behavior
require their own runtime evidence under [#14255](https://github.com/EffortlessMetrics/ripr-swarm/issues/14255).

### Required agent-root policy inventories

Both complete provider roots retain a marked required-precommit command inventory.
`check-agent-skills` reads the existing literal `PRECOMMIT_GATE_COMMANDS` owner in
`xtask/src/main.rs` and requires each inventory to name exactly those commands,
once each, inside its declared Bash block. A missing, empty, duplicate, computed
or unsupported owner shape refuses; it cannot select zero obligations. Commands
mentioned outside the block, including comments, do not satisfy membership.
The existing xtask tests continue to bind that source owner to the report and
actual precommit execution path. This check does not add or remove executed gates.

The roots also retain identical marked copies of the bounded product-evidence
contract, including static evidence vocabulary and evidence-promotion invariants.
The check compares only that shared block, normalizing line endings. Other prose
and provider routes stay independently authored. Missing, empty, repeated or
reversed blocks refuse. Byte agreement does not establish semantic correctness,
loaded-rule equivalence or runtime obedience; those remain separate #3785/#3926
acceptance. The policy preflight input identity already covers both roots and
`xtask/src`, so changing the gate owner invalidates an earlier preflight receipt.

### Shared directives and provider boundaries

The [instruction disposition inventory](../AGENT_WORKFLOWS.md#instruction-authority-and-provider-dispositions)
classifies the applicable root, skill, review-context and provider-configuration
clauses. Shared candidate custody, changed-surface proof, source/final review,
request-attempt recovery, package architecture and native queue duties remain
common in the two complete provider routes. Provider bootstrap and review
presentation differences retain their explicit scope; they do not add ownership
reservations or alternate landing authority. Historical helpers and product
plugin instructions are distinguished from the active repository route.

This source reconciliation adds no mechanical full-prose equivalence check,
executed gate or runtime qualification. The existing required-gate and shared
evidence-block checks retain their bounded contracts. Actual loaded files and
provider behavior, the separate runner-role acceptance, and the current release
operating-control ruling still require their own evidence and disposition.

## Non-Goals

- No runtime analyzer behavior.
- No mutation execution.
- No coverage dashboard.
- No proof system beyond named repo proof commands.
- No package split.
- No public output schema change in this spec slice.
- No branch-protection promotion before advisory burn-in.
- No support-tier claim promotion without a support-tier row.
- No policy exception without a policy-ledger row.
- No duplicate support-tier truth inside specs.
- No duplicate CI lane truth inside specs.
- No invented active-goal fields or merge rules.
- No reliance on chat history as the source of truth.

## Acceptance Examples

Given an accepted spec with `Linked proposal: RIPR-PROP-0015`, the document
artifact validator resolves `RIPR-PROP-0015` to the proposal file and reports a
clear error if the proposal file or ID is missing.

Given an active goal work item with status `ready`, the goal validator requires
at least one proof command or receipt reference and reports the work item ID if
the proof is missing.

Given a support-tier row that labels a surface `Stable`, the support-tier
validator requires a non-empty proof command and reports the surface name if the
proof is missing.

Given a policy exception row, the policy-ledger validator requires owner,
reason, scope, and review posture before treating the row as valid.

Given a PR that changes only the source-of-truth doctrine docs, the claim
boundary states that no validator, CI behavior, support-tier claim, or policy
ledger has changed.

Given a committed spec-only change with the malformed no-impact declaration,
the standalone leaf and actual `check-fast` dispatch both fail with
`spec_support_tier_reference_missing`. Canonical `None.` plus a separate
explanation passes and emits the leaf and aggregate success reports.

Given an applicable selector but an aggregate receipt omitting the support-tier
leaf, strict dispatch rejects the receipt. Given unrelated near-match paths or
no changed paths, support-tier validation is not applicable.

## Test Mapping

`xtask/tests/help_hierarchy.rs::check_fast_is_discoverable_with_its_local_proof_boundary`
exercises the built binary's exhaustive and detailed help. It rejects an omitted
or duplicate command, a false CI-enforcement marker, and missing selector, report, build-cost,
or broader-validation boundaries.

Focused tests for `cargo xtask check-doc-artifacts` include:

- `rejects_duplicate_artifact_id`;
- `rejects_missing_artifact_file`;
- `rejects_unknown_status`;
- `rejects_missing_linked_proposal`;
- `accepts_superseded_with_replacement`;
- `rejects_kind_path_mismatch`;
- `accepts_standalone_spec_reason`.

Focused tests for `cargo xtask check-goals` source-of-truth coverage include:

- `rejects_unknown_goal_status`;
- `rejects_unknown_work_item_status`;
- `rejects_ready_item_without_proof`;
- `rejects_blocked_item_without_blocker`;
- `rejects_unknown_referenced_artifact`;
- `rejects_unsupported_policy_field`.

The subprocess test
`xtask/tests/workspace_gate_root.rs::public_gates_refuse_nested_calls_before_touching_the_workspace`
checks the seven public dispatch arms against a second workspace and a foreign
workspace with the same directory layout. It also verifies that calls from a
valid root reach the formatter through `fix-pr`, `check-pr` and `ci-full`.

Local routing controls in `xtask/tests/support_tier_fast_route.rs` and
`xtask/src/check_fast_strict.rs` include:

- `committed_spec_declarations_reach_actual_check_fast_dispatch`: actual leaf
  and aggregate execution in a small independent Git/Cargo repository, extended
  and inline malformed declarations, canonical `None.`, current selector-bound
  failure and success receipts, path/root isolation, and zero-path no-op. The
  same test retains one real-repository support-tier leaf check;
- `selected_support_tier_inputs_require_leaf_receipt`: every applicable input
  family requires a support-tier entry in the bounded `Ran` section;
- `support_tier_near_matches_keep_noop_applicability`: unrelated paths and empty
  selectors do not select the leaf.

Focused tests for `cargo xtask check-support-tiers` include:

- `rejects_stable_claim_without_proof`;
- `rejects_empty_proof_command`;
- `accepts_advisory_claim_without_stable_proof`;
- `reports_readme_claim_missing_support_tier_row` once claim scanning is
  mature.

Docs-only PRs that add or amend this spec should run:

```bash
git diff --check
cargo xtask check-spec-format
cargo xtask check-spec-numbering
cargo xtask check-doc-index
cargo xtask check-static-language
```

## Implementation Mapping

This spec coordinates these accepted source-of-truth surfaces:

- document artifact ledger in `policy/doc-artifacts.toml`;
- `cargo xtask check-doc-artifacts`;
- support-tier claim map in `docs/status/SUPPORT_TIERS.md`;
- `cargo xtask check-support-tiers`;
- public maintenance gate root validation in `xtask/src/workspace_gate.rs::from_root`,
  called by `xtask/src/dispatch.rs::execute`;
- local applicability and execution in `xtask/src/main.rs::check_fast_gates` and
  `::categorize_changed_files`, with strict dispatch receipt validation in
  `xtask/src/check_fast_strict.rs::validate_fast_report`;
- active goal manifest documentation and `cargo xtask check-goals` coverage;
- PR and issue templates under `.github/`;
- advisory source-of-truth CI before blocking promotion;
- `cargo xtask repo-contract-report`;
- `cargo xtask pr-body --work-item <id>`, limited to ready or active work items
  with resolved proposal, spec, and plan references;
- `cargo xtask closeout --goal <goal-id>`.
- [source-of-truth closeout](../handoffs/2026-05-23-source-of-truth-control-plane-closeout.md).

Existing related surfaces:

- [source-of-truth docs](../source-of-truth/README.md);
- [repo tracking model](../REPO_TRACKING_MODEL.md);
- [spec/proposal system guide](../SPEC_PROPOSAL_SYSTEM.md);
- [Codex goals guide](../CODEX_GOALS.md);
- [support tiers](../status/SUPPORT_TIERS.md);
- [policy ledgers](../../policy/);
- [handoffs](../handoffs/).

## Metrics

Source-of-truth reports should be able to derive:

- total registered artifacts;
- artifacts by kind and status;
- unresolved artifact links;
- accepted specs without proposal or standalone reason;
- active, ready, and blocked work items with current blocker text;
- ready work items without proof commands;
- blocked work items without blockers;
- stable or stabilizing claims without proof commands;
- policy exceptions missing owner, reason, scope, or review posture;
- superseded artifacts with valid replacements;
- recently completed work items and closeouts.
