# Merge flow for swarm PRs

## Live route and October 21 target

**Live order: label PR Result -> final published-head review -> native
enqueue -> required queue run -> GitHub's protected squash.** The native queue is
active and landing PRs: [#14710 entered the queue on November 14, 2026 and landed
through it on November 15](https://github.com/EffortlessMetrics/ripr-swarm/pull/14710).
Direct expected-head squash is refused
([#14247](https://github.com/EffortlessMetrics/ripr-swarm/issues/14247)); the old
no-queue and conditional-activation prose below is retained only as history.

Steven selected native queue-time qualification on October 21, 2026 under
[#4984](https://github.com/EffortlessMetrics/ripr-swarm/issues/4984#issuecomment-6308919863).
That target is now live; it does not weaken review, proof, protected squash, or
separate release authority.
Since #9106, `.github/workflows/routed-rust.yml` also subscribes to
`merge_group` (`checks_requested`) so the required `Ripr Rust Small Result` can be
earned once per queue entry on the exact queued merge commit (see
[CI](CI.md#merge-queue-request-cutover)). Admission is per constituent PR in
`merge_group.base_sha..merge_group.head_sha` (#8082): every constituent commit
must form a linear single-parent squash chain, bind to its live PR head and
queue entry, pass candidate/cut/review/thread admission, and belong to the
base repository before hosted product jobs are allocated. The explicit
`merge-ready` label requests the PR Result: the protected-base capability
selects H admission or bootstrap full qualification as described below.
Manual main qualification remains full. Ordinary main/master product replay is retired;
[the landed observer](CI.md#main-health-sentinel) reads exact native G=M proof. The branch summary names
`Ripr Rust Small Result` (application 15368); a complete current enforcement
readback is still required before changing settings. A file or issue edit does
not install new protection.

The installed `merge-ready` label requests the PR Result; Ready alone requests
nothing, and neither one enqueues the PR. After reviewing those results and the
current findings, use the native queue procedure below. Do not treat either state
as permission to skip checks or merge directly. Current user rulings and controller
decisions supersede older no-queue target prose; source, rehearsed, active and
accepted remain separate states.

## Who owns the change

Development publication, updates and review use no Actions workflow after the
#4842 auxiliary-trigger retirement. Label cutover and hosted App activation remain
open. Main replay is retired with current H admission and full G protection, opportunistic caches and
mandatory cold recomputation; no recurring warmer is introduced (#7827).
See [the event inventory](CI.md#development-events-and-retained-bootstrap-route).

The existing native Actions job remains the required H/G producer. Each owner
requests `merge-ready` for the selected, source-reviewed candidate, inspects the
phase-labelled Result and makes the final integration judgment before enqueue.
The native H/G phase split below removes duplicated H product execution after
its protected-base generation lands; it retains the label interface. Later
publisher or control-profile work is not a prerequisite for this bounded change.

### Native H admission and G qualification

The two phases use the same required context and native Actions job lifetime:

| Subject | Phase | Required work |
| --- | --- | --- |
| Ordinary labelled H, with protected-base `native-h-admission-v1` | `admission` | Exact-head candidate/cut/scope admission, current source review, live PR/review/thread checks and same-run/attempt/succession checks. No Rust, docs-gate or extension product jobs. |
| H based on a trusted bundle without the capability | `qualification` | Existing full selected PR qualification. This includes the enabling PR itself. |
| Actual native G | `qualification` | Existing selected hosted gates and both test shards, or the docs gate, plus applicable extension proof and final constituent currentness checks. |
| History-sync H or allowed manual main request | `qualification` | Existing full qualification and all route-specific authorization/composition checks. |

The capability is an output of the existing hash-verified admission action,
checked out from P's immutable first parent for PRs and G's base for queue runs.
The candidate action does not activate its own H shortcut. An absent capability
keeps full H; an unknown nonempty capability refuses. Unknown or missing proof
phases also refuse. Mechanical relocation may use H admission, but its G still
needs the full selected product proof and exact typed relocation evidence.

**Activation precondition:** before landing this source generation, revalidate
that active ruleset
[`18845973`](https://github.com/EffortlessMetrics/ripr-swarm/rules/18845973)
applies to the current protected `main` branch, requires the native merge queue
with `grouping_strategy=ALLGREEN` and `Ripr Rust Small Result`, and grants no
bypass of those requirements. The November 30, 2026 readback established
default/main targeting, ALLGREEN queue enforcement, the required Result and an
empty bypass list; retain the fresh readback with the activation evidence.

ALLGREEN requires each queued prefix to earn its own required G Result; an
incremental docs-only tail does not qualify an unproved Rust prefix. HEADGREEN
is outside this activation claim.

[GitHub aggregates applicable rulesets and branch protection](https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/managing-rulesets/about-rulesets#about-rule-layering),
so additional protections cannot weaken this verified enforcement floor. The
complete set of additional requirements is not established: this integration
does not support the branch-rules union endpoint and cannot read classic branch
protection with its current access. Continue to satisfy any additional
requirements GitHub enforces through the ordinary PR and native queue route;
this evidence does not claim a complete settings inventory.

The workflow does not acquire admin permission or read settings on every run.
No new result publisher, credential, permission, required context or ruleset is
introduced. The existing read-only token still reads repository metadata.
No development event or main-push subscription is added; `push` remains only
the pre-existing non-subscribed compatibility case in the phase/result controls.

An H admission green proves metadata eligibility for that request; it does not
prove P or G product behavior, authorize a direct merge, or attest a landed M.
The observer continues to accept exact native G=M proof only. This change
preserves the installed caller trust boundary: a candidate-controlled workflow
can already modify the native Result producer. It does not establish protected
workflow-source enforcement merely because GitHub Actions issued the check.
Final review/currentness reads are still not an atomic lock against a finding or
withdrawal after the last read. Reconcile actual M if landing wins that race.

**Ordinary-route acceptance:** first qualify and land the enabling candidate
through its full H and full G runs. On the next eligible ordinary candidate,
record H, P, the trusted base, run/attempt, reported generation and `admission`
phase; confirm all product jobs are skipped and the Result is the expected
native check. Measure request-to-Result time against the five-minute target,
including runner wait separately. Before enqueue, recheck exact head and current
review; then inspect the actual G's full selected portfolio and final Result,
and read back protected M. Retain failures, cancellations and retries in the
cost denominator. Source controls alone do not establish hosted timing, check
attachment or an actual landing. It establishes neither the older <=20-minute
elapsed active-qualification objective nor the newer <20 total raw runner-minute
objective per accepted submission/stack, including H, G/prefixes, preparation,
failures, cancellations and retries.

**Rollback:** pause new admissions, restore the trusted bundle/caller to full H
qualification and verify that behavior before any separately authorized removal
of queue enforcement. Reconcile in-flight requests pinned to older bases and
their cached admission Results; do not leave any cheap H success as sufficient
protection for a direct landing. No settings change belongs to this source PR.
Retain ALLGREEN until any separately authorized replacement has its own
qualified scope/protection design; restoring full H alone does not establish
compatibility with HEADGREEN.

### Explicit ordinary PR dispatch support

The same routed workflow also supports an explicitly selected ordinary PR
through `workflow_dispatch`. This is support for the label retirement, not the
retirement itself: `pull_request:labeled` remains installed, including its
existing full history-sync proof. Do not request both interfaces for one
candidate. The ordinary mode refuses a `history-sync` subject. The separate
full-history interface below preserves that proof. Removing the label
subscription still requires its native acceptance and reconciliation of older
live consumers; qualification does not grant history-preserving landing
permission under queue-only enforcement.

Use this interface only after the protected main admission bundle advertises
`native-pr-dispatch-v1` as well as `native-h-admission-v1`, and the exact selected
H contains this dispatch schema and the cross-interface succession guard. An
older H does not acquire new workflow code merely because main has it. Preserve
the legacy route during this transition or reconcile that specific prerequisite;
unrelated main movement is not a reason to restack or repeat proof.

After source review of the selected exact head, dispatch on its same-repository
PR branch, supplying the current PR number and full reviewed H:

```bash
gh workflow run routed-rust.yml --repo EffortlessMetrics/ripr-swarm --ref BRANCH \
  -f mode=pr-admission -f pr_number=NUMBER -f expected_head=FULL_REVIEWED_HEAD
```

The PR must remain open, non-Draft, labeled `merge-ready`, on that branch/head,
and target this repository's main. The label is eligibility metadata for this
interface; the dispatch is the request. The native workflow SHA and ref must
match H and the selected branch. Admission obtains its executable bundle and
capabilities from an independently resolved immutable protected-main B, never
from candidate H. Missing/unknown capabilities, a changed head/ref, missing
review, unresolved threads, cut refusal or withdrawn readiness refuse the
request. An admitted ordinary H allocates no product jobs; actual native G
still needs its complete selected qualification before protected landing.

Record the returned native run identity and verify `event=workflow_dispatch`,
this workflow path, H, branch, `PR admission NUMBER FULL_REVIEWED_HEAD`, attempt
and the native Result check. If a client does not return the run ID or the
write response is uncertain, reconcile the native same-workflow/H dispatch
inventory before any retry. A green from another invocation or an older attempt
does not replace that readback. Observe both the exact run's final conclusion
and its Result; cancellation is not qualification.

Same-head succession reads every installed PR request interface. A newer matching request revokes
an older invocation even if the successor fails or is cancelled. Native branch,
workflow and request-class bindings exclude another PR branch, ordinary label
metadata and main maintenance. Explicit dispatch concurrency uses the native
ref, not the unvalidated PR-number input. Its group does not immediately cancel
legacy jobs in another group; retain any overlap in the cost denominator. The
existing candidate-controlled workflow and final-read race limitations above
remain; this support adds no independent publisher or atomic revocation fence.

### Explicit full history-sync dispatch support

Use `mode=history-sync` only after protected main advertises
`native-history-sync-dispatch-v1` alongside the ordinary dispatch/admission
capabilities and the reviewed H contains this complete interface. A historical
head does not acquire the workflow schema or product judges when main moves.
Its owner must reconcile that specific prerequisite and review the resulting H.
Keep the legacy label subscription until the replacement has native proof.

```bash
gh workflow run routed-rust.yml --repo EffortlessMetrics/ripr-swarm --ref BRANCH \
  -f mode=history-sync -f pr_number=NUMBER -f expected_head=FULL_REVIEWED_HEAD
```

The open, non-Draft, same-repository PR must target main and retain both
`merge-ready` and `history-sync`. The existing source declaration, privileged
history-label actor and current admin/maintain role, claim, cut and review
conditions still apply. The explicit dispatch requests proof; labels remain
live eligibility and authorization metadata.

Here S is the declared source, D is the declared historical destination base,
B is the independently resolved current protected main, and H is the reviewed
head. Admission reads GitHub's actual `refs/pull/NUMBER/merge` P and tree T,
requires ordered parents `[B,H]`, and freezes one subject. The native dispatch
workflow/run remains H. Gates, both Rust shards, their verifier and extension
e2e check out P; their receipts name the actual checkout. Markdown-only net
diffs still receive full history qualification. The original B matcher judges
P, generation-pin claims use H against its fork with B, and no judge substitutes
a moving `origin/main` or a newly constructed merge.

The existing live witness binds S/D/B/H/P/T and the exact privileged label event.
The final Result re-reads it, the native merge ref, source review and eligibility,
and requires the same canonical subject plus all full-proof children. A changed
head/base/composition or removed/reapplied authorization needs a fresh request;
the witness is readback, not an atomic landing lease. Only the existing
diff-scoped PR-evidence family records `not_applicable:history_sync:H`; all other
proof remains required. An ordinary, main or queue request cannot use that record.

Read back `event=workflow_dispatch`, this workflow path, exact H/branch,
`History sync NUMBER FULL_REVIEWED_HEAD`, native run/attempt and its Result.
Reconcile the native inventory before retrying an uncertain write. Newer
matching legacy, ordinary or history requests revoke the older request even
when the successor fails or is cancelled. Preserve the separately recorded P/T
and witness with that native H receipt. This is full qualification of P, not
a native merge-group G=M receipt or seed-producer authority.

The history-preserving landing remains a separate owner-controlled decision.
This interface neither enqueues the sync into the squash queue nor permits a
direct merge, protection exception, settings change or release action.

### Full manual main qualification

Full manual main qualification now names its mode and supplies no PR inputs:

```bash
gh workflow run routed-rust.yml --repo EffortlessMetrics/ripr-swarm --ref main \
  -f mode=main-qualification
```

Missing/unknown mode, tags and unbound branch dispatches refuse. Full main and
G proof keep their current children and permissions. Before retiring labels,
observe a valid native H dispatch, the expected native check attachment, stale
and superseded-request refusal, full G proof and protected M. Source controls
establish none of those hosted observations or a timing/cost saving by themselves.

The PR's owning lead carries review, repair, qualification and landing through
the applicable protected route without asking for routine repo permission again.
One writer owns each candidate through its authorized issue-to-merge outcome,
with evolving directed review stages inline in the main context. Optional
in-session subagents and advisory bots (for example `ub-review`; see `CI.md`) add evidence; they are not mandatory
reviewer identities or substitutes for owner review. Preserve actual required
reviews and checks. Routine repairs, evidence comments and finish-through do
not require parent payload approval; coordinate actual overlapping writers and
consequential changes. Do not
force-push another writer's branch, start a competing repair or make a second
candidate merely to keep an agent occupied.

Before final authorization:

1. Inspect the exact published head, focused proof and the intended acceptance.
   Complete substantive review from useful different angles and record its
   source identity, findings and evidence-backed dispositions.
2. Read submitted reviews, ordinary Conversation comments and all unresolved
   inline threads, including outdated ones. Reply with the repair or refutation,
   resolve only addressed threads and read back the resolution. A quota response,
   missing review or automatic addressed label is not a clean review.
3. Reconcile product fit, scope, dependencies, current main and any material new
   finding. A clean earlier review does not suppress later valid findings.
4. Preserve actual native enforcement. Administrative permission is not permission
   to bypass a required check. Settings cutover has its own qualified apply owner.

Useful review and local evidence can be complete before future hosted proof
exists. Missing future CI must not make requesting CI circular. Conversely,
source review is not a claim that required execution already passed.

## Installed label-request procedure

`Ripr Rust Small Result` is requested by applying `merge-ready`. Ready is review
state, not the request. Other labels produce `Merge-ready Nonrequest`, not the
required result.

- Open Drafts early and use the shared
  [Draft to Ready handoff](PR_AUTOMATION.md#draft-to-ready-handoff).
- For changes to the evidence-promotion corpus or analyzer cache schema, run
  `cargo xtask check-evidence-promotion-honesty --pre-label <PR> <target-branch>`
  from a trusted development checkout with `origin` pointing to the base repository.
  This uses the local `xtask` build. A fresh checkout incurs its usual first build. Compare
  the printed head with the reviewed commit. The command checks every report
  against the schema and historical pins in the published merge tree. It refuses
  a missing merge ref or parents that differ from the observed target and PR head.
  On refusal, refresh the composition or genuinely recapture the named reports on
  the updated branch, then rerun before labeling. Repeat after a rebase. The
  hosted PR and queue jobs still run the full honesty gate on their own trees.
- Apply lane-selecting labels such as `full-ci` before `merge-ready`.
- A push after a request needs affected review/proof refreshed. Inspect current
  request and run state before any new request, using the shared handoff. Preserve
  a current-subject in-flight run; reapplying the label cancels it.
- Unbound branch/tag dispatch of `routed-rust.yml` remains refused (#5394).
  The [explicit ordinary PR interface](#explicit-ordinary-pr-dispatch-support)
  requires its installed protected-base capability and support at the selected
  H; preserve the label route for older heads and history-sync.
- Inspect the real check results and current findings, make the final integration
  judgment, then enqueue the exact reviewed head. GitHub performs the protected
  squash after successful queue qualification. Use the
  [enqueue interface](#enqueue-interface) below. Never arm auto-merge as a wait,
  and never use the refused direct expected-head squash route (#14247).

In the qualification phase, the docs-only route requires positive surface
classification and the actual docs gate. Admission-only H defers that proof to
G. Skipped work is never described as executed product proof.
Main being red does not justify repeating known-failing broad work; identify the
existing incident/repair owner and preserve unrelated candidate evidence.

## Native queue landing procedure

```text
cheap development / Draft publication
-> focused proof + substantive review + joined repairs
-> apply merge-ready and inspect the current PR Result and its proof phase
-> exact-head product/scope judgment and conditional merge authorization
-> native enqueue
-> one expensive required qualification on current merge-group G
-> GitHub queue-driven protected squash if required conditions remain satisfied
-> cheap landed M reconciliation
```

Enqueue authorizes automatic landing if proof succeeds; it is not a neutral
request for tests. All expected source changes and material review dispositions
belong before it. The owner still handles ejection, new findings and final
readback. No resident polling worker is needed while native CI owns the wait.

Keep H (reviewed head), P (historical PR synthetic merge), G (native queue
composition) and M (actual landed commit/tree) distinct. A green P does not prove
compatibility with a later base. Bind G to its base, ordered constituent heads,
actual checkout/tree, selected proof, trusted producer and run/attempt. Squash
changes commit identity; reconcile the corresponding tested and landed tree.

GitHub requires required contexts before enqueue and again on G. Cheap PR
admission is activated by the protected-base capability after queue-only landing
is enforced and verified. Never emit unconditional/skipped required success or
allow cheap admission to authorize a direct merge. Recheck current review and
eligibility before G's final required result; unchanged H can acquire a blocker.

Start native canaries with build concurrency 1, one-entry landing, squash and
all entries required to pass. These are bootstrap settings, not a universal
throughput ceiling. Merge limits do not batch builds. Tune from measured first-G
pass rate, invalidations, queue age, capacity and cost per accepted change.
The older <=20-minute complete-active-qualification objective measures elapsed
time; report queue delay separately. The newer economics objective is <20 total
raw runner-minutes per accepted submission/stack, including H, every G/prefix,
preparation, failures, cancellations and retries. These are different measures;
neither a fast metadata result nor one green G establishes the whole-stack cost.

### Enqueue interface

A session with the native route enqueues there (the GitHub UI or the GraphQL
enqueue mutation). A session limited to REST, such as a cloud thread session,
has no native enqueue call. Steven ruled on November 21, 2026:

> Cloud threads may enqueue swarm PRs with the auto-merge call once they're
> green and reviewed on the exact head.

The call is:

```bash
gh api -X PUT repos/EffortlessMetrics/ripr-swarm/pulls/<n>/ccr/auto_merge -f merge_method=squash
```

A session authorized to enqueue the PR and holding GraphQL access, such as a
local `gh api graphql`, uses the native mutation instead. It takes the pull
request's node id (`gh pr view <n> --json id --jq .id`) and binds the entry to
the reviewed head:

```graphql
mutation($prId: ID!, $head: GitObjectID!) {
  enqueuePullRequest(input: {pullRequestId: $prId, expectedHeadOid: $head}) {
    mergeQueueEntry { id position state enqueuedAt }
  }
}
```

```bash
gh api graphql -F query=@enqueue.graphql -F prId="<pull request node id>" -F head="<full reviewed head sha>"
```

On November 23, 2026 a local session signed in as the repository owner found
both REST auto-merge paths answering `404 Not Found`: `pulls/<n>/ccr/auto_merge`
above, and the same path without `ccr/`, `pulls/<n>/auto_merge`. The PR stayed
unarmed and no `added_to_merge_queue` event appeared, so there was nothing to
disarm. The mutation above enqueued that PR (#15773), which then landed through
the queue. The cause of the 404 was not established. The readbacks below apply
to either call.

The call is an enqueue, never an armed wait. Read all of these back on the
exact reviewed head immediately before issuing it:

1. `Ripr Rust Small Result` and every other required result have completed
   successfully on that head. Queued, running, missing or earlier-head results
   do not count.
2. The final `REVIEW_READY` marker review for that head is posted and admits
   (see [review marker](#review-marker-read-by-admission)). A source-only
   `SOURCE_REVIEW_READY` attestation admits qualification but is not the final
   review, so it does not satisfy this condition.
3. The head is unchanged since that review, the PR has no conflict, and no
   review thread or material finding is open.
4. When the PR adds or changes a file under `fixtures/*/expected/`, its
   qualification is still current against the rendered wording on `main`. A
   clean merge state does not show this. Every human golden carries the shared
   legend and state lines, so a wording change that lands on `main` after the
   PR's `Merge-ready request` run leaves the PR's new goldens out of date
   while the PR still reads green and mergeable. Such a PR is ejected in the
   queue at `Golden and fixture contracts`, and the ejection rebuilds every
   entry behind it. Compare the two times:

   ```bash
   gh api "repos/EffortlessMetrics/ripr-swarm/commits?sha=main&path=crates/ripr/src/output&per_page=1" --jq '.[0].commit.committer.date'
   gh api "repos/EffortlessMetrics/ripr-swarm/actions/workflows/routed-rust.yml/runs?event=pull_request&head_sha=<full reviewed head sha>&per_page=100" --jq '[.workflow_runs[] | select(.display_title | startswith("Merge-ready request "))] | max_by(.created_at) | .created_at'
   ```

   The second read is scoped to the routed workflow and the head, so other
   workflows' runs cannot push the request off the page. An empty answer means
   no qualification was read, which is not a pass.

   The comparison only rejects. A run that is later than the commit is
   necessary and proves nothing about the tree that run checked: the gates
   job's `Prepare fresh base merge for goldens` step re-merges onto the current
   base, but it falls back to the original checkout with a warning when the
   fetch or the merge preview is unavailable. Read that step in the run before
   relying on it. The comparison also sees only `main`. A PR that is already
   in the queue ahead and changes `crates/ripr/src/output` (#16468 on November
   28, 2026) is not on `main` yet, and the group composes it under yours: when
   one is queued, wait for it to land and compare again.

   If the commit is later than the run, do not enqueue. Dispatch the hosted
   formatting-only re-bless for the PR (`goldens-rebless.yml` on `main`, input
   `pr`), or merge `main` and re-bless locally. When that produces a new head,
   review and qualify it. When it finds no drift it pushes nothing, and the
   older run still does not cover the newer wording: remove and reapply
   `merge-ready` for a fresh run on the unchanged head. On November 27 and 28, 2026 the wording changes #16429 and #16460 left
   about 29 open PRs with out-of-date goldens; #15496 entered the queue on a run
   from before them, and six groups of one wave reported its drift.

With every requirement already met, GitHub places the PR in the queue at once.
Do not issue the call while a required result is pending so that the PR lands
later on its own: that is the armed wait this route excludes, and a finding
that arrives during the wait would not stop it. Read back that the PR entered
the queue. The queue entry itself is a GraphQL field; over REST, read the PR
timeline for an `added_to_merge_queue` event later than the call
(`gh api "repos/EffortlessMetrics/ripr-swarm/issues/<n>/timeline?per_page=100&page=<k>"`).
The timeline is oldest first and paged, so read through the last page; the
first page of a busy PR does not hold recent events. If the PR shows auto-merge
armed without that event, a requirement
was not met: disarm it with `-X DELETE` on the same path, verify the readback,
and reconcile before trying again.

To withdraw a PR that is already in the queue, for example when a material
finding arrives after enqueue, a REST-only session has no dequeue mutation. Use
two calls in this order:

```bash
gh api -X DELETE repos/EffortlessMetrics/ripr-swarm/pulls/<n>/ccr/auto_merge
gh api -X POST repos/EffortlessMetrics/ripr-swarm/pulls/<n>/ccr/convert_to_draft
```

The first call disarms auto-merge so nothing re-enqueues the PR; the second
removes the queue entry, because queue membership does not survive a
conversion to Draft. Read back `"draft": true` on the PR and, on the last page
of the PR timeline, a `removed_from_merge_queue` event later than the most
recent `added_to_merge_queue`; an earlier withdrawal's event does not count.
The removal event can trail the conversion by several minutes: on #16039 the
conversion was recorded at 05:56Z on November 22, 2026 and the removal at
06:02Z. Until it appears, the withdrawal is not confirmed. A queue run that has
already merged the PR cannot be withdrawn this way; check for a `merged` event
first.

With the auto-merge request deleted, nothing is left to put the PR back in the
queue when it returns to Ready. That step was not part of the #16039 receipt,
so read the timeline once more after marking Ready. After the repair, the
review, qualification and enqueue conditions above apply again on the new head.

The ruling covers `ripr-swarm` only and changes no setting, required check or
release authority.

### Review marker read by admission

`Admit PR Candidate` runs for the label request and for every queue constituent,
and it parses review bodies
([CI source-review semantics](CI.md#merge-queue-request-cutover)). For a
`COMMENT` review to admit:

- Write the first line as the bare marker, `SOURCE_REVIEW_READY` or
  `REVIEW_READY`. The script accepts only a narrow set of tails after it, and a
  first line such as `SOURCE_REVIEW_READY for head <sha> (...)` has been
  refused, so do not rely on a tail.
- No later line states a disposition. A line states one when it carries a
  `disposition` field label (the last field of the `review-pr` record does), or
  opens with or consists of a state token such as `REVIEW_INCOMPLETE` or
  `REPAIR_REQUIRED`; fenced text is scanned for any state token. A state word
  quoted inside ordinary prose is narration and is not read, but the boundary
  is the grammar in `CI.md`, not intuition. The reliable form is an inspection
  record in prose without those tokens, with any structured record in a
  Conversation comment.
- Every agent session posts as the same login, and admission reads the latest
  review per login. A later refusing review supersedes an earlier admitting one
  on the same head, so a well-meant follow-up record can break an admissible PR.
  Post follow-up evidence as a Conversation comment, or post a plain marker
  review after it.

`.github/actions/pr-candidate-admission/review_disposition.py` is the authority
for this, with its cases in
`tools/repo-policy/tests/review_disposition_admission.rs`. Check a PR before
labelling or enqueueing; exit status 0 admits. Hosted admission runs the script
from the trusted base, so run the base copy here too. The command receives a
GitHub token and must not execute a candidate branch's version of the script:

```bash
git fetch origin main
base_copy="$(mktemp -d)/review_disposition.py"
git show origin/main:.github/actions/pr-candidate-admission/review_disposition.py > "$base_copy"
GH_TOKEN=$(gh auth token) python3 -I "$base_copy" \
  --repository EffortlessMetrics/ripr-swarm --pr <n> --head <full head sha>
```

Exit status 0 means a readiness carrier admits. It does not distinguish the
source-only marker from the final one; read the review itself for that.

A refused label-request admission is repaired by fixing the review, then
removing and reapplying `merge-ready` for a fresh PR Result on the exact
head. A refused queue constituent is different: the entry is ejected, relabelling
does not start a merge-group run, and the PR is enqueued again after the review
is repaired and the current PR Result is confirmed (see
[qualification recovery](agent-context/convergence-runbook.md)).

### Result refused at the eligibility recheck

`Ripr Rust Small Result` re-reads the PR after the child jobs finish. A failure
whose error line reads `eligibility recheck refused at stage
review_decision_and_threads` came from that read, not from the Rust jobs. The
stage refuses when any review thread on the PR is unresolved, including bot
threads and outdated ones, when the review decision is `CHANGES_REQUESTED`, when
the head moved, or, in a queue run, when the queue entry no longer matches. A
failed or malformed GraphQL read reports the same stage, so the stage name
alone does not prove a review blocker: read the PR's threads and review
decision before concluding. In a merge group the recheck walks every
constituent but the error line names the tip PR, so the refusing PR may be an
earlier constituent. The usual case is a bot reviewer's threads opened after
the request and still open when Result ran.

On historical runs, do not diagnose it from the routing summary. `runner_query_http` `401` with
`reason=runner_api_failed` records only that the self-hosted runner inventory
query was refused and routing fell back to the GitHub-hosted leg; the workflow's
own warning says the PR is not red for that.

To repair: answer and resolve the threads and confirm the head is unchanged.
Then start a fresh run by the route that produced the refused one. For a
`merge-ready` PR run, remove and reapply the label, but not while a current-head
run is queued or running. For a merge-group run, enqueue the PR again;
relabelling requests the PR Result; only enqueue creates a new merge group.

The `admission_binding` recheck compares the admitted request with the current
run ID and attempt (`routed-rust.yml`, `EXPECTED_REQUEST`; #8858). Re-running
only Result with admission output from an earlier attempt fails this comparison.
If admission also runs again, it can emit a binding for the new attempt, so
attempt binding alone does not make every rerun fail. The current review, head,
thread and request-succession checks still apply. For normal recovery, use the
fresh-request procedure above.

To prevent it: after publishing or pushing, give the bot reviewers about five
minutes, disposition and resolve their threads, and only then apply
`merge-ready`. `Admit PR Candidate` reads the live threads when its step runs,
shortly after the request, and refuses the run there if any is unresolved,
naming them; if that read fails it only warns and leaves the decision to the
recheck. A thread opened after that read is not seen until Result, so resolve
it before the child jobs finish; one still open at the recheck costs the whole
run.

## Existing implementation owners and cutover order

Keep #8082's existing caller owner and the landed #8890/#8327 request work.
Do not overwrite their branches or recreate their completed slices.

| Seam | Existing owner | Queue-specific work |
|---|---|---|
| Subject and trust | #4836 / #8082 | Replace PR-only assumptions with actual G identity and verified constituent admission; preserve source/control separation |
| Review and request | #4985 / #4986 / #8157 | Exact-H admission and pre-enqueue final judgment; late finding/head-change withdrawal; no repeated expensive PR run |
| Portfolio/event perimeter | #4987 / #4841 | One applicable G transaction, conservative selectors, required child completeness; retire duplicate broad callers only after replacement proof |
| Cache and settings | #7827 / #4832 / #4834 / #4838 | Cold fixture/dependency preparation, safe cache writer, reviewed live enforcement apply/readback and rollback |
| Native acceptance | #4840 / #4842 | Actual enqueue -> G proof -> protected M; failed composition, ejection, restoration and fresh-session continuation |

Sequence the rollout:

1. Record the complete live enforcement union, protected producers, active runs,
   current source and cache authority. Do not infer them from settings YAML.
2. Stage the G producer under a non-required rehearsal identity. Admission,
   docs-only selection, `full-ci`, fork trust and PR evidence currently consume
   PR fields; an added event alone cannot adapt them. Group scope is the union
   of applicable constituent and integration risks, not one guessed PR number.
3. Prove every required G result, negative controls and frozen-source review.
   Full legacy PR qualification was kept during the bounded queue bootstrap.
4. Apply/read back queue enforcement through #4838. Demonstrate an actual native
   queue transaction before changing protected PR success to cheap admission.
5. Retire the remaining duplicate label and child routes coherently. The bounded
   main-push retirement keeps current H admission, full G authority, cold
   recomputation and cheap landed observation. Distinct incident/deep/release obligations remain.
6. Observe a real operating cohort before declaring economics or adoption accepted.

Rollback restores and verifies full PR qualification before queue-only protection
can be removed. Pause new admissions and reconcile in-flight work first. Never
leave cheap admission as the only protection for a direct landing.

The #9015/#9034 interaction is the semantic-composition falsifier. The #8861
fixture failure is also a dependency-preparation problem: a warm cache containing
an old fixture pin can hide it even on current G. Preserve the existing repair
owner and prove declared fixture preparation from a cold dependency state; do not
repin audited fixture authority merely to follow the workspace's cache contents.

## Mechanical test-relocation route

Moving an inline `#[cfg(test)] mod NAME { BODY }` to its out-of-line file
(#15193) de-indents every line, so a relocation PR is all deletions plus
additions and exceeds the ordinary 160-file / 3,700-line cap without changing a
token of Rust. Admission honors a verified relocation instead (#15217):

```text
Mechanical relocation: inline-cfg-test-v1
```

With exactly that body line, `candidate_admission.py` reads every changed file
at the PR's merge base and exact head and hands them to
`.github/actions/pr-candidate-admission/mechanical_relocation.py`, read from the
trusted bundle. The verifier re-derives the relocation from the base and admits
only a head that matches it:

- each changed owner under `crates/ripr/src` or `crates/ripr-contract/src` is
  byte-identical to the base with relocated module bodies replaced by `;` (and,
  for a module whose name is neither `tests` nor `*_tests`, a
  `#[path = "<stem>/<name>_tests.rs"]` line relative to the owner's directory);
- an owner that another file loads through `#[path]` or `include!` (listed in
  `policy/relocation-indirect-owners.txt`, read from the base and kept current
  by `indirect-owners --check`, which also fails on any load form it cannot
  resolve to one plain literal and on any unreviewed published-source
  `macro_rules!` that shadows a comma-neutral macro) resolves plain `mod name;`
  children from its loader, so each of its modules instead moves beside it
  under `#[path = "<stem>_tests.rs"]` (`<stem>_<name>.rs` for a `*_tests` name,
  `<stem>_<name>_tests.rs` otherwise): rustc resolves an out-of-line `#[path]`
  relative to the directory of the file holding the attribute, however that
  file was loaded;
- each added file is the Rust-resolved file of one relocated module and carries
  its body token for token (multi-character operators are single tokens, doc
  comments stay in place as tokens, non-ASCII identifiers are single tokens and
  other non-ASCII outside strings and comments refuses) and its comments
  unchanged, between the same identifiers and literals and before the same code
  token. rustfmt may re-wrap lines, add or drop a trailing comma before a closer (not a 1-tuple's,
  and not inside macros other than the standard comma-neutral ones), and drop
  the braces of a one-expression closure body (whose opening `|` follows `=`,
  `(`, `,`, `move` or a similar non-operand token, so never a binary `|`) or
  match-arm block that ends its closure or arm and does not start with a
  block-like expression, a `m! { .. }` call or an attribute; relative
  `include_str!`/`include_bytes!`/`include!` paths are re-based to the new
  directory;
- `policy/inline-test-modules.txt` lowers one ceiling per relocated module, and
  every other path-keyed metadata file (traceability, allowlists) equals the
  base re-keyed by the transform's own rule: references to a moved test, or to
  a function defined only in the moved body, name the test file, a
  `.ripr/test_intent.toml` block's `path` follows its `test` only when that
  function moved, an allowlist row moves only when its pattern left the
  owner, and an exact-count row (process and network allowlists,
  allow-attributes) whose pattern ends up in more than one file splits into
  one row per file with that file's count;
- an architecture exception keyed on the owner (`!OWNER` or
  `!cfg(test):OWNER`) gains a plain `!TARGET` row with the same reason for each
  moved module holding its pattern, since a moved body is wholly `#[cfg(test)]`
  content, and the owner row stays only while the owner still holds the
  pattern (a `cfg(test)`-scoped one that would both stay and move is refused,
  and so is a deny rule keyed on the owner itself);
  an `[[allow]]` block keyed by `path` follows its subject when that subject
  moved to exactly one module: the containing function of a no-panic entry,
  or every `process::exit(literal)` site of a CLI-exit pin; a path-keyed
  metadata file the diff leaves alone must need no re-keying;
- a module relocated under its own name (loaded through the transform's
  `#[path]`) adds exactly its target to `policy/relocation-indirect-owners.txt`,
  and no other relocation changes that list;
- every listed file's blob id is the hash of the head content read, so the
  listing and the contents describe one head.

Any other file, construct, rename or unreadable fact rejects, and the PR is
judged on the ordinary route with the reason in the admission detail. Refused
constructs: `file!`, `line!`, `column!` and `stringify!` (also as raw
identifiers), the location API (`::caller`, `.location(`, `panic::Location`),
`#[track_caller]`, any `path` attribute in the body
or on the module, a `use` that imports a location, include or comma-neutral
macro name, a `macro_rules!` of a comma-neutral name, a non-test cfg, and in
the owner a location construct after the first relocated module (every later
line moves up), and a moved module that runs proptest while its owner has a
tracked `proptest-regressions/<rel>.txt` seed file whose records are not all
at the target's seed path yet (the copy lands first, in its own PR). Residual the verifier
cannot see: another file that reads an owner's source with `include_str!` and
asserts on its test text (`include-readers <owners>` lists them, and `apply`
prints each one for review); a moved test that skips its own owner by path
(`apply` prints each moved string literal naming the owner's file); a macro defined in another
file (or a glob-imported dependency macro) that expands to `line!()` or
`proptest!` (whose seeds then key on the moved file) or shadows a comma-neutral
name (a `#[path]` inside inline modules resolves under every
prefix of their names, and one on an inline module itself fails
`indirect-owners`); the required run still
builds and runs every test. A
validated relocation that would exceed the ordinary caps trades them for the
relocation ceiling of 400 files / 40,000 changed lines, and nothing else (a
smaller one is admitted on the ordinary route): claim identity, head freshness, competing candidates and the
hard cut still apply, and the required run still builds and runs every test.
Diff-scoped PR evidence is recorded `not_applicable:mechanical_relocation:<head>`
because no behavior changed; the Result accepts that record only for a
`mechanical_relocation_admitted` head. In the merge queue a relocation must be
its group's only constituent.

To produce one, run the same transform locally and check it before pushing:

```bash
python3 .github/actions/pr-candidate-admission/mechanical_relocation.py apply <owner.rs>...
python3 .github/actions/pr-candidate-admission/mechanical_relocation.py verify --base origin/main
```

## Historical history-sync route (source and swarm merges)

This section records the former interim history-sync profile under the
`merge-ready` label route (#12437). Queue-only enforcement is now active, so the
ordinary landing procedure above does not offer this true-merge route. History-sync
PRs require an explicitly authorized protection exception or a separately decided
route; a normal direct merge is not permitted.

The former profile was not a new pull_request-triggered CI lane: it rode the
merge-ready-requested run and added no workflow trigger. Queue landing now runs
product CI on `merge_group`; the explicit `merge-ready` request and manual
dispatch remain installed until the label route retires, and history-preserving
syncs and release transactions remain a
separate exceptional profile. Any successor must keep the S/B/H/G identity
binding, privileged authorization and typed diff-scoped
`not_applicable: history_sync` semantics described here.

Use it only for a history-preserving sync merge between
`EffortlessMetrics/ripr` and `EffortlessMetrics/ripr-swarm`: the source-to-swarm
sync, the swarm-to-source promotion, or a post-release back-sync. A true merge
cannot be split without losing the history it exists to keep, so it would
otherwise be refused as `qualification_scope_oversized`, and its diff is far
above the PR-evidence producer's changed-line guard.

The PR body carries the ordinary claim lines plus exactly one of each:

```text
History-sync source: EffortlessMetrics/ripr@<full 40-hex sha>
History-sync destination base: <full 40-hex sha>
```

Admission honors the route only when every condition holds; otherwise the PR
gets the ordinary route, and an oversized refusal says why the label was not
honored:

- the `history-sync` label is present and its latest label event is a labeling
  by an account whose role on this repository is `admin` or `maintain`;
- the request is a `merge-ready` pull_request event or the installed explicit
  full-history interface above (never a merge-queue entry), and head and base
  are this repository (no fork);
- the declared source repository is the other repository of the pair, and the
  source commit `S` exists there and is on (or is) its default-branch tip;
- with `H` the exact admitted PR head and `B` the declared destination base,
  `S` and `B` are both ancestors of `H`, `B` is an ancestor of the live base
  tip, and `S` is not reachable from `B`, so the PR genuinely brings in new
  source history. The shape of `H` itself is not authority: repair commits
  after the sync merge are expected.

The rust-gates job then binds the tested commit `G` (the pull_request merge
ref) to the same identities before it records anything: `G`'s parents must be
the base tip then `H`, `B` must be in that base tip, `S` must be in `H`, and `S`
must not already be in that base tip. A moved head, a base that already carries
`S`, or any unreadable ancestry fails the job.

A validated subject is admitted as `history_sync_admitted`, past the size caps
only. Claim identity, competing candidates, the hard-cut packet, unresolved
threads, Draft state and head binding still refuse as usual. Every gate still
runs: formatting, policies, clippy, goldens, fixtures, corpora, the full tests,
doctests, the extension e2e when selected, and the late eligibility recheck,
which also requires the `history-sync` label to still be present. Only the
diff-scoped PR-evidence producers (`ripr-pr` and its check, review comments,
impacted evidence, PR summary, annotations, and the schema sweep's PR rows) are
not run, because a sync merge is not one reviewable change. The PR evidence step
records `not_applicable:history_sync:<head>` instead, and `Ripr Rust Small
Result` accepts that record only for a `history_sync_admitted` admission of the
same head. Any other run that carries it fails.

The merge queue is never relaxed: a `merge_group` run keeps the squash-only
queued-commit rule, admission does not honor `history-sync` there, and a
two-parent queued commit is refused. A history-sync PR formerly qualified
through the pull_request-mode `merge-ready` request and landed as a true merge
commit, never a squash or rebase, bound to the qualified head `H`:
`gh pr merge <n> --merge --match-head-commit <H>`. That command belonged to the
pre-queue-enforcement profile and is not an alternative landing route now. With
queue-only enforcement active, a history sync needs an explicitly authorized
protection exception or a separately decided route (#4838, #4840); neither is
provided here.

## Conflicts, incidents and landing

A behind-only branch normally needs no update or unaffected proof replay. Resolve
real conflicts through the current writer with an ordinary history-preserving
main merge; do not blindly choose ours/theirs for source or generated evidence.
A future installed exact-base rule still applies until its qualified replacement.

GitHub issues, PRs, checks and queue entries carry shared state. A session-local
`/mnt/project-files/merge-queue/status.md` may be advisory but is not a required
shared coordination database or a substitute for live GitHub evidence.

A main-health incident has one integration owner. Parallel diagnosis may continue,
but ordinary queue admission pauses while the designated repair is qualified.
The health guard must admit that verified repair without granting a blanket
bypass or requiring already-green main. Record cause, current state, owner and
next transition on the existing incident.

After landing, read back M and the accepted candidate; verify the corresponding
tree and claim closure. A returned merge acknowledgment is not the readback.
An incidental post-merge compile can detect a fault but is not pre-merge
composition proof. Under #4984, the selected merge-queue-only qualification
direction supersedes the former one-hour-AND-ten-merges automatic main-health
target. Retain historical observations with their original subjects and scope;
they do not authorize routine full post-merge replay. Current installed workflow
and required-check obligations remain binding until verified cutover; this
document does not disable a workflow. Named incident, deep and release proof
retain their separate purposes and authority. Release synchronization into
`ripr`, packaging, publication and installed verification remain separate
transactions.

A small clear review fix belongs in the candidate. A genuinely out-of-scope gap
gets an existing or new evidenced issue; a valid later nit is not erased by an
earlier clean review. Close only acceptance actually delivered.

Platform contract: [Managing a merge queue](https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/configuring-pull-request-merges/managing-a-merge-queue).
