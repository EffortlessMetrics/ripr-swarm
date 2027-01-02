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
| Ordinary labelled H, with protected-base `native-h-admission-v1` | `admission` | Exact-head candidate/cut/scope admission, current source review, live PR/review/thread checks and same-run/attempt/succession checks, the indirect-owner check for affected previews, then formatting, workflow and agent-skill policy, changelog validation and `ripr` test-file layout (`cargo policy preflight`) on the admitted PR preview. Full native policy and product proof remain pending on G. No product build, test, docs-gate or extension jobs. |
| H based on a trusted bundle without the capability | `qualification` | Existing full selected PR qualification. This includes the enabling PR itself. |
| Actual native G | `qualification` | Existing selected hosted gates and both test shards, or the docs gate, plus applicable extension proof and final constituent currentness checks. |
| History-sync H or allowed manual main request | `qualification` | Existing full qualification and all route-specific authorization/composition checks. |

**Relocation inventory on H (#19956).** After selecting ordinary admission,
`Admit PR Candidate` compares the preview with its first parent. A change to
any tracked `.rs` file (including a deletion or rename), `Cargo.toml`,
`.gitattributes`, the relocation helper or `policy/relocation-indirect-owners.txt`
runs the protected first parent's `indirect-owners --check` on the whole preview.
An unknown comparison, stale inventory or unreadable check fails admission.
For a stale list, run
`python3 .github/actions/pr-candidate-admission/mechanical_relocation.py indirect-owners --write`
and commit the updated list. Product-scoped G still checks its own tree
in `xtask ci-policy` and the test shard.

**Product-independent H source policy (#17709).** The job `Repository policy
preflight for the admitted head` checks out only the preview and its parents
(depth two). It verifies that the second parent of `github.sha` is the admitted
head, then runs `cargo fmt --check` and
`cargo run --locked -p repo-policy -- preflight`. These check formatting,
workflow and agent-skill policy, changelog entries and test-file layout.
The job skips the product cache, fixture
fetch, RIPR build and native test compilation. Result requires success on H
and a skipped job on every qualification. G still needs its own applicable
formatting proof.

**Changelog on H (#22519).** The same preflight checks every fragment,
the sections in `docs/CHANGELOG_POLICY.md` and the Unreleased entries in
`CHANGELOG.md`. An issue or PR reference can appear on an indented continuation
of its bullet. A duplicate can span two files. Search the job log for
`check-changelog-fragments failed` and rerun `cargo policy preflight` locally
after fixing the named entries. Only workflow and agent-skill checks enter
the reusable receipt. Product-scoped G runs the changelog check again in
`xtask ci-policy` on the combined tree.

The earlier #17438 mitigation ran full `xtask ci-policy` here after repeated
queue failures ([measurement](https://github.com/EffortlessMetrics/ripr-swarm/issues/17438#issuecomment-7532659307)).
That default feature graph reaches RIPR, and its policy coverage check enumerates
native test binaries. Product-scoped G keeps both obligations. The former H-only
listing switch can no longer suppress G's native enumeration. H catches fewer
policy classes before enqueue and never claims native coverage or qualification.
Docs changes that delete or rename a path or touch non-UTF-8 files forfeit the
local listing skip. The report discloses when a run produced no fresh listing.
See the [CI replacement](ci/CI_REPLACEMENT.md) for the remaining planning,
product sharing, retirement and cost work.

The capability comes from the hash-verified admission action checked out at P's
immutable first parent for PRs. For queue runs, admission pins the earlier of
G's base and protected main on the same chain. A missing or divergent comparison
refuses admission. Result also verifies that the exact live queue ref still
points to G before accepting qualification (#4834).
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
- If `Admit PR Candidate` refuses a `merge-ready` request, the routed workflow
  automatically removes the `merge-ready` label from that PR and posts the
  first refusal line as a comment (at most one comment per distinct refusal,
  keyed by head and refusal text). A refused PR therefore cannot keep
  re-requesting qualification on the same refusal. Fix the named refusal,
  then re-apply `merge-ready` for a fresh request. The automatic strip only
  removes that one label; it never adds labels, closes or drafts the PR, and
  does not enqueue it or change queue settings.
- A push after a request needs affected review/proof refreshed. Inspect current
  request and run state before any new request, using the shared handoff. Preserve
  a current-subject in-flight run; reapplying the label cancels it.
- Do not dispatch `routed-rust.yml` on a PR branch (#5394).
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
After the enqueue readback, do not watch the queue run; read the landing in a
[spaced snapshot](agent-context/remote-wait-discipline.md#bounded-rechecks).

### Focused tests before enqueue

Run the tests the change touches during development. On a 15 GB host, try
the [local test-area route](agent-context/validation.md#lib-unit-tests-on-a-small-host)
for `ripr` library tests (#17707). This Bash command checks the LSP area.

```bash
RIPR_LIB_TEST_AREAS=lsp CARGO_INCREMENTAL=0 cargo test --locked -j1 -p ripr --lib -- lsp::
```

The area limits compilation. The trailing filter limits execution. Check the
partial-build warning and confirm the intended tests actually ran. Keep the
variable scoped to that command. For integration tests,
`cargo test -p ripr --test <name>` still selects one target, including
a standalone suite member.

If local proof does not fit or you need another platform, the manual
`Focused Tests` workflow (`focused-tests.yml`) is available on the pushed
branch. Neither route is a required admission check on H (#17709). Full
qualification on G remains authoritative.

The `ripr` lib test does not build in a 15 GB cloud session container, and its
strict Clippy unit does not fit there either, so a change can otherwise reach
the merge queue with its unit tests and lints never run. A failure there ejects
the entry and rebuilds every entry behind it. Between 2026-12-17 and 2026-12-24,
67 of about 80 pull requests that broke a queue group had run no hosted check
first (#19956). Before the final review and before applying `merge-ready`, run
the pre-queue check on the pushed branch with the manual `Focused Tests`
workflow (`focused-tests.yml`). One command, no inputs:

```bash
gh api -X POST repos/EffortlessMetrics/ripr-swarm/actions/workflows/focused-tests.yml/dispatches \
  -f ref=<branch>
```

The default filter is `touched`. It reads the paths the branch changed since its
merge base with `main` and selects from them (`cargo policy focused-selection`):

| The branch changes | The run executes |
| --- | --- |
| `crates/ripr/**` outside `tests/`, `crates/ripr-contract/**` (which adds that crate's own unit tests), `fixtures/**`, `tests/fixtures/**`, `schemas/**`, `ripr.toml.example`, `.github/actions/**`, or `crates/ripr/tests/{fixtures,data,lsp_lifecycle}/**` | every `ripr` library unit test |
| `crates/ripr/tests/<name>.rs` or `crates/ripr/tests/<name>/**`, where `<name>.rs` or `<name>/main.rs` is a test target | that integration test binary only |
| `xtask/**` | every `xtask` test (and every `repo-policy` test for `xtask/src/policy/**`, which that package also compiles) |
| `tools/repo-policy/**` | every `repo-policy` test |
| `.github/**`, `policy/**`, `.config/**` or other `tools/**` | every `xtask` and `repo-policy` test |
| root `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml`, `clippy.toml`, `.cargo/**` | every library, `xtask` and `repo-policy` test (no integration test binary) |

With `touched`, the `Focused checks` job also runs `cargo fmt --check`,
admission's relocation owner list check (`mechanical_relocation.py indirect-owners --check`), the
queue's three Clippy commands and, when `crates/ripr/**` outside `tests/`,
`crates/ripr-contract/**`, `fixtures/**`, `tests/fixtures/**` or a workspace
input from the last table row changed, `cargo xtask goldens check-with-fixtures`.
Each of
those steps runs even when an earlier one failed, so one dispatch reports every
class. The checks job took about 12 minutes on its first hosted run (cold,
without goldens), and every `ripr` library unit test takes about 17. What `touched` does not run: an existing integration test or `xtask`
test that a library change breaks, tests that embed a changed file outside the
table (`docs/**`, `AGENTS.md`, `CLAUDE.md`, `packaging/**`, `metrics/**`,
`benchmarks/**`, `editors/**`),
a change under shared test support (`crates/ripr/tests/common`, `support`,
`fixtures`, `data`, or a directory another test file mounts; the selection step
warns and prints those paths as `unmapped`), doctests, the repository policy
gates of `precommit`, the verdict and honesty corpora, the editor suite, and
anything that depends on entries queued ahead. It checks the branch head as pushed, so merge `main`
first when the branch is behind. Widen with an explicit filterset when the
change calls for it; this example requests only the hosted library leg for the
same LSP area on the pushed branch:

```bash
gh api -X POST repos/EffortlessMetrics/ripr-swarm/actions/workflows/focused-tests.yml/dispatches \
  -f "ref=$(git branch --show-current)" -f 'inputs[packages]=ripr' -f 'inputs[legs]=lib' \
  -f 'inputs[filter]=test(/lsp::/)'
```

`packages` is a space-separated list of workspace packages (default `ripr`; not
read by `touched`), and `filter` is `touched` or a nextest filterset (`all()`
runs every test of the packages and costs about as much as the queue's own two
shards). `checks` is `auto` (the checks job runs with `touched` only), `yes` or
`no`. The test run has two jobs: `lib`
builds only the library unit tests and runs the filter's `kind(lib)` tests, and
`other` builds every target and runs the rest. One job for both stopped fitting
its time limit (#19693). When a filter can match on one side only, add
`-f 'inputs[legs]=lib'` or `-f 'inputs[legs]=other'` to skip the other build;
the `lib` job skips a named package that has no library target, and with `legs=lib` fails when none is left (#19774). A filter that matches no test
in any job fails the `Focused tests result` job rather than passing (`touched`
may select no test, for a prose-only branch, and only warns when a selected
binary holds no test under the default features), and that job is the one verdict to
cite: it also fails when the checks job failed. Record the run link and its
`head_sha` in the pull request. A change to path handling, line endings,
process control or a `cfg`-gated branch can run the same selection on a native
host with `-f 'inputs[runner]=windows-latest'` or
`-f 'inputs[runner]=macos-latest'` (#5427). Those builds are cold, and a
filter does not shrink a build, so name one package and one leg (`legs=lib`
for `ripr` unit tests). Measured on 2026-12-24: the cold `ripr` unit-test build
took 13.5 minutes on `windows-latest` (run 51687875302) and did not finish
inside the step's 70 minutes on `macos-latest` (run 51687877839), so on macOS
use this route only for packages other than `ripr` (its `other` leg builds
the same unit-test target), and leave `ripr` to the macOS advisory lane. On
Windows the selection leaves out the real-ACL tests (#10621). Read the run with
`actions/workflows/focused-tests.yml/runs?branch=<branch>` and check that its
`head_sha` is the head you will enqueue. The branch must contain the workflow
file, so a branch cut before it landed merges main first. This run is
development evidence only: it is not qualification, not a required check and not
merge authority, and the queue's `Ripr Rust Small Result` stays the proof of
record.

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

The queue (ruleset `main`) builds up to 15 entries (read on December 26, 2026;
the depth was 5 from December 5, 2026), squashes and requires all
entries to pass. Merge limits do not batch builds. Tune from measured first-G
pass rate, invalidations, queue age, capacity and cost per accepted change.

On December 5, 2026, the owner authorized setting the build depth to 5, down
from 20. In the preceding 24 hours, 611 groups landed 69 PRs for about 40,400
raw job-minutes. 291 of those groups failed only because an entry ahead of them
had failed. With at least about one entry in four failing its first group, a
group deeper than about five rarely lands. Building it mostly adds invalidated
work ([measurement](https://github.com/EffortlessMetrics/ripr-swarm/issues/14500#issuecomment-7446065815)).

A group stops once a hosted lane has failed. When the gates lane or the
sharded test lane concludes `failure` on a `merge_group` run, a small job with
no candidate code cancels the rest of the run. The gates lane is the `Rust
gates`, `PR evidence` and `Perl library tests` jobs of `rust-gates.yml`: it
fails when any of them fails, but only after all have ended, so a gate failure
does not stop the group while PR evidence or the Perl tests are still running
(#20606). `Summarize routed result` still
runs and fails on the cancelled lane, so the queue ejects the entry without
waiting for the rest of the group. A cancellation can end a group early but
never pass it. PR admission and manual dispatch do not stop early.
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
   (see [review marker](#review-marker-read-by-admission)). While review creation
   is throttled, the description line
   `Source review: REVIEW_READY <40-hex head>` meets this condition instead
   ([rules](#review-marker-while-review-creation-is-throttled)). A source-only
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

   A wording PR avoids this for everyone else by adding an entry to the golden
   wording migration table (`xtask/src/reports/fixtures/wording_migrations.rs`,
   #19434) in the same commit as the wording change. `goldens check` then
   accepts a human golden that still carries the entry's exact old text when
   replacing it with the new text reproduces the output, so queued fixture PRs
   with the old wording keep passing in either landing order. SARIF never
   migrates. `check.json` accepts an old text only in six named prose fields
   and only by a listed old-to-new pair (`json_prose.rs`, #20800): a changed
   key, id, verdict, count, any other text, or a missing or added field is
   still drift. Migration is `goldens check` equivalence only; bless
   planning still sees the canonical-byte change so an explicit bless can drain
   old wording. A later sweep PR re-blesses the remaining old-wording goldens
   and deletes the entry. When the old line holds a per-fixture path, add a
   line rule instead (`LINE_MIGRATIONS`, #17605): an old prefix, one path token
   with no whitespace or backtick, an old suffix, and the list of accepted new
   spans. It is checked line by line, and every other line must still match.
   A variable one-to-two-line split neither form can express needs a dedicated
   narrow split rule in the same module: name its issue, match the whole
   retired shape, preserve its variable data exactly, restrict it to the
   surfaces where that shape is valid, and prove it hides no unrelated drift.
   `VERIFY_CONFIDENCE_SPLIT_MIGRATIONS` is the installed example (#17363); do
   not widen one into a generic line rewriter without a second use.

   If the commit is later than the run, do not enqueue. Dispatch the hosted
   formatting-only re-bless for the PR (`goldens-rebless.yml` on `main`, input
   `pr`), or merge `main` and re-bless locally. When that produces a new head,
   review and qualify it. When it finds no drift it pushes nothing, and the
   older run still does not cover the newer wording: remove and reapply
   `merge-ready` for a fresh run on the unchanged head. On November 27 and 28, 2026 the wording changes #16429 and #16460 left
   about 29 open PRs with out-of-date goldens; #15496 entered the queue on a run
   from before them, and six groups of one wave reported its drift.
5. The bot reviewers have finished on that head. On December 10, 2026 two of
   them each published a check run on the head: `CodeRabbit` and
   `Graphite / AI Reviews`. Read them on every page (the filter also prints
   Graphite's `mergeability_check` run, which is not a review):

   ```bash
   gh api --paginate -X GET "repos/EffortlessMetrics/ripr-swarm/commits/<full reviewed head sha>/check-runs" -f per_page=100 --jq '.check_runs[] | select(.app.slug == "coderabbitai" or .app.slug == "graphite-app") | [.name, .status, .conclusion, .output.title] | @tsv'
   ```

   Wait while either is `queued` or `in_progress`, then read the review
   threads again and disposition and resolve any that are open. A `CodeRabbit`
   run that completed `neutral` with the title `Review rate limited` (#18846)
   did not review the head. That review can still arrive later, so it is not a
   clean result: read the threads again before the entry reaches the front.

Admission re-reads the live threads in every queue run, so a thread opened
after the entry exists refuses that entry's composition until it is resolved
(#17438). The repository's `.coderabbit.yaml` asks for that review earlier: it
includes Drafts, and it excludes a PR that carries `merge-ready` from automatic
review. Open the Draft early, let the review finish there, and apply the label
only after its threads are settled.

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

Withdrawing a queued PR is not free. Queue groups are cumulative: each group
is built on top of every entry ahead of it, so removing an entry that is
already building cancels and rebuilds every group behind it, exactly as a
failed group does. Between 08:00Z on December 25, 2026 and 00:36Z on
December 26, 2026 the queue recorded 127 successful merge-group runs and 436
cancelled ones, and restarts, not runners, limited merge speed (#20587). No
restart in that window followed a withdrawal; the ones whose cause was read
followed failed groups. The rules below keep withdrawals from becoming another
cause.

A queued PR counts as building once its current queue entry has a merge-group
run in any state, queued, running or finished: a group that has passed and is
waiting for the entries ahead of it is still what the groups behind it are
built on. Over REST, list `actions/runs?event=merge_group` and look for a run
created after the PR's latest `added_to_merge_queue` event whose `head_branch`
starts with `gh-readonly-queue/main/pr-<n>-`. The list is paged and busy, so
bound it by that event's time and read every page:

```bash
gh api -X GET repos/EffortlessMetrics/ripr-swarm/actions/runs \
  -f event=merge_group -f 'created=>=<added_to_merge_queue time>' \
  -f per_page=100 -f page=<k>
```

Only a complete read that finds no such run shows the PR is not building. The
queue position itself is a GraphQL field; when the run list cannot be read in
full, or the answer is unclear, treat the PR as building.

- Withdraw a building PR when it will fail its queue run or is very likely to,
  when it would break `main` (a red required check, or a crash or regression
  a user of the landed commit would meet, tested or not), or when the finding is one that must not land at all: a false
  promotion of static evidence, a wrong actionable repair signal, a security
  or data-loss defect, or anything the product contract in `CLAUDE.md` refuses.
  That such a defect passes every test is not a reason to let it land.
- For any other valid finding on a building PR, such as a missed case, a
  wording fault or a test gap, let the entry land and repair it in a follow-up
  PR. This is the one exception to "a material finding withdraws readiness",
  and it has to be made visible, because an unresolved thread or a refusing
  review still fails the queue run's own recheck and would eject the entry
  anyway. First open the follow-up PR or issue; it states the finding, links
  the thread and stays open until the repair lands. Then reply on the thread
  with its link, resolve the thread, and say in a Conversation comment what
  was deferred and why. Do not post a refusing review for a finding handled
  this way; if one is already posted, supersede it with a later admitting
  review that names the follow-up.
- A PR that is queued and not yet building can be withdrawn at the cost of its
  own place.
- A PR the queue removed for a failure it did not cause, such as a runner that
  ran out of disk or lost its connection, or a failure in a group ahead of it,
  needs no repair. Read the failing job's log first, quote what failed in a PR
  comment, and enqueue it again only after reading back all of the enqueue
  conditions above on the current head. If it is removed a second time, stop
  and find the cause before a third attempt.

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
  record in prose without those tokens, with any structured record in the PR's
  one [record comment](agent-context/remote-wait-discipline.md#few-writes-and-stop-when-throttled).
- Every agent session posts as the same login, and admission reads the latest
  substantive review per login. A later substantive review supersedes an
  earlier admitting one on the same head even when it is positive-intent
  narrative such as `FINAL REVIEW: READY TO ENQUEUE` or `Verdict:
  REVIEW_READY`: neither is an accepted first-line carrier, and the verdict's
  non-`APPROVE` value is a negative statement rather than neutral prose. Empty or
  recognized chatter and a malformed-marker body scored neutral add no
  statement; any other substantive body does, fail-closed. Add follow-up
  evidence by editing the record comment, not by posting another review. If a
  later review has already superseded the marker and the conclusion still holds,
  post one fresh plain marker review.
  When readiness is withdrawn, use the machine-read negative `review-pr` exit
  truthful to the result: `REPAIR_REQUIRED` for a defect or
  `REVIEW_INCOMPLETE` for missing evidence. Do not invent markers such as
  `REVIEW_HELD`; other valid exits, including bare `NOT_ESTABLISHED`, do not
  veto a description attestation in the installed parser, so confirm withdrawal
  or refusal rather than relying on them.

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

A merge of the base branch into an attested head does not need a new marker
when it leaves the PR's own change unchanged (#18997). When the ordinary read
refuses head H2, the script walks back at most five merges and admits H2 on an
earlier head H1's attestation only if every hop holds: H2 has exactly two
parents, H1 first and an ancestor of the live base branch second; no trusted
review says anything at H2; H1's attestation is effective under the rules
above, supersession included; and the per-file diff from the second parent to
H2 equals H1's diff from its merge base with that parent, context lines
included and `@@` hunk headers compared separately. Because the compare diff
shows neither file modes nor where a hunk sits, the tree is checked too: every
PR file has the same mode at H1 and H2; a file the base did not touch must be
the same blob at both heads; and in a file the base did touch, the base must
not change its mode and each PR hunk must sit exactly where the base's own
change moved those lines, clear of the base's hunks. A conflict resolution, an
extra edit in the merge, a mode flip, a hunk moved elsewhere, or a base edit
next to one of the PR's hunks therefore needs a fresh marker. A diff the compare API cannot give in full (300 or more files,
a file without a patch, or a patch whose `+`/`-` lines disagree with its
counts) refuses. The log names the carried head, or the hop that refused. The
merge group still judges the composition with the base on its own `base_sha`.
Offline checks pass the same facts with `--commit-facts FILE`; the shape is in
`CommitFacts` and the cases are in
`tools/repo-policy/tests/review_disposition_admission/main_merge_carry.rs`.

A refused label-request admission is repaired by fixing the review, then
removing and reapplying `merge-ready` for a fresh PR Result on the exact
head. A refused queue constituent is different: the entry is ejected, relabelling
does not start a merge-group run, and the PR is enqueued again after the review
is repaired and the current PR Result is confirmed (see
[qualification recovery](agent-context/convergence-runbook.md)).

### Review marker while review creation is throttled

When GitHub refuses the marker review because the account is creating content too
fast, switch at the first refusal. First read the PR's reviews back, because the
refused call can still have landed. Then edit the PR description to carry exactly
one line, at column zero and outside code fences and HTML comments:

```text
Source review: REVIEW_READY <40-hex head>
```

The same admission script accepts this line for the label request, for each queue
constituent and at the Result recheck
([CI source-review semantics](CI.md#merge-queue-request-cutover)). It changes
where the conclusion is stated, not what must be true:

- Write `REVIEW_READY` only after the final published-head review. Before that,
  an earned source-only conclusion uses `SOURCE_REVIEW_READY` on the same line,
  which admits qualification but does not meet the enqueue condition.
- Give the full lowercase head SHA. A push makes the line stale; rewrite it only
  after the new head is reviewed.
- Keep `disposition:` and `VERDICT:` fields and state-token table cells out of the
  description. With any of them the line attests nothing. Write what was
  inspected as prose.
- The line does not clear a trusted reviewer's negative review on that head. That
  needs a later ready review or approval from the same login, so in that case wait
  for the limit to end.
- The line works only for a same-repository PR whose author is an owner, member
  or collaborator.
- To withdraw readiness, remove the line, then record the negative result.

Edit the description from its current text so that no other field is lost, read it
back, and run the check above before labelling or enqueueing. When reviews can be
posted again, use the native review for the next head. Do not post one only to
repeat a line that already admits.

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

To prevent it: after publishing or pushing, wait for the bot reviewers' check
runs on the head to complete (about five minutes; see the
[enqueue interface](#enqueue-interface) readbacks), disposition and resolve
their threads, and only then apply `merge-ready`. `Admit PR Candidate` reads
the live threads when its step runs,
shortly after the request, and refuses the run there if any is unresolved,
naming them; if that read fails it only warns and leaves the decision to the
recheck. A thread opened after that read is not seen until Result, so resolve
it before the child jobs finish; one still open at the recheck costs the whole
run.

## Existing implementation owners and cutover order

Keep the routed caller on `main` and the landed #8890/#8327 request work. PR
#8082, the staged caller draft, was closed unmerged on 2027-01-01: per-constituent
admission (#14671) and the label-only request route (#8890, its first slice)
have landed, and #12973 retired the auxiliary development Actions. Do not
recreate completed slices.

| Seam | Existing owner | Queue-specific work |
|---|---|---|
| Subject and trust | #4836 | Replace PR-only assumptions with actual G identity and verified constituent admission; preserve source/control separation |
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
- the request is a `merge-ready` pull_request event (never a merge-queue entry),
  and head and base are this repository (no fork);
- the declared source repository is the other repository of the pair, and the
  source commit `S` exists there and is on (or is) its default-branch tip;
- with `H` the exact admitted PR head and `B` the declared destination base,
  `S` and `B` are both ancestors of `H`, `B` is an ancestor of the live base
  tip, and `S` is not reachable from `B`, so the PR genuinely brings in new
  source history. The shape of `H` itself is not authority: repair commits
  after the sync merge are expected.

The PR evidence job of `rust-gates.yml` then binds the tested commit `G` (the pull_request merge
ref) to the same identities before it records anything: `G`'s parents must be
the base tip then `H`, `B` must be in that base tip, `S` must be in `H`, and `S`
must not already be in that base tip. A moved head, a base that already carries
`S`, or any unreadable ancestry fails the job.

The continuity witness (`history_sync_live.py`), read at admission and again
before the terminal result, binds the admitted base, not the live tip. With
`B0` the base this request carried, the live PR must still name head `H`, base
`B0` and merge commit `G`; `G`'s parents must be exactly `[B0, H]`; and `B0`
must be live `main` or an ancestor of it. `main` landing other work during the
hosted run therefore does not refuse the run, because the tested tree is still
`B0` merged with `H`. A `main` that no longer contains `B0` (rewritten,
diverged, or unreadable), a moved head, or a recomposed merge commit refuses.
What the result then proves is that exact composition: commits that landed on
`main` after `B0` are not in the hosted-tested tree. The landing step binds the
qualified `H`. The relaxation covers a clean move only. The Rust gates still
refuse a moved `main` that conflicts with `H` ("Base moved and now conflicts",
in `Prepare fresh base merge for goldens` and `Base still merges cleanly`),
with no history-sync exemption, and GitHub refuses a conflicting merge at
landing. The goldens gate also runs on `H` merged with the `main` it reads at
that step. Apart from that, the hosted run does not re-test a clean textual
merge with later landings.

That gap is bounded before landing, not by the hosted run. With `M` the live
`main` commit and both commits fetched, the operator runs:

```bash
python3 .github/actions/pr-candidate-admission/history_sync_landing.py --main <M> --head <H>
```

It builds the merge `[M, H]` in a scratch worktree, moving no ref, and runs
`cargo check --workspace --all-targets`, `cargo xtask goldens check` and
`cargo xtask check-architecture` there. A conflict, an unread commit or any
failed gate refuses, and nothing may land. A pass names the exact `M` it
judged. The check takes longer than the interval between landings on a busy
`main`, so the read made immediately before the merge is the guard:

```bash
python3 .github/actions/pr-candidate-admission/history_sync_landing.py guard --main <M> --head <H>
```

It fetches live `main` and passes when that is still `M`, or when `M` is an
ancestor of it, it is at most 10 commits past `M`, and it still merges with
`H` without conflict (a local `git merge-tree`, not GitHub's mergeable flag).
Otherwise it refuses and the check is repeated on the new tip. Up to 10
commits can therefore land with `H` without having been compiled against it.
A true-merge landing under a protection exception creates no merge-queue group
of its own, so that tree gets its first hosted run only when a later
merge-queue group builds on it, if one does. A gate that runs longer than one
hour is stopped and counts as failed, and a scratch worktree that cannot be
removed is not a pass. An interrupted check stops its running gate before it
removes the worktree. The check runs on Linux or WSL only and refuses on
native Windows. Both commands are local operator checks that no workflow
invokes, not hosted proof and not a lease on `main`: a landing in the seconds
between the guard and the merge is not covered.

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
