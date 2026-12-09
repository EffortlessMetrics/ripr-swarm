---
name: deliver-pr
description: Carry one coherent issue or claim from current repository truth through proof, implementation, substantive current-head review, merge, and reconciliation. Use for a selected PR-sized lane or an existing PR.
---

# Useful result

One coherent claim has one current candidate, current proof and review for the affected seams, a durable GitHub PR state, and an accurate issue disposition after merge or deliberate closure.

# Route markers

- `review_route:deliver_pr_to_review_pr`

# PR operating contract markers

- `pr_contract:current_claim_search`
- `pr_contract:duplicate_check_before_conflict`
- `pr_contract:behind_only_no_restack`
- `pr_contract:routine_repo_writes`
- `pr_contract:ordinary_squash_merge`
- `pr_contract:local_commit_not_delivery`

# Incident route markers

- `incident_route:currentness_before_class`
- `incident_route:no_poll_child`
- `incident_route:same_subject_retry_bounded`

# Lifecycle orientation

For work spanning product learning, ordinary delivery or release handoff, use
[the lifecycle map](../../../docs/PRODUCT_LIFECYCLE.md). It connects existing
owners rather than adding a mandatory document chain. Revisit test completeness
and cost, simplification, documentation and product fit when the affected
question needs another pass. The map distinguishes the late-CI migration target
from active machinery; it does not replace current checks or authorize a cutover.

# Procedure

1. Hydrate the selected claim from the current user instruction, root `AGENTS.md`, the issue, governing artifacts, current source, live GitHub state, and any existing PR. Prior summaries and subagent reports are leads until verified.
2. Search current source, all-state PRs, recently merged PRs, and the controlling issue for an equivalent implementation before creating a branch. Reuse the current candidate when one exists.
3. Identify the earliest missing or stale judgment:
   - premise or issue quality;
   - proof design;
   - implementation;
   - test hardening;
   - simplification;
   - candidate challenge;
   - substantive current-head review;
   - review-comment repair;
   - integration proof;
   - reconciliation.
