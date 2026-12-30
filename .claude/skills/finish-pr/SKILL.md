---
name: finish-pr
description: Publish or resume one PR, require substantive exact-head review, address current review and CI evidence, merge after final judgment, and reconcile after merge. Use when a coherent candidate exists or a PR already owns the claim.
---

# Useful result

The selected PR has an exact current head, a current `review-pr` disposition, all substantive findings repaired or evidence-refuted, required proof current for affected seams, remote waits represented honestly, and issue state reconciled after merge or deliberate closure.

# Route markers

- `review_route:finish_pr_requires_review_ready`
- `review_route:finish_pr_resolves_repaired_threads`

# Finish contract markers

- `finish_contract:routine_repo_writes`
- `finish_contract:ordinary_squash_merge`
- `finish_contract:duplicate_recheck`
- `finish_contract:behind_only_no_restack`

# Incident route markers

When a current `admission_incident.v1` packet is available, route before opening a PR-local repair loop.

- `incident_route:currentness_before_class`
- `incident_route:candidate_escape_revoke_repair_ready`
- `incident_route:candidate_escape_requires_proof_feedback`
- `incident_route:integration_not_behind_main_only`
- `incident_route:instrument_repair_before_retry`
- `incident_route:infrastructure_same_subject_no_mutation`
- `incident_route:superseded_no_h2_contamination`
- `incident_route:not_proven_no_convenient_retry`
- `incident_route:retain_incident_lineage`

# Entry condition

`finish-pr` owns publication, remote review/CI repair, merge, and reconciliation. It does not silently manufacture the substantive review pass.

A committed candidate with `REVIEW_INCOMPLETE` may enter so the procedure can publish the PR and obtain remote evidence. Before landing, the exact published PR head must have a current `REVIEW_READY` result from `review-pr`. When the head changes materially, re-enter `review-pr` for affected currentness dimensions.

Routine publication and convergence inside the selected repository claim—push ordinary branch, open/update PR, reply to review, repair CI, resolve addressed threads, use protected squash merge, and clean lane-created state—do not require another owner approval. Separate authorization remains required for force-push/shared-history rewriting, settings/rulesets/secrets, public tags, releases, registry or marketplace package publication, signing or release credentials, durable-evidence deletion, or work outside the selected goal.

