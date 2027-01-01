# Agent Workflows

This repository supports high-level goal delivery through complete provider
sets:

```text
AGENTS consumers: AGENTS.md + .agents/skills/**
Claude:           CLAUDE.md + .claude/skills/**
```

Select the provider's own skill file. Do not route one provider through the
other provider's files. A runtime that selects AGENTS.md and ignores CLAUDE.md
uses the [AGENTS provider entrypoints](../AGENTS.md#provider-entrypoints);
absence of native skill import does not prevent reading the applicable procedure
directly.

The normal outer flow is:

```text
high-level goal
→ deliver-goal
→ one distinct PR claim
→ deliver-pr
→ prepare-issue / prepare-proof / build-candidate as needed
→ commit one exact candidate head
→ review-pr candidate pass
→ finish-pr publication or PR resumption
→ review-pr published-head pass with remote evidence
→ finish-pr merge convergence and reconciliation
→ merge or durable in-flight state
→ continue until the actual goal is satisfied
```

The pre-publication pass normally exits `REVIEW_INCOMPLETE` when hosted checks,
artifacts, or external review do not yet exist. Only the exact published PR head
may receive `REVIEW_READY` for merge convergence.

## Starting from a high-level goal

Use `deliver-goal` when the user states an outcome rather than one scoped issue.

1. Preserve the user's parent end state, constraints, non-goals, assumptions and
   accepted scope. A session, runtime progress bar or current PR batch does not
   establish a smaller goal.
2. Rehydrate from current user and repository instructions, current source,
   issues/PRs and retained evidence. Summaries and subagent reports are leads,
   not permission or completion authority. Instructions define the task;
   artifacts establish observed results.
3. Identify the distinct claims required by the parent acceptance predicates.
   Resume an equivalent existing issue or PR before creating new work.
4. Advance a ready coherent claim with `deliver-pr`; use independent candidate
   worktrees and implementation agents when useful and available.
5. When a PR reaches CI, review or the native merge queue, retain it in flight
   and advance another ready claim. A build blocks its own transition, not the
   whole goal.
6. Reconcile after merge or deliberate closure, then select the next ready
   claim. A reconciliation document accompanies delivery; it does not replace it.
7. Evaluate the actual parent, including missing or stale evidence. Unknown
   evidence calls for investigation while useful authorized work remains.
8. Stop only when the parent is satisfied, the user stops the work, a material
   non-derivable owner decision remains, or no authorized executable work remains
   because of named capability, prerequisite or authorization boundaries.
   All-useful-work-waiting is `GOAL_IN_FLIGHT`, not completion.

Runtime goal text contains durable end conditions, not volatile PR numbers or
worker names. Replace stale objective text with a successor preserving the
parent; do not ask the user to dictate a recoverable goal again.

When progress counts are useful, count nonoverlapping accepted parent predicates
against the complete selected denominator. Do not count both umbrellas and
children, use PR count as release progress, invent percentages, or infer time to
cut from a percentage. Scope changes need their governing ruling or evidence.

A local commit is useful unpublished evidence, an open PR is in flight, and a
merged PR is landed implementation. Candidate selection, qualification, source
integration, ship authorization, publication and public verification are later
separate judgments. A completed subgoal never closes its parent automatically.
An explicitly requested read-only analysis may finish with its requested report;
do not impose a PR requirement on that different task.

## Starting from an issue

Use `deliver-pr`.

1. Read the issue and linked governing artifacts.
2. Verify the premise against current source and the real consumer.
3. Search all-state and recently merged PRs for equivalent work.
4. Enter at the earliest missing or stale judgment: premise, proof,
   implementation, hardening, simplification, challenge, substantive review,
   review repair, integration proof or reconciliation.
5. Commit the coherent candidate before exact-head review.
6. Continue through candidate review, publication, published-head review,
   review/CI repair, merge and reconciliation unless a genuine boundary remains.

Filing an issue is not completion when implementation was requested. Do not
recreate completed stages because a new session arrived later. Before resolving
a conflict or opening another PR, check whether upstream already delivered or
superseded the claim. Preserve only the genuine unique residual.

## Starting from an existing PR

Use `deliver-pr`, `review-pr` or `finish-pr` according to candidate maturity.

Read the complete current-head diff, PR body, governing issue, review threads
and required checks. Thread/check inspection is remote triage, not substantive
review. Follow changed behavior into its semantic owner and consumers; challenge
the oracle, failure paths, contracts, platforms and artifact identity.

Repair valid findings on the same candidate; refute incorrect findings with
source-backed evidence. Confirm a repair or reply exists before resolving a
thread, then read back its state. Inspect all pages. A bot's automatic addressed
label is not evidence of repair.

Leave a behind-only branch alone. Reconcile actual conflicts, changed explicit
prerequisites, failed combined-tree proof or a genuinely applicable exact-base
rule. Ordinary swarm PRs use protected squash merge. The controlled
history-preserving source-integration transaction follows its own authority,
not this ordinary merge method.

A PR waiting on CI remains useful in-flight work. Yield to another ready claim
rather than polling unchanged remote state. Revisit after a material event.

## The seven public skills

| Skill | Owns |
|---|---|
| `deliver-goal` | Parent end state, acceptance, ready claims, in-flight work and final satisfaction judgment |
| `deliver-pr` | One coherent acceptance-and-rollback claim from premise to merge/closure and reconciliation |
| `prepare-issue` | Current premise, semantic owner, scope, dependencies, negative acceptance and non-goals |
| `prepare-proof` | Positive and discriminating negative proof, production-path reachability, identity and claim limits |
| `build-candidate` | Implementation, tests, simplification, challenge and repair on one committed candidate |
| `review-pr` | Substantive exact-head inspection with current source, oracle, contract, platform and hosted evidence |
| `finish-pr` | Publication, remote repair, earned merge convergence, acceptance reconciliation and cleanup |

Each provider's skill file contains the full procedure. This page is routing and
shared contract context, not a second implementation of every procedure.

## Instruction authority and provider dispositions

The #3785 directive census distinguishes common operating duties from actual
provider setup and review presentation. The two complete skill trees retain
their own entrypoints and wording; a difference is not automatically a provider
exception. The following are source dispositions, not runtime-loading evidence
or an additional prerequisite document chain.

| Surface or clause family | Category and applicable authority |
|---|---|
| `AGENTS.md`, `CLAUDE.md` and their seven skills | Shared delivery, evidence, review and finish duties. Each provider reads its own complete procedure; shared duties do not become optional because the prose differs. The marked precommit inventories and evidence block have the separate structural contract in [RIPR-SPEC-0060](specs/RIPR-SPEC-0060-source-of-truth-stack.md#required-agent-root-policy-inventories). |
| Candidate custody in both `prepare-issue` and `deliver-pr` routes | Shared all-state claim search before publication and immediately after opening, current owner/activity inspection, real handoff and preservation of an advanced head or unique residual. Concurrent candidates are compared by actual acceptance and coordinated custody, not creation order alone. A user-authorized untouched interval permits investigation, not abandonment or ownership transfer. Claim comments communicate facts; no mandatory reservation comment or literal `State:` field is imposed. |
| Changelog and changed-surface proof in both `build-candidate` routes | Shared conditional duties: fragment/exemption/defer disposition before publication or Ready, retained CLI and native-path controls for affected rerun admission, process-policy proof for command builders, and focused proof before the aggregate. Unavailable local execution keeps its existing evidence limit; this is not an unconditional full matrix. |
| Both `review-pr` and `finish-pr` routes | Shared committed-subject and review-owned workspace law, separate source attestation and final review, latest-review carrier semantics, original request/run/attempt binding, and native queue landing. Reuse a suitable owned tree; isolate mutating controls and preserve the submitted candidate. Source readiness can obtain qualification, while final review and actual required checks govern enqueue. |
| Architecture and package examples in roots and Factory context | Shared one-product boundary, ADR 0027 lockstep internal support packages and bounded unpublished automation exception. Source package listing is distinct from retained publish-stage rehearsal under the existing release owners. SARIF is an existing output surface. |
| `AGENTS.override.md` and `GEMINI.md` | Provider bootstrap: Codex selects the canonical AGENTS route; Gemini has its checked relative AGENTS import. The files introduce no new merge or ownership authority and do not prove a live runtime loaded them. |
| `.github/copilot-instructions.md` | Explicit Copilot setup delta: supported online Linux Actions preparation and the pinned toolchain in the invoking Bash shell, with setup-receipt diagnostics when needed. This is not installation authority for unrelated environments. |
| `.factory/skills/review-guidelines/SKILL.md` and Rust/security/Actions rules | Shared conditional review context selected by the affected surface. Native queue law governs ordinary landing. Factory severity/record format, English output, notification hygiene and suggestion limits are provider presentation; Droid workflow retirement and normal-output settings remain explicit provider constraints. |
| `.ub-review.toml` | Provider tool configuration and substantive-output policy. Its internal gate name neither declares a live required-status setting nor requests an Actions subscription or grants merge authority. |
| The guarded-merge helper and its tests | Explicitly superseded historical implementation and fixture context. Its help identifies the refused direct-merge route; it is not an alternate operating instruction. |
| Product-distributed Muse setup and repair skills | Conditional installed-plugin workflows, including their own tool/root and repair-attempt contracts. They do not govern ordinary repository release merges merely because their source is tracked here. |
| `.github/settings.yml` and `.pre-commit-hooks.yaml` | Settings-App input and consumer hook manifest, respectively. Neither is an agent instruction root, evidence of live enforcement, or permission to apply settings. |

The tracked-tree census found no nested `AGENTS.md`/`CLAUDE.md`, no additional
`.agents`/`.claude` settings or hooks, and no separate competing provider policy
tree beyond the entrypoints above. Retain that observation with its reviewed
commit; a future file needs its own applicable-authority classification. This
table does not mechanically prove that all prose is equivalent.

The source correction removes the stale direct-merge, single-package and
main-cache-writer instructions, restores the missing common skill clauses, and
retains the useful elapsed-time custody rule in both provider routes. It proves
neither actual loaded files nor obedience. #3785/#3926 runtime acceptance and the
separate #3825 runner-role contract are not established by this source correction.
The release operating-control decision under
[#2766 comment 6890074672](https://github.com/EffortlessMetrics/ripr-swarm/issues/2766#issuecomment-6890074672)
still needs current provider/runtime evidence or an explicit bounded accepted
disposition. A source checker, an older two-tree acceptance, or an unrelated
successful PR cannot substitute for that decision.

## Exact-head review contract

An exact review subject is a committed Git object. An uncommitted worktree cannot
receive an exact-head disposition. Bind:

```text
reviewed_head_sha
integration_basis
claim_boundary
changed_surfaces_and_semantic_owners_inspected
blocking_findings
non_blocking_suggestions
refuted_or_stale_findings
proof_and_ci_observed
proof_or_review_missing
affected_currentness_dimensions
residual_assumptions_and_non_claims
disposition
```

Review the applicable evidence dimensions:

1. semantic ownership, authority, provenance and identity;
2. failure paths, rollback, cleanup, atomicity, replay, races and concurrency;
3. fixture construction, nonempty intended subjects, production reachability and
   whether old or wrong behavior can still pass;
4. rendered CLI/API/LSP/help/output behavior rather than source coincidence;
5. runtime/schema/docs/generated/output/support parity;
6. platform, packaging, process, trust, security and permissions;
7. exact-head required/advisory jobs, selected/executed subjects, skips, failures,
   reports and artifacts.

Challenge load-bearing claims with a counterexample, alternate case, removal or
wrong-implementation experiment, or an explicit reason it is impractical. A
clean review records what was inspected and what remains unverified. Naked LGTM,
green CI and an empty thread list are not semantic review.

Valid dispositions include `SOURCE_REVIEW_READY`, `REVIEW_READY`,
`REPAIR_REQUIRED`, `REVIEW_INCOMPLETE`, `INSTRUMENT_FAILURE`,
`INFRASTRUCTURE_FAILURE`, `EXTERNAL_BLOCKER` and `NOT_ESTABLISHED`. Complete
source/oracle/contract review with applicable source proof may earn source
readiness for qualification while final review remains incomplete. Missing
claim-essential source proof or a material finding prevents that source
judgment. Missing hosted evidence prevents merge readiness, not publication to
obtain that evidence. Follow the provider's source-attestation procedure and
the [installed review marker](MERGE_FLOW.md#review-marker-read-by-admission);
keep evidence-only follow-ups in the PR's one
[record comment](agent-context/remote-wait-discipline.md#few-writes-and-stop-when-throttled)
so they do not replace the current native review carrier.
On the author's own PR, use a `COMMENT` review with explicit disposition; the
platform's author-review constraint is not approval.

Keep these false-confidence boundaries:

- unavailable/quota-limited/skipped/stale reviewers are missing review for that
  provider; an adequate permitted alternative can supply the judgment;
- zero intended subjects is not proof;
- atomic individual writes are not automatically an atomic transaction;
- hashes bind bytes, not their claimed producer or invocation;
- docs and PR prose cannot strengthen runtime/schema authority;
- `mergeStateStatus: BLOCKED` is not a diagnosis of a human approval requirement;
- a structural instruction checker does not prove semantic consistency, actual
  provider loading or model compliance.

## Agents, decisions and candidate ownership

Many distinct claims may be in flight. One coherent claim normally has one
current candidate and one writer. Delegate independent implementation to
separate candidate worktrees; readers/reviewers may inspect without moving or
editing a writer's checkout. Give the delegate the claim, inputs, exact question,
non-goals, write boundary, proof and handback. The root verifies load-bearing
citations and owns integration.

Do not create rival implementations, permanent role rosters, reservations,
overlap maps, sibling monitoring or repository-global orchestration state.
A different persona is not automatically independent; a different oracle,
source, tool, platform or failure perspective can be.

Choose the strongest reversible in-scope option after research. Routine
commits, ordinary pushes, PR creation/updates, review and CI repairs, protected
squash merge and lane cleanup are part of an authorized delivery goal. Do not
ask again merely because main moved or multiple implementations are possible.

Escalate only a non-derivable material choice, expanded scope, changed exposure,
destructive action or genuinely unavailable required capability/authorization.
Settings/rulesets/secrets, shared-history rewrites, durable-evidence deletion and
public release actions need their applicable explicit authorization. A future
publication boundary does not block reversible preparation.

## Local proof and precommit

Read `docs/agent-context/validation.md` for actual-shell detection, native exit
status, background-task ownership and environment-specific proof. The host OS
alone does not determine shell grammar. Stderr noise or a success-looking line
alone is not a terminal result.

Use focused proof during implementation. Before publication, use:

```bash
cargo xtask precommit
```

`precommit` is the authoritative local shift-left entry point. It preserves
policy checks and selects Rust linting from the actual local change set. For
changed Rust, on-diff Clippy compiles the impacted package/targets, not isolated
changed lines.

`check-fast` is a cheaper diff-aware route, not an alias for `precommit` or full
qualification. Independently verify its selector/base and ran/skipped report;
a failed or empty selector does not prove that nothing needed testing.

Full-workspace and release qualification are separate fixed-candidate steps.
Do not front-load every hosted gate onto a local machine merely to publish a
coherent candidate. When local execution is unavailable, retain that gap and use
the available hosted route without inventing a local pass. Preserve every
required merge check and substantive review.

Serialize Cargo operations sharing a candidate worktree, target lock or memory
bottleneck; do not kill unrelated processes. Bind owned background commands to
their original task/driver and logs, not process-name guesses. Hooks are thin
conveniences around canonical commands, not independent policy authorities.

## Currentness, merge and reconciliation

Keep the candidate head, integration basis and squash/merge-group result
separate. Refresh only affected implementation, stimulus, oracle, public-claim,
generated, conflict, integration and head-identity dimensions. Unrelated main
movement is not automatic invalidation.

`finish-pr` publishes coherent `REVIEW_INCOMPLETE` candidates to obtain hosted
evidence. After current-head required qualification is green, final published-head
`REVIEW_READY` admits, and findings/threads are addressed, use the installed
[native queue interface](MERGE_FLOW.md#enqueue-interface). Its permitted
auto-merge call enqueues an already-green reviewed head; it is never an armed
wait. Inspect the actual merge-group subject and its required proof before
claiming protected queue-driven landing. Direct expected-head squash and the
historical guarded helper are refused routes. For routine progression inspect
PR-visible checks and reviews, not branch-protection or ruleset settings. Unknown
checks are not passed; a forbidden settings read is not a blanket blocker.
Preserve native enforcement without weakening or bypassing it.

After merge/closure, verify the actual repository object, reconcile delivered
and remaining issue acceptance, update the parent, preserve residual work,
refresh required generated evidence and remove only lane-created residue.
Closing a child does not close its parent.

## Durable sources

| Artifact | Use |
|---|---|
| GitHub issues | Current claim, acceptance, dependencies, decisions and residual work |
| GitHub PRs, reviews and checks | Published candidate, review, proof and integration state |
| `docs/ROADMAP.md` | Product direction |
| `docs/IMPLEMENTATION_PLAN.md` | Current implementation direction |
| `docs/IMPLEMENTATION_CAMPAIGNS.md` | Historical/multi-PR context, not a global queue |
| `.allow/spec-system/slices/` | PR-local claim boundaries |
| `docs/specs/` and `.ripr/traceability.toml` | Spec-test-code relationships |
| `docs/LEARNINGS.md` | Durable failure modes and invariants |
| Provider roots and skills | Operating instructions and procedure |

For a bounded repair handoff of one seam — for example when resuming a repair
attempt in a fresh session — `ripr agent card --root . --seam-id ID [--json]`
is the default compact handoff (`RepairCardV1`, RIPR-SPEC-0194); `ripr agent
packet` remains the full-detail compatibility route. See
[LLM_OPERATOR_GUIDE.md](LLM_OPERATOR_GUIDE.md) and the
[Output Schema](OUTPUT_SCHEMA.md) § "Repair card".

To go from one Rust `ripr check` finding to a test in one step, run
`ripr agent stub --root . --at FILE:LINE --kind FAMILY` as the finding prints
it (or `--seam-id ID`). If `--at` names a line with no stubbable gap of its own
while another gap is in the same function, the command refuses as
`no_gap_at_line` (exit 3, nothing written) and names that gap; pass `--nearest`
to stub it instead. When the change moved a limit or added a condition,
the printed command also carries the old one (`--was 'value >= 10'`, or
`--was false` for an added guard), so the suggested input gives the two
conditions different answers (#21814). Add it yourself when you write the
command by hand; for a constant whose value changed, write its old value in the
condition. `--kind` is the finding's probe family; only seams of that kind
are tried, so it picks the seam the finding reported when its line
holds several, and two separate seams of that kind on one line are refused
with their seam IDs. With `--at` and `--kind`, selection reads that one file's seams without using
classification to pick the seam. The exact classified entry then owns
placement and refusals, including integration-file targets and unresolved
cross-language targets. The command also uses its inventory grip so JSON and
human output can disclose it: a strongly_gripped seam stays
`state: ready` (exit 0) and the disclosure names the real reason — the seam is
exposed because its tests already discriminate it, so a stub would add
nothing; only a class a user severity actually disables is described as
"configured off" (#8891). Running `--write` again for the same seam reports
the stub already written at the file (with the run command) instead of
suffixing a `_2` duplicate; a different test that happens to share the name
still suffixes. A bare `--at` (no `--kind`) classifies that one file and tries only
its reported gaps, so it never stubs a seam the tests already pin. It prints a compiling `#[test]` placed in the
owner file's inline `#[cfg(test)]` module, a new inline module, or the
proposed `tests/` file, calling the changed function with its real receiver
and arguments and a boundary input when the changed comparison names one. A
trait-impl method is called as `<Type as Trait>::method`, and an impl with
only lifetime generics binds its receiver as `Type<'_>`. A method's receiver
is built from a constructor of its type when one is established: the first
call with all-literal arguments that an existing test in the target module
makes (copied as written), else a no-argument `new`, `empty` or `default` constructor, else
`<Type as ::core::default::Default>::default()` for a `#[derive(Default)]`
type with no generic arguments; a call inside a closure is not copied;
otherwise it stays a labelled `todo!()`. Human output
names the source on a `Receiver:` line (#8361). When the owner file
has several inline test modules enabled under plain `cfg(test)`, the stub goes
into the one that already names the owner, else the nearest one after it, else
the nearest one before it; feature- or target-gated modules are never chosen.
An owner behind a cfg in its own file that a plain `cargo test` build may not
enable (a gate on the parent's `mod` declaration is refused via the declaring-module chain, #5616, unless a default feature switches it on, #22726), or in an impl
local to a function body or `const` block, is refused as `owner_unsupported`.
The expected value is a labelled `todo!()`, so the test fails until it is
written. `--write` applies it; `--json` emits the `rust_test_stub` document.
Its `run_command` runs only that test through the owning package's
`--manifest-path` and, for an integration file, the effective cargo target
name (an explicit `[[test]]` name wins over the file stem). It is `null` when
no Cargo package owns the file or that target name cannot be established
(for example `autotests = false` without an explicit entry, an edition-2015 package whose explicit `[[test]]` entries disable auto-discovery, `harness = false`, or `required-features`, which is omitted conservatively because default-feature resolution is not attempted). When
the seam's repair route is established, the stub also names the journey it
feeds: human output prints `Next repair: ripr agent repair --root <root>
--seam-id <id> --phase before` after the Write/Run lines, and the
`rust_test_stub` document carries the same start command, the repair packet's
admitted `allowed_edit_surface`, and — when the stub's placement differs from
that surface — a `placement_divergence` naming both files. The `next_repair`
block was introduced in schema `0.3` (#8727) and is retained in schema `0.5`.
It is absent once the stub is in its file, because the repair starts from the
committed test file (#20912). Changes made before the stub are named in
`uncommitted_files`; commit them first. Start the repair before `--write`, or
finish the
stub by hand.
`--at --kind` retains shape selection and ambiguity checks, then reuses the
exact classified gap entry when available for placement and the divergence
write guard. No route is invented when the packet cannot be established. A
`--at` path that matches files with gaps in several crates is refused; pass
the full path or the seam ID.

Stub generation supports Rust `.rs` paths only. A non-Rust `--at` path
receives the typed `unsupported_language` refusal (exit 3, including with
`--write`) before Rust seam analysis. For a reported Python, TypeScript, or
other language gap, use its `ripr check` test file/node and verify command
when available. Add or strengthen the test by hand, run that verify command
or the repository's test command, then rerun `ripr check` to refresh the
finding. The refusal does not claim that the finding is absent and writes
no stub.

When the file has seams but the selected function has none of the requested
family, the not-found message names the requested `FAMILY`. Its `nearest:`
list contains only seams of that family, filtered before the five-entry limit.
A file with only other families offers no nearest entries. An empty list is
rendered as `nearest: none`; a suffix selector searches reported gaps, so an
empty list does not establish that the file has no seam of that family. These
not-found decisions keep exit 3. With `--json`, stdout carries the schema-0.5
`rust_test_stub` refused envelope and stderr carries the prose; without it,
stdout stays empty.

No `.ripr/goals/active.toml`, current-writer file, stage file or agent-liveness
record selects ordinary work. Keep status changes evidence-bound and update an
existing owned reconciliation comment rather than repeatedly appending copies.

## Honest stopping conditions

A lane can yield as `PR_IN_FLIGHT`, `WAITING_REQUIRED_CHECKS`,
`WAITING_EXTERNAL_REVIEW` or `WAITING_INTEGRATION_PROOF`; that is not parent
completion. A merged PR or deliberate closure is terminal for that claim only.

The parent stops when it is satisfied, the user stops it, a non-derivable material
decision remains, or no authorized executable work remains behind named
capability/prerequisite/authorization boundaries. Retain the unmet predicates
and exact next transition. `NOT_ESTABLISHED` describes missing evidence, not
permission to stop available investigation.

An issue filed, PR opened, busy compiler, behind-only branch, conceivable
alternative design, unavailable review bot, exhausted local checklist or lack
of newly found issues is not sufficient to complete the parent goal.