4. Enter at that point. Do not recreate completed ceremony merely because this session arrived later.
5. If the issue is missing or materially wrong, use `prepare-issue` and continue.
6. If proof is absent or self-confirming, use `prepare-proof` and continue.
7. Build or repair the one current candidate with `build-candidate` and materialize an exact committed head.
8. Perform `review-pr` on that exact head inline in the owning session's main context, with distinct directed challenges; subagents and bot input are optional evidence. Before publication, retain unavailable remote checks, artifacts, and required review evidence as `REVIEW_INCOMPLETE`; do not convert them to pass.
9. Use `finish-pr` to publish or resume the exact candidate when no equivalent PR already exists. Committing, pushing an ordinary branch, opening or updating the PR, and repairing it are routine delivery inside the selected claim; do not pause for owner permission. Immediately before pushing to a candidate branch, re-read the PR head (`gh pr view --json headRefOid` or equivalent) and compare it with the expected candidate SHA; see Candidate law for an externally advanced head. An agent-authored PR body must include the `.github/pull_request_template.md` Source-of-truth Links and Candidate Relationships lines verbatim, with real values, before first Ready (see `finish-pr` step 2); validate it offline with `cargo xtask check-pr-shape --body-file <path>` or `--body-env <var>` fed from `gh pr view --json body`, and fix every missing or placeholder line it names before the Ready transition.
10. Immediately before publication, before resolving a conflict, and before replacing a supposedly stale candidate, repeat the claim-identity search against current `main`, open PRs, and recently merged PRs. If equivalent work landed, stop conflict repair, preserve any unique residual, and close or disposition the duplicate instead of manufacturing a rival PR. Repeat the search immediately after opening the PR. Resolve concurrent candidates through [Candidate custody](../prepare-issue/SKILL.md#candidate-custody): compare actual acceptance, coordinate the owning candidate and preserve unique residuals; creation order alone does not select the winner.
11. Re-enter `review-pr` on the exact published PR head after remote evidence is available. A green check set, empty thread list, or unavailable reviewer does not establish substantive review.
12. Route `REPAIR_REQUIRED` back through the same candidate, then refresh only the affected proof and review dimensions. Classify a PR gate failure from current head, source and relevant base evidence as `inherited`, `candidate`, or `not established`; record the evidence and uncertainty in the PR body or owned comment. Reproduce on the relevant exact base when inheritance is plausible and that comparison changes the repair route. A safe candidate repair need not wait for an irrelevant or unavailable base build, but unknown must not be called inherited or passed. For gate-relevant repairs run `cargo xtask ci-policy` when available instead of spending a known-red hosted cycle. Local `precommit` is not equivalent to `ci-policy` coverage.
13. Immediately before entering `finish-pr` merge convergence, re-read the PR head (`gh pr view --json headRefOid` or equivalent) and compare it with the reviewed candidate SHA. Only a current `REVIEW_READY` PR head may enter `finish-pr` merge convergence; a head that differs from the reviewed SHA does not enter merge convergence without re-verification. Explicit incomplete or blocking review states remain draft or durably in flight.
14. After merge or deliberate closure, verify current `main`, update delivered versus remaining acceptance, update parents, and release the candidate worktree.

# Continuation handoff

At a phase change or bounded worker return, confirm the current user scope and
surviving limits before selecting the next transition. Keep the authorized
issue-through-merge outcome with the owning session as stages evolve. Retire
an obsolete assistant-imposed phase restriction only when the active user
instruction names the implementation outcome and that instruction is quoted
in the session record; preserve explicit user limits, task-scoped boundaries
imposed by the coordinating owner or run script until that owner retires
them, and actual resource denials; route genuine doubt to the user. A routine phase boundary is not a parent approval
lease; continue authorized repairs, factual comments and finish-through. Tracking
updates support that work without becoming a new engineering gate.

A bounded worker finishing its phase returns an obligation, not parent
completion. The delivery owner verifies its evidence and takes the next useful
authorized transition, or assigns it through an available worker. At handback
or a remote-owned wait, update the existing issue/PR using the shared
[PR-native continuation record](../../../docs/PR_AUTOMATION.md#pr-native-continuation-record).
Keep the exact candidate, evidence, dependency, owner and resume condition there;
a fresh worker enters the earliest missing judgment without a long briefing or
another tracker. If no executable transition remains, name who/what can resume;
do not imply an unarranged worker or background watch will do it.

Use the [paired continuation scenarios](../../../docs/agent-context/delivery-continuation-scenarios.md)
for changes to these boundaries; scenario decisions do not establish real delivery.

# Candidate law

- One coherent claim normally has one branch, worktree, candidate, and PR.
- A local edit or local commit is an unpublished candidate and counts as zero repository delivery. Delivery begins when the branch and PR are reachable; the claim becomes landed only after protected merge and becomes terminal only after acceptance reconciliation.
- Do not create rival implementations merely to manufacture parallelism.
- Multiple writers may contribute genuinely disjoint pieces only through one integrating candidate owner.
- Do not inspect sibling worktrees or reserve files, crates, APIs, or semantic surfaces.
- A behind-only branch needs no action. Unrelated movement on `main` does not require a rebase, restack, force-push, or broad re-proof.
- A status helper's `BEHIND` observation requests integration judgment, not branch movement. Identify a material reason under the next rule before updating; retain Draft or running-check waits and reuse unaffected proof. Follow the recommendation into per-PR packets and board findings/dispositions so another projection cannot turn the observation into branch-update authority.
- Rebase or update only for an actual content conflict, changed explicit prerequisite, material combined-tree failure, or repository policy that explicitly applies to this candidate.
- Before repairing a conflict, first determine whether the conflicting upstream change already satisfies or supersedes the claim.
- If the published head was externally advanced past the expected candidate SHA, adopt the advanced head as the candidate of record only after diff verification: inspect the new commits and diff and refresh the affected review dimensions. Never force-push over an externally advanced head, and never merge a SHA that differs from the reviewed head without re-verification. This creates no reservation, lease, lock, or sibling-monitoring surface.

# Merge law

Ordinary `ripr-swarm` development PRs use protected squash merge. The squash result is the integration object; the branch's age or distance behind `main` is not a defect by itself. Exact history-preserving source-integration transactions are a separate controlled path and must follow their governing issue rather than this ordinary squash rule.

# Release-scope law

- Pin release membership to the exact immutable head SHA, ancestry, and release manifests.
- Treat the reviewed immutable pin receipt as the sole membership authority: qualification, source preflight, and finalization consume it unchanged. Ordinary `main` or swarm movement never repins or changes membership; repin only after a release-invalidating exact-candidate qualification or source-preflight failure, with an explicit superseding receipt.
- Never close, draft, lock, relabel, retarget, or otherwise mutate an unrelated PR to freeze release scope; unrelated PRs stay open and may evolve.
- A post-pin merge does not retarget the release. Close only this selected PR for its own evidence-backed terminal disposition; never close-now/reopen-after-release.

# Proof and review currentness

Track currentness by dimension rather than treating every SHA change as total invalidation:

- production implementation;
- test stimulus;
- test oracle;
- public claim;
- generated relationships;
- golden drift inherited from a main change;
- conflict resolution;
- integration basis;
- candidate head identity.

Refresh only the dimensions changed by the latest edit. Unrelated movement on `main` invalidates nothing by itself. A current-head review that covered only comments or CI is not a substitute for `review-pr`'s semantic-owner, oracle, contract-parity, platform, and exact-head evidence pass.

# Useful fan-out

The owner normally inspects authority, tests, correctness, security, compatibility, product behavior and platform semantics through directed review in its main context. Optional in-session subagents may inspect a bounded question; an observational step does not make that step permanently read-only. One writer integrates accepted repairs. A delegated writer receives the candidate-owned worktree and is the only mutator until handback. Conflicting reports must be resolved against canonical source and actual behavior before publication.

# Valid exits

- `PR_MERGED`
- `PR_IN_FLIGHT`
- `WAITING_REQUIRED_CHECKS`
- `WAITING_EXTERNAL_REVIEW`
- `WAITING_INTEGRATION_PROOF`
- `PR_CLOSED_WITH_DISPOSITION`
- `REPAIR_REQUIRED`
- `REVIEW_INCOMPLETE`
- `EXTERNAL_BLOCKER`
- `NEEDS_OWNER_DECISION`
- `NOT_ESTABLISHED`

A remote-owned wait yields to the goal loop; it does not keep the root polling unchanged state.