Preserve the review-pr marker ordering and the separate
[source attestation](../review-pr/SKILL.md#source-attestation-and-final-review)
when final review awaits hosted or integration evidence, before labelling or
enqueueing. A later substantive same-account native review supersedes an earlier
positive marker in the installed admission consumer, including positive-intent
narrative that is not the bare marker. Add evidence-only follow-ups to the PR's
one record comment, edited in place. If a later review
has already superseded the marker and the conclusion still holds, post one fresh
plain marker. While review creation is throttled, use the
[description route](../../../docs/MERGE_FLOW.md#review-marker-while-review-creation-is-throttled).
Material findings
still withdraw readiness and require affected proof and review, recorded with
the machine-read negative `review-pr` exit truthful to the result rather than an
invented marker.

# Procedure

"Protected squash merge" means the normal squash operation respecting existing
enforcement. It does not require protection to exist or authorize installing it.
Do not read protection or ruleset settings or credential values for routine
PR progression. Inspect exact-head PR-visible checks, review and merge state;
unknown checks are not passed. A settings-read 403 is not a blanket blocker or
a reason to request broader access. An ordinary PR/check read failure is a
separate evidence gap. After required proof and review, the native merge queue is
the installed landing route for ordinary PRs; landing is only via native enqueue.
Direct expected-head squash and the guarded merge script are a refused
historical route (#14247), not an alternative landing route, and must not be used
after a rejection or for any other reason. Verify the current required
Result and all other applicable checks. A session without the native enqueue
call may use the auto-merge REST call as its enqueue under the
[enqueue interface](../../../docs/MERGE_FLOW.md#enqueue-interface) conditions:
every required result already green on the exact reviewed head and the final
review marker posted and admitting. Never issue it as an armed wait while a
required result is pending, and never retry without
reconciling an uncertain outcome. Check observations and mutation are not
atomic, so retain native enforcement. Report a rejection without guessing its
cause; never bypass enforcement or change settings.

Read the Result's proof phase. The protected-base native admission generation
selects metadata-only H admission; an older base or history-sync retains full H
qualification. An admission green establishes eligibility to enqueue, with full
selected product proof still required on actual G. It is not product proof or
permission to merge directly. Follow the [phase contract](../../../docs/MERGE_FLOW.md#native-h-admission-and-g-qualification); do not add settings reads to routine PR progression.

Before retrying a terminal Result, inspect its original request and native
run/attempt binding under [CI eligibility semantics](../../../docs/CI.md#merge-queue-request-cutover).
A Result-only retry cannot reuse an older attempt's admission. Follow the
installed recovery route; passing child jobs remain evidence, not permission
to bypass binding or duplicate a queued/running current-subject request.

1. Reuse the PR that already owns the claim. Search current source, all-state PRs, recently merged PRs, and the controlling issue immediately before publishing a new PR. Publish a new PR only when no equivalent candidate exists. Coordinate actual ownership and preserve unique work as described in `prepare-issue`.
2. Write a complete body:
   - production and evidence delta;
   - acceptance matrix;
   - governing issue/spec/ADR;
   - proof actually run;
   - limitations and non-claims;
   - rollback boundary;
   - exact candidate SHA.
   Follow the shared [PR body admission contract](../../../docs/PR_AUTOMATION.md#pr-body-admission-contract).
   Create the PR once, keep one [record comment](../../../docs/agent-context/remote-wait-discipline.md#few-writes-and-stop-when-throttled) and edit it in place. When GitHub throttles a create, stop and back off; do not switch endpoints.
3. Publish as Draft and inspect current reviews, inline threads, required and advisory checks, mergeability, and head identity. Keep the candidate Draft through the review, repair and composition steps below.
4. Locate the current-head `review-pr` record. If it is missing, stale, covers only automated comments/CI, or is anchored to another head, run `review-pr` before treating the candidate as merge-ready.
5. Classify every automated or human finding as:
   - valid source defect;
   - test or oracle defect;
   - stale/obsolete;
   - incorrect finding;
   - infrastructure or instrument failure;
   - missing proof/review;
   - not established.
6. Repair valid findings through the same candidate. For an incorrect finding, reply with source-backed evidence. Resolve only after the reply or repair exists.
7. Collect the read-only [review conversation inventory](../../../docs/agent-context/review-conversations.md) before disposition and refresh it with final merge gates. A failed or partial lookup is unknown, not an empty list. As merge preparation, resolve every thread that now holds a landed repair or a source-backed reply. Unresolved threads are a merge blocker in their own right, separate from whether review was sufficient: a candidate can hold `REVIEW_READY`, pass every required check, and still be refused. This does not soften the previous step. The one other case is a finding deferred from a building queue entry under the [enqueue interface](../../../docs/MERGE_FLOW.md#enqueue-interface) withdrawal rules: there the reply links an open follow-up PR or issue that states the finding. A thread with neither a repair nor a reply stays open, and resolving in order to clear a blocker rather than because the finding is addressed is a false-confidence action. Read each thread's state back after acting; a rejected call or a thread still reported unresolved keeps merge preparation blocked, and neither may be assumed to have succeeded. The reply and the resolve are independent operations that fail independently—confirm the reply exists before issuing the resolve and leave the thread open when that confirmation fails.
8. Refresh only proof and review dimensions affected by the repair, then obtain a new or amended `review-pr` disposition for the exact head.
9. Distinguish candidate-head proof from integration proof:
   - the PR head is the implementation/review subject;
   - current `main` or queued predecessors are the integration basis;
   - the ordinary squash result is the combined-tree subject.
10. Do not update a behind-only branch. Unrelated movement on `main` is normal and does not require restacking, force-pushing, or rerunning unaffected proof. Reconcile only an actual conflict, explicit stack change, material prerequisite change, failed combined-tree proof, or exact-base policy that applies to this candidate.
11. Before spending time on conflict repair, re-run the claim-identity search. When upstream or another PR already delivered the same claim, stop, compare for unique residuals, record the winning implementation, and close or disposition the duplicate rather than resolving a dead candidate.
12. Select the applicable route in [merge flow](../../../docs/MERGE_FLOW.md). Apply the shared [Draft to Ready handoff](../../../docs/PR_AUTOMATION.md#draft-to-ready-handoff), retaining its PR-native continuation record. Only then inspect the existing request and run state for the exact head and subject, follow the handoff, and confirm the [review marker](../../../docs/MERGE_FLOW.md#review-marker-read-by-admission) admits before requesting the PR Result with `merge-ready`. Applying `merge-ready` requests the required PR Result (`Ripr Rust Small Result`); it does not enqueue and is not a merge authorization. Never reapply the label over a queued or running current-subject run. Before the first label on a head, also dispatch the hosted pre-queue check on the pushed branch (`gh api -X POST repos/EffortlessMetrics/ripr-swarm/actions/workflows/focused-tests.yml/dispatches -f ref=<branch>`), wait for its `Focused tests result` on that exact head and record the run in the PR: the PR Result compiles no product code (it checks formatting and source policy), so this voluntary run is the only place tests, Clippy and goldens run before the queue ([Focused tests before enqueue](../../../docs/MERGE_FLOW.md#focused-tests-before-enqueue)). Before the first label on a head, allow about five minutes for bot review threads and resolve them: an unresolved thread at the Result recheck fails the whole run ([Result refused at the eligibility recheck](../../../docs/MERGE_FLOW.md#result-refused-at-the-eligibility-recheck)), and the repair is a relabel, not a re-run. A push or material finding returns through that same Draft repair wave, not an immediate re-toggle. After the current PR Result is green, inspect current required proof and findings, make the pre-enqueue judgment, and enqueue the exact head through the native merge queue.
13. Do not infer review from an empty thread list, reviewer quota/unavailability, or green required checks. Do not infer a human approval requirement or exact cause from `mergeStateStatus: BLOCKED`; inspect available PR/check evidence and report what is known. Do not query settings for routine diagnosis.
14. Follow [merge flow](../../../docs/MERGE_FLOW.md): applying `merge-ready` requests the required PR Result (`Ripr Rust Small Result`); it does not enqueue and is not a landing authorization. After the current PR Result is green, inspect current required proof and findings, make the pre-enqueue judgment, and enqueue the exact head through the native merge queue, using the [enqueue interface](../../../docs/MERGE_FLOW.md#enqueue-interface) the session actually has; the REST auto-merge call is an enqueue on an already-green reviewed head, never an armed wait. Before enqueue, confirm the [review marker](../../../docs/MERGE_FLOW.md#review-marker-read-by-admission) admits. Preserve required checks and approvals. When GitHub owns the next transition, return an in-flight result instead of polling unchanged state. Read each wake as [one snapshot](../../../docs/agent-context/remote-wait-discipline.md#one-wake-one-snapshot), and after the enqueue readback do not watch the queue run. The parent goal may advance another independent claim while this PR waits.
15. Merge ordinary `ripr-swarm` development PRs with the repository's protected squash method. Exact history-preserving source-integration transactions are a separate controlled path and follow their governing issue instead of this rule.
16. After merge, verify `main`, update issue acceptance, parent state, generated evidence, and any residual work. A merged PR means implementation landed; it does not by itself complete the parent issue, release phase, or high-level goal.
17. After deliberate closure or supersession, record the winning candidate and preserved residual work.
18. Close out every lane-created worktree and generated resource using [bounded storage closeout](../../../docs/PR_AUTOMATION.md#bounded-local-storage-and-proof-retention). Return each exact resource as released, retained with a concrete consumer/evidence reason, or awaiting owner verification. Preserve required proof and unique work; use the already-authorized recoverable handling for confirmed inactive residue instead of leaving every previous executable expanded indefinitely. A terminal PR disposition alone is not resource-release evidence.

# Blocking discoveries and repair stacks

Do not merge known-red work into main. Keep technical results truthful: add the
regression that exposes a discovered defect even when the development branch turns
red. Filing an issue, replying to a review, or resolving its thread does not repair it.
A candidate-introduced, worsened, or claim-falsifying defect requires
`REPAIR_REQUIRED`; unavailable evidence stays `NOT_ESTABLISHED`.

The root selects the smallest useful repair route and one writer per candidate:

- **Candidate defect:** repair the existing PR by default. A child repair may isolate
  useful implementation/review work, but its unsafe parent cannot land first. Fold
  the child into the parent or one combined integration candidate, then prove and
  review the resulting tree before main receives it.
- **Independent prerequisite defect:** reuse its existing repair owner or create one
  bounded repair PR. Dependent work may stack above that repair. After it lands,
  reconcile the dependent delta and refresh affected integration evidence; do not
  duplicate the repair across every blocked PR.
- **Independent non-blocking discovery:** record why the current claim remains true
  and exposure is not worsened, then retain a durable follow-up. An issue URL alone
  cannot establish that classification.

Record the exact parent/head, child-only delta, writer, proof basis, and landing
route for a stack. Parent/child CI is stack-local evidence, not protected-main
acceptance. Never arm child auto-merge into an unprotected feature branch to bypass
that boundary. A contiguous independently safe, reviewed, and proved prefix may
land normally; do not flatten every stack into a giant PR. Preserve unique work
and findings across squash, retarget, and incorporation, and close only the
acceptance actually satisfied by the landed result.

A new material finding withdraws readiness even on an unchanged head. If auto-merge
is armed, disarm it through the available authorized GitHub operation and verify the
readback before resolving the blocking thread. An unavailable or failed disarm is
an integration-control blocker; do not claim the merge is contained. If the PR is
already in the merge queue and the session has no native dequeue, follow the
[enqueue interface](../../../docs/MERGE_FLOW.md#enqueue-interface) withdrawal:
delete the auto-merge request, then convert the PR to Draft, and read back the
queue removal. A withdrawal rebuilds every group behind the entry. For a PR whose
group is already building, that section says which findings still require a
withdrawal (a queue-run failure, a break of `main`, a false promotion, a wrong
actionable signal, a security or data-loss defect) and how any other finding is
deferred to a follow-up PR with the thread answered and resolved.
After repair,
affected proof and cumulative rereview must restore `REVIEW_READY` before the final merge judgment.
Old green, an unrelated later comment, or a completed agent run cannot restore it.

Keep disjoint work moving. For the selected claim, usable repair/proof work outranks
passive waiting; genuine remote waits name their owner and decision-changing event
without an idle polling worker. Batch related findings into one repair wave, preserve
unaffected review, and do not force branch churn or a global intake freeze. These
instructions govern agent decisions; they do not install branch protection.
Applying `merge-ready` is the request for the required PR Result
(`Ripr Rust Small Result`); it does not enqueue and is not a landing
authorization. Enqueue through the native merge queue after that current Result
is green. Being Ready for review is not REVIEW_READY or permission to arm
auto-merge; the auto-merge call is permitted only as the immediate enqueue
described in the [enqueue interface](../../../docs/MERGE_FLOW.md#enqueue-interface).

Crate rehearsal for a release is `cargo xtask publish-dry-run`, run from the
source root: it builds the publish stage and packages from it. The real publish
then runs from that retained stage under `docs/RELEASE.md` and
`docs/RELEASE_TRANSACTION.md`. A plain `cargo package` or
`cargo publish --dry-run` of the checkout is not release evidence.

# Release-scope law

For a pinned release, treat the reviewed immutable pin receipt as the sole membership authority: qualification, source preflight, and finalization consume its exact ref, ancestry, ordered SHA digest, PR dispositions, and manifests unchanged. Ordinary `main` or swarm movement never repins or changes membership; repin only after a release-invalidating exact-candidate qualification or source-preflight failure, with an explicit superseding receipt. Do not close, draft, lock, relabel, retarget, or otherwise mutate unrelated PRs to freeze scope; they remain open and may evolve, and post-pin merges do not retarget the release. Close only this selected PR for its own evidence-backed terminal disposition—never close-now/reopen-after-release.

# Review law

Review and focused checks run in the owning session. Do not start an Actions
review by publishing, toggling Ready, adding labels or posting a tool mention.
The retained label requests the current H Result; actual G retains full selected
qualification. It is not routine development feedback; #4838 owns the label
interface's final queue-only replacement.

The owning session performs directed inline review in its main context through `review-pr`, changing perspective with explicit criteria, targeted checks and counterexamples. Subagents and advisory bot input (for example `ub-review`; see `docs/CI.md`) are optional extra evidence, not mandatory reviewer identities. Preserve actual required reviews and protections and valid historical review; refresh affected or newly requested dimensions only. The accountable root verifies and integrates the result.

Quota, unavailable, skipped, failed, or stale review-provider output is missing review, not a clean result. A self-review on the author's PR uses a `COMMENT` event with an explicit disposition because GitHub cannot request changes from the author; that platform constraint is not approval.

# Valid exits

- `PR_MERGED`
- `PR_IN_FLIGHT`
- `WAITING_REQUIRED_CHECKS`
- `WAITING_EXTERNAL_REVIEW`
- `WAITING_INTEGRATION_PROOF`
- `PR_CLOSED_WITH_DISPOSITION`
- `REPAIR_REQUIRED`
- `REVIEW_INCOMPLETE`
- `INSTRUMENT_FAILURE`
- `INFRASTRUCTURE_FAILURE`
- `EXTERNAL_BLOCKER`
- `NOT_ESTABLISHED`
