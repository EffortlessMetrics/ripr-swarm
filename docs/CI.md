# CI Strategy

CI should protect correctness without making ordinary contribution slow or
noisy. Default CI is advisory for static exposure findings until calibration and
configuration are mature enough to support opt-in failure policies.

New to RIPR in CI? Start with the short ordered path in
[Adopting RIPR in CI](ADOPTING_IN_CI.md); this page is the long reference.

For the repository CI rebuild, start with
[Implement the CI replacement](ci/CI_REPLACEMENT.md). It maps the accepted work
graph to source owners, focused proof and the protected cutover boundary.

## Required shard discovery supervision

The required Linux shard calls opt into `native-list-v1` for Nextest 0.9.149.
The workflow writes a unique tool configuration under `RUNNER_TEMP`; the
authenticated shard-workflow blob supplies its literal bytes. The repository
configuration enables the wrapper capability but selects no wrapper itself.
Other profiles, Windows and the unsharded gate keep their existing invocations.

The hook uses the already prepared normal `xtask` to supervise both native
libtest listing variants (`--list --format terse`, with and without
`--ignored`). It does not wrap actual tests or start another build. Each child
has an eight-minute deadline, 16 MiB per raw output stream, owned process-group
settlement, up to five seconds for final pipe closure and up to five seconds for
output forwarding. Deadline, overflow, incomplete output, cancellation or
unconfirmed cleanup returns nonzero. No truncated output becomes a successful
inventory; the existing full-list, partition, JUnit and zero-exit checks remain
required. `pipefail` preserves a listing failure through the sorting pipeline.

The owner observes TERM, INT and loss of its observed parent. It cannot handle
SIGKILL or establish an upstream Nextest failure after a wrapper has already
exited. This boundary addresses a live listing child, not every possible
Nextest startup failure. The outer 40-minute step cap remains unchanged; there
is no retry. A configured target runner is not silently discarded: the scoped
native-only hook refuses an unsupported command shape.

Opted-in `run-context.txt` declares
`command_semantics=normalized-test-selection` and
`native_list_supervision=native-list-v1`. Its `command` is the selected test
set, not the full argv. The verifier requires the exact scoped configuration
and a NUL-delimited argv receipt for the partition list, full list on shard 1,
and run. Each receipt is the step's declaration, written with `printf` just
before the native call. It is not an observation of the process that ran
(#17205). The verifier requires each declaration to equal the canonical argv,
and `xtask/tests/rust_gate_workflow_contract.rs` requires the three native call
lines in the committed step to be the canonical commands, so the declared and
executed text agree in the authenticated workflow blob. Nothing in the lane
records the argv a selection command received; the `discovery/` frames observe
the listing of each test binary only. Ephemeral configuration paths may differ
between shards; each shard must use one path consistently. The same four commit-bound input blobs remain
mandatory. The required verifier caller supplies
`--require-native-list-supervision`, so removing both mode fields cannot select
the legacy contract. Unchanged legacy callers keep their original options and
command contract.

The shard artifact also retains bounded per-Nextest-run JSONL start/finish
frames under `discovery/`, including executable/argv, native exit or signal,
stream completion and cleanup outcome. Missing terminal frames or publication
errors are incomplete observations. These diagnostics do not replace native
test evidence or establish a saving. The eight-minute threshold and wrapper
overhead still require observation on the pinned hosted route.

Evidence-publication errors return nonzero and attempt to retain the report path
and I/O error on stderr. That best-effort diagnostic relay has its own five-second
limit, so a failed report can add five seconds after normal forwarding.

## Python wheel applicability (#4987)

The Python wheel workflow retains its callable and explicit manual
qualification routes. Its ordinary PR trigger is retired under #4842; the
former PR applicability controls below remain conservative producer logic,
not permission to restore development CI. Its lightweight `applicability` job independently runs the
product-free `cargo policy check-workflows` before selecting expensive work.
Only a diff confined to `policy/workflow_allowlist.txt`, with a unique unchanged
wheel-owned record and unambiguous parsed records at both endpoints, can skip
`build-wheel` and its two pip/uv consumers. Record comparison uses
`merge-base(event base, event head)` to event head, matching three-dot selection.
The validator keeps its existing duplicate-record policy; applicability retains
all records and treats duplicate normalized keys as uncertainty.

Wheel record additions, deletions, renames or changes, mixed diffs, other ledgers,
product/package/xtask changes, workflow/selector edits and unavailable or malformed
history retain qualification. Failed/skipped applicability or missing outputs
also retain qualification, while cancellation still stops expensive work.
Consumers explicitly require a successful wheel build and a non-cancelled run,
including after an applicability failure; that failure remains visible.
A source-identical pre-#7411 policy dispatcher is recognized by its Git blob
identity and conservatively qualifies with a diagnostic. Other dispatcher
versions execute the selector normally; source inspection, candidate identity,
command or malformed-output failures stay failures. Selector output is validated
before publishing the decision. The separate `mcp_evidence_pair` manual dispatch
has no applicability dependency and remains independently reachable. Distribution
source checks remain inside qualifying wheel work; Windows and the broader
#4633/#4493 programme retain their existing contracts.

The expected avoidance for an eligible unrelated-ledger event is one release
wheel build and two consumers, offset by the lightweight policy/selection job.
No measured runner-time savings are claimed. Local controls execute the actual
workflow shell with the production policy binary and real Git histories, and
exercise the checked-in job predicates and dependency wiring; they do not claim
hosted Actions or wheel qualification.

The wheel's package source-contract step selects the complete
`policy::distribution::` test namespace, including sibling guidance, wheelhouse,
version and archive-contract modules. The compiled-inventory regression compares
the workflow filter through libtest with that complete nonempty inventory and
rejects the former root-tests-only selection, a zero-match filter and an
overbroad policy filter. Enumeration is separate from the step's test execution;
these source controls do not qualify a built wheel or guard every possible
zero-test command.

The read-only package-family rehearsal checks the packed npm launcher against the
selected release. For each of the five targets, `package-qualification-gate`
compares the install receipt with that launcher and the qualified native payload.
The [distribution guide](PYPI_NPM_DISTRIBUTION.md#installed-qualification) describes
the version, target and digest checks.

## Merge queue request (cutover)

`routed-rust.yml` also subscribes to `merge_group` (`checks_requested`), so the
required `Ripr Rust Small Result` can be earned once per merge-queue entry, on
the exact queued merge commit, instead of by a label. The queue run reads the
queued PR's claim and scope (#8192) through the same admission job: the PR
number comes from the merge-group branch name
(`gh-readonly-queue/<base>/pr-<n>-<sha>`) and the PR's labels are forwarded to
the gate (`full-ci` still selects the advisory reports, `ripr-waive` still
reaches the PR-evidence step). The resolver accepts a head-suffixed ref or a
base-suffixed fallback; neither ref spelling identifies the queued H, so the
queued commit's tree must also equal the live head merged onto the group base
(`git merge-tree --write-tree <base> <head>`, with the head fetched from the
PR's own `refs/pull/<n>/head` and required to match the head read from the API).
A different head, extra content, a merge conflict, a moved PR ref or missing
history refuses. Admission is per constituent PR in `merge_group.base_sha..merge_group.head_sha` (#8082): every constituent commit must form a linear single-parent squash chain, bind to its live PR head (`git merge-tree --write-tree <prev> <head>`) and `mergeQueueEntry`, pass candidate/cut/review/thread admission, and belong to the base repository before hosted product jobs are allocated. The
`merge-ready` label request remains the H entrypoint. With the protected-base
`native-h-admission-v1` capability it produces H admission (metadata checks plus
formatting and product-independent policy checks, #17709 and #22519). Without
that capability it retains full PR qualification. G always retains full selected
qualification. See the [phase contract, rollout and rollback](MERGE_FLOW.md#native-h-admission-and-g-qualification).

On a merge group, admission runs the protected queue check before fetching
history and again after choosing the proof phase (#8198). The second check
also reads required results from earlier groups. A confirmed stale ref or
failed predecessor stops admission before formatting or allocating Rust,
documentation or extension jobs. Admission refuses a checkout that remains
shallow after fetching history, even when the download reports success.
A single eight-minute deadline starts before the initial checkout. Resolution
shares the remaining seconds across history, pull refs, retries and API calls
for every constituent. An invalid or exhausted deadline fails admission. The
ten-minute job keeps about two minutes for the remaining checks. The timer
does not apply to the separate product jobs or to ordinary PR requests.

A failed-job retry can retain outputs from the previous admission. The
merge-group Rust, Docs and extension E2E jobs compare the admission request
with the current run ID and attempt before allocating product work. A stale
request skips those jobs. Result still rechecks eligibility and refuses the
stale request. Follow the [merge flow](MERGE_FLOW.md) to qualify a fresh
group. An attempt that also runs admission can produce a fresh request.

Hosted gate and shard jobs recheck their own exact native queue ref before
their next expensive phase (#16731). The shared `queue-group-current` action
binds `merge_group/checks_requested`, repository, `main` base, queue ref, event
SHA, native SHA and actual checkout. A complete authenticated HTTP 200
queue listing can withhold the next phase if the exact ref is absent or
points to a different SHA. Neither case needs a second read. The action
allows 64 KiB plus 768 bytes per validated queue ref for the entire HTTP
response, capped at 256 KiB before parsing. The separate `main` read for a
matching ref retains its 64 KiB limit. An oversized response leaves the
observation `unknown` and the next phase eligible to run.

The native event's `merge_group.base_sha` is this group's first parent. It
names the group directly ahead or `main` for the first group. The guard walks
first parents from this head back to current `main`. Every commit strictly
between the head and `main` represents one group ahead. This excludes any
group already in `main`. The guard considers a matching ref stale only if
one of those predecessor SHAs has no live queue ref. Matching
prefixes are not exact matches. Another unrelated live queue group never
revokes this one. HTTP errors, unavailable credentials or checkout, partial or
ambiguous responses, duplicate JSON keys, pagination headers, invalid `main`
metadata, missing history and malformed metadata are reported as `unknown` and
retain the existing proof. The action has no qualification or cancellation
authority: a withheld phase fails its job, preserving the required Result's
refusal of incomplete proof. Work already running and diagnostic artifact
retention are unchanged.

The docs-only job uses the same check between the Markdown contract tests
and the full precommit table. This costs at most one namespace read, plus one
`main` read when the exact ref is current, per docs-only merge group.

Each queue run also starts `cancel-superseded-queue-runs` (#17438), a job that
checks out nothing and feeds no Result. It lists the other queued and
in-progress `merge_group` runs of this workflow, every page of both lists, and
cancels each one whose exact native queue ref now reads back absent (that single
ref's own response has status 404) or names a different commit, the same
`superseded` fact the guard proves. A commit counts only when the response body
names exactly that ref and a commit object with a lowercase 40-hex SHA. It never cancels its own run or a run younger than two
minutes, whose ref may still be propagating. Staleness needs positive evidence:
a failed or unparseable run-list page cancels nothing, an exact-ref read that
fails any other way, returns several frames or answers with another ref or a
non-commit leaves that run alone, a refused
cancel is skipped, and nothing is cancelled unless the run's own live ref first
reads back exactly. Each case still succeeds. A queue edit rebuilds every later
composition under new refs, so this stops the old compositions' five hosted
jobs within about a minute instead of at their next guard boundary (3 to 20
minutes later). The main-health observer accepts the job as optional
housekeeping outside the required checks.

#### Queue API bounds for merge groups

Use the row for the job layout in `rust-gates.yml`. The totals
include both admission checks, goldens and Perl. They bound aggregate
runner time waiting for the API. Local validation takes extra time.

| Two-shard layout | Ref checks | Predecessor checks |
| --- | ---: | ---: |
| PR evidence in the gates job | 28 reads in 168 s | 32 reads in 288 s |
| PR evidence in a separate job with its own setup guard | 30 reads in 180 s | 36 reads in 324 s |
| Perl library tests also in a separate job with its own setup guard | 32 reads in 192 s | 40 reads in 360 s |

**Product subtotal excluding admission, goldens and Perl**

The checks precede gate setup, repository policy, Clippy, verdict corpora, the
setup and the producers of the separate PR evidence job, each shard's build and tests, and shard 2's post-test Rust-only
Clippy. Ordinary test failure still reaches that lint; an earlier guard's
supersession cannot be cleared by a later unknown read. Each invocation makes
at most two GETs, each limited to five seconds plus one second of termination
grace, with no retries. A full two-shard qualification therefore adds at most
twenty-two reads and 132 raw runner-seconds of API wait; local validation is
additional. Logs and step summaries report the decision, reason, call count
and measured API seconds.

Five other ref checks run on this route. Two run in admission, one before
goldens and two in the Perl library test job, before its setup and before the
tests. These add at most ten reads and 60 runner-seconds. A depth-one checkout has no parent
to inspect, so its first admission check only reads the queue namespace.
The docs route uses the two admission checks and a check before precommit.
Measure actual savings on the native queue.

Result separately distinguishes supersession from genuine exact-tree failure
(#17183). It reads this run's job/step metadata on merge-group events, counts
lanes stopped at the queue guard, and reports the measured last-current to
first-withheld runner-second window. If a non-guard step also failed, the
ordinary hosted or sharded-test failure remains the primary message and the
supersession evidence is appended rather than hidden; when only queue guards
failed, supersession itself is the failure cause. Shard verification uses the
same narrow evidence to skip artifact download/cover verification only when
both shards never started after guard failure. A malformed or incomplete jobs
frame still requires full verification.

For the predecessor subtotal below, count each product stage once by name.
Each shard runs both its build and its test check. Admission has its own
predecessor check after history resolution.

Seven of those checkpoints also read the groups ahead (#17438): repository
policy, goldens and Clippy in the gates job, the producers in the PR evidence
job, the tests in the Perl library test job, and the build and the tests in
each shard. Under the ALLGREEN queue a group that contains a failed entry cannot
land, yet it used to run for 20 to 40 more minutes: on December 10, 2026, 17
runs behind an entry refused at admission at 17:46Z ran until 18:06Z to 18:15Z.
The second step of `queue-group-current`, enabled with `predecessors: 'true'`,
reads the tip of `main` and lists the first-parent commits between it and the
group head, each of which is the head of one group ahead, and reads one page of
the newest `merge_group` runs. `merge_group.base_sha` is only the parent of the
group (the head of the group directly ahead), so the first version, which
walked from that base, always reported `no_group_ahead` and stopped nothing
(read on 60 gate and shard jobs on December 13, 2026).

The check requires a complete first page of up to 100 runs with distinct
numeric IDs. It picks the newest run of each commit and reads the check runs
of at most two failed or canceled candidates. It stops only for one failed
`Ripr Rust Small Result` from GitHub Actions (App 15368) on the exact commit
with a job URL and check suite matching that run. Reruns share the run URL,
so only a first attempt can withhold proof. A short page, repeated JSON key,
malformed job URL or ambiguous identity keeps normal qualification in place.
A failed or cancelled run whose
required result is green, cancelled, absent, still running, duplicated or from
another run does not count, because such a group can still land. A base
that is not the parent, a `main` that is not among the 257 commits behind the
head, a failed or partial read and malformed metadata report
`unknown` and retain the existing proof. The step adds at most two GETs per
enabled checkpoint and up to two more when a candidate exists, each limited to
eight seconds plus one second of termination grace, so a two-shard
qualification adds up to 36 reads; the first group of a window adds one per
checkpoint and a run whose ref check already failed adds none. It reads only, and like the ref check it
can fail its own job without cancelling other work.

The product budget above excludes the predecessor read in admission.
Add up to four reads and 36 runner-seconds there. The first admission
check only verifies the ref. The stop rests on two facts about the
queue. The ruleset groups ALLGREEN; if it moves to a strategy that lands a
failed group behind a green one, remove the `predecessors` inputs first. And a
failed `merge_group` run is re-queued, never re-run: "Re-run failed jobs"
cannot pass the admission binding (#8858), but "Re-run all jobs" mints a new
admission, and between the failure and that re-run the groups behind would
already have stopped and failed their own results.

The terminal Result now pins the initially admitted PR/head and native
run/attempt. After the children finish, it rechecks the open, non-draft,
same-repository destination and head, the request label for label requests,
the same queue-entry identity for queue requests, GitHub's current blocking
review decision, and every page of review threads. Missing or malformed
evidence refuses the result; a Result-only retry cannot reuse admission from
an older attempt. Main/manual authorities and child-result checks remain.

Same-head succession (#4986, #8082): as the last live read, the Result also
lists the same workflow's runs for the same head (queue requests: the same
queue-entry commit) and event. A newer run of the same request kind, a newer
attempt of this run, a missing or duplicate own record, a failed or
non-JSON read, an inconsistent count or an inventory beyond ten pages refuses,
so the superseded invocation cannot report success. An ordinary label event is
another run title and revokes nothing. Re-applying `merge-ready` creates a new
run for the same head, which intentionally supersedes the earlier request: the
label route stays valid, but only its newest run can qualify. Order is by run
number, whatever the newer run's own outcome; the read uses the existing
`actions: read` permission and changes no trigger or required context. It is a
non-atomic read, not proof that the hosted race is closed or of which check
GitHub selects for protection.

The admission job also refuses a `merge-ready` pull-request request whose PR has
unresolved review threads, naming each thread, so the author learns in seconds
instead of after the roughly hour-long run. It is an early courtesy only: a read
failure is a warning, and the late recheck above remains the authority.

When `Admit PR Candidate` fails on a same-repository `merge-ready` request, the
`Remove merge-ready after an admission refusal` hygiene job in the same run
removes only the `merge-ready` label from that PR and posts the first refusal
line as a comment. The structured candidate or hard-cut verdict supplies that
line when admission recorded one; otherwise the first failure annotation of the
`Admit PR Candidate` job does (for example the source-review attestation
refusal). A hidden marker keyed by the requested head and the refusal text
limits this to one comment per distinct refusal, so repeated events cannot
spam the PR. This stops a refused request from re-requesting qualification
every few minutes (PR #19868). The job never adds a label, closes or drafts
anything, is not in the Result's `needs`, and changes neither admission nor
queue settings; re-applying `merge-ready` after fixing the refusal remains the
request route.

Source review disposition (#8157): a `merge-ready` request also needs a current-head
source review attestation, read by `review_disposition.py` from the immutable trusted
admission bundle (the preview base for pull requests or a protected main ancestor
for queue entries). The bundle hash check covers this script. The admission job refuses
at request time and the Result job repeats the read before the eligibility recheck. A trusted
(OWNER/MEMBER/COLLABORATOR) reviewer must post a native APPROVED, or a COMMENT whose
first line is the readiness marker with an allowed tail; a trusted reviewer's later
negative or `CHANGES_REQUESTED` review refuses. The marker line is the binding signal.
An explicit `VERDICT:` field is recognized only at line start after the same list,
quote, heading, emphasis or code prefix. Its whole value must be `APPROVE`, with an
optional 7-40 hexadecimal head SHA, to admit; `BLOCK`, `ABSTAIN`, empty and
unrecognized values refuse. An `APPROVE`-led value that is not exactly that form
(such as `APPROVE <sha> — no blocking findings`) is neutral: it neither attests nor
refuses, so it cannot veto the marker, while one that also names a blocking word
still refuses. A table row whose first cell is `Verdict` uses that same
grammar: the trailing pipe is optional, a row whose value side carries more than one
non-empty cell refuses as ambiguous, and a `Verdict` header row above a delimiter
row states nothing. An APPROVE field is not a readiness carrier: the
separate first-line readiness marker is still required. A PR description carrying `VERDICT:` or a first-cell
`Verdict` table row has a competing field and attests nothing, whatever the value.
Free-prose retraction on later lines is best-effort (#12835). A later line changes the
disposition only when it states one: it opens, after list (bulleted, numbered or task),
quote, heading, emphasis or code markers, with a `disposition:` field or a state token;
it is a state token alone; it carries a `disposition` field label anywhere (such as
`Final disposition:` or a `| Disposition | ... |` table row); or it is a table row with a
cell that holds only a state token. Fenced text is still scanned for any state token. A
PR description that carries any of these field shapes besides its `Source review:` line
is ambiguous and attests nothing. In a review body only, a field label of up to 61
characters without backticks, followed by a colon (ASCII or fullwidth), `->`, `=>` or `=`
and a non-positive state token, also states it (`VERDICT: REPAIR_REQUIRED`,
`Status (round 2): CHANGES_REQUESTED`, `Status -> REPAIR_REQUIRED`, #14592). A positive
value under a label (`- **Status:** REVIEW_READY`) is narration, not a refusal.
A COMMENT whose first line is `VERDICT: APPROVE <full 40-character head SHA>` at
column zero, with the SHA equal to that review's head and only a blocker-free tail
after it, is the same attestation in verdict form. `VERDICT: BLOCK` /
`VERDICT: BLOCKED <sha>` on that first line is a negative statement, as is a
`Verdict` field whose value is not `APPROVE`-led (`Verdict: REVIEW_READY`
therefore refuses instead of attesting). An `APPROVE`-led malformed value is
neutral unless its remainder contradicts or negates approval (#8157, #14592,
#14603). That malformed-`APPROVE` neutrality only means the verdict is neither
an attestation nor a negative veto; a separate substantive review containing it
still supersedes that login's earlier marker under the latest-review rule.
A state word inside prose, such as a backticked quotation of a marker or "the earlier
review is superseded", is narration and is not read, because that scan ejected fully
green queue entries after the whole run (#11566). The PR author can still
self-attest (unchanged), and retractions posted as issue comments are not read.
All three positive carriers (native approval, ready COMMENT, and description)
first check outstanding trusted current-head negative COMMENT statements (#14578).
Neutral replies do not clear them. Only the same reviewer's later explicit ready
COMMENT or current trusted native approval on this head resolves their objection;
another reviewer cannot resolve it, and a dismissed approval cannot resolve it.
Native `CHANGES_REQUESTED` remains a separate veto until its native decisive
state is superseded. Review timestamp and native ID order these statements,
independently of input-page order; missing submission timestamps still refuse.
A negated change/repair phrase is resolved work, not a blocker: `no code change
needed`, `no changes needed` and `without a change` admit, as does a phrase with
a subject word from the closed set in `review_disposition.py` such as `no cache
version change is needed`, while `Code change
needed`, `A change is needed`, `Changes required` and `Repairs required` still
refuse. The phrase is stripped only when it ends a sentence and no recognized
refutation cue appears before it in the same clause or after it in the same
sentence; a comma resets the clause. The rest of the line is scanned
separately, so `No code change needed. The build is red.` and `No changes are
needed. That is false.` still refuse (#14355). The cue sets are closed
enumerations, so a phrasing outside them is not detected. The check is
same-sentence/line only: a refutation on a separate line, such as `It is not
true.` followed by `No changes are needed.`, is not detected.
A negated blocker phrase is a resolved finding too: `No source blocker found.`
and `no source blockers remain` admit, while `Blocker found.` and a later
blocker sentence such as `No source blocker found. The build is red.` still
refuse; the cue set is closed, and a refutation after the phrase — including an
italicized `*That is false.*` — still refuses (#15980). The remainder scan is
best-effort, not complete: a defect phrasing outside the closed vocabulary still
admits, so the gate is a strong filter rather than a proof.
Both carriers screen later lines the same way, so a residual written as plain
narration (`Residual: the hosted lane on this head has not run.`) admits under
either, while a retraction word used as narration (`the withdrawn attribution`)
refuses under either. A `| Verdict | Notes |` column header row above a table
delimiter states nothing under either carrier (the VERDICT carrier used to refuse
it). A later refused body from the same login supersedes that
login's earlier attesting review even at an unchanged head. A refusal therefore
prints `source review refusal detail:` lines after the generic message, naming
the review, the refusing line and the phrase it matched (or the short, overlong,
uppercase or wrong VERDICT SHA), and saying when that review superseded an
earlier attesting review at the same head. Review text, logins and timestamps
are folded to one line with `::` split and `%` escaped before they are printed. The details only explain the decision; they never change it
(#14929).

The gate log identifies the review it used by its native GitHub review ID
(#14568). An empty thread reply or recognized chatter such as `Thanks, will look.`
leaves the earlier marker's ID in the notice. Other prose can still supersede
that marker. When that causes a refusal, the detail names both the later review
and the earlier marker by ID. A native approval takes priority over a comment.
If only the PR description attests, the notice names that source instead. A
review carried across a clean base merge keeps its original head and review ID.
If an ID cannot be read, the log says it is unavailable. A failed ID comparison
still refuses.

When GitHub throttles review writes ("was submitted too quickly"; the limit is per
account), the same attestation can be carried by the pull request description
instead (#4984). Put exactly one line at column zero, outside code fences and HTML
comments:

```text
Source review: REVIEW_READY <full 40-character head SHA>
```

`SOURCE_REVIEW_READY` is accepted in place of `REVIEW_READY`. The SHA must be the
full lowercase current head, so the line goes stale on the next push and has to be
rewritten for the new head. The line is read only for a same-repository pull
request whose author association is OWNER, MEMBER or COLLABORATOR, the same accounts
that could already self-attest with a COMMENT review. It is another carrier for the
same statement, not another authority: a `CHANGES_REQUESTED` review or a trusted
reviewer's current negative review still refuses, and removing the line withdraws
the attestation before the Result job's recheck. A description that also carries a
`disposition:` line attests nothing, and a trusted reviewer's negative current-head
review keeps refusing after that reviewer's own neutral thread replies, until they
post a ready review themselves. Record what the review inspected
in the description or a later comment; the line itself carries no prose. Prefer
the native review when it can be posted, since its commit binding is set by GitHub.

Leave a blank line after a quoted paragraph. Markdown can treat a line at
column zero as part of the quote, so a marker there cannot attest the head.
The reader can also refuse a marker after an indented list or heading when
the end of the quote is unclear. A blank separator removes that ambiguity.
Emphasized text such as `**# Title**` does not end a quote. A literal
`<blockquote>`, `<pre>` or `<code>` block beginning a line also prevents a
field inside that block from attesting the head, even after a blank line.
Use a matching closing tag on its own line. An opening or closing tag shown
as inline code inside the block does not change its extent.

A separate line that opens with a state token such as `REPAIR_REQUIRED`,
`REVIEW_INCOMPLETE` or `SOURCE_REVIEW_SUPERSEDED` also invalidates the
description. The same applies to a second filled `Source review:` field or
to `not`, `not yet` or `no longer` followed by a readiness marker. These lines
compete in either order, even in a list, quote or fence. A JSON object or
field starting a line with a `"disposition"` key also competes. A code fence
can contain an example decision, so any whole state token there prevents
attestation. That includes HTML comments shown as code. Hidden HTML comments
outside fences and inline prose such as “We tested `REPAIR_REQUIRED`” are fine.
An ambiguous description supplies no evidence of its own and leaves the
native review decision intact (#8157).

This is a late eligibility check, not queue-cutover acceptance. The tree match
binds the queued commit to the head GitHub reports live at admission; it does not
establish that this is the head a reviewer judged ready, and its premise (GitHub's
squash tree equals `merge-tree(base, head)`) is checked here only on past
squash merges and by local fixtures, not on a native queue entry. Candidate-local admission code
also remains a trusted-source prerequisite. Neither these API freshness reads
nor a tree match authenticates an arbitrary caller workflow or makes the final
read and protected merge atomic. Preserve the installed gates until the
source, producer and live-enforcement migration in [MERGE_FLOW](MERGE_FLOW.md)
is qualified.

## Development events and retained bootstrap route

Development checks and review run in-session, using retained UB/Droid guidance.
Draft publication, Ready transitions and PR updates start no repository Actions;
retired subscribers cannot be replaced with job guards that still allocate runs.

The source retirement under #4842 removes 41 automatic event roots from 28
workflow files. Auxiliary PR subscriptions and duplicate auxiliary main-push
builds are gone. The routed caller on `main` calls the Rust gates, the test
shards and the VS Code e2e leaf. The printed-command, Python-wheel and
Windows-subset leaves stay callable but have no caller: that wiring was staged
in PR #8082, which was closed unmerged on 2027-01-01 (its landed slices stay).
Explicit manual proof and separately purposed security, corpus and
maintenance schedules retain their declared scope. #14500 retires main product
replay and makes the sentinel a native-proof observer. The protected-base
generation selects cheap H admission, with full G qualification retained;
bootstrap and history-sync H keep full proof. Label-interface and #4842 timer
retirement remain open.

Native activation remains incomplete; these event edges are bootstrap debt:

| Retained source | Event and purpose | Retirement condition |
| --- | --- | --- |
| `routed-rust.yml` | `pull_request: labeled` requests the current protected H Result; the known protected-base generation selects admission only, while other labels start its nonrequest wrapper | Retire the label interface after its native replacement is qualified; full G proof remains required |
| `main-health-sentinel.yml` | Existing `9,39 * * * *` timer and manual observation; exact landed native qualification, no build/test | Further timer retirement remains with #4842; no replacement cadence or product warmer is introduced |

Do not convert the protected PR result into a cheap success while a direct merge
could consume it. #4834/#4838 own the reviewed source/settings delta, readback and
rollback. Keep the caller implementation on `main`; do not create a parallel
controller. The existing label route remains the bounded bootstrap interface
until its replacement is qualified. After verified activation, admission is
conditional authorization to land, actual G is qualified once, and the owning
session reconciles M without routine main replay.

Before publication, run `cargo policy check-workflows`: it rejects new PR,
review, comment and push subscribers (even skipped jobs), plus unauditable
flow/alias/duplicate declarations. Exact-file label/main exceptions establish
no live settings, execution, queue admission or economic acceptance.

Only the inspected roots and exact crons below are allowed; unknown names,
renamed main-health timers and expanded cadences fail. Retaining these separate
purposes establishes neither economical cadence nor lifecycle activation.

| Retained scheduled root | Current purpose |
| --- | --- |
| `main-health-sentinel.yml` | Existing timer now reads exact landed native qualification without product execution; further timer retirement remains separate |
| `droid-security-scan.yml`, `security.yml` | Security/advisory drift observation |
| `dx-scoreboard.yml` | DX scoreboard measurement |
| `first-run-install.yml` | Published/default install-surface observation |
| `fuzz.yml`, `kani.yml` | Fuzzing and bounded model-checking proof |
| `issue-staleness-watchdog.yml` | Stale issue path citations |
| `pr-staleness-watchdog.yml` | Legacy label/request staleness; retire with that interface |
| `macos-advisory.yml`, `windows-advisory.yml` | Named platform-advisory portfolios |
| `pilot-ranking.yml`, `rust-corpus.yml` | Corpus/ranking measurement |
| `printed-command-paste.yml` | Cross-platform shell compatibility |
| `public-proof.yml` | Public proof drift |
| `size-scaling.yml` | Scaling measurement |
| `source-of-truth.yml` | Source/spec maintenance digest |

`scratch-gc.yml` is manual-only after #14295 retired its half-hourly timer.
It retains lease-governed terminal scratch reclamation through dispatch;
the separate `ci_scratch` policy rejects automatic triggers for this lane.

### What starts what in this source stage

| Action | Repository Actions behavior |
| --- | --- |
| Open, development-branch push, synchronize, reopen, edit, Draft or Ready transition | No development workflow |
| Review or ordinary Conversation comment | No development workflow |
| Apply a label | The one retained legacy label subscriber may start; this is an unresolved cutover edge, not the final zero-label design |
| Native queue `checks_requested` | Existing composed-candidate qualification route |
| Ordinary main push | No push-triggered workflow; native G supplies qualification |
| Explicit selected proof | Its named callable/manual authority; no automatic admission or landing |

`hard-cut-watch.yml` is an explicit main-only release/incident audit. Its required
`release_or_incident` input names the question, and its unchanged whole-range
checker judges the cut through the dispatched commit. The release owner keeps
the coordinated merge/queue hold, dispatches the audit on the exact current
control tip, and retains the successful `Hard-cut main watch` check for
`freeze-readiness` predicate 8. A green native Result or main-health observation
does not supply that receipt. Missing, failed, cancelled, skipped or wrong-head
audit evidence leaves the release predicate unmet; later main movement requires
fresh ancestry judgment and an explicitly selected audit. Follow the
[freeze activation procedure](releases/0.11.0-cut-checklist.md#25-freeze-activation-5391).

The required check's source and live enforcement remain separate from this
inventory. Inspect current source, exact head, review findings and native state
before any consequential request. Do not infer readiness from a missing or
skipped check, a quiet PR, or an earlier green result.

## Verification Economics Policy

CI is a product surface. A contributor should be able to tell what ran, why it
ran, what it cost, what it produced, and which explicit label or follow-up
artifact changes that behavior.

`ripr` uses **Local Evidence Minutes** (LEM) as the planning unit for CI cost.
One LEM is approximately one minute of hosted CI time on one normal GitHub
runner, including setup, toolchain/cache work, command runtime, report writing,
and artifact upload for that lane. LEM is intentionally approximate until
`target/ci/ci-actuals.json` exists; PRs should still estimate the order of
magnitude so reviewers can notice when a small docs change starts paying for a
release-style proof.

Budget bands:

| Band | Estimated cost | Expected posture |
| --- | ---: | --- |
| `small` | 0-5 LEM | docs, policy metadata, or focused code checks |
| `medium` | 6-20 LEM | ordinary product PR with Rust and policy gates |
| `large` | 21-60 LEM | multi-surface PR, extension checks, or broad evidence artifacts |
| `release` | 61+ LEM | explicit `release-check` or `full-ci` proof |

CI lanes are grouped by posture, not by how convenient they are to place in one
workflow file.

| Posture | Purpose | Examples | Default behavior |
| --- | --- | --- | --- |
| Required | Cheap merge-safety and policy invariants. | `fmt`, `cargo check`, clippy, focused tests, static-language, file/workflow/process/dependency policy, output-contract checks for schema/output changes. | Blocking on ordinary PRs that touch the relevant surface. |
| Advisory | Evidence that helps review but should not block routine work until calibrated. | coverage, Test Analytics, `ripr` self-dogfood, SARIF upload, agent-loop artifacts, Droid review, future Clippy lints, broad security posture scans. | Upload artifacts or comments; do not fail the PR by default. |
| On-demand / release | Expensive, slow, or release-bearing proof. | `cargo package`, `cargo xtask publish-dry-run`, VSIX packaging, server archive checks, release readiness, full workspace proof. | Run by each lane's named manual, scheduled or callable route; the `release-check` and `full-ci` labels start no release lane; avoid default PR blocking. |

The current `ci.yml` still carries some release-like proof in the primary Rust
job. Treat that as legacy posture while the CI split is rolled out. New CI work
should move toward small required gates at the front door, advisory evidence by
default, and label-gated release proof.

This section defines the target policy. It does not mean the current workflows
already implement PR planning, label-gated lane selection, CI actuals, or
budget enforcement. Until those later PRs land, the "Current Workflows" section
below remains the source of truth for what GitHub Actions runs today.

## Codex CI-Efficiency Compatibility Invariants (Hard Guardrails)

When asking Codex or other automation agents to "make CI cheaper," treat this
section as strict compatibility policy for CI-efficiency PRs. It constrains
future workflow and planner changes, but it does not override the current
workflow behavior documented in [Current Workflows](#current-workflows).

### 1) Concurrency semantics for heavy/core PR workflows

- Do **not** change heavy/core workflow concurrency as a generic efficiency
  edit. The PR must name the current behavior and the intended behavior.
- Treat both models as product decisions:
  - no-cancel preserves a running expensive job and allows only one pending
    replacement;
  - synchronize-cancel favors the latest commit and may abandon near-complete
    work;
  - Request-cancel (current `routed-rust.yml`, #4986) runs the PR Result
    only on a `merge-ready` label event and cancels only when a repeated
    request replaces it; ordinary labels use a unique group and cannot cancel it.
- Any switch to or from `cancel-in-progress` must document the affected
  workflows, rollback path, cost tradeoff, and review impact.
- Cheap metadata-only workflows may use `cancel-in-progress: true`, but only as
  an explicit documented exception.

### 2) Change classification before lane selection

- Do **not** build a future planner that routes all changed files through Rust
  CI.
- Treat metadata/control-plane surfaces as candidates for light paths unless
  mixed with real Rust/build/test changes, including:
  - `docs/**`, markdown-only edits, `README*`, `CHANGELOG*`, `SECURITY*`,
    `CONTRIBUTING*`;
  - `policy/**`, `plans/**`, `badges/**`, `AGENTS.md`;
  - `.github/CODEOWNERS`, `.github/dependabot.yml`,
    `.github/pull_request_template.md`, `.github/PULL_REQUEST_TEMPLATE/**`;
  - `docs/tracking/**`, `ci/hardware/**` receipt files, `.rails/**`,
    `.uselesskey/**`.
- Treat `.github/workflows/**` as a special workflow-change surface:
  - not docs-light;
  - route to minimal hosted workflow safety/validation unless policy requires
    more.
- Until a classifier is implemented and validated, the active workflows remain
  the source of truth. Do not claim a docs-only PR skipped Rust proof unless the
  check run evidence shows that it did.

### 3) Target PR planner policy

The target planner should classify first, then choose the cheapest truthful
lane:

- docs/control-plane-only -> no Rust compile;
- workflow-only -> hosted YAML/workflow validation, no full Rust by default;
- Rust source/build/test touched -> routed Rust-small;
- hardware/GPU/receipt-only -> syntax/receipt validation only;
- mixed or unknown -> Rust-small, not full CI.

Full CI is opt-in by policy trigger (label/manual dispatch/release/
schedule/merge queue), not the default PR path.

### 4) Hosted required execution

The protected Rust-small route uses GitHub-hosted gates and two hosted test
partitions after exact candidate admission (#14200). Runner inventory, private
host availability and scratch fallback do not select required execution.
`Ripr Rust Small Result` remains the single protected check; both hosted
producers must succeed for a product qualification.

Changes to that proof must preserve the routed-runner documentation and the
branch-protection contract. A broader hosted full-CI selection still requires
its named proof obligation, cost and explicit trigger such as `full-ci`,
`release-check` or `ci-budget-ack`.

### 5) Artifact policy

- Avoid default-path artifact uploads with `if: always()` unless merge policy
  requires them and they are tiny.
- Prefer upload-on-failure with short retention (3-7 days) for diagnostics.
- Keep receipt uploads minimal, especially for docs/control-plane-only paths.

#### Diagnostic retrieval windows

These four diagnostic copies have an explicit 14-day retrieval window (#14250).
The two-week window is the retrieval budget for investigating daily and manually requested runs;
it does not depend on a later scheduled run succeeding. Workflow maintainers
own the corresponding diagnostics. Their upload conditions and evidence checks
remain in their producing workflows.

| Workflow / artifact | Consumer and retained evidence |
| --- | --- |
| `future-clippy.yml` / `ripr-future-clippy` | Maintainer investigation of lint readiness and instrumentation failures. Native status and identity are also printed in the job summary; the scan log is streamed to the job log. |
| `macos-advisory.yml` / `macos-advisory-logs-clippy`, `macos-advisory-logs-lib-build-N`, `macos-advisory-logs-lib-tests-N` (and the one-day `macos-advisory-lib-test-binary-lib-build-N` handovers) | Maintainer investigation of native Clippy and library-test outcomes. The job judges its local logs and statuses before upload and retains the verdict in its summary. |
| `windows-gate.yml` / `ripr-windows-gate-subset` | Maintainer investigation of the subset logs and statuses. `Ripr Windows Gate Result` consumes job outputs, not the uploaded artifact. |
| `kani.yml` / `ripr-kani` | Maintainer inspection of the per-harness report. `cargo xtask kani` prints the same report to the job log and judges the run before upload. |

No workflow downloads these four artifacts. Their retrieval window is not a
retention rule for release or qualification evidence, failure reproducer inputs,
or reports consumed by later runs. In particular, `dx-scoreboard` feeds the
outcome page, `outcome-receipts` and `dx-trend-receipts` carry historical trend inputs, and Windows
Advisory artifacts support retained native dependency receipts. Those artifacts
keep their existing retention. A diagnostic needed for a longer-lived proof or
incident must receive its own retention treatment before its copy expires;
rerunning produces a new observation, not the original evidence.

### 6) Required validation for CI-only efficiency PRs

Every CI-efficiency PR should show evidence appropriate to the edited surface:

- `git diff --check`;
- docs/policy-only changes: the relevant docs, policy, and static-language
  checks, plus an explicit claim boundary;
- workflow changes: YAML/workflow validation and a note confirming the current
  and intended concurrency semantics;
- classification logic changes: dry-run or unit checks covering:
  - docs-only;
  - `.rails/**`;
  - `.uselesskey/**`;
  - workflow file change;
  - Rust file change;
  - mixed docs + Rust.

### PR Planning

A future CI forecast must establish qualification decision value before it
earns automatic execution. The planned `target/ci/ci-plan.json` artifact should record:

- changed files;
- detected risk packs;
- expected required, advisory, and on-demand lanes;
- estimated LEM;
- labels that changed lane selection;
- artifact families expected from each lane.

Example step summary:

```text
PR Plan
- Scope: Rust product + docs
- Required lanes: rust, policy, output-contracts
- Advisory lanes: coverage, ripr-self-dogfood
- Skipped by default: vscode, release package, future-clippy
- Estimated cost: 14 LEM
- To run all: add full-ci
```

The automatic PR Plan placeholder is retired under #4987. It had no decision
output or downstream qualification consumer. Its changed-file and ledger-presence
diagnostic remains an optional [local recipe](ci/pr-plan.md#local-advisory-diagnostic).
Candidate shaping uses the existing `pr-ready`, `check-fast`, `precommit`, and
`check-pr` owners; no planner or new Ready advisory lane is installed.
`cargo xtask ci plan` and the numeric forecast remain planned. Authors should
still fill the PR template's CI economics section for CI-affecting changes.

### Risk Packs

Risk packs are the planned machine-readable replacement for broad path guesses.
They map changed paths to lanes and artifacts. The first implementation should
live in policy files such as `policy/ci-risk-packs.toml` and should start
structural: validate that packs, lane names, and schema versions exist before
trying to infer perfect cost.

Initial pack shape:

```toml
[risk_pack.rust_product]
paths = ["crates/ripr/src/**"]
required = ["rust", "policy", "output-contracts"]
advisory = ["coverage", "ripr-self-dogfood"]

[risk_pack.vscode]
paths = ["editors/vscode/**"]
required = ["vscode-compile", "vscode-e2e"]
advisory = []

[risk_pack.docs_only]
paths = ["docs/**", "README.md", "CHANGELOG.md"]
required = ["docs", "static-language"]
advisory = []
```

Risk packs must stay explainable. If a lane runs because a pack matched, the PR
plan should name the pack and paths that triggered it.

The seed policy ledgers are machine-readable but non-enforcing:

- `policy/ci-budget.toml` records LEM bands, label effects, and default budget
  posture;
- `policy/ci-lane-whitelist.toml` records allowed target lane IDs and artifact
  families;
- `policy/ci-risk-packs.toml` maps changed path families to required,
  advisory, and on-demand lane IDs;
- `policy/ci-whitelist-exceptions.toml` records current workflow behavior that
  intentionally differs from the target policy while the split rolls out.

`cargo xtask check-ci-lane-whitelist` validates these files structurally:
schema version, lane IDs, label IDs, artifact family IDs, owners, and reasons.
It does not fail a PR because a risk pack matched or an estimate changed.

### Artifact Families

Generated artifacts should have predictable paths and one index. Planned CI
artifacts are grouped by family:

| Family | Expected paths |
| --- | --- |
| `ci-plan` | `target/ci/ci-plan.json`, `target/ci/ci-actuals.json` (planned) |
| `ripr-evidence` | `target/ripr/reports/index.md`, `target/ripr/reports/repo-exposure.json`, `target/ripr/reports/repo-sarif.json` |
| `editor-agent-loop` | `target/ripr/reports/operator-cockpit.{json,md}`, `target/ripr/reports/agent-receipt.json`, `target/ripr/workflow/agent-seam-packets.json`, `target/ripr/workflow/workflow.json`, `target/ripr/workflow/commands.md`, `target/ripr/workflow/agent-status.{json,md}`, `target/ripr/workflow/agent-review-summary.{json,md}`, `target/ripr/workflow/agent-packet.json`, `target/ripr/workflow/agent-brief.json`, `target/ripr/workflow/agent-verify.json`, plus compatibility copies under `target/ripr/agent/` |
| `release-readiness` | package lists, publish dry-run transcript, VSIX package proof, server archive proof |
| `vscode-test-host-diagnostics` | `target/ripr/vscode-test-host-diagnostics/` (failure-only VS Code test-host logs; 5 MiB collector cap, 5-day artifact retention) |

The report index should be the front door for artifact discovery. CI should not
require reviewers to inspect raw job logs to find the packet that justifies a
decision.

For repo-local operator work, run:

```bash
cargo xtask cockpit
cargo xtask pr-ready
cargo xtask check-pr
```

`cockpit` is the repo-level advisory front panel for board state,
source-of-truth checks, generated-evidence rails, badge ownership, and command
catalog coverage. `pr-ready` is the active-branch pre-review packet. Neither
command changes badge endpoint JSON, branch protection, baseline state,
suppressions, generated tests, or policy authority.
Use [Merge freshness and watcher policy](MERGE_WATCH_POLICY.md) when watching a
specific PR through hosted checks, branch freshness, Droid/advisory status, and
merge execution.

PR Plan has no hosted artifact producer after retirement; the optional local
diagnostic is not a qualification artifact. The `editor-agent-loop`
paths reflect the current split between the local bulk packet envelope
(`agent-seam-packets.json`) and generated CI's focused agent artifacts under
`target/ripr/agent/`.

### Label Policy

Labels are policy inputs, not folklore. Each supported label must have one
documented effect:

These label effects are the target policy. Active workflow switches are called
out below; remaining label effects stay documented until follow-up PRs
implement and validate the lane-selection logic.

| Label | Effect |
| --- | --- |
| `merge-ready` | Retained legacy protected-request label only, pending #4838. Auxiliary workflows no longer subscribe to label events. This is not the final native-queue request interface. |
| `full-ci` | Select broader proof in the retained protected caller, including extension e2e. It must be present when `merge-ready` is applied; adding it afterward does not rerun the lanes or start retired auxiliary workflows. Demotes `ripr-waive` for this PR. |
| `release-check` | Target vocabulary for release-surface selection; it does not start the retired auxiliary CI route. Callable CI uses `run_release_proof`. |
| `vscode` | Run editor extension lanes even when no editor path changed. |
| `coverage` | Retained target vocabulary; coverage now requires explicit manual dispatch. |
| `ripr-waive` | Acknowledge a soft static exposure finding for this PR. Does not skip CI and does not apply when `full-ci` is present. |
| `ci-budget-ack` | Acknowledge that this PR intentionally exceeds the expected LEM band. |
| `clippy-future` | Retained target vocabulary; the future-Clippy workflow now requires explicit manual dispatch. |
| `windows-ci` | Retained target vocabulary; Windows advisory runs on its schedule or explicit dispatch, not a PR label. |

New labels that affect CI must update this table, the PR template, and the
budget/risk-pack policy files in the same PR.

These labels are the documented target vocabulary. Callable qualification consumes
explicit selection. A label alone starts no auxiliary workflow; legacy
label-consumer branches are retained until a caller migration replaces them;
the staged one (PR #8082) was closed unmerged on 2027-01-01. The retained Rust release-surface proof includes package list,
publish dry-run (lockstep rehearsal, including unlocked install resolution), and
release-readiness. Other label effects remain target vocabulary until a later PR
wires them into a PR plan or workflow condition. The GitHub Settings App
contract in `.github/settings.yml` codifies these label names, descriptions,
and colors so the reviewable vocabulary does not drift in the GitHub UI.

### Advisory Windows Lane

This repository is developed on Windows and Linux but was only continuously
validated on Linux. Platform-specific test-harness bugs therefore shipped and
stayed green on `main`: four separate classes were found only once someone ran
the suite on Windows by hand — #2390 (path interpolated into JSON), #2391 (host
separator compared against server output), #2409 (fixture swallowed a git
failure), #2429 (host separator in a portable output contract).

The drift runs in both directions. #2337 is the inverse case — goldens blessed
on Windows that fail on Linux. Each platform was blind to the other's breakage,
and single-platform CI was the root cause enabling both.

`.github/workflows/windows-advisory.yml` (#2442) closes the gap:

- **Scope.** `cargo test --workspace`, twice. Each sample is split by test
  target: three `windows-advisory-integration` jobs run every integration
  target (by first letter of its name, with complementary patterns), and the
  `windows-advisory` job runs the unit targets and doctests, then joins all
  parts into one verdict. The summarizer refuses a target two parts both ran
  and checks each sample against the executables an unsplit
  `cargo test --workspace --no-run` built, so a target no part selects fails
  the lane. No test or golden `cargo xtask`
  gates and no blessing — a Windows lane that blessed or checked goldens would
  institutionalize the #2337 drift it exists to catch. There is one required
  `cargo xtask` step, `windows-advisory-summary`, which validates the two run
  logs and their captured exit statuses; it is evidence validation, not a test
  gate, and it fails the job when the evidence is missing or unusable. It also
  compares the failures with `policy/windows-known-failures.txt` (#19665): a
  test that failed in both runs and is not on the list fails the job, and so
  does a listed test that passed in both or that neither run started. The job
  still gates no merge. Run a new failure down first; list it only with the
  issue that owns the repair.
- **Case-insensitive host controls (#18027).** Linux CI runs on a
  case-sensitive filesystem. There the Python control
  `python_case_variant_sibling` still passes if the analyzer probes the disk
  instead of reading directory listings (#16385); it fails only where the host
  ignores letter case. Its proof is this nightly lane, which is advisory and
  neither a PR trigger nor a required check. The integration jobs run it with
  `typescript_paths_case_variant`, whose answer does not depend on the host,
  and the unit job runs the `disk_spelling` and tsconfig library tests, as
  macOS Advisory does on case-insensitive APFS. To reproduce the host locally,
  mount a `ciopfs` directory and run the built test executable directly with
  `TMPDIR` pointing into it: `.cargo/config.toml` forces `TMPDIR=target` for
  every `cargo test`.
- **Second build pass (#20633).** When the workspace test-binary build ends
  with a nonzero or missing status, one more pass runs
  `cargo test --workspace --no-run --jobs 2` under a 30-minute deadline,
  reusing the artifacts the first pass finished. The first log and status are
  uploaded as `windows-build-pass1.*`. If the second pass also fails, both
  samples are still incomplete evidence.
- **Real-ACL tests.** The three `doctor` cache probes and the xtask
  unreadable-subtree sweep need a real directory deny, which Git for Windows
  bash bypasses (it enables backup and restore privileges). The bash test steps
  skip them (`ACL_SKIPS`) and a `shell: pwsh` step runs them with its own
  `windows-acl.log` and `windows-acl.status`; they are not part of the
  two-run verdict. The step ends with `cargo xtask
  windows-advisory-acl-evidence`, which pins the four full libtest paths and
  fails the step when the status or log is missing or unreadable, the runner
  reported spawn status 127, or an expected test is missing, duplicated or
  ignored in the log: a status file alone cannot tell these four tests from a
  renamed filter that matched nothing (#10621).
- **Retained file-policy evidence.** Immediately after unit runs 1 and 2, a
  `cargo test -p xtask --no-run` warm-up step builds the `xtask` package
  selection; then an isolated `policy_checker_facade_runs_current_repo_checks`
  run, started from a copy of that build's `xtask` test executable, writes the
  report and subject sidecar, and
  `cargo xtask windows-advisory-file-policy-evidence` admits
  `target/ripr/reports/file-policy.md` only when the facade log, cargo status,
  checkout head, sidecar report-byte SHA-256, and packet oracle agree (#5044).
  The warm-up has the Cargo selection the facade step copies its executable
  from: a test-name filter chooses tests to run, not what Cargo compiles, and
  `xtask` has no lib target so there are no doctests. Every `--workspace` step
  here selects a different test-mode feature graph (for example `tokio`
  `process` and `test-util` from `ripr` dev-dependencies; #12245), so a cold
  package selection builds outside the facade's wrapper instead of
  inside the checks' budget. The pair sits after run 2, whose own facade
  observation ends on that package selection, so the warm-up is usually
  seconds. The warm-up runs under `!cancelled()` and fails closed: a failure or
  timeout is visible in the job, and the facade and admission steps still run
  and refuse missing evidence. The earlier order was warm on run 48935858144
  (`Finished test profile in 0.49s`, 97 s) and compiled cold inside the wrapper
  on runs 49071240050 (7m35s build) and 49219291645 (6m08s build); that is an
  observed difference between runs, not a controlled A/B on the cause, and
  #12245 stays open until a hosted advisory run shows the facade step green with
  this order. The warm-up covers the facade invocation's outer build only; the
  policy checks it runs still spawn their own `covered_by` Cargo builds inside
  the wrapper. Since #12668 the facade is that copied executable rather than a
  `cargo test` child: one `covered_by` build relinks the `xtask` test
  executable, and Windows refuses to overwrite a running image (facade status
  101 on runs 49982640112, 50448077864 and 51254965748). The wrapper is 45
  minutes, the facade child's own build deadline is 40
  (`RIPR_TOOL_BUILD_TIMEOUT_SECS=2400`) and the step limit is 50, because the
  check's own builds measured 13 to 19 minutes on hosted Windows; the checks
  and the admission are unchanged. Proof run 51688282532 admitted the report
  in 25.6 minutes. A sidecar from another report cannot qualify changed bytes even
  when both reports have valid coverage rows. Uploading
  the path with `if-no-files-found: ignore` is not admission.
- **`Rust Test Shards`** (`rust-test-shards.yml`, called by `routed-rust.yml`) is the GitHub-hosted route's required test phase (#10507, #12777, divided by kind of test target since #20418): two `cargo nextest run --workspace --profile ci` jobs, shard 1 with the library, program and example unit tests and the `xtask` integration tests, shard 2 with the other integration tests, that start alongside the hosted `rust-gates.yml` job (called with `test-shards: 2`, which runs every other gate) on that job's own condition, so the required context fits inside the merge queue's status-check timeout (#4838; a later gate failure still spends the shard minutes), plus `rust-test-shards-verify`, which runs `cargo xtask verify-test-shards` and fails unless every shard has status 0, a current run context (repository, checkout, run, attempt, profile, target kind, exit) and a complete JUnit report whose testcases are exactly the tests its programs list, and the programs both shards built are exactly the test targets that the retained `cargo metadata` names, each one once. A target of a kind that neither shard runs is refused. The verifier parses XML before retaining complete suite elements and anchors each receipt’s four ordered input blobs to `Cargo.lock`, `.config/nextest.toml`, `.github/workflows/rust-gates.yml` and `.github/workflows/rust-test-shards.yml` at the expected checkout commit; malformed or unsupported namespaced XML, unresolved inputs, shared incorrect hashes, duplicate or reserved run-context keys (`shards` and `verified_attempts` are reserved for the combined receipt) and noncanonical artifact attempt suffixes fail closed. A single matched download may extract directly into the destination rather than an artifact-named child directory; the verifier discovers that shard from its unique canonical attempt and partition receipt, then applies the same checks. Mixed flat and artifact-named layouts fail closed, and a present shard never substitutes for missing partitions. It then retains the combined `junit.xml` and `run-context.txt` under the unsharded artifact name. `Ripr Rust Small Result` fails unless it passed; the self-hosted routes keep the single-command step. In merge-queue runs the shard matrix is fail-fast: a failed shard cancels its sibling, so the routed stop job can cancel the gates and the queue ejects the entry without waiting for the other shard (median 8.3 minutes from the first failed test step to the Result on 2026-12-07/08). PR and manual runs keep both shards for complete diagnostics. The shards restore their own `ripr-swarm-rust-shards` cache, restored opportunistically from compatible existing default-branch entries. A miss rebuilds dependencies and all workspace tests; only an already-selected manual main qualification lets shard 1 save. No recurring cache warmer is retained. The shards set `CARGO_PROFILE_DEV_DEBUG=0` for every Cargo call, so their test binaries carry no debug info: generating and linking it for about 345 test executables pushed a 16 GB runner deep into swap and past its build limit (#11566). A failing test still reports its panic location; only backtrace frames lose file and line. Each shard compiles only what it runs. Shard 1 compiles the library test targets first, then its other targets without `xtask`, then `xtask`: the `ripr` library test is one compiler process that needs most of the runner's memory, and building it beside the integration targets kept it in swap for 21 to 28 minutes against 9 to 10 alone (#20418). Each shard writes its program inventory and its test list from the prepared binaries before it runs the tests; listing after the run cost shard 4 four to six minutes on every run (#12915). Shard 1 also uploads the `xtask` binary its workspace test preparation produced (debug sections stripped), and the verify job runs that binary instead of installing a toolchain and compiling xtask again, which took about 2.4 minutes after the last shard finished. The build step's 45 minute limit and the shard job's 90 minute limit are hang guards set from measurement (#19632): on 2026-12-17, 116 green merge-group builds took 16.6 to 27.8 minutes and green shard jobs up to 59.2, so the former 30 and 60 minute limits ejected an entry whenever a hosted runner was slow. Change the two together. The test step's limit is 60 minutes: the first runs divided by kind of target took 27 to 36 minutes for shard 2 on 2026-12-30, and nextest needs 20 more to name a test that hangs at the end (#20418).
  The verifier limits each uncompressed partition or workspace list to 16 MiB and each shard JUnit report to 32 MiB. In [queue run 46728540485, attempt 1](https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/46728540485), the full list was 3,438,007 bytes and the two JUnit reports totaled 6,816,564 bytes. Both limits allow over four times those whole-workspace observations, including when one shard carries the full suite. Run context has an 8 KiB limit (803 bytes observed), including during singleton discovery. Status allows four bytes for a decimal shell exit code and newline. Native argv retains its 32 KiB limit and the tool configuration allows exactly the canonical content. The verifier refuses oversized receipts before parsing them.
  Give the verifier a stable download tree and a separate, trusted output
  directory. Use an absolute or relative `--dir` with no `..` or linked
  components. The verifier checks the download root and its immediate entries,
  searches for singleton contexts outside artifact-named directories and walks
  the selected named attempts. It refuses symlinks, Windows reparse points and
  special files it encounters, even internal links or linked extras beside an
  ordinary receipt. Directory listing and entry inspection errors also fail
  verification. Only the selected first shard can supply the workspace list.
  These checks assume a static tree. They do not detect hard links, mount
  boundaries or changes between inspection and open.
  #8194 removes two private workspace builds, preserving complete coverage,
  profile, retries and doctests. Measure total occupancy and the complete critical
  path; fewer workers alone does not prove a shorter qualification.
  The existing shard artifact also retains `nextest/ci/build-metrics/` (#12767):
  five-second system-memory samples, sampled minimum available memory and maximum
  swap use, and separate elapsed time, native exit and largest-process RSS for
  each serialized Cargo build. RSS is the largest command or waited descendant,
  not aggregate memory or necessarily rustc. Missing measurements are unavailable,
  not zero; diagnostics neither add a build nor change its exit status.
  The existing dependency-seed `report` also retains an optional
  `executable_footprint` census from the two completed Cargo JSON captures
  (#11594/#8194). It records their digests and the logical size of each unique
  Cargo-reported executable path, with its package, target and profile, in
  descending size order. Repeated records for one path count once; distinct paths
  count separately even when they share contents or an inode. Missing, unsafe,
  conflicting or incomplete observations are unavailable and expose no partial
  total; the existing freshness counters and native build result are unchanged.
  Read the census beside the same artifact's checkout/run/attempt context and
  native build commands. Its inventory covers recorded executable fields only:
  it does not establish Nextest membership, debug-section or duplicate-content
  sizes, runtime-resource completeness, archive size or transport feasibility.
  The shared report also runs in gates, whose captured commands do not constitute
  a complete workspace build. The census starts no command, reads no executable
  contents and adds no build or archive. Its helper remains a dependency-seed
  generation input, so changing the diagnostics invalidates the old seed key.
  The hosted `rust-gates.yml` job adds the same 8 GiB swap file before its
  repository policy preflight, and so before its two Clippy passes (#15935,
  #19714). The `ripr` lib-test unit alone reaches about 11 GiB resident. The
  workspace lint pass checks `xtask` beside it, and the preflight's covered_by
  combined build compiles it beside the `ripr` integration tests; each lost
  the 16 GiB runner mid-step (exit 143) at three build jobs with only the
  image's 4 GB swap file. The `Ripr Docs Gate` job in `routed-rust.yml` adds it
  before its first build for the same reason: its `ripr` test builds lost the
  runner three times on 2026-12-25 and 2026-12-26. The
  `Record lint memory baseline` step prints
  `lint_memory_before_pswpout`
  and `lint_memory_before_oom_kill` from `/proc/vmstat`, and the
  `Report lint memory pressure` step prints the matching `lint_memory_after_`
  lines, so the difference is what the lint passes cost on a run that
  finished. A lost runner reaches neither report. The scratch route is
  unchanged.
- **`Focused Tests`** (`focused-tests.yml`, manual `workflow_dispatch` only) is the voluntary pre-queue check. With its default filter `touched` it selects tests from the paths the branch changed (`cargo policy focused-selection`: every `ripr` library unit test for a library change, the edited integration test binaries, and the `xtask` and `repo-policy` suites for automation, workflow and policy changes) and its `Focused checks` job runs `cargo fmt --check`, the three Clippy commands of `rust-gates.yml` (kept equal by the `focused_checks_parity` test in `repo-policy`) and, when the change can move them, `cargo xtask goldens check-with-fixtures` (#19956). With an explicit filterset it builds the workspace packages named in its `packages` input and runs `cargo nextest run --profile ci -E <filter>` on hosted runners with the shards' swap headroom and a read-only shard cache. Its `runner` input (default `ubuntu-latest`) also accepts `windows-latest` and `macos-latest`, which run the same test selection natively with a cold build and without the Linux-only disk and swap steps, so a platform-sensitive change can be compiled and tested on that host before the nightly advisory lanes see it (#5427); on Windows the selection leaves out the real-ACL tests, which fail closed under Git for Windows bash (#10621); the `Focused checks` job always runs on Linux. The tests run as two jobs, `lib` (library unit tests, built with `--lib`) and `other` (binary and integration tests), selectable with the `legs` input, and a `Focused tests result` job that fails when a leg or the checks job failed or a filterset selected no test (#19693). It is the pre-enqueue way to run `ripr` lib and integration tests that do not build in a 15 GB session container ([Focused tests before enqueue](MERGE_FLOW.md#focused-tests-before-enqueue), #17438). It is advisory development evidence, not wired to pull requests, never saves a cache, and does not replace `Ripr Rust Small Result`.
- **`Linux Nextest Shards`** (`linux-nextest-shards.yml`, manual `workflow_dispatch` only) runs the required Rust test step as four `cargo nextest --partition count:N/4` jobs on hosted 4-core runners and reports each shard's build and run seconds and JUnit test count and checks the four partitions are a disjoint cover of the workspace test list, so the wall-clock of a sharded step can be measured (#10341; the hosted required route now shards, see `Rust Test Shards`). When a shard uploaded no test list, because it was cancelled by a newer dispatch or lost its runner, `partition-check` names the shards it did not receive and fails with "the partition was not measured" instead of comparing (#17206). It is advisory, not wired to pull requests, and does not replace `Ripr Rust Small Result`.
- **`Windows Advisory Shards`** (`windows-advisory-shards.yml`, manual `workflow_dispatch` only) runs the same workspace tests as four `cargo nextest --partition count:N/4` jobs plus a doctest job, each with its own log artifact and failure summary, so a Windows test failure is attributable to a shard without a 75-minute single step (#9272). The four tests that need a real directory deny ACL are excluded from those bash partitions and run in a `shell: pwsh` step of shard 1 (20-minute step timeout, own `acl.log` and `acl.status`), because Git for Windows bash enables backup and restore privileges that bypass the deny. Each shard records `JOB_START` at the first step and the nextest watchdog fires at `min(44 min, time left before the 80-minute job cap minus an 8-minute summarize/upload reserve)`, writing a SLOW/TIMEOUT/FAIL heartbeat so a hang that would otherwise be cancelled at the job cap still leaves a named in-flight test, a status, and an `always()` artifact; the shard-1 real-ACL step is skipped once the watchdog fired so it cannot spend that reserve (#12338). It is advisory and does not replace the nightly lane.
- **`Windows Watchdog Qualification`** (`windows-watchdog-qualification.yml`, manual `workflow_dispatch` only) extracts the shard workflow's shipped test step, shortens only its timer to 12 seconds and runs it against a native fixture process tree in three cells: mapped, a primary-only-kill mutation that must fail the descendant check, and forced-missing mapping. It checks root identity, primary reaping, descendant termination, an unowned sentinel and uploaded receipts. It qualifies only the shortened bound (#9272).
- **`Pilot Measure`** (`pilot-measure.yml`, manual `workflow_dispatch` only) builds a release `ripr` on a hosted runner, runs `ripr pilot` on this repository with default budgets and reports the byte sizes of `repo-exposure.json`, `agent-seam-packets.json` and the output tree, the exit code and each document's `run_status` in the job summary, then runs `ripr check --format agent --committed` on the pinned humantime commit plus the fortnight gap patch from `docs/AGENT_AS_USER_RUNS.md` and prints whether the terminal state is `open=` or `stop=`. It asserts nothing and never fails on a size or finding; the pilot output uploads as a 7-day `pilot-measure` artifact. It exists so #11951 (packet size target) and #12058 (humantime `open=`) can be confirmed on a current-main release binary.
- **Test steps run under `windows-advisory-run`** (#9272, #9660). The
  `--no-default-features` test parts and both workspace runs go through
  `cargo xtask windows-advisory-run`, which owns the cargo process tree (a Job
  Object on Windows). It streams output to the job log as it arrives and into
  the log file, ends the whole tree at its own deadline (40 minutes for the
  `--no-default-features` unit targets, 60 for each of its integration parts,
  15 for its doctests, 70 for each workspace run), and on a timeout
  names every test libtest reported as running for over 60 seconds with no
  result, so a stuck run points at a test. It records cargo's exit code in the
  status file (124 when it enforced the deadline, 127 when the command could
  not start) and exits 0, so test outcomes stay advisory and a missing status is
  still reported as missing evidence by the summarizer. Both streams share one
  pipe so cargo's `Running` headers and libtest's results keep the order the
  summarizer attributes by. It also bounds the wait for output after cargo
  exits and requests termination of the process tree when a descendant keeps
  the pipe open (a Job Object kills the whole tree on Windows), which is what a
  `| tee` could not do: a test that leaks a child kept
  the step alive after cargo finished until the 90-minute job limit cancelled
  the whole lane (run 39549631529), and two jobs ran for hours past a
  75-minute step limit with no output (jobs 119992784688 and 120026188944). The
  runner executable is copied to `target/advisory-run/` first, because
  `cargo test --workspace` rebuilds `xtask.exe` and Windows will not replace a
  running image. Job-log delivery runs on its own thread behind a bounded
  queue, so a stalled job-log pipe cannot delay the deadline: the log file keeps
  every line and the runner reports what the job log lost. Termination runs on a helper thread that owns the child, because the
  owner's reap and its drop poll without a bound; the runner observes the
  primary for ten seconds, abandons a call that has not returned in twenty, and
  reports a failed or unconfirmed termination instead of waiting indefinitely
  or claiming success.
  A read error on the command's pipe or a write error on the log file means the
  log may be incomplete, so the status file is withheld and the summarizer
  refuses the step. Repeating `--timeout-minutes`, `--log` or `--status` is
  refused. The Windows-native forced-deadline control runs with
  `workflow_dispatch` input `runner_probe_only` (job
  `windows-advisory-runner-probe`), without the full lanes. The check steps still redirect to a file and replay it with
  `cat`. Every step also carries its own `timeout-minutes` as a backstop above
  the runner deadline, and later steps run under `!cancelled()`. The job
  deadline (270 minutes) exceeds the sum of the step deadlines
  (15+45+15+15+75+75, including the runner build), so those steps alone cannot
  exhaust it (setup, summary compilation and the manual isolation repeats have
  no separate deadline). The manual nested-alias isolation repeats use the
  redirect-and-replay form.
- **Rust-only tests in parts (#2400, #16036).** One
  `cargo test -p ripr --no-default-features --features lang-rust` step did not
  fit its 40-minute deadline (run 44952408835: 8 minutes of build, 11 of unit
  tests, then only the `a*` to `l*` integration targets). `windows-advisory`
  now runs that feature set's unit targets (`--lib --bins`) and doctests, and
  each `windows-advisory-integration` part runs its third of the `ripr`
  integration targets after both samples, under its own deadline. On run
  45008347596 the parts took 21 minutes (unit), under 1 (doctests), and 27,
  20 and 34 (`a-c`, `d-o`, `rest`), each with every target reached.
  `cargo xtask windows-advisory-feature-rows` prints the feature-combination
  section: one row per part and a joined `nofeatures-test` row that is FAIL
  when a part failed, PASS only when every part passed, and INCOMPLETE when a
  part was cut at its deadline (124), could not start (127) or left no
  status. A cut part is missing evidence, not a test failure. The rows stay
  advisory.
- **Two samples per run.** The suite runs twice on purpose: one sample cannot
  separate a reproducible failure from a load-dependent flake. The summarizer
  tracks three states per test (failed, observed pass, not observed) and reports
  `masked_unknown` rather than guessing about a test it never saw. Two failures
  are reported as `repeated_failure`, not "deterministic" — a shared race can
  reproduce twice.
- **Advisory outcomes, non-advisory evidence.** A failing test does not fail the
  job. A missing log, a missing captured exit status, or a summarizer crash
  does. A lane that reports success while proving nothing is exactly the
  false-confidence condition it exists to prevent.
- **Public's no-default-features fallback is superseded (#16122).** Public ripr
  #1745 added `windows-advisory-summary --nofeatures-log <path>
  --nofeatures-status <path>` after run 35497884041, where the unbounded
  `--no-default-features` test step consumed the whole job before either
  workspace run started, so the verdict could only report two missing logs. In
  this lane that step runs under `windows-advisory-run`, which ends it at its
  own deadline and names every test libtest reported as running for over 60
  seconds with no result, and the workspace runs start regardless. The
  summarizer refuses both flags and the catalog does not list them; a test holds
  the catalog entry, its documented arity and the parser's listed flags to
  agreement. When swarm returns to public, the option's removal there is
  deliberate.
- **Selection.** A daily schedule and explicit `workflow_dispatch`. PR and
  label subscriptions are retired. `runner_probe_only` selects the manual
  runner probe instead of the full and subset jobs.
- **Advisory subset (#4938).** On the retained schedule or a manual dispatch
  without `runner_probe_only`, `windows-advisory-subset` runs a fast advisory Windows job
  (`lsp::gap_artifacts` and Cargo-home identity lib tests, the #4918 cache-warning smoke,
  the Windows process-ownership (`process_owner::tests`, including argument round-trip and spawn-error
  controls), verify-execute cancellation containment, the VS Code managed-server install lock suite
  under plain mocha on Node (#9498), xtask timed-capture
  (`capture_output_with`) and LSP poisoned-initialize (#3802) controls, and
  `cargo clippy -p ripr --all-targets`) under the same advisory contract as
  the lane. It does not gate merges; #4337, #4918, and #4921 were each caught
  only by a native-Windows audit, so native-Windows verification of new
  product behavior remains an author and audit responsibility.

- **Manual Windows gate (#5088).** `.github/workflows/windows-gate.yml` accepts
  only `workflow_dispatch`; it has no PR or main-push subscription. Dispatch
  conservatively selects `windows_relevant=true`, so `windows-gate-run` executes
  the three-class subset from #4938 (`lsp::gap_artifacts`, the #4918 cache-warning
  smoke, and `cargo clippy -p ripr --all-targets`) on `windows-latest`. Missing
  evidence fails the run job, and failing command verdicts fail
  `Ripr Windows Gate Result`. The retained diff selector and pass-as-skip logic
  describe legacy event handling, not an automatic route. The check remains
  advisory; this source does not add a branch-protection requirement.

- **Subject identity (#5043).** Observations and failure reasons are keyed by
  Cargo target kind, source path, exact executable basename (including its
  Cargo hash), and test name. Both samples execute the same compiled workspace;
  a changed hash cannot borrow a pass or manufacture a repeated failure. Cargo
  text does not expose integration-target package IDs, so the report does not
  invent them. Artifact directories, validated Windows separators and the
  `.exe` suffix are presentation; raw Cargo headers remain visible beside the
  normalized target identity. Doctests use their explicit `Doc-tests` name as
  a distinct target kind, without inferred package ownership.
- **Owning-target evidence.** Each release-seam control declares its Cargo
  target kind, source and executable stem as well as its exact test name. The
  selector must identify one exact artifact across both logs. Zero or multiple
  candidate artifacts, including hash drift across samples, cannot satisfy a
  required control. A control failure stays advisory; an absent or ambiguous
  owner is refused. Name-only legacy logs, malformed target headers, duplicate
  target transitions (including doctests), duplicate observations and orphan
  test rows are `incomplete_evidence` with actionable provenance reasons.
  Recollect both complete logs from one build rather than mixing histories.
  The summary still counts observed subjects rather than failure-section echoes.
- **Completion evidence (#5107).** Every owning harness needs an announcement
  and a well-formed completion. The completion's verdict and passed, failed,
  ignored and measured counts must agree with the observed rows and announced
  subjects. Filtered-out counts do not represent executed subjects. Malformed,
  contradictory or orphan completions are `incomplete_evidence`; a captured
  zero exit status cannot override observed test failures. Measured benchmark
  rows are outside this lane's supported Cargo-test text and remain incomplete
  evidence. Valid empty harnesses, ignored rows, filtered runs and multiple
  doctest batches retain their existing semantics.
- **Unavailable samples.** Cross-run verdicts require two usable runs. A
  missing log/status or incomplete evidence is never translated into ordinary
  test absence to produce `masked_unknown`. Observed counts, target provenance
  and bounded failure reasons remain available even when no verdict can be
  derived. Genuine subject absence in a usable run still produces
  `masked_unknown`, and the existing compile/harness-failure distinction and
  advisory failing-test policy remain unchanged.
- **Diagnostic presentation.** Provenance errors, reached targets and raw
  headers each show at most 20 entries per run. Each verdict category shows at
  most 20 subjects; the failure-reason section shows at most 20 distinct
  subjects, each with its reasons from up to two runs. Omitted entries and
  complete totals are stated exactly. Every displayed log-derived identity,
  provenance error, header and reason retains at most 240 Unicode scalar
  values, followed by an explicit `… [truncated]` marker when shortened. These
  are section-entry and scalar limits, not a whole-report byte budget. Parsing
  retains all identities, errors and raw headers; display excerpts never become
  identity keys or merge subjects. These limits do not change evidence refusal,
  observed totals or verdicts. Full original text remains in the logs.

- **Console provenance limit.** This is a bounded parser for the lane's Cargo
  text, not universal authentication of test origin. Target completion expires
  ownership; a later headerless harness cannot inherit it. Announced counts
  must agree with observed rows. The retained native log's well-formed empty
  child harness supplies no subjects and does not end its parent. Nonempty
  nested harnesses have unproven attribution and are refused. Ordinary captured
  failure stdout remains reason text; complete header/result-shaped content in
  an unterminated captured block is ambiguous and refused. Doctests may have
  multiple announced batches beneath their explicit header. Reliable origin
  for arbitrary interleaved or deliberately forged console output would need
  structured producer evidence, which this change neither adds nor claims.

The production-command corpus in `xtask/tests/windows_advisory_identity.rs`
checks completion/exit consistency, unavailable samples, colliding names,
cross-target pass/failure substitution, independent
failure reasons, same-source executables, hash/path boundaries, owning-control
absence/ambiguity, ANSI logs and doctest transitions. These synthetic text
controls qualify the parser; they do not claim native Windows test execution.

Promotion to required is gated on #2430 and on stability across repeated runs on
hardware that reproduces the failures — the hosted runner does not reproduce the
parallel-load class in #2419 at all, so green runs there prove nothing about it.
Promoting a lane that is already red converts a useful signal into background
noise reviewers learn to skip, which is the false-confidence failure mode in
reverse.

Measured on `7b7d1322`: 3781 library tests and 150 CLI smoke tests pass on
Windows. The original count of 14 known failures was reduced by #2417, #2416,
and #2431. One failure remains — #2430,
`lsp_lifecycle::compat_journey_collect_workspace_status_over_real_wire`, where
`ripr.refresh` exceeds the harness's 15s response budget. Unlike the #2419
class, it reproduces on the hosted runner: two independent `windows-latest` runs
produced the identical `timed out waiting for response id 3`, and it reproduces
5 of 5 on a Windows developer host. That is the lane doing its job — a platform
question that could not be settled from one machine, settled by CI.

### Advisory macOS Lane

`.github/workflows/macos-advisory.yml` (#8391) gives CI a native macOS cargo
signal. Before it, the only macOS jobs built and archived the server or pasted
printed commands, so macOS-only dead code behind `cfg(target_os = "linux")`
gating (#8055, #8060), `/var` -> `/private/var` temp paths and APFS case or
normalization behavior surfaced only on a maintainer's local run.

- **What runs.** On `macos-15`: `macos-advisory-clippy` (`cargo clippy -p ripr -p xtask --all-targets -- -D
  warnings`), and the library tests in three parts. Each
  `macos-advisory-lib-build-N` job runs `cargo test -p ripr --lib --no-run`
  with `RIPR_LIB_TEST_AREAS` set to its part of the areas and hands the test
  executable over as an artifact; `macos-advisory-lib-tests-N` runs that
  executable from the package directory. Parts 1 and 2 name their areas and
  part 3 takes every other gated area, so a new area cannot be left out.
  Ungated tests run in every part, so the three totals do not add up to the
  suite. As steps of one job they were cancelled by the limit every night
  from 2026-11-12, and the library tests did not fit a job of their own
  either: the `ripr` test build takes 24 to 36 minutes (one `rustc` that
  needs about 14 GB on a 7 GB runner) and the tests about 9 (#8391). From
  30 Nov the cold build ran past 37 minutes on three of four nightlies, so
  its step may now run for 57 minutes; it ran out of those as well on 17, 18
  and 25 Dec, which is why it is split. Clippy takes 18 to over 37 minutes
  (it ran past its former 37-minute step on 4 Dec), so its step may also run
  for 57. The clippy and build jobs have a 60-minute limit; the test job
  keeps 40. A slower
  night fails that job as missing evidence. The integration suites are not part of this lane.
- **Contract.** Clippy and test outcomes are advisory and appear in the job
  summary. A missing log or exit status, a missing test executable, or a
  library run whose last result line does not account for every test it
  started, fails the job. A library-test job runs only when every leg of
  `macos-advisory` succeeded; a failed leg leaves it skipped rather than
  starting it to fail on an executable that was never handed over. It is not a
  required check.
- **Selection.** A daily schedule and explicit `workflow_dispatch` only.
  The retained job predicates do not restore a PR or label subscription.

### Advisory Kani Lane

The maintained [formal-verification guide](formal-verification/README.md)
defines claim/result identity, evidence retention, admitted qualification and
the maintainer runbook. Its design contracts and implementation work index
distinguish current source from candidates and planned assurance.

`.github/workflows/kani.yml` (RIPR-SPEC-0371) runs Kani bounded model checking
over pure cores. It follows "lighter, later, tighter": it is not a required
check and does not run on ordinary pushes or PR updates.

- **What runs.** `cargo xtask kani`, which runs `cargo kani` once per owning package (`ripr`
  and `ripr-contract`) over discovered `#[kani::proof]` harnesses (harnesses live in `#[cfg(kani)]` modules next to the
  code they prove; `crates/ripr/src/kani_smoke.rs` is the lane's own smoke
  harness) with `kani-verifier` pinned to 0.68.0, installed with `cargo install
  --locked` and `cargo kani setup`, cached through `Swatinem/rust-cache`
  (`~/.kani` and the cargo bin directory).
- **Contract.** Per harness the report (`target/ripr/reports/kani.md`) says
  `VERIFIED` (native success within the harness's documented bounds and
  verification policy, with one positive-total complete cover summary),
  `FAILED` (native verification failure or a known unsatisfied required cover)
  or `NOT-ESTABLISHED` (tool missing, a harness over its 900 s per-harness timeout,
  no verdict, or missing/zero/malformed/repeated/inconsistent/undetermined cover
  evidence). Regular property statuses of `UNDETERMINED`, `ERROR` or an
  unrecognized word cannot be overridden by a complete cover count. An
  unsatisfied cover fails the lane's reachability policy; it does not establish
  that every assertion is vacuous. Anything but `VERIFIED` fails the job, and so
  does a missing tool or zero harnesses (`--allow-empty` is a local-only opt-out
  for empty selections, not incomplete evidence). Nothing passes by absence.
- **Not a claim.** A `VERIFIED` row is a bounded check of a pure core. It is not a
  full-program proof, not a runtime-mutation result and not evidence about code
  a harness does not call.
- **Selection.** A daily schedule and explicit `workflow_dispatch` only;
  the PR/label subscription is retired. Kani runs once per owning package
  (`ripr`, then `ripr-contract`) under one whole-run deadline and compiles each
  whole library, so a run takes minutes and several GB of memory.

### Advisory Printed-Command Paste Lane

`.github/workflows/printed-command-paste.yml` runs the
`printed_command_paste` integration test on Linux, macOS and Windows. ripr
prints commands for people and agents to paste (`ripr explain`, `ripr agent
repair --phase after`, regeneration and recovery lines, the commands inside
JSON and the artifacts it writes), and each surface was once fixed by hand
after a hostile path broke it (#5188, #5232, #5247, #5269).

- **What runs.** The main flows run against one fixture whose root and source
  file names hold spaces, apostrophes, typographic quotes, backticks, `$`,
  `;` payloads and non-ASCII text. Every printed command is lifted out of the
  output and pasted into bash, sh, zsh, PowerShell 7 and Windows PowerShell,
  as the platform provides them, from a foreign working directory and from a
  relative `--root`. A line labelled `(PowerShell)` is the PowerShell form of
  the command before it; a command with none is pasted unchanged, which is the
  contract `COMMAND_SHELL_DISCLOSURE` prints. JSON-carried commands are Bash
  records and run at the repository root.
- **Oracle.** `ripr` and `git` resolve to argv recorders. A command fails when
  it does not reach the program exactly once, passes different argv in
  different shells, passes an argument holding a fragment of a hostile name
  that is not the whole path or finding id, names a `--root` that is not the
  fixture (or none, from a foreign directory), or leaves a canary or any file
  beside the shell.
- **Known gaps.** `KNOWN_GAPS` in the test lists commands that do not paste
  correctly yet, each with its surface and reason. The ledger is strict both
  ways: a listed gap is reported, not failed, and a row whose gap stops
  reproducing fails the lane until the row is deleted.
- **Shells.** A shell named in `RIPR_PASTE_REQUIRE` that is missing fails the
  run; the workflow sets it per OS. Anywhere else a missing shell is skipped
  with a notice, which is how the test behaves in the required Rust lane. `RIPR_PASTE_REPORT=<file>`
  writes every collected command as JSON lines, and `RIPR_PASTE_KEEP=1` keeps
  the fixture.
- **Selection.** A nightly schedule, explicit `workflow_dispatch`, and a
  `workflow_call` with frozen subject identity. No PR-path subscription remains.
  The workflow is advisory, but the same test also runs as an
  ordinary test in the required Rust lane (with whatever shells that runner
  has), so a new unlisted gap fails that lane too until it is fixed or listed.

### Advisory Specification Maintenance Digest

The Source of Truth workflow owns the advisory spec maintenance digest
(#3467). `cargo xtask specs digest` runs the same inventory pipeline as
`specs maintenance` (one scan, one DTO) and writes the full
`spec-maintenance.{json,md}` reports plus a short bounded
`spec-maintenance-digest.md` for the step summary; the full report is
retained as the `ripr-spec-maintenance` artifact.

- **Triggers.** The retained weekly schedule and explicit `workflow_dispatch`
  only. Spec-governance edits and other PR updates do not start this workflow.
- **Three states.** Candidates found (`maintenance_status:
  attention_required`) and no candidates (`clean`) are both successful
  observations; neither count changes the exit status. A structurally blind
  scan (the spec index absent and nothing scanned) is `attention_required`,
  not `clean`. An instrument failure (unreadable spec, serialization error)
  exits nonzero with no digest written, the step fails visibly, and the
  `if: always()` summary annotates `maintenance_status: instrument_failure`
  — a failed advisory observation, not a failed required gate.
- **Non-blocking by construction.** The digest job is `continue-on-error`
  and is not in `.github/settings.yml` required contexts; a scheduled run
  queues behind an active one (`cancel-in-progress: false`) so a nearly
  complete inventory is not discarded. The lane creates no issues,
  comments, labels, or branch-protection mutation.

### Cheaper Signal First

When adding CI coverage for a failure mode, prefer the cheapest stable signal
that catches the issue:

1. static policy check;
2. focused unit test;
3. fixture or golden output;
4. integration smoke;
5. advisory report;
6. release-style proof.

Do not add a broad required workflow when a local `xtask` checker or focused
test can catch the same failure earlier with clearer repair instructions.

### CI Actuals

Forecasts should become measurable. Planned lane actuals should emit
`target/ci/ci-actuals.json` with one record per lane:

```json
{
  "schema_version": "0.1",
  "workflow": "ci",
  "job": "rust",
  "status": "success",
  "duration_seconds": 212,
  "runner": "ubuntu-latest",
  "estimated_lem": 8,
  "actual_lem": 9,
  "cache_hit": true
}
```

Budget guards should remain advisory until the repo has enough actuals to
separate normal variance from waste.

### Rollback

Every CI-affecting PR should describe how to back out the change without
weakening branch safety. Examples:

- remove a new advisory workflow without changing required gates;
- revert a risk pack while keeping the old required lane;
- disable an artifact upload while keeping the underlying local report command;
- move a release proof back to manual dispatch if it proves too costly.

If rollback requires branch-protection changes, the PR must say so explicitly
and should usually be split.

## Current Workflows

### Workflow correctness

`workflow-lint.yml` retains jactionlint 2.5.0 for explicit manual proof.
Development lint runs in the owning session without a PR subscriber.
The manual workflow downloads the fixed release archive, verifies its pinned
SHA-256, and checks the repository with `--profile correctness --no-online`,
explicitly loading `.github/jactionlint.yaml` so user-global suppressions cannot
change the local or hosted rule set.
It does not allocate Rust CI, call the GitHub API, upload artifacts, or become
a new required check. Findings and operational failures fail the lint job;
there is no baseline or continue-on-error escape.

This initial semantic check explicitly excludes external ShellCheck and
Pyflakes. The `github-script-syntax` check needs Node 20 or newer on `PATH`;
local runs without it must record that JavaScript syntax coverage as omitted.
It does not claim ShellCheck/Pyflakes coverage or replace repository policy,
security checks, release qualification, or hosted cache measurements. The
existing qualification and release workflows are unchanged. The lint lane's
legacy PR cancellation expression is dormant. Its concurrency group is separate
from qualification/release jobs, and manual runs use their unique run IDs so one
dispatch cannot replace another pending dispatch. Rollback removes
this optional workflow, its linter configuration and policy entries without
changing protected checks.

Use the pinned [local command](agent-context/validation.md#workflow-policy)
before publishing workflow changes; a successful YAML parse is not equivalent.

### Repository guard for automatic workflows

A fast-forward promotion makes the frozen ripr-swarm tree the public
`EffortlessMetrics/ripr` tree byte for byte, so every workflow file here also
lands in public ripr. `cargo xtask check-workflows` therefore refuses a workflow
with an automatic event (a schedule, pull request, merge queue or push) unless
one of these holds, as recorded in `policy/repository-guard.toml`:

- every job opens its `if:` with `github.repository == 'EffortlessMetrics/ripr-swarm'`,
  either alone or as `github.repository == 'EffortlessMetrics/ripr-swarm' && (...)`
  with the parenthesis closing at the end;
- the file is listed under `runs_in_both` with a reason (today
  `droid-security-scan`, `source-of-truth` and `windows-advisory`, which public
  ripr already runs on a schedule);
- the file is a source-only workflow (`.github/workflows/source-only-*`) whose
  jobs carry the source repository guard.

The guard is matched as exact text. In ripr-swarm it is true, so
`guard && (E)` runs exactly when `E` ran before, with the same status
functions: a required swarm job such as Routed Rust's `result` still reports.
A misspelled guard is refused instead of quietly skipping a required swarm job,
which GitHub would count as passing. For the same reason a guarded job on a
pull request or merge queue event may not produce a required context listed in
public ripr's settings contract (`.github/source-settings.yml`, when present):
in public ripr that job is skipped.

### Swarm Routed Rust

`ripr-swarm` adds `.github/workflows/routed-rust.yml` as the development-trunk
Rust gate. It exposes one branch-protection-facing check:

```text
Ripr Rust Small Result
```

The hosted implementation jobs remain conditional on admission and scope and
should not be required directly. `Ripr Rust Small on GitHub Hosted` and
`Ripr Rust Small tests on GitHub Hosted` start in parallel after successful
admission and docs-surface detection when `proof_phase` is `qualification`.
Product qualification requires both;
docs-only qualification retains its docs gate. Cancellation prevents obsolete
requests from starting either hosted producer.

For admitted non-docs qualification, the admission job first installs and
verifies Rust 1.100.0 (the build pin) with rustfmt in its isolated toolchain home, then requires
`cargo fmt --check` on the actual integration checkout (#8198). Formatting
failure prevents the gate, shard and extension product jobs from allocating.
Docs-only qualification skips this step. H admission checks formatting on
its own preview.
Only exit zero with the same clean tracked checkout before and after the command
emits a formatting receipt, bound to repository, checkout, run, attempt and
pinned toolchain. Result requires that exact receipt for full proof and refuses
one on H or docs-only proof. The hosted two-shard gate validates the same-run
handoff instead of repeating formatting. Empty handoffs retain the mandatory
local formatter for legacy, unsharded and scratch callers; invalid nonempty
handoffs fail. Rollback must restore the local check and remove the shared
receipt producer, forwarding and Result requirement together. This changes
allocation order, not the required product checks; native timing and failure
observations must still be charged to the qualifying request.

The normal required workflow does not query runner inventory, read
`EM_RUNNER_READ_TOKEN`, choose private hosts or retry after scratch tempfails
(#14200). The historical workflow name stays stable for existing check and
report consumers. Ordinary H admission allocates neither hosted producer, the
docs gate, nor extension product jobs. When relocation inputs change,
`Admit PR Candidate` checks the [indirect-owner inventory](MERGE_FLOW.md#native-h-admission-and-g-qualification)
on the preview with the protected scanner before allocating the policy job
(#19956). The next job is `Repository policy preflight for the admitted head`
on the admitted PR preview (#17709).
It checks out the preview at depth two to verify its second parent, then runs
`cargo fmt --check` followed by `cargo run --locked -p repo-policy -- preflight`.
It checks workflow and agent-skill policy, test-file layout and the
[changelog fragments and Unreleased entries](MERGE_FLOW.md#native-h-admission-and-g-qualification)
without restoring a product cache or building RIPR or native tests.
Product-scoped G requires complete policy
and native file-policy coverage. Docs-only G retains its selected qualification.
H does not claim either qualification passed. On the Docs route, deletion, rename, unreadable input or invalid UTF-8
forfeits the unaffected-change-set listing skip. A skipped listing supplies no fresh evidence.
Its Result requires current metadata verdicts, that preflight to succeed and all
product children to be skipped, and reports the `admission` proof phase. Every
qualification requires the preflight job to be skipped. It carries no product evidence. The trusted-base capability keeps the
enabling PR on full H proof; all actual G requests remain `qualification`.
History-sync and manual main qualification also remain full. The native required
context, permissions and enforcement settings are unchanged (#14500).

Label events are not an implicit full-gate refresh, and Draft iteration does not
allocate the heavy required gate (#4986):

```text
opened / reopened / synchronize while Draft:
  no Routed Rust Small run; the merge-ready-gated lanes skip as well

ready_for_review (Draft -> Ready):
  no Routed Rust Small run; Ready is review state, not a request

labeled `merge-ready`:
  the sole pull-request Result request; validates the exact labelled head
  protected-base generation selects H admission or bootstrap full qualification
  qualification alone allocates the selected product lanes

labeled (any other label):
  Routed Rust Small runs only its cheap result job, named `Merge-ready
  Nonrequest`; it never creates or refreshes `Ripr Rust Small Result`

unlabeled:
  no Routed Rust Small run

push to main or master:
  no Routed Rust Small run; observe exact landed native qualification

workflow_dispatch on main or master:
  launch only for its explicitly selected qualification purpose

workflow_dispatch on another branch or tag:
  diagnostic jobs may run; the required Result explicitly fails
```

`windows-ci` remains selection vocabulary; the Windows advisory workflow runs
on its retained schedule or explicit dispatch, not on a PR label.
`cancel-in-progress` is `github.event_name == 'pull_request'` and the concurrency
group is qualified by `github.event_name` (and unique per run for a nonrequest
label), so a repeated `merge-ready` request replaces the prior admission attempt
while independent queue and manual work and ordinary labels cannot replace each
other. A PR with no request has no required check and blocks rather than
inheriting stale proof. The result job name is an expression that yields
`Ripr Rust Small Result` only for queue/manual runs and a `merge-ready` request. A manual dispatch on a branch or
tag other than `refs/heads/main` or `refs/heads/master` is diagnostic-only:
its implementation jobs may run, but Result fails explicitly even if they all
pass (#5394). The summary names the `merge-ready` request. This preserves
workflow-testing diagnostics without letting a run that skips PR-only evidence
qualify a PR. A skipped Result would report success, so the refusal runs inside
the Result shell; it is not a job-level skip or a renamed required check.

What this means for authors and agents:

Development review now runs in the owning session. `.ub-review.toml` and
Factory review guidance retain useful configuration; no repository Actions
subscriber runs these reviews on publication, synchronization, Ready, labels or
comments. Historical provider receipts keep their original source and scope.
Unavailable, failed or skipped provider output remains missing evidence. The
owner still performs substantive exact-head review and resolves current findings
before conditional admission. The separately purposed scheduled Droid security
scan retains its existing safeguards.

For historical ub-review runs and other Actions triage, `cargo xtask ci-budget`
lists each observed terminal failed or cancelled job with its run, selected
attempt, head, job ID and evidence. A completed failing routed test, build or
Clippy step on a job with a recorded runner assignment and start is a
product-step failure even if a diagnostic mentions shutdown. A shard step counts
only as a canonical `shard n of total` with `1 <= n <= total`.
A cancelled check with GitHub's explicit higher-priority-request message reports
supersession. A shutdown or lost-communication message on a terminal job
with a recorded runner assignment and start reports an apparent runner interruption. Check annotations do not authenticate
the emitter or establish provider preemption. A bare exit 143, attempt count,
nearby push or empty job inventory leaves the cause unknown. A cancelled run
supplies no passing test result. Use the step, job and queue timestamps for
different questions; delayed finalization alone does not measure runner work.

Offline `ci-budget --input` accepts the existing run-list JSON with `headSha`
and `attempt`. Each embedded `jobs` row can include the corresponding Actions
job REST object in `native_job` and the check-run annotations array in
`annotations`. The live report obtains these from read-only endpoints for
terminal failures and cancellations. Missing, inconsistent or ambiguous evidence
stays visible. A run ID of zero, or two records for the same run, attempt and
job, leaves every affected row unknown with its diagnostics shown. Supplied snapshots are diagnostic inputs.

The retained `.ub-review.toml` still names `opened`, `synchronize` and `reopened`
as its publication policy for explicit tool consumers. That configuration does
not subscribe a repository workflow to those events. The readiness contracts
keep the configuration check and its missing/changed/malformed controls; the
retired workflow's event, concurrency and action-input tests retire with it.

UB's receipt reporter stays in `xtask`, with its explicit example tests. Local
example test and run invocations can use `--no-default-features` to build the JSON
reader without xtask's product/parser dependencies. The default `automation`
feature retains the ordinary xtask commands, examples and workspace test graph;
`perl-identity` also retains it. Reporter source, receipt interpretation, native
failure reporting and advisory posture are unchanged. This reduces reporter
build work; it does not establish a full UB run within 20 minutes or repair
timed-out or refused sensors.

The reusable required Rust gates prepare both locked owner-return fixtures,
`owner_return_pin_fallible_literal/input` and
`owner_return_pin_json_real_literal/input`, before repository policy and tests.
Their independent lockfiles remain authoritative: a workspace dependency update
does not prepare the JSON fixture's pinned `serde_json` version. Both fetches
must succeed in the same Cargo home the offline test probes use. For a workflow
repair, verify the executed reusable-workflow revision and preparation-step
result; a checked-out workflow blob in the test context alone does not prove
which controller executed.

The independent user-text judge uses the validated merge-group event `base_sha`
before all constituents, or the validated PR merge's first parent. Conflicting,
missing or unavailable identities fail before worktree creation. The base's
matcher judges the complete candidate tree: `cargo policy check-user-text --tree`
when that base provides it, otherwise the legacy xtask interface and pinned
compiler repairs. A modern matcher failure never falls back. The candidate's
live-output check remains in `ci-policy`; executable history controls cover the
base-selection rules in `rust_gate_workflow_contract/matcher_replay.rs`.

When a session invokes a proof tool whose offline fixture requires locked
preparation, prepare that fixture in the same effective Cargo home and preserve
the native result. Retiring an Actions consumer does not make its historical
failed sensor evidence pass or establish that another consumer ran.

The protected result summary reports hosted gate and shard outcomes and the
existing admission/evidence identities. It emits no runner inventory counts or
query-status claims because no inventory read occurs. `cargo xtask ci-budget`
continues to recognize historical private-host and route jobs so their actual
cost and failure classifications remain visible alongside current hosted runs.
Runs with only skipped implementation jobs remain in the denominator as
`not_executed`; absent job inventory remains `unknown`. A green H admission is
not credited as a successful hosted product lane. The report's cross-event
workflow conclusions are not product-qualification or landed-change counts.

The reusable `rust-gates.yml` retains its scratch inputs for explicitly selected
manual callers. The [self-hosted proof runbook](swarm-development.md#self-hosted-proof-runbook)
applies to that separate diagnostic work; it does not select required execution.

In the qualification phase, the protected `Ripr Rust Small Result` job also requires applicable VS Code extension e2e on admitted bootstrap `merge-ready` and native merge-group requests (#12122, #12252, #8082). Ordinary H admission allocates neither extension job and defers that product proof to G. The e2e is a job of `routed-rust.yml`'s own run: `vscode surface` classifies the admitted PR diff or, for merge groups, the diff from G's unique common ancestor with a freshly fetched destination tip, and `vscode extension e2e` calls the reusable `vscode-e2e.yml` when it selects. A queue request tests `github.sha`, the admitted composition G, so an earlier constituent's extension change is included even when the tip PR is Rust-only. Admission supplies the union of constituent labels. The Result lists both jobs in `needs`, so it reads this run's results by construction and no other request's run can be mistaken for it. `vscode surface` selects on the `full-ci` or `vscode` label, on any change under `editors/vscode/` or to `ci.yml`, `vscode-e2e.yml` or `routed-rust.yml`, and on every doubt (missing or malformed identities, unavailable history, several merge bases, a failed or empty diff). Missing merge-group identities never fall back to the tip PR's diff. The Result fails closed unless the selection succeeded and either it selected and the e2e succeeded, or it did not select and the e2e was skipped; a selected e2e that failed, was cancelled or skipped, an unselected e2e that ran, or an unreadable selection all fail. Manual-dispatch results do not require it. The extension qualification contract remains unchanged; the retained label interface is a separate retirement. The `CI` workflow retains manual dispatch and its frozen `subject_sha` callable path; its ordinary PR and main-push triggers are retired.

On the hosted test shards the existing #19021 link option is scoped to
RIPR integration tests in this checkout. When the test profile disables
debug information and leaves stripping unspecified, the shard sets
`RIPR_PACKED_TESTS_ROOT` before Cargo runs. The linker drops symbol tables
from those executables. Panics retain their location, though backtraces
can lose frame names. A profile strip setting or an explicit
`CARGO_PROFILE_TEST_DEBUG` or `CARGO_PROFILE_TEST_STRIP` takes precedence.
The option leaves the CLI, library tests and coverage workflow alone.

The hosted Rust gates, test shards, Focused Tests, Docs Gate and VS Code
end-to-end jobs set `CARGO_PROFILE_DEV_DEBUG=0` and
`CARGO_PROFILE_DEV_STRIP=symbols` before any Cargo call, to match the workspace
test profile. With only one of the two, a `cargo build` beside a test build
recompiles nearly every dependency: 262 of 268 packages in one test shard
(#20418).
Their dev builds lose debug metadata and backtrace symbol names. Changing these
settings can cause a cold cache. Cargo can reuse compatible dependencies across
profiles and still rebuilds crates with different feature sets. The Markdown
contracts, full precommit, packaged server and genuine editor fixture still run.

Test programs are linked without symbol names (`[profile.test] strip = "symbols"`
in the workspace `Cargo.toml`). About 380 of them link the whole library, and
with names they no longer fit a hosted shard's disk (#21160). Panic messages
keep their file and line; set `CARGO_PROFILE_TEST_STRIP=none` to name backtrace
frames.

Separate gate/shard caches restore compatible default-branch entries. Only
selected manual main qualification may save (shard 1 for tests); no PR/G write
or automatic warmer is added. Missing, incompatible or evicted entries require
cold recomputation. #7827 pins these domains and mandatory consumers; #7685 owns
contamination controls. Hit rates, persistence and cold cost require native proof;
restore errors remain infrastructure failures.

The diff-scoped PR evidence (`ripr-pr`, review comments, impacted evidence, PR
summary and annotations, each with its `--check`) runs in the `PR evidence` job
of `rust-gates.yml`, beside the `Rust gates` job (#20606). At the end of the
gates job it took 251 to 2,393 s over 30 green merge-queue runs and made that
job the longest of half of them. The new job has its own checkout, queue guards,
admitted-subject check and build, validates the `pr-evidence` and
`review-comments` rows of the schema sweep on the bytes it wrote, and uploads
them as `<artifact-name>-pr-evidence`. It restores the gates job's cache domain
and never saves it. It does not use the self-hosted scratch trees, whose names
and lease belong to one job per run attempt. `routed-rust.yml` reads one
`rust-github` result for the whole workflow, so any job failing fails `Ripr Rust Small
Result`. That result exists only when all jobs have ended: a gate failure stops the
merge group no earlier than the evidence and Perl jobs finish. The guard directly before
the producers also reads the groups ahead (#17438), so evidence does not start
behind an entry whose required result has already failed. Evidence that has
started runs to its end: an entry ahead that fails later, or a gate failure in
its own group, does not interrupt it.

The Perl adapter library tests, `cargo test -p ripr --lib --locked --features
lang-perl -- perl` (#17207), run in a third job, `Perl library tests`, beside
the other two (#20606). The feature needs a separate library test build in
whatever job runs it. As the last step of shard 1 it took 9 to 15 minutes, and
shard 1 was often the longest job of the run (#20418). At the end of the
evidence job it took 10 to 18 minutes and made that job the longest in 13 of 60
green merge-queue runs on December 31, 2026. It runs on every event and uploads
nothing. Its guard directly before the tests reads the groups ahead (#17438). A
queue run no longer waits for the evidence before these tests, so failed
evidence does not skip them. The separate job costs one more hosted job per run.

`<artifact-name>` keeps its `target/` root (`ripr/reports/`, `ripr/receipts/`).
The files of `target/ripr/pr/`, `target/ripr/review/`,
`target/xtask/impacted-evidence/` and
`target/ripr/reports/pr-evidence-summary.{json,md}` are now in
`<artifact-name>-pr-evidence`, with the same root. Each artifact has its own
`ripr/reports/schema-producer-sweep.json`, for the rows that job validated.
Unless the caller sets `upload-success-artifacts`, the `<artifact-name>` and
`<artifact-name>-pr-evidence` uploads happen only when their own job fails: an
evidence-only failure uploads `<artifact-name>-pr-evidence` and not the
`<artifact-name>` reports. The `-nextest` and `-wildcard-calibration` uploads
of the gates job keep their own conditions.

Rust qualification runs dependency, process and network checks once. Their
original diagnostics and exit statuses remain authoritative. Cheap policy
checks precede native enumeration in the gates job (#17438). Local `precommit`
keeps file policy first.

The standalone `cargo xtask ci-policy` checks the complete inventory. With
packed qualification, `ci-policy-native gate` checks the independent targets
and reports `full_proof_pending`. The packed job runs
`target/debug/xtask ci-policy-native ripr` against its prepared workspace.
Result requires both receipts for the same plan, tree and attempt before
accepting coverage (#13705).
Beside the hosted test shards, `ci-policy --covered-by-in-test-shards` leaves the
test-valued `covered_by` selectors to the shard verifier, which checks them
against the tests that ran (`--check-covered-by`,
[RIPR-SPEC-0280](specs/RIPR-SPEC-0280-covered-by-instrument-failure-contract.md)
Rule 12). A selector that names no test then fails that job instead of the gates.
Promotion honesty remains separate. `goldens check-with-fixtures` evaluates once
and produces both required reports. The [product-gate plan](ci/PRODUCT_GATE_PLAN.md)
defines these obligations. Docs-only qualification uses `precommit` with the
frozen inventory and runs both golden and live CLI user-text checks (#17709).
Advisory artifacts remain non-blocking and release packaging stays separate.
The docs gate job may run for 90 minutes: a merge group restores no cache and
`precommit` builds with one cargo job on the hosted runner, and the earlier 45
minute limit cancelled a docs-only entry during Clippy (#19791). Before its
test builds the job adds the test shards' 8 GiB swap file: five merge-group
runs on 2026-12-25 lost their runner in the step that compiles the `ripr`
library unit tests for a `docs/CI.md` change (four with exit 143 during that
compile, one with lost communication and no log), and running out of memory
is the likely cause, though no log recorded memory use (#19956).

The docs gate freezes the fetched protected-main commit, event base and
checked-out integration before selecting work (#14488, #14644). One shared
NUL-delimited inventory retains every outstanding first-parent entry and the
event tip, including removed paths, both sides of renames and edit/revert
pairs. Only ancestry already accepted on the frozen protected branch
discharges prefix work. Precommit coverage and Clippy, the other changed-path
consumers, and the conditional Markdown and capability steps use this same
inventory. Missing or inconsistent identities or inventory refuse narrower
selection. The event base remains separate provenance; the local
`origin/main` ref is not rebound. Ordinary local precommit keeps its existing
selection when the hosted inventory is unset.

The legacy `CI` workflow (`.github/workflows/ci.yml`) no longer runs the
workspace test suite; the routed `Ripr Rust Small` lane owns ordinary
merge-safety, and its runner contract is in
[PRODUCT_GATE_PLAN.md](ci/PRODUCT_GATE_PLAN.md) (#3825). The legacy workflow's
`Perl and release proof` job runs on manual dispatch or a validated frozen-subject
call selecting `run_release_proof`. It has no PR or main-push subscription and
keeps the non-default `lang-perl` feature proof:

```bash
cargo check -p ripr --features lang-perl
cargo test -p ripr --features lang-perl --lib analysis::language::perl
cargo test -p xtask --features perl-identity reports::sarif::identity_tests
```

That job and the `msrv` job add the test shards' 8 GiB swap file before they
build. Both compile the `ripr` lib-test unit, and both have lost the 16 GiB
hosted runner while doing it (exit 143, no compiler error).

A validated callable selection also runs the release-surface package checks
below. Plain manual dispatch runs the Perl proof but does not select these
package steps: their retained predicates require callable subject inputs or
legacy push/PR context. A label alone cannot start this workflow.

```bash
cargo package -p ripr --list
cargo xtask publish-dry-run
release_version="$(cargo pkgid -p ripr | sed 's/.*#//')"
cargo xtask release-readiness --version "$release_version"
```

`cargo xtask publish-dry-run` is the ADR 0027 lockstep rehearsal: it dry-runs
`ripr-contract`, packages `ripr` from the publish stage (a copy of the
workspace whose `ripr` source has no inline `#[cfg(test)]` modules, #14198)
together with `ripr-contract` in one multi-package `cargo package`, fails when a packaged crate is over the
crates.io default upload limit, then builds
the packaged crate the way `cargo install ripr` without `--locked` does: it
unpacks the `.crate`, deletes its `Cargo.lock`, re-resolves, and checks. It
catches a dependency that only compiles under the committed lock (#3787). A
bare `cargo publish -p ripr --dry-run` cannot pass before `ripr-contract`
exists on crates.io, because `ripr` requires it with an exact version.

The legacy workflow's `Rust-only feature lane` job (#4252) runs the Rust-only
feature set (#2400, #3128) on Linux:

```bash
cargo nextest run -p ripr --locked --no-default-features --features lang-rust --no-fail-fast --profile ci
cargo test -p ripr --locked --no-default-features --features lang-rust --no-fail-fast --doc
```

The doctest step runs even when a test failed, because nextest runs no
doctests. The job's limit is 60 minutes (#20634): with one test binary at a
time, run 51703902944 needed 11m49s to build, 5.6 minutes of library tests and
about 27 minutes of integration targets, and the former 45-minute limit
cancelled it before the doctests finished. Under nextest, run 51725777519 took
30.5 minutes; the `ci` profile ends a hung test only after 20 minutes, so the
limit leaves room for that named diagnostic.

It runs on manual dispatch or a validated frozen-subject call selecting
`run_rust_only`. It is not a required check. The required run lints the
Rust-only library with warnings denied (#14263, see
[Clippy policy](CLIPPY_POLICY.md#required-feature-coverage)); it does not
run the Rust-only tests. The Windows advisory lane runs the
same feature set on Windows with `cargo test`. The retained PR diff selector is legacy handling,
not an active subscription: callable selection comes from explicit admitted
inputs, and manual dispatch runs the lane unconditionally.
The CI workflow also has an explicit MSRV job that sets
`RUSTUP_TOOLCHAIN=1.95.0` and runs:

```bash
cargo +1.95.0 check --locked --workspace --all-targets
```

The `release-proof` and `rust-only-features` jobs select the Rust `1.100.0`
build/release compiler. The MSRV job checks the retained `1.95` source minimum
independently of the repository's newer toolchain pin. It runs on manual
dispatch or a validated callable selection with `run_msrv` and has no
independent PR subscription.

The legacy workflow's `release-proof`, `rust-only-features`, and `msrv` jobs
run on `ubuntu-latest`. They carry release-surface and baseline proof and must not
depend on self-hosted runner capacity when preparing a source release. The
routed Rust-small workflow remains the swarm development lane that selects
self-hosted runners when available and falls back to hosted capacity.

Local shaping commands are intentionally separate from CI because they mutate
the worktree:

```bash
cargo xtask shape
cargo xtask fix-pr
cargo xtask commands
cargo xtask pr-summary
cargo xtask pr-ready
cargo xtask pr-triage-report
cargo xtask gh-pr-status --pr <number>
cargo xtask suggested-fixes
cargo xtask check-command-catalog
cargo xtask precommit
cargo xtask check-pr
cargo xtask fixtures
cargo xtask goldens check
cargo xtask golden-drift
cargo xtask test-oracle-report
cargo xtask dogfood
cargo xtask critic
cargo xtask reports index
cargo xtask receipts
cargo xtask receipts check
```

They are safe to run before checks. `shape` runs `cargo fmt`, sorts allowlists,
ensures `target/ripr/reports`, and writes a local report. `fix-pr` currently
runs `shape`, refreshes `pr-summary`, and writes a local fix-pr report.
`commands` writes the xtask mutability catalog under `target/ripr/reports/` so
agents can distinguish mutating commands, non-mutating checks, report-only
commands, external-state reads, external-state mutations, and
argument-dependent commands.
`check-command-catalog` verifies that the help catalog and mutability catalog
stay aligned, that write surfaces are documented, and that external-state
mutations remain judgment-required.
`pr-summary` writes `target/ripr/reports/pr-summary.md` from git diff/status.
`pr-ready` writes `target/ripr/reports/pr-ready.md` and
`target/ripr/reports/pr-ready.json` by composing worktree doctor, command
catalog, PR summary, critic, receipts check, suggested fixes, generated-clean,
and badge diff policy into one advisory local operator packet.
`pr-triage-report` writes the advisory open-board hygiene report as Markdown
and JSON.
`gh-pr-status --pr <number>` writes a read-only merge-readiness packet for one
PR as Markdown and JSON, including merge state, required check status when
GitHub exposes it, reviews, Droid status, and the next safe action.
`suggested-fixes` writes a deterministic repair patch and companion report
under `target/ripr/reports/`; it suggests allowlist ordering fixes and docs
index table ordering for specs and ADRs, plus traceability behavior block
ordering by spec ID and capability block ordering by spec ID and capability ID.
It never writes badge values, baselines, suppressions, goldens, dependency
exceptions, or schema changes.
`precommit` is the cheap non-mutating local guardrail. `check-pr` is the
review-ready local gate and intentionally does not run package or publish
dry-run checks. `check-badge-diff-policy` fails ordinary PRs that carry
generated badge endpoint diffs, while `check-generated-clean` fails generated
target/sample build residue and shares the same badge endpoint boundary.
`fixtures` and
`goldens check` validate the current fixture and
expected-output scaffolding without accepting output drift. `golden-drift`
writes advisory Markdown and JSON summaries of semantic expected-output drift
for reviewers. Required Rust CI runs `cargo xtask goldens check-with-fixtures`.
For a PR running without an explicit subject SHA, the gate checks for an advanced base.
A clean merge against that base runs in a temporary worktree under the resolved
job scratch directory (`TMPDIR`, falling back to `RUNNER_TEMP` on hosted jobs).
An unchanged base or an unavailable base fetch leaves goldens on the admitted
checkout. A confirmed merge conflict fails preparation. Exact-subject runs use
their admitted checkout directly. For a fresh merge, Cargo gives its workspace packages a distinct artifact identity, reuses
registry dependencies, and writes the fresh executables under that worktree.
The original admitted checkout and its binaries remain available for capability
and verdict checks. PR evidence builds its own in its separate job. The gate writes its golden reports and wildcard
calibration outputs to the usual upload paths.
It evaluates each selected fixture once and writes both `fixtures.md` and the existing golden
reports from that in-memory result. It retains preparation, assistant-loop corpus,
expected-class ratchet, drift, line-ending and provenance checks. The fixture
report retains its fixtures-only verdict; golden-only failures still fail the
combined command. Early preparation or report-write failures return non-success
and do not establish both reports. Both obligations remain in the gate plan;
the workflow reports the actual `goldens_fixtures` step outcome and retains
both reports instead of claiming two independently executed steps. The command
does not reuse prior reports or itself establish a hosted timing improvement (#8198).
`test-oracle-report` writes an advisory baseline for the strength
of `ripr`'s own Rust test oracles. If no tests are selected, both report formats
use status `not_run` and explain that oracle evidence was not established; this
is distinct from a nonempty all-strong `pass` and remains advisory. `dogfood` writes a
`ripr`-on-`ripr` report from stable fixture diffs; its findings stay advisory,
but the command, and `ci-full`, fails when any scenario records errors (report
status `warn`). `critic` writes an advisory
adversarial review packet from the current diff, reports, and receipts.
`reports index` writes a reviewer front door for generated reports and includes
the repo-ops packet statuses for command mutability, PR-ready, worktree doctor,
PR triage, per-PR merge readiness, generated-clean, badge diff policy, command
catalog coverage, critic, receipts, suggested fixes, and `check-pr`.
`receipts` writes machine-readable gate evidence under `target/ripr/receipts`,
and `receipts check` validates the receipt set.

The fuller automation model is documented in [PR automation](PR_AUTOMATION.md).
Deterministic shaping should happen locally; CI should verify the committed
tree and upload reports when available.

Codex Goals runs should treat CI artifacts as campaign receipts. A campaign can
advance through multiple work items, but each scoped PR should leave the same
shape/check/report artifacts that CI uploads for human review.

Current policy checks write Markdown reports to `target/ripr/reports` when they
run. The Rust workflow generates `target/ripr/reports/index.md` and writes it
to the GitHub Actions job summary when present. To keep ordinary PR CI cheap,
it uploads the report and receipt directories as the `ripr-pr-reports` artifact
only on failure or when the PR is labeled `full-ci`.

Local policy checks can also be run directly:

```bash
cargo xtask check-static-language
cargo xtask check-no-panic-family
cargo xtask check-allow-attributes
cargo xtask check-local-context
cargo xtask check-file-policy
cargo xtask check-executable-files
cargo xtask check-workflows
cargo xtask check-spec-format
cargo xtask check-spec-numbering
cargo xtask check-fixture-contracts
cargo xtask check-traceability
cargo xtask check-capabilities
cargo xtask check-workspace-shape
cargo xtask check-architecture
cargo xtask check-public-api
cargo xtask check-output-contracts
cargo xtask check-identity-registry
cargo xtask check-doc-index
cargo xtask check-readme-state
cargo xtask markdown-links
cargo xtask check-pr-shape
cargo xtask check-generated
cargo xtask check-command-catalog
cargo xtask check-badge-diff-policy
cargo xtask check-generated-clean
cargo xtask check-dependencies
cargo xtask check-supply-chain
cargo xtask check-process-policy
cargo xtask check-network-policy
```

Fixture and golden scaffolding checks can be run directly with:

```bash
cargo xtask fixtures
cargo xtask goldens check
cargo xtask golden-drift
cargo xtask test-oracle-report
cargo xtask dogfood
cargo xtask critic
cargo xtask reports index
cargo xtask receipts
cargo xtask receipts check
```

The VS Code workflow currently runs:

```bash
cd editors/vscode
corepack enable npm
npm ci
npm run compile
npm run package
xvfb-run -a npm run test:e2e
```

The extension e2e (`vscode-e2e.yml`) runs as a job of an admitted `merge-ready` or merge-group routed run when the selected diff changes `editors/vscode/**`, `ci.yml`, `vscode-e2e.yml` or `routed-rust.yml`, or admission supplies the `vscode` or `full-ci` label. PRs use the admitted PR diff. Merge groups compare G with its unique common ancestor with a freshly fetched destination tip, then test the queued composition. The event base may itself be an unlanded lower G, so it is not a complete comparison baseline. A lower prefix landed with the same commit identity becomes part of the destination; unreadable, shallow, disconnected or ambiguous destination history keeps extension proof selected. The `vscode surface` job selects on any classification failure. Other PRs and groups skip it. The legacy `CI` workflow runs it on manual dispatch or a validated frozen-subject call selecting `run_vscode`; its main-push subscription is retired. A skipped selected e2e fails the required routed result (#12122, #8082).

The selector first tries an anonymous, bounded bare fetch of the exact comparison
commits and their trees from this public repository. It does not need source
blobs or a working copy. An unavailable or invalid fast-path subject retains the
original complete checkout. Both paths run the same conservative selector and,
for merge groups, freshly fetch the protected destination before choosing the
comparison base. No prior selection result is reused. Local Git controls cover
blobless transport and full-checkout parity; net hosted runner-time savings
require a complete native run, including misses and fallback costs.

The `test:e2e` step launches a headless VS Code instance via `@vscode/test-electron`, activates the extension in a fixture Rust workspace, and runs the smoke test suite. `xvfb-run` provides the virtual display required on Linux CI runners. The runner pins host user-data at `target/ripr/vscode-test-user-data` (logs under `logs/`). If the host fails — including before Mocha starts — it copies a size-capped, redacted log subset into `target/ripr/vscode-test-host-diagnostics/`. The vscode job uploads that directory only on `failure()`, with 5-day retention. Diagnostic collection cannot change the original test exit status and is not a root-cause fix.

The VS Code extension build and extension publish workflows use Node 24. The
reusable editor smoke proof also enables the extension package's pinned npm
package manager before its explicit `npm ci`; the minimum source-build contract
is Node 24 or later and npm 11 or later. This is separate from the VS Code
extension-host compatibility declared in `editors/vscode/package.json`.

The coverage workflow currently runs:

```bash
cargo llvm-cov clean --workspace
cargo build -p ripr
RIPR_TEST_BINARY="$PWD/target/llvm-cov-target/debug/ripr" CARGO_PROFILE_TEST_STRIP=debuginfo target/debug/repo-policy run-coverage
```

The workflow prepares the diagnostic adapter and locked fixtures before these
steps. The ordinary build serves fixtures that request `target/debug/ripr`.
The adapter runs `cargo llvm-cov nextest --workspace --all-features --profile ci --lcov --output-path lcov.info`.
The four analyzer-spawning xtask harnesses select its instrumented normal
binary through `RIPR_TEST_BINARY`.

It uploads `lcov.info` as the `rust-lcov` GitHub Actions artifact and uploads
the same file to Codecov with the `rust` flag and `rust-workspace` upload name.

Coverage runs only on explicit manual dispatch. The `rust-lcov` artifact upload
is attempted with `always()`, retains the file for five days, and fails if the
file is absent. The Codecov upload is selected on dispatch, uses the repository
`CODECOV_TOKEN` secret, and sets `fail_ci_if_error: false`; upload errors are
non-blocking. Retained push, same-repository PR, and fork-skip predicates are
dormant because the workflow subscribes to none of those events. Fork PRs do
not start coverage or artifact generation.

Codecov project and patch status checks are not yet branch-protection gates.
After the emitted status names and baseline are stable, a later scoped PR can
ratchet Codecov status requirements and branch protection separately.

**Coverage Baseline Calibration**

As of 2026-05-04, the main branch coverage baseline is stable at **75.5%**
(product crate: 94.8%, automation: 59%). The project target of 75% in
`codecov.yml` is appropriate for this baseline.

Codecov now tracks product and automation coverage separately to prevent
automation code from obscuring product quality:

- **Product crate** (crates/ripr/src/): target 94% (project), 94% (patch), threshold 1%/3%
- **Automation** (xtask/src/): target 59% (project), 75% (patch), threshold 1%/10%
  The automation project target aligns with the current 59% baseline, allowing ratchet
  growth as xtask debt is paid down. The patch threshold of 10% provides initial ratchet
  tolerance for the large, unevenly-tested xtask main.rs.

The component split uses Codecov's path-based named statuses. Future coverage
ratchets should follow the [calibration strategy](IMPLEMENTATION_CAMPAIGNS.md).

The Test Analytics workflow currently runs the all-features suite as four
nextest hash partitions (#12916), mirroring the required shards, plus doctests
on shard 1 only:

```bash
cargo nextest run --workspace --all-features --profile ci --partition hash:N/4
cargo test --workspace --doc
```

Test Analytics runs only on explicit manual dispatch. A combine job verifies
that its four partitions form a disjoint, complete, green cover of the
all-features workspace (`cargo xtask verify-test-shards --all-features`) before
publishing the combined `rust-junit` artifact and advisory slow-test report.
The verifier also requires shard 1’s selected artifact to retain a zero exit
status from `cargo test --workspace --doc`.
The Codecov test-results upload also requires a nonempty `CODECOV_TOKEN`.
The retained fork predicates are dormant because PR events are retired; the
lane remains advisory and the required shards retain blocking enforcement.

### Merge-ready Conflict Notice

A `merge-ready` label on a PR that conflicts with its base starts no
`routed-rust.yml` run, because GitHub creates no `pull_request` run without a
test-merge ref (#9842, #9250).
The label-time `merge-ready-conflict-notice.yml` companion is retired (#14500).
[GitHub's default event policy](https://docs.github.com/en/actions/reference/security/securely-using-pull_request_target#default-policy-for-pull_request_target)
blocks `pull_request_target` in affected public repositories from December 2,
2026; a source change to `pull_request` would still leave conflicting PRs
without a run. No event-policy exception replaces the retired subscriber.

The existing [PR Staleness Watchdog](#pr-staleness-watchdog) supplies the
supplemental comment and `merge-ready conflict` status for a current, same-repo,
non-draft, labelled head whose mergeability is `dirty`. It needs no test-merge
ref and keeps the historical per-head/base marker, status identity, final
eligibility reads and clearing behavior. Its scheduled entrypoint, permissions
and no-checkout/no-dispatch boundary are unchanged.

This intentionally replaces the old label-time notice with the next healthy
scheduled sweep: the nominal cadence is 30 minutes, plus scheduling, runner
queue and execution time. It is not a 30-minute maximum or a five-minute
admission promise. Unreadable mergeability or API errors can defer a head to
later sweeps; queued heads whose mergeability remains unknown are not covered
by this notice. GitHub still blocks merging a conflict immediately, and the
required native G proof remains mandatory. The supplemental status/comment is
not the required Result. Resolve the conflict before requesting the current PR
Result; do not repeatedly relabel an in-flight request to obtain a notice.

### Base Still Merges Cleanly (rust-gates)

`actions/checkout` tests the merge ref as it stood when a pull-request run was
admitted. The `Base still merges cleanly` step of `rust-gates.yml` (`pull_request`
events only) runs just before `Required Rust tests`, fetches the current base and
runs `git merge-tree --write-tree HEAD^2 origin/<base>`. If the base moved and now
conflicts with the PR head, the step fails with an error naming the base, the PR head
and the remedy (merge the base, resolve, re-apply `merge-ready`), so the required
check goes red before the ~18-minute test step instead of after it (#10341). It cannot
cancel the run (that needs `actions: write`) and it only looks once, so a conflict
that appears later still finishes the run. It fails open: a failed fetch, or a Git
older than 2.38 (no `merge-tree --write-tree`), emits a warning and passes. Its
outcome has its own row in the gate summary. `xtask/tests/rust_gate_merge_ref_check.rs`
runs the step's script against real Git repositories.

### PR Staleness Watchdog

GitHub sometimes silently drops the `pull_request` event delivery that creates
the `routed-rust.yml` run for a pushed PR head SHA, leaving a PR blocked with
no required check to retry (#4937; incidents #4528/#4537 ~9 hours dark,
#4923 ~35 minutes).
`.github/workflows/pr-staleness-watchdog.yml` runs every 30 minutes, finds open
same-repo, non-draft PR heads with no `Ripr Rust Small Result` check run on the
head SHA, and reports them (step-summary row plus a workflow warning). It is
alert-only (#4986; issue #4937 option ii): it never dispatches
`routed-rust.yml` and holds no `actions: write` permission. With
merge-ready-label admission, a labeled head without the required check is a
dropped label-triggered delivery, a push made after the label, or a conflicting
head with no merge ref (#7079). A conflicting (`dirty`) PR silently gets zero
`pull_request` runs because `routed-rust.yml` evaluates from the merge ref,
which does not exist while the PR conflicts. The watchdog cannot tell a
dropped delivery from a post-label push, but its summary row carries each PR's
`mergeable_state`, so the conflicted dark mode is distinguishable from both at
a glance. A head mutated after the request has revoked its own admission
and must not be qualified by a lighter branch-head dispatch (which skips the
`pull_request`-scoped PR-evidence steps). Before re-applying the label, check
merge conflicts first: query the PR's `mergeable_state`; `dirty` means repair
the conflict, then re-apply `merge-ready` for the composed head. That handoff also governs recovery from a
dropped delivery. The watchdog lists `routed-rust.yml` PR runs for the head
SHA and matches each request to the target PR. It reports queued or in-progress
requests as in flight because re-applying the label would cancel them. For the
newest completed request, it reads one page of jobs from the current attempt
and verifies the Result job's exact check-run ID, head and suite. The commit
check listing can omit older suites, and an older attempt in the same suite
can retain its Result. An unreadable or ambiguous read defers the head. When
preparing a re-apply notice, the watchdog finishes its comment census and final
eligibility read before publishing the verdict or writing on that head
(#15577). The sweep stops starting heads after a time budget
(`WATCHDOG_BUDGET_SECONDS`, default 420 s, under the 10-minute job cap). It
reports the unreached heads in its totals and a `Partial sweep` warning, and
it rotates its start by run number so successive sweeps cover different heads
(#18642). Mergeability is read once per head and never retried
in-sweep (#14636): `mergeable_state` is not resolved for heads in the merge
queue, which read `unknown` on repeated polls, and the former in-sweep retry
spent 10 s of sleep per queued head, which alone exceeded the job cap once most
eligible heads were queued. A non-queued head that reads `unknown` is the lazy
first read after a base push and resolves on its own. A head whose
mergeability is still unreadable is classified `mergeability unreadable` and
deferred to the next sweep rather than given the re-apply remedy, which cannot
create a merge ref for a conflicted head; it is counted in the sweep totals and
re-read by the next sweep, so each sweep defers a head at most once per
interval; a queued head can stay unresolved for as long as it remains queued,
because GitHub does not resolve mergeability for a queued head. Conflict
detection requires `mergeable_state == "dirty"`, so conflict notices are
unavailable for those heads — and a queued head is the
worst place to lose that signal, because it is about to merge. The sweep says so
per head and in its totals rather than implying coverage; the queue's own
`removed_from_merge_queue` event with `reason=merge_conflict` is the only signal
that exists for a queued head, and watching it is a separate change. Drafts and
fork heads are
not qualified, as are PRs without the `merge-ready` label (no request was made); the sweep still clears their stale conflict status, as described below. The one write is the conflict report (#10136): a labeled, non-draft, same-repo PR that is `dirty` and whose head has no `merge-ready conflict` failure from the actions bot gets one comment per head and base plus that failing status (preserving the marker and context of the retired label-time notice), and a PR that is no longer conflicting and still carries that failure gets a success status. The job holds `pull-requests: write` and `statuses: write` and still never dispatches. A labeled, non-draft, same-repo head that is not conflicting (mergeability computed), has no required check and no merge-ready run in flight was pushed after the label or lost its label event: the sweep comments once per head (marker `merge-ready-dark`) asking the author to remove and re-apply `merge-ready` (#10136). The comment names the cause (no run exists, or a run finished without the check, for example an admission refusal), and the sweep stays quiet for 10 minutes after any PR activity so a label just applied is not mistaken for a dropped one. A draft or unlabeled same-repo PR whose head still carries the actions bot's failing `merge-ready conflict` status gets a success status, so a removed label or a draft conversion does not leave a stale red status (#10136). Each sweep's summary table is the audit
trail. `xtask/tests/pr_readiness_workflow_contract.rs` pins the alert-only
shape (no dispatch command, no `actions: write`), the in-flight check, and
the `mergeable_state` column.

#### Inspect queued heads against main

See the [operator observation contract](MERGE_WATCH_POLICY.md#operator-queue-conflict-observation-contract)
for partial fetches, pathless conflicts and private output-directory permissions.

Run `cargo xtask merge-queue conflicts <new-output-directory>` to inspect the
current private swarm queue on demand. It requires Git with `--attr-source`
and `merge-tree --write-tree`, authenticated read
access through `gh api --paginate --slurp` (GitHub CLI 2.48 or newer), and Git read access to the swarm through SSH. Saved-page replay skips `gh` and requires Git read access for nonempty snapshots. The output
directory's parent must exist. The initial fetch can use the operator's configured
transport and credential helpers. It disables hooks and fetches complete
objects. The later Git comparisons disable lazy fetching, ignore system and
global Git configuration such as custom merge drivers, use each compared
base commit as the source for repository attributes (including built-in merge
rules), ignore the user attributes file, and do not check out
the candidate trees. An unsupported `--attr-source` is detected once and leaves every head
unexamined with a Git upgrade hint. The command records the paginated queue response
as `queue-pages.json`, fetches the observed commits into a fresh bare
`objects.git`, and writes `queue-conflicts.json`. To repeat the comparison on
exactly the same input, pass `--input <saved-queue-pages.json>` with a new
output directory. Normal completion and handled failures remove the private
object store. A killed process may leave `<new-output-directory>/objects.git`;
remove that directory after confirming its command has exited.

Each entry compares the PR's observed head to the same main commit. GitHub's
queue order and speculative merge-group results are separate evidence.
Pagination refuses differing main commits, inconsistent counts or positions,
and repeated PRs. The pages describe the observed membership during the
read; GitHub can change membership afterward.

A conflict lists Git's paths. Where the same path stays conflicted up to a
verified first-parent edge, the report identifies the commit at which its
latest continuous conflicting interval began. The command walks back at most
64 first-parent edges per conflicted head after finishing the base comparisons.
A null boundary carries the reason history could not establish the transition.
The whole command gives its child operations a shared 480-second budget.
Missing objects, timeouts and other failed comparisons produce an explicit
`unexamined` row and a nonzero exit once the report has been written. A failed
census cannot produce a complete report. The operator can inspect the evidence
and coordinate with the PR owner. The command has no GitHub write operation
and the scheduled watchdog does not invoke it (#14705).

#### Read the queue health report

Run `cargo xtask merge-queue health` to see how the queue behaved over the last
24 hours. `--hours <n>` accepts 1 to 168. It sends only GraphQL queries and REST
`GET` requests through an authenticated `gh`, changes nothing on GitHub, and no
workflow runs it. It writes three files under `--out` (default
`target/ripr/reports/merge-queue`):

- `queue-health.md` and `queue-health.json`: the report.
- `queue-health-pages.json`: the answers it was built from. Pass this file to
  `--input` to rebuild the report without GitHub. A replay keeps the saved
  clock and can narrow the window but not widen it.

How to read the numbers:

- **Not established (`null`)** means the section is incomplete, and
  `completeness.reasons` says why. It never means zero. A refused or malformed
  read also makes the command exit nonzero after it writes the report. Reaching
  a page or inspection limit does not. An unhealthy queue does not either.
- **Merges** come from each pull request's merge time. A successful merge also
  produces a removal event, so **removals without a merge** (`ejections`)
  exclude those. The JSON lists pull requests where the two sources disagree.
- **Manual removals** are split into the queue bot, other bots and people. The
  event does not say why the bot removed an entry, so the report does not call
  it a failure.
- **Failed, then cancelled** is a group whose own checks failed before the
  workflow cancelled the rest of it. **Superseded** is a group stopped by the
  native queue guard, or one with no failed job that was followed by a group on
  another base during the same stay in the queue. The guard also stops a group
  when one ahead of it has already failed. Any other cancelled group is
  **cause unknown**. At most 100 failed or cancelled runs are inspected, the
  cancelled ones first; if some are left, these counts and **Failed** are null.
  When the queue events are missing and a cancelled group needs them to be
  sorted, only **superseded** and **cause unknown** are null.
- **Rebuilt groups** counts the extra bases each pull request was tested on
  during one stay, starting from the first group in the window. Leaving and
  re-entering the queue starts a new stay. Repeated attempts of one run are
  counted separately in the JSON.
- **Run seconds** go from the run's start to its last update. Cancelled groups
  never count as passing runs.
- **Queue length** is the length when the command ran, not a history.

The [health tests](../xtask/src/reports/merge_queue/health/tests.rs) cover the
counting and refusal rules with inline answers. They do not check GitHub's live
schema.

### Preview or post one queued conflict notice

From a conflict row in `queue-conflicts.json`, copy the PR number, the observed
main SHA and the PR head SHA. Use a separate, new output directory for every
attempt. Preview requires authenticated read access to the repository and its queue.

```sh
cargo xtask merge-queue conflict-notice <new-output-directory> <pr> <main-sha> <head-sha>
```

The command checks the live queue entry, fetches just the selected commits and
reruns the Git comparisons. A preview includes the paths and their verified
first-parent transitions. Clean heads and incomplete or unattributed
comparisons produce no advisory. The JSON receipt records the comparison and
the disposition. The existing private-directory guidance applies.

To publish the previewed observation, repeat the command with the same SHAs,
a fresh output directory, and `--post`. That mode requires a local operator
with permission to comment on the PR. It can add one comment. It reads
existing comments across all pages and checks current main, PR head and native
entry again immediately before submission. Serialize attempts for the same
PR. GitHub's comment endpoint has no atomic membership check or unique marker
constraint. The comment therefore names both observed commits. A later serial
run suppresses the same trusted marker. The command commits the immutable
`queue-conflict-notice-pending.json` intent before dispatch and writes the final
`queue-conflict-notice.json` separately. A failed final membership or comment
read records `not_submitted`. A transport failure after dispatch records
`unconfirmed`. If the terminal receipt cannot be committed, the diagnostic
retains the comment ID or the transport error alongside the storage error.
After an uncertain submission, copy the first line of the saved intent's
`body` and look for that exact marker in comments on the original PR:

```bash
gh api --hostname github.com --paginate repos/EffortlessMetrics/ripr-swarm/issues/<pr>/comments --jq '.[] | [.id, .user.login, .author_association, (.body | split("\n")[0])] | @json'
```

Compare the first line and confirm the author is the authenticated operator or
has a MEMBER, OWNER or COLLABORATOR association. This read also works after main
moves or the PR leaves the queue. A matching comment supplies its ID. An
incomplete API read leaves delivery uncertain. While the original membership
and commits still match, a preview in a fresh directory also checks for the
marker. The scheduled watchdog does not run this command.

### Issue Staleness Watchdog

Open investigation issues often cite repo-rooted `path:line` evidence that
decays as `main` moves (#5079). `.github/workflows/issue-staleness-watchdog.yml`
runs weekly (Monday 06:17 UTC) plus on `workflow_dispatch`, lists open issues,
extracts up to five rooted path citations per issue, and asks the commits API
whether each cited path changed after the issue was filed. On a positive signal
it applies `status/needs-reverify` and posts or edits exactly one comment marked
`<!-- issue-staleness-watchdog -->`; it never closes an issue or removes the
label. Bounds mirror the PR watchdog caps in spirit: ≤50 newly labeled issues
per sweep, ≤300 commits-API calls, and a per-sweep step-summary table as the
audit trail. Issues are ordered oldest first across the whole list, and the
start of each sweep rotates by one run's worth of issues (300 calls / 5 paths)
per week, so unchanged issues cannot spend the commits budget ahead of later
ones forever. A `refresh` dispatch input re-checks issues that
already carry the label and updates the owned comment only.
`xtask/tests/issue_staleness_watchdog.rs` replays the sweep script against a
fake `gh`.

### Main Health Sentinel

The sentinel retains its `9,39 * * * *` timer, manual main-only request and
serialized advisory tracker. It reads prior qualification without product
execution or merge authority. Full selected G qualification remains required;
an H admission Result cannot open or heal the monitor.

`tools/ci/main-qualification.py` requires exact G=M, one native routed run,
current attempt, complete jobs, the authenticated Actions Result and local
workflow sources at M. Result owns applicability; hosted two-shard and docs-only
layouts are supported. A hosted run needs its green `PR evidence` job, or, from
before #20606, the green `PR evidence` step in its gates job. It also needs its
green `Perl library tests` job, or, from before that job, the green Perl step in
the evidence job or in test shard 1. Ambiguous, missing, stale, unreadable, incomplete or
unsupported evidence is **unknown**, fails the monitor and cannot open or heal
the tracker. G≠M is unknown. A failed unlanded G does not diagnose current main.

A GitHub HTTP 5xx or 429, or a read timeout, is retried inside the same 120 s
read budget, and the log names only the HTTP status. A fault that outlasts the
retries stays unknown and fails the monitor. When main has moved past the
scheduled commit (`main_moved`, unlike an unreadable ref), the subject is
superseded: the judge posts a notice and passes, the verdict stays unknown, and
the next run reads the new main. A failed tracker search warns and leaves the
tracker alone; the judge step already carries a red verdict (#17171).

Green records prior qualification, not fresh execution. Red records an
authenticated qualification failure, possibly infrastructure rather than product.
Failures are recorded once per M/run/attempt. Before completion and every issue
mutation, including closure after a recovery comment, the observer rereads main,
sole-run selection and attempt/source/job/check facts. Reads are bounded, not an
atomic write fence or a detection-latency promise.

`main_health_sentinel_contract.rs` runs the real reader and tracker against API
fixtures, including late competing runs, attempt changes and main movement.

#### Observe a frozen native stack

For a frozen-stack observation, record the trunk commit and the ordered PR numbers and head commits
before enrollment. Once GitHub creates the queue entries, record their native
IDs against those same PRs and heads. Seal this file independently of the
workflow that will produce the observation. An arrival after the freeze belongs
to a subsequent cohort. Obtain the two workflow blob IDs from independently
reviewed source.

The JSON file has three required fields. The placeholders below show where to
put full 40-character lowercase hexadecimal Git object IDs and native queue-entry IDs.

```json
{
  "trunk": "<trunk-commit>",
  "members": [
    {"pr": 105, "head": "<first-pr-head>", "queue_entry": "<first-entry-id>"},
    {"pr": 108, "head": "<second-pr-head>", "queue_entry": "<second-entry-id>"}
  ],
  "workflow_blobs": {
    ".github/workflows/routed-rust.yml": "<reviewed-caller-blob>",
    ".github/workflows/rust-gates.yml": "<reviewed-producer-blob>"
  }
}
```

Include every member in order (2–100). Each PR number, head and queue entry
must be distinct. While the landed group commit is still the tip of main, run

```bash
python3 -I tools/ci/main-qualification.py \
  --repository EffortlessMetrics/ripr-swarm --sha "$LANDED_GROUP_SHA" \
  --frozen-stack freeze.json --out observed.json
```

A green verdict with `hosted_group_digest` records a match to the first-attempt
hosted Rust gates job's terminal checkout and clean tracked tree. The existing
Result owns qualification. A stale attempt, suffix-only event, changed source,
or missing receipt yields unknown for a previously green qualification. The
reader preserves an authenticated red Result. The digest grants no authority
to merge and makes no claim about individual shard binaries.

The #14500 contract maps to `HostedStackTests` in
`tools/ci/test_main_qualification.py`.
`test_actual_admission_drives_hosted_producer_for_three_independent_heads`
runs the admission and receipt scripts.
`test_membership_recomposition_and_tampering` and
`test_wrong_source_tree_issuer_attempt_and_marker` exercise refusals in
`hosted_stack` in `tools/ci/main-qualification.py`. The workflow steps are
`Record hosted group checkout` in `rust-gates.yml` and
`Hosted group receipt …` in `routed-rust.yml`. The API fixture supplies the
resolved step name. Confirming its actual rendering requires a native receipt.

### Golden Re-bless

Re-blessing renderer-prose golden drift used to be a per-agent ritual: run the
arbiter-platform check, read `golden-drift.json`, bless fixture by fixture,
confirm clean, push, and re-request qualification — each step a hand-run
command on the right platform
(`docs/agent-context/validation.md`, "Golden fixtures and the blessing
platform"). `.github/workflows/goldens-rebless.yml` (#11736, Proposal A)
turns that ritual into one bounded `workflow_dispatch` job (`pr` input,
optional `note`). The dispatching actor still decides *that* a PR's goldens
should be re-blessed; the workflow owns *whether that judgment is safe*.

The pipeline has four jobs so PR-authored code never shares a job with a
write token. `prepare` (`pull-requests: write`) is pure `gh api` (no checkout,
no PR code): the input is validated as a PR number, the PR must be open and
unmerged on this repository (fork heads are refused — the token holds no write
there), and it must be mergeable, because `refs/pull/N/merge` only exists
while the PR merges cleanly. It then records its convergence claim in the
PR_AUTOMATION.md house format and refuses while another actor's claim is
younger than 4 hours. It refuses a head branch that is the default branch, is protected, or whose protection cannot be read. `bless` (`contents: read`, no token) checks out the
two-parent integration tree the required merge-ready qualification already
compiles and executes, with `persist-credentials: false` and `fetch-depth: 2`, verifies the merge commit's second parent is the preflight head (a stale merge ref is refused), restores no build cache, and runs the judge,
the bless loop and the confirmation. It uploads only a patch and the drift
report as artifacts.

The judge is a jq gate over `golden-drift.json` (status must be `warn`, at
least one entry, zero `check.json`-surface entries, all nine semantic arrays
empty) plus an independent `git diff --no-index` byte compare of every
drifted fixture's `check.json`. The byte compare is deliberately stricter than
the classifier's normalized `formatting_only` label: a renderer PR that only
moves finding locations inside `check.json` changes the machine contract and
is refused here even though the classifier calls it formatting-only. The judge
runs beside PR-authored xtask, so it is a consistency check on that tier's
output, not the authority boundary. The bless loop runs `cargo xtask goldens
bless` per fixture, deriving each `--reason` from that fixture's own `SPEC.md`
id, all-or-nothing: a mixed drift set (semantic `human.txt` changes,
`check.json` entries, contract or run errors) is refused whole, and the
`refuse` job comments the classified drift on the PR with zero pushes.

`publish` (`contents: write`) executes no PR-authored code. It checks out the
preflight head SHA, validates the patch (fixture names match
`^[A-Za-z0-9_][A-Za-z0-9_-]*$`, every touched path is a regular file under
`fixtures/<judged-name>/expected/`, no renames, copies, symlinks or mode
changes), applies it on top of that head so the bot commit has the PR head as
its only parent (no merge of the base branch enters the PR branch), checks the
`git ls-remote` writer guard, and pushes one bot-authored commit. The Git
push credential is injected only in that step; the other jobs hold only the
`GITHUB_TOKEN` scope their `gh api` calls need.

Trust boundary: a `workflow_dispatch` runs the workflow file from whichever
ref the dispatcher selects, and the job guard `github.ref ==
'refs/heads/main'` cannot defend against a modified copy of the same file. The
boundary this route relies on is repository write access, since a dispatcher
can already push to any unprotected same-repository PR branch. Pinning the
publish job to the default branch with a deployment-branch-restricted
environment is a settings change tracked in #12855.

Re-arm is a comment, not a label flip. A `GITHUB_TOKEN` push and label edit
create no workflow runs, so the route cannot restart admission and
qualification itself; after the push it comments the exact command (remove and
re-apply `merge-ready`) and leaves labels untouched, so a cancelled run can
never strand a PR without its label. Non-goals: no semantic-drift auto-bless
ever, no bypass of the evidence-promotion honesty gates, no required-check
authority, no Windows evidence. `xtask/tests/goldens_rebless_workflow_contract.rs` pins the route:
the merge-ref checkout, `persist-credentials: false`, fork/conflict
preflight, the 4h claim scan, the locked-manifest fetch list, every judge
gate, the byte-identity witness, the SPEC-derived bless loop, the
confirmation-before-push ordering, the job split between PR-authored code and the write token, the patch validation and head-parented push, the comment-only re-arm, and
the allowlist budget row.

### Self-Hosted Runner Placement

The everyday required Rust gate uses `routed-rust.yml`'s GitHub-hosted gates and
test shards and exposes the single branch-protection check
`Ripr Rust Small Result` (#14200). Shared scratch support in the reusable gate
is available only when explicitly selected by a separate caller.

The auxiliary placement below reflects current workflow declarations, not the
older shared-runner migration plan. PR-label predicates left in some jobs do not
create subscriptions. The protected routed caller above retains its narrow
bootstrap label route, explicit manual authority and merge-group support; this table does not
establish queue activation, installed runner capacity, or execution within a
20-minute qualification budget.

| Workflow / job | Declared runner | Current admission |
| --- | --- | --- |
| `ci.yml` release, Rust-only and MSRV jobs | `ubuntu-latest` | Manual dispatch or frozen-subject callable selection |
| `ci.yml` identity and result jobs | `ubuntu-latest` | Frozen-subject callable path only |
| `ci.yml` `vscode` via `vscode-e2e.yml` | `ubuntu-latest` | Manual dispatch or callable `run_vscode` selection |
| `coverage.yml`, `test-analytics.yml` | `ubuntu-latest` | Manual dispatch only |
| `future-clippy.yml` both jobs | `ubuntu-latest` | Manual dispatch only |
| `kani.yml` | `ubuntu-latest` | Retained schedule or manual dispatch |
| `security.yml` `cargo-deny` | `ubuntu-latest` | Retained schedule or manual dispatch |
| `security.yml` `deny-tracker` | `ubuntu-latest` | Schedule on main in this repository, after cargo-deny success or failure |
| `security.yml` `dependency-review` | `ubuntu-latest` | Manual dispatch with explicit base/head commit IDs; no PR subscription |
| `source-of-truth.yml` both jobs | `ubuntu-latest` | Retained schedule or manual dispatch |
| `badge-endpoints.yml` | `ubuntu-latest` | Manual dispatch only |
| `droid-security-scan.yml` | `ubuntu-latest` | Weekly schedule or manual dispatch |

Automatic Droid PR review was retired in #8052. The separate `@droid`
comment listener was retired in #12973.
The auxiliary jobs retain their own cache and runner contracts. See the current
[workflow declarations](../.github/workflows/) for exact job guards and timeouts.

Publication workflow `publish-extension.yml`, the read-only release VSIX builder
`release-vsix.yml` and server-binary rehearsal `release-server-binaries.yml`, and branch protection
(`.github/settings.yml`) are intentionally out of scope for this placement
change. Public release publication belongs to `EffortlessMetrics/ripr`.

## SARIF and Policy Contract

Campaign 5B SARIF work is governed by
[RIPR-SPEC-0008](specs/RIPR-SPEC-0008-sarif-ci-policy.md). The contract is
advisory by default: generating SARIF must not make ordinary pull requests
block unless an explicit baseline policy mode is requested.

The defaults-first adoption contract in
[RIPR-SPEC-0009](specs/RIPR-SPEC-0009-defaults-first-adoption.md) keeps that
stance for first-run CI recipes: copyable or generated GitHub Actions should
upload review guidance by default, not fail CI unless the repository opts into
a baseline policy.

SARIF artifact commands:

```bash
cargo run -p ripr -- check --format sarif > target/ripr/reports/ripr-findings.sarif.json
cargo run -p ripr -- check --format repo-sarif > target/ripr/reports/ripr-seams.sarif.json
```

The results array is bounded by `RIPR_SARIF_RESULTS_BYTES` (default
`1000000`, `0` removes the cap). When a result is left out, the file carries a
warning `toolExecutionNotifications` entry, `ripr check` warns on stderr, and
the generated workflow's log and job summary state how many are missing
(#20332). To change the cap there, set the variable in the workflow `env:`.

SARIF consumes configured severity from `ripr.toml`:

| Config severity | SARIF behavior |
| --- | --- |
| `warning` | `level: "warning"` |
| `info` | `level: "note"` |
| `note` | `level: "note"` |
| `off` | omitted |

The opt-in baseline policy compares current SARIF against a checked-in baseline
using `ruleId` plus `partialFingerprints.riprFingerprintV1`.

The local policy command writes `target/ripr/reports/sarif-policy.{json,md}`:

```bash
cargo xtask sarif-policy \
  --current target/ripr/reports/ripr-seams.sarif.json \
  --baseline .ripr/sarif-baseline.json \
  --mode baseline-check
```

To make new warning-level results blocking, opt in explicitly:

```bash
cargo xtask sarif-policy \
  --current target/ripr/reports/ripr-seams.sarif.json \
  --baseline .ripr/sarif-baseline.json \
  --mode fail-on-new-warning
```

Missing baselines remain advisory by default. Use `--missing-baseline error`
only when the repository has deliberately adopted a required SARIF baseline.

Policy modes:

| Mode | Default? | Behavior |
| --- | --- | --- |
| `advisory` | yes | Emit reports and exit successfully. |
| `baseline-check` | no | Report new configured-warning results relative to a baseline. |
| `fail-on-new-warning` | no | Exit non-zero when new configured-warning results appear. |

### Copyable RIPR Advisory Workflow

External repositories can start with a non-blocking pull-request workflow that
installs `ripr`, runs the defaults-first pilot loop, writes repo report and
badge artifacts, uploads them for review, and optionally publishes SARIF to
GitHub code scanning. Preview the GitHub template first:

```bash
ripr init --ci github --dry-run
```

If the preview calls `ripr reports ci-packet` but pins ripr 0.10.0, keep
the template out of CI. That release rejects the command. When a compatible
release is available, preview again. With a compatible pin, generate the
workflow with `ripr init --ci github`. To refresh an existing workflow, follow
the [upgrade guide](INSTALL_CHANNELS.md#refresh-generated-ci-without-resetting-configuration).

GitLab merge-request adopters can start with the smaller advisory slice:

```bash
ripr init --ci gitlab
```

That writes `.gitlab-ci.yml` with `allow_failure: true`, runs `ripr check` and
`ripr review-comments` on merge-request pipelines, and uploads `target/ripr/**`
artifacts. It does not publish MR comments, render SARIF, or configure gate modes.
If your ripr is a development build, read the
[GitLab caveat](ADOPTING_IN_CI.md#gitlab-merge-requests) first.

When the pipeline pins a release older than the generating build, it omits
`review-comments --check-output`, which ripr 0.10.0 rejects.

The generated GitHub workflow uploads `target/ripr` (pilot, workflow, agent, report and review artifacts) and `target/ci` as the `ripr-reports` artifact. The official GitHub
SARIF upload documentation uses `github/codeql-action/upload-sarif@v4`; keep
the RIPR job, artifact upload, and optional SARIF steps advisory until the
repository has chosen a baseline policy.

A released `ripr` generates a workflow that installs the exact version
that generated it, because its steps use that version's commands and flags;
a later release does not change CI behavior until you regenerate. Its
`Install ripr` step runs the `ripr-check` composite Action from the same
release tag (`EffortlessMetrics/ripr/.github/actions/ripr-check@v<version>`,
`install-only: true`), so the installer lives in one place rather than being
copied into every generated workflow (#5409). The tag is the same trust root as
the release archive and checksum the installer downloads. That installer
downloads the release's prebuilt binary from the `EffortlessMetrics/ripr`
GitHub Release and checks it against the release's published SHA-256, which
takes seconds instead of the minutes `cargo install` spends compiling. A
checksum mismatch, a missing checksum, or a malformed archive fails the step
instead of falling back. Windows x64 installs the release's `zip` (extracted
with the `tar.exe` that Windows ships, then `ripr.exe` is run by absolute path);
Windows ARM64 is reported as unsupported. On a runner with no prebuilt archive
(for example Linux ARM32), or when the download fails, it falls back to
`cargo install ripr --version <that version> --locked`, which needs a Rust
toolchain on the runner; on a runner without `cargo` the step fails and says
to add a toolchain step. A `ripr` already on PATH is reused only when it
reports exactly the pinned version. A development build newer than the
latest release cannot pin itself — that version has no release tag, archive
or crates.io package, so the install would fail. Instead it pins the
latest release and warns on stderr, naming both versions and the refresh
command (#5208); the installed release may be older than the generating
steps, so review the workflow and regenerate with a released `ripr` when one
is available. The workflow also restores ripr's analysis cache
(`RIPR_CACHE_DIR`, outside the checkout) with `actions/cache` (pinned to a commit SHA), so later pushes
to a pull request reuse the facts of files they did not change. Entries are
keyed on file contents, configuration, and the ripr version, so a restored
entry that no longer matches is a miss rather than stale evidence. To upgrade, install
the newer `ripr` and compare its `ripr init --ci github --force --dry-run`
output with the committed file (`--force` lets the dry run plan over the
existing file; nothing is written). With `--ci`, `--force` replaces only the
workflow: an existing `ripr.toml` is left unchanged, so refreshing CI keeps the
repository's settings (`ripr init --force` without `--ci` resets the config).
`ripr doctor` flags a workflow that installs ripr unpinned or at another
version; when the pin is the intentional latest-release fallback for the
running unreleased `ripr`, it says so and prescribes upgrading `ripr` first,
since refreshing immediately would rewrite the identical pin. On pull requests the workflow checks out the PR head
commit, not GitHub's `refs/pull/N/merge` commit, so annotation and review
comment lines match the lines in the PR diff after the base branch moves. A
newer push cancels the older run of the same PR. Dependabot runs get a
read-only token, so their inline-comment plan records
`missing_write_permission` instead of attempting a post.

For a CI-first user, the useful output is the artifact packet:

- `target/ripr/pilot/` - first-screen pilot summary, repo exposure snapshot,
  and agent seam packets;
- `target/ripr/workflow/` - selected-seam workflow manifest, commands,
  status JSON/Markdown, review summary JSON/Markdown, the before snapshot,
  and agent packet and brief JSON when a top seam is available;
- `target/ripr/agent/` - compatibility copies of packet and brief JSON for
  the top seam when one is available;
- `target/ripr/reports/` - SARIF files when enabled, repo badge JSON,
  `gap-decision-ledger.{json,md}`,
  `assistant-loop-health.{json,md}`, `first-useful-action.{json,md}`,
  `pr-review-front-panel.{json,md}`, `start-here.{json,md}`,
  `waiver-aging.{json,md}`, `suppression-health.{json,md}`,
  `policy-readiness.{json,md}`, and `index.{json,md}`.
- `target/ripr/review/` - PR test guidance JSON and Markdown when
  `ripr review-comments` runs on pull requests.

CI prepares the before side of the repair loop only. There is no test edit
between two snapshots of one CI checkout, so the workflow writes no after
snapshot, verify JSON, agent receipt, or targeted-test outcome. The
`ripr repair <seam-id> --root .` command the summary gives as its next step
starts the repair where the test edit happens; the
`ripr continue ... --attempt` command it prints runs verify and writes the
receipt. The summary labels the low-level verify and receipt commands as steps
that run after the test edit.

The workflow also writes a `RIPR advisory summary` step summary with one
command, `ripr reports ci-summary --root . >> "$GITHUB_STEP_SUMMARY"`, which
reads the artifacts earlier steps wrote and prints a regeneration route for any
that are missing or malformed instead of failing. When the pinned ripr did not install (even if an older one is on PATH),
the step writes a short summary saying so and pointing at the install step's
log instead of leaving the summary empty. When `target/ripr/review/comments.json`
exists, the summary opens with "What RIPR found in this pull request": the count
of changed-behavior spots where the tests may not notice a wrong result, the first
spot with its missing check, and the `ripr agent repair` start when it is a plain
`ripr agent repair ...` command (an unfinished analysis is never reported as clean).
A changed line RIPR has no test to suggest for (a card whose `gap_state` is
present and not `actionable`) is not one of those spots: the summary and the
pull request summary comment count such lines apart, name the first, and do not
call the result clean. When no test was found to reach the line, they ask for a
first test that runs the function. On a PR with readable guidance, the front page shows the gate status, analysis
limits and available report paths in the `ripr-reports` artifact. Open
`ripr/reports/index.md` there to navigate the complete packet. Missing guidance
and non-PR runs retain the detailed diagnostic sections. To preview those
sections locally against the same checkout and run settings, run
`ripr reports ci-summary --root . --full`. This command reads existing artifacts.
When RIPR reached its item limit, the count of changed-behavior spots reads
"At least N" and one line says how many more findings are in no report.
On pull
requests, the generated workflow writes that report before emitting
changed-line check annotations by default without posting inline review
comments.

See [LLM operator guide](LLM_OPERATOR_GUIDE.md) for the same status, workflow
packet, verify, receipt, and reviewer-summary loop outside CI. See
[PR review guidance](PR_REVIEW_GUIDANCE.md) for the PR-facing annotation
contract and review workflow. See
[PR review front panel workflow](PR_REVIEW_FRONT_PANEL_WORKFLOW.md) for the
first-screen summary that composes PR guidance, first useful action, assistant
proof, assistant-loop health, ledger, baseline, gate, calibration,
coverage/grip, and receipt artifacts.

### Composite Action (`ripr-check`)

For a one-step advisory check without the generated workflow, use the
composite Action in `.github/actions/ripr-check`. A complete workflow:

```yaml
name: ripr
on: pull_request
permissions:
  contents: read
jobs:
  ripr:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v6
      - uses: EffortlessMetrics/ripr/.github/actions/ripr-check@<release tag or commit SHA>
```

Replace the placeholder with a release tag (for example `v0.11.0` once it is
published) or a commit SHA of `EffortlessMetrics/ripr`, not a branch. The default `actions/checkout` (`fetch-depth: 1`) is enough. On a
`pull_request` event the Action fetches the base branch and deepens a shallow
checkout in doubling steps (50, 100, ... 1,600 commits, then the rest) until
HEAD meets the base, so the diff has a merge base (#14800). A full checkout is
not touched. An explicit branch `base` (`origin/main`, `main` or
`refs/heads/main`) or full
commit SHA is fetched and deepened the same way; a `base` starting with `-` is
refused with exit 2 (#15399). On a `push` event to the default branch the base
is the commit before the push, so the pushed commits are what ripr checks. A
`merge_group` run compares with the commit the group was built on
(`merge_group.base_sha`), so a queue that targets a release branch does not
report commits that branch already had. A
run on any other ref with no pull request base (a push to another branch, a
manual `workflow_dispatch` or scheduled run there)
compares with the default branch, which the Action fetches and deepens the
same way (#17884). A manual, scheduled or first-push run on the default branch
itself compares with `origin/<default branch>`, whatever that branch is called,
so it has nothing to compare and reports an empty diff (#20395). A push to
the default branch whose `before` commit the remote no longer has (a force
push removes it) gets a warning and the same comparison, instead of a failed
step; a fetch that fails for any other reason still fails the check (#20404). If `ripr.toml`
sets `analysis.base_ref`, those runs use it instead (with `fetch-base`, the
default branch is still the one fetched and named). With a base such as a tag or
`origin/main~1`, use `fetch-depth: 0`. If history is still missing,
`ripr check` names the repair.

Inputs: `install-only` (`true` installs ripr onto PATH and skips `ripr check`
and the cache step; the generated workflow uses this), `fetch-base` (`true` with `install-only` still fetches the base branch and deepens a one-commit checkout until the two meet, using the job token for that step when the checkout kept no credential; the generated workflow uses this too), `version` (default: the release pinned in the Action at that tag; installs that
release's prebuilt archive after checking its published SHA-256, and falls
back to `cargo install ripr --version <version> --locked` where no archive
exists), `mode` (`instant`, `draft`, `fast`, `deep`, `ready`), `format` (any `ripr check` format,
for example `human`, `json`, `sarif` or `github` for file annotations), `base`
and `cache`. An empty `base` uses the pull request base branch on
`pull_request` events, the bases above on other events, and ripr's own
default-branch detection where the event names no default branch.
`working-directory` (default `.`) is the directory of the repository to check,
relative to the workspace: set it to the `path:` given to `actions/checkout`.
The base is picked and fetched there and `ripr check` runs there; without it a
checkout made with `path:` fails, because the workspace itself is not a
repository (#20398). It must be the repository root: from a folder inside the
checkout ripr sees only the changes and tests under that folder (a Cargo
workspace member loses the tests that live in a sibling crate), and a
`ripr.toml` `analysis.base_ref` at the root is not read by the base step.
`cache` (default `true`) restores and saves ripr's analysis cache under the
runner's temp directory with `actions/cache` pinned to a commit SHA, so later
pushes re-analyze only changed files. ripr checks each entry against file
contents, configuration and its own version, so a stale entry is a miss.
Restore and save are separate steps: the save runs only after a completed
check that wrote a cache file (newer than the check's start) and when the
restore was not an exact hit. A ripr that writes no cache (0.10.0 and
earlier) adds no `actions/cache` warning, and entries restored from an
earlier commit that the check left untouched are not stored again (#18041).
A warm run that only refreshes its `.build-use` retention marker saves
nothing either. As before, a check that could not complete saves nothing. The
check waits one second before running ripr so coarse file times still order
its writes.

Output: the report goes to the job log and to a file. A text report also goes
to the job summary (cut at 60 KB). For a `json` or `sarif` report (and their
`-compact` forms) a following step adds one line read from the report:
`Analysis complete` with the outcome kind and the number of findings the
analysis recorded (a bounded report, `"document_complete": false`, is said to
hold only part of them, and SARIF `results` can list fewer); a bold `No
changed behavior was checked ... not a clean result` line when the outcome is `no_scope`,
`no_changed_lines` or `no_behavioral_candidates`; or a bold `Analysis
incomplete ... this is not a clean result` line when the report says
`"analysis_complete": false`. An incomplete analysis and `no_scope` also get
one warning annotation, so neither reads as a clean run (#20396). A report
without those fields (ripr 0.10.0 and earlier) adds no line. Step outputs are `exit-code` and `report`
(the file's path, for example to pass a SARIF file to an upload step). Findings
are advisory: a completed check exits 0 whatever it found. A check that could
not complete (exit 2, or 3 when ripr declines) fails the step. It also emits one
error annotation and a job-summary line that give the exit meaning and ripr's
own reason (up to eight lines, so a configuration error keeps its fix hint;
the Action sets `RIPR_QUIET` so progress lines stay out of it) ([exit
codes](EXIT_CODES.md)). Replayed report and stderr
text cannot issue workflow commands, except the report of `format: github`,
whose annotations are the point. To block on new gaps,
use the generated workflow's gate modes ([adopting in CI](ADOPTING_IN_CI.md)).

Fork and Dependabot pull requests: the Action needs only `contents: read`. It
writes nothing to the pull request, so it behaves the same on a fork's
read-only token. GitHub scopes a cache that a pull request saves to that pull
request, and the cache lives outside the checkout. Run it on `pull_request`,
never `pull_request_target`. For the summary comment, inline comments, SARIF
upload and artifacts, use the generated workflow above.

The Action's `Install ripr` step is the generated workflow's installer
(#5409, #6245): Windows x64 installs the release `zip` (extracted with the
`tar.exe` under `%SystemRoot%\System32`, flat-root listing only), Windows ARM64
stops with an explicit unsupported error, a missing or mismatched checksum, bad
archive or wrong payload exits 1 with no `cargo install` fallback, and the
installed `ripr` must report exactly the requested version.

### ripr-swarm dogfood review (#12910, #12973)

The repository's automatic `ripr-pr.yml` advisory-comment workflow is retired.
Development checks and review run in the owning session; a Draft job guard would
still allocate a workflow on PR updates. The product analyzer, generated adopter
workflow, and reusable Action above remain available. In-session review can use
`ripr check --committed --mode draft --format agent` with the intended base and
head checked out explicitly. This does not post a comment or supply qualification.

The archive install, published-install matrix, and outcome-page workflows also
remain available through explicit `workflow_dispatch`, without recurring timers.
Their proof payloads, matrices, artifacts, and existing timeouts are unchanged;
manual availability does not establish execution or compliance with a 20-minute
qualification budget. The historical filename `outcome-nightly.yml` is retained.

### PR Test Guidance Annotations

RIPR-SPEC-0012 defines the pinned planning contract for the PR-facing
projection of the same evidence packet. The default CI surface is a GitHub job
summary plus check annotations. Inline PR review comments should
remain opt-in because they create durable review-thread noise when ranking or
placement is wrong.

The generated workflow runs the pure renderer on pull requests:

```bash
ripr review-comments \
  --root . \
  --base "origin/$GITHUB_BASE_REF" \
  --head HEAD \
  --check-output target/ripr/pr/check.json \
  --out target/ripr/review/comments.json
```

That base/head route projects Rust seams only. When the pull request changed
only Python, TypeScript or JavaScript files (the report warns
`preview_language_findings_not_projected` and lists no changed Rust production
file), `ripr reports ci-packet` renders the same `comments.json` from the pull
request's own `check.json` through the gap-ledger route, so the summary
comment, the annotations, the inline-comment plan and the gate read those
languages' cards (#17926):

```bash
ripr reports gap-ledger --root . \
  --check-output target/ripr/pr/check.json \
  --out target/ripr/pr/gap-decision-ledger.json \
  --out-md target/ripr/pr/gap-decision-ledger.md
ripr review-comments --root . --base "origin/$GITHUB_BASE_REF" --head HEAD \
  --gap-ledger target/ripr/pr/gap-decision-ledger.json \
  --out target/ripr/review/comments.json
```

A gap record that gets no card (no repair route, not eligible for a PR comment)
is reported as a changed-line finding to review by hand, never as a clean
result. If either command fails, the base/head report is written again. A pull
request that changed Rust as well keeps the base/head report and its warning.

`ripr reports ci-packet` applies a suppression policy to its `check`, the
base/head `review-comments` route, and diff SARIF (`check --diff … --format
sarif`) before `gate evaluate` runs. The preview-language `--gap-ledger` route
inherits suppression state from the policy-aware `check` output; repo SARIF and
`review-comments --gap-ledger` do not take `--suppression-policy`. Precedence is
`--suppression-policy`, then non-empty `RIPR_SUPPRESSION_POLICY`, then
`[suppressions] path` only when that key is authored in `ripr.toml` (the default
`.ripr/suppressions.toml` spelling alone does not opt in). An explicit path is
validated fail-closed and forwarded to child commands without rewriting; a
non-UTF-8 `RIPR_SUPPRESSION_POLICY` is refused before any step. With no
override, a missing configured file means no policy is applied. Matching seams
move to the `suppressed` array and `ripr gate evaluate` reads them as
non-blocking. The packet writes
`target/ripr/reports/ci-packet-settings.json` with `selected` and `applied`:
`applied` is true only after a producer child actually starts with
`--suppression-policy` on its argv (destination validation and other pre-spawn
refusals keep `applied` false while `selected` stays true). See [coming from cargo-mutants](FROM_CARGO_MUTANTS.md#suppressing-in-ci).

That renderer writes JSON and Markdown under `target/ripr/review/` and does
not post to GitHub by itself. Teams replacing a cargo-mutants exit-`2` CI gate
can pair it with `ripr gate evaluate --mode acknowledgeable`; see
[coming from cargo-mutants](FROM_CARGO_MUTANTS.md). The generated workflow then:

- appends the Markdown summary to `$GITHUB_STEP_SUMMARY`;
- emits check annotations from changed-line entries;
- uploads the JSON and Markdown as artifacts;
- keeps inline PR review comments disabled by default.

Selection and placement must stay conservative:

- comment only when production Rust changed and a visible actionable seam maps
  to the changed region or owner function;
- skip recommendations when a nearby test changed in the pull request;
- target only changed lines, otherwise fall back to summary-only guidance;
- cap inline review comments to three by default, and fill those slots with
  gaps that name a missing check before any card that offers no test to add;
- never post a card that offers no test to add (any `gap_state` other than
  `actionable`, including none) as an inline review comment: the publish plan
  skips it as `not_publishable`. A present non-actionable state (a static
  limitation) annotates as a `::notice` reading "RIPR has no test to suggest
  here: ...", not a `::warning`; a card with no `gap_state` keeps the
  `::warning`;
- in an inline review comment, include the missing discriminator, the function,
  the recommended test file, the related test to imitate, the suggested
  assertion shape, and the repair start
  (`ripr agent repair --root . --seam-id <seam-id> --phase before`) when the
  seam is repair-ready. Check annotations carry only the reason and that
  repair start, so they never name a path inside the CI runner's checkout.

The LLM guidance in annotations is bounded handoff material. It should ask for
one focused test, avoid production edits unless explicitly requested, and point
to `ripr agent verify` after the edit. It must not ask an LLM to decide which
diff regions matter, run mutation testing, or claim runtime confirmation.

The generated workflow includes the optional inline review-comment publisher,
but keeps it disabled by default. Set `RIPR_COMMENT_MODE=plan` to upload and
summarize the read-only publish plan, or `RIPR_COMMENT_MODE=inline` to publish
same-repository changed-line comments only when the plan reports safe
operations. The publisher posts only from `comments[]`, targets changed lines
only, caps comment count, deduplicates by `dedupe_key`, and leaves gate
decisions as the separate pass/fail authority.

See [PR inline comment publisher workflow](PR_INLINE_COMMENT_PUBLISHER_WORKFLOW.md)
for rollout guidance, publish-plan review, fork and permission behavior,
dedupe/upsert expectations, and rollback.

The generated workflow also captures existing RIPR inline-comment metadata
(`ripr pr-comments existing`), turns the publish plan into GitHub API requests
(`ripr pr-comments requests`, which writes none unless the plan is safe to
publish), and only calls GitHub for them in explicit `inline` mode. Read those
steps in the output of `ripr init --ci github --dry-run`; this page does not
keep a copy because a copy drifts from what the command writes.

One step is kept here because a test holds it byte-equal to the template: the
step that runs the analysis and report steps with one command. The token-holding
comment capture and publish steps and the summary stay in YAML around it.
`ripr reports ci-packet` runs the pilot, the pull request diff capture (which pins the diff presentation so
ambient Git configuration cannot change the bytes RIPR analyzes, #4005), the
PR guidance, the comment plan, SARIF and badge renders, the gate, the ledgers,
start-here, the report index, and the changed-line annotations, each as a log
group named after the step it replaced. `ripr help reports` lists its
failure rules, and `--step NAME` reruns one step locally. The packet exits
`3` when the gate blocked and nothing else required failed, and `2` when a
required step could not complete ([EXIT_CODES.md](EXIT_CODES.md#ci-integration)).

Whatever a child command sends to the job log reaches it on the packet's
stdout inside a `::stop-commands::` window with a fresh random token: always
the child's stderr, and its stdout unless the step writes that to a report
file. A report quotes repository text, and a pull request can name a file
`x<newline>::error::...`; inside the window the runner reads no line of it as
a workflow command (#15918). The packet's own group markers, step errors and
changed-line annotations are printed outside the windows.

When `ripr agent start` exits 3 for the top seam, the packet logs `RIPR agent
loop skipped: ... declined` and moves on. Exit 3 means ripr declined (see
[EXIT_CODES.md](EXIT_CODES.md)); it is an expected outcome, not a failed step,
and no agent brief or packet is written for that seam (#11206). Any other
nonzero exit from `agent start` is still logged as a failure with its exit
code.

The PR-guidance producer runs its `ripr check --format json` child with the
findings-array byte budget disabled (`RIPR_CHECK_FINDINGS_BYTES=0`, #11143):
`review-comments` needs the complete document and applies its own brief caps
before anything reaches the PR, while the default 1 MB budget would hand it a
findings-bounded (`limited_findings_bound`) prefix that it — and every other
gate-denominator consumer — must refuse fail-closed. The override covers only
that child, so hand-run `ripr check` output keeps the ambient budget; set
`RIPR_CHECK_FINDINGS_BYTES=0` yourself (or raise the byte value) when an
outside-the-packet hand-off needs the full findings array.

#### Large pull requests

A PR whose diff is larger than the per-language changed-line limits
(`RIPR_MAX_DIFF_CHANGED_RUST_LINES`, `RIPR_MAX_DIFF_CHANGED_PYTHON_LINES`,
`RIPR_MAX_DIFF_CHANGED_TYPESCRIPT_LINES`, each 2000 by default) is analyzed
as a bounded partition instead of refused (#13641). `ripr check` analyzes a
deterministic subset of whole files within the partial budgets
(`RIPR_PARTIAL_DIFF_FILE_BUDGET`, `RIPR_PARTIAL_DIFF_LINE_BUDGET`, the line
budget clamped to the smallest limit among the languages the diff contains) and reports
`analysis_scope.run_status = limited_partial_scope` with the selected files,
lower-bound uninspected counts, the stop reason, and
`gate_eligibility = ineligible`. A file that alone exceeds its language's
limit is never split or analyzed: it is left out, listed in
`analysis_scope.over_limit_files`, and counted as uninspected. A partial
result is advisory — never a gate, baseline, badge, or RIPR Zero input.

A run is still declined, not a clean result, when no changed file fits its
language limit, or when a memory guard fires (the streaming diff-parse guards
such as `RIPR_MAX_DIFF_CHANGED_LINES`, or `RIPR_MAX_DIFF_INDEX_FILES`).
`ripr check` then refuses before analyzing anything (exit 2) and writes a
typed refusal envelope to `target/ripr/pr/check.json` — for example
`analysis_scope.run_status = diff_scope_oversized` with the producer's
message naming the measured lines and the limit that fired. The envelope also
carries its repair route (`analysis_scope.repair_route` and
`run_limitations[].repair_route`).

Downstream packets name the refusal instead of discarding it (#11161):

- The job summary (`ripr reports ci-summary`) opens First-run status with
  `#### PR analysis did not run`, quoting the typed run status, the
  producer's message, that nothing was analyzed, and the next step.
- `ripr review-comments --check-output` rejects the refusal envelope with a
  `producer refusal (run_status: …)` error carrying the same message and
  next step, instead of the generic `missing analysis_outcome`.

Under a blocking `RIPR_GATE_MODE` both a refusal and a partial result fail
the gate closed — naming the cause does not admit the PR. To get complete
guidance on a large PR, either split it into smaller stacked PRs, run a
narrower diff (`ripr check --path <glob>` and/or `--exclude <glob>` to analyze
a subset; files left out are reported as not analyzed), or raise both the
language limit and the partial budgets for a single command on a machine
with enough memory (for example
`RIPR_MAX_DIFF_CHANGED_RUST_LINES=5000 RIPR_PARTIAL_DIFF_LINE_BUDGET=5000`;
raising the limit alone keeps the default 1000-line partial budget). The
partial result's widen instruction names the exact values. See
[Configuration](CONFIGURATION.md) for the budget variables.

```yaml
      - name: Run RIPR
        env:
          RIPR_CACHE_DIR: ${{ runner.temp }}/ripr-cache
        run: ripr reports ci-packet --root .
```

#### Generated workflow settings and steps

The generated file keeps one-line comments and points here for the reasons
behind each setting (#5409). Each entry below is what the file used to say
inline.

Repository variables (Settings > Secrets and variables > Actions > Variables)
configure the workflow, so changing a mode never means editing the file:

- `RIPR_GATE_MODE` is the gate authority. Empty (the default) is advisory only
  and the job never fails. `visible-only` runs the gate and prints its result
  without blocking the job. `acknowledgeable` runs the gate and lets the PR
  author acknowledge a finding to merge. `baseline-check` fails when exposure
  is worse than the baseline. `calibrated-gate` fails only on new,
  high-confidence, policy-eligible gaps and needs baseline and calibration
  inputs. See [calibrated gate policy](CALIBRATED_GATE_POLICY.md).
- `RIPR_GATE_BASELINE` is an optional path to a reviewed baseline ledger file,
  such as `.ripr/gate-baseline.json`, that `baseline-check` and
  `calibrated-gate` compare current evidence against. Empty by default.
  The gate refuses a baseline whose recorded `schema_version` is not the
  supported one (the same refusal `ripr baseline diff` applies; the gate,
  unlike `baseline diff`, still accepts a hand-built baseline that omits
  `schema_version`). It also refuses a baseline whose recorded `root`
  (top-level or on any indexed item) is a non-string value or an absolute path
  that differs from the gate's absolute root; this root refusal is gate-only.
  Absent, `null`, blank and relative roots are accepted as unknown, because
  relative and absolute spellings of one checkout are not comparable. The
  comparison is textual (separators and trailing slashes are normalized, but
  there is no canonicalization), so case, verbatim-prefix or symlink spellings
  of the same checkout can differ. The remedy for a refused baseline is to
  re-create it with `--root .`.
- `RIPR_COMMENT_MODE` controls PR review comments. `off` (the default) posts
  nothing and leaves findings in artifacts; `plan` computes and uploads a
  comment plan without posting; `inline` publishes inline review comments on
  changed lines.
- `RIPR_SUPPRESSION_POLICY` optionally overrides the suppression file that
  `ripr reports ci-packet` applies to its check and review-comments producers.
  When empty, `ci-packet` applies `[suppressions] path` from `ripr.toml` when
  that file exists under the checkout.
- `RIPR_SUMMARY_COMMENT` controls the one summary comment on the pull request
  conversation. `true` (the default) posts a short digest of the changed-behavior
  findings and updates that same comment on every push, so a reviewer sees the
  result without opening the Actions run; `false` turns it off. Each row names
  where the change is, the changed code with its function's short name, and
  what the tests may miss: the missing check when RIPR has one, otherwise the
  row's reason (#17807). A Python or TypeScript repair card quotes the changed line and its missing check as code (#20338). A pull request with nothing to look at on its changed
  lines gets no comment, and a comment left by an earlier push is updated to
  say the findings are gone. Spots in unchanged code near the change never
  post a comment on their own; when the comment is shown they are one line
  after the findings (#17806). It is skipped for fork and Dependabot pull
  requests, whose token cannot write; those still get the job summary, check
  annotations and SARIF. Only the comment `github-actions[bot]` posted is ever
  updated. When `RIPR_GATE_MODE` lets the gate fail the job (any value other
  than empty or `visible-only`), the comment's footer says the check can block
  merging instead of calling the result advisory, and a blocked gate, a gate
  configuration error or an unknown mode is stated at the top of the comment
  (#15718).
- `RIPR_UPLOAD_SARIF` is set in the file, not as a variable. `"true"` uploads
  SARIF to the Security tab; set `"false"` if the repository does not use code
  scanning. Code scanning is free on public repositories; a private repository
  needs GitHub Code Security (Advanced Security), and a fork or Dependabot pull
  request has a read-only token that cannot upload. Where the upload cannot
  work it fails, and because the upload steps are `continue-on-error` the job
  stays green: the **Explain failed SARIF upload** step then adds a
  `RIPR SARIF upload failed` warning to the run page. Set `"false"` to stop
  trying; the job summary, annotations and artifacts do not depend on it.
  When the upload works, GitHub code scanning adds a `ripr` check and turns
  each diff finding on a changed line into a pull request review comment from
  `github-advanced-security[bot]`. `RIPR_COMMENT_MODE` does not control those
  comments; `"false"` here is the switch that stops them. Findings ripr could
  not judge (`infection_unknown`, `propagation_unknown`, `static_unknown`) are
  left out of the uploaded file, which records how many in its run property
  `ripr_omitted_unjudged_findings`; they stay in `target/ripr/pr/check.json`
  and the `ripr-reports` artifact (#17422). Findings that tests appear to
  notice (`exposed`) are left out the same way, counted in
  `ripr_omitted_exposed_findings`, so a code-scanning comment always names a
  gap and a well-tested changed line gets none (#18963). `ripr check --format
  sarif` run directly, for example through the `ripr-check` action, still
  lists both kinds. On Python, TypeScript and JavaScript files the job summary,
  summary comment and annotations likewise do not count an `exposed` finding for
  manual review; a counted row names the class, the changed line and what the
  tests may miss (#20330, #20331).

Pilot deadline (#11205). Set the optional `RIPR_PILOT_TIMEOUT_MS` repository
variable (positive milliseconds) when `ripr pilot` stops at its deadline on a
large repository. The generated workflow passes it through its `env:`. The
`ripr reports ci-packet` pilot step then
passes it as an explicit `ripr pilot --timeout-ms` hard limit, with no
automatic extension; unset keeps pilot's 30 s default plus its automatic
extension, and a non-numeric or zero value is refused. When the pilot packet
is the timeout partial, the step summary's First-run status names the pilot
deadline as the cause of the missing artifacts, the effect, and this next
step (#11205). Per-file facts computed before the deadline are written to
`target/ripr/cache`, so restoring that directory between runs lets the retry
resume.
The workflow only forwards the variable; it takes effect with a ripr release
that reads it, and a workflow pinned to an older release ignores it without
error.

Permissions and job settings:

- `pull-requests: write` is used by the summary comment and by
  `RIPR_COMMENT_MODE=inline`. If you set `RIPR_SUMMARY_COMMENT` to `false` and
  keep `RIPR_COMMENT_MODE` at `off`, nothing writes to the pull request; set it
  to `read` then. If it is `read` while a comment step is still on, that step's
  first write fails with `HTTP 403`: the step prints a
  `RIPR comment publish failed` warning that names the permission and the two
  variables, stops, and fails; it is `continue-on-error`, so the job stays
  green and the warning shows on the run page (#17655).
- `security-events: write` is used only for the SARIF upload. Remove it and set
  `RIPR_UPLOAD_SARIF` to `"false"` if the repository does not use code
  scanning.
- `labeled` and `unlabeled` re-run the gate when a waiver label such as
  `ripr-waive` is added or removed, since the gate reads labels from the event.
  The job runs for them only when `RIPR_GATE_MODE` is set to a mode other than
  `visible-only`; in advisory (unset) and `visible-only` mode an unrelated label
  does nothing. `labeled` and `unlabeled` each use their own concurrency group,
  so a label never cancels an analysis in flight for a push or the other label
  event.
- Every run step is bash (`$'\t'` in the publish loop), so `defaults.run.shell`
  pins bash; the steps still parse if the job moves to `windows-latest`, whose
  default shell is PowerShell.
- One run per pull request: a newer push cancels the older run. Only the
  newest head's placements are valid, and two overlapping runs would each
  snapshot the existing inline comments before either publishes, then both
  create the same cards.
- The job is `continue-on-error` unless `RIPR_GATE_MODE` names a blocking mode,
  so with the default empty or `visible-only` mode a failure never fails the
  PR.

Steps:

- **Checkout** analyzes the PR head, not GitHub's `refs/pull/N/merge` commit.
  Review comments and `::warning` annotations are placed on the PR head's
  lines; when the base branch has moved lines in a changed file, merge-commit
  line numbers point at the wrong line, and GitHub rejects the whole review when
  a line falls outside the PR diff. `upload-sarif` detects the head checkout and
  reports it as `refs/pull/N/head`. A manual run keeps the dispatched commit.
  `persist-credentials: false` leaves no token in `.git/config`, where
  PR-controlled code (build scripts, analyzed sources) could read it; no step
  pushes or fetches after checkout.
- **Remove checked-in RIPR artifacts** deletes `target/ripr` and `target/ci`
  before the first RIPR step. The gate, ledger, and policy steps read several
  files there only when present (sarif-policy, agent-verify, agent-receipt,
  calibration, coverage), and nothing in the workflow writes some of them, so a
  pull request could commit forged copies (`git add -f`). Steps you add later
  that write there still work. ripr's analysis cache lives outside the
  checkout, so the cleanup never discards it.
- **Install ripr** pins the version whose commands the steps use; an unpinned
  install takes the newest release, whose CLI may not match. It runs the
  `ripr-check` Action of that release tag with `install-only: true`, which downloads that
  release's prebuilt binary (a zip on Windows x64) and checks it against the
  published SHA-256 before extracting it, falls back to `cargo install` only
  where there is no prebuilt binary, and fails with the fix when the runner has
  no cargo. An integrity or archive rejection never falls back, and Windows
  ARM64 is an explicit unsupported error. The summary step reads this step's outcome
  by its id.
- **actions/cache** restores ripr's analysis cache. Entries are keyed on file
  contents, configuration, and the ripr version, so an entry that no longer
  matches is a miss, never stale evidence. GitHub scopes a cache a pull request
  saves to that pull request, and the cache lives outside the checkout, so a
  pull request cannot commit one. The action is pinned to a commit SHA because
  the job holds a token with write scopes.
- **Capture existing RIPR inline comments** pipes the pull request's review
  comments into `ripr pr-comments existing`, which keeps only comments the
  workflow posted (author `github-actions[bot]`, type `Bot`) that carry a
  `ripr:dedupe` marker. Anyone can write the marker; a marked comment from
  another author must not suppress a RIPR card or be PATCHed by this job.
- **Run RIPR** is the one command above. It reads no token; the comment steps
  around it hold that.
- **Publish RIPR summary comment** pipes the pull request's conversation
  comments into `ripr pr-comments summary`, which renders the digest and writes
  one POST (or a PATCH of the bot's earlier comment); the step sends it with
  `gh api`. It is `continue-on-error` and skips fork and Dependabot heads.
  Two known limits: it runs only when `Run RIPR` left
  `target/ripr/review/comments.json`, so if that step fails before writing it,
  an earlier push's comment stays as it was (stale) rather than being marked
  incomplete; and two overlapping runs can each find no earlier comment and
  post two, after which the later runs update only the first. Concurrency
  groups on the workflow narrow the race; neither is a correctness claim about
  the code under review.
- **Publish RIPR inline comments** runs `ripr pr-comments requests`, which turns
  the publish plan into an ordered list of GitHub API requests (updates first,
  then one review for new cards), and the step sends each one with `gh api`.
  ripr writes no request when the plan is not safe to publish; when nothing is
  blocked and nothing is publishable it says there is nothing to post and
  counts the skipped recommendations by reason (#17809). It folds CR/LF
  in every message it prints so a repository path cannot start a line GitHub
  reads as a workflow command. Like the summary step, it skips fork and
  Dependabot heads, whose token is read-only.
- **Upload RIPR diff findings** stays `continue-on-error`: upload infrastructure
  is not analysis authority (#2009), so a code-scanning outage must not fail a
  gate the analysis passed. It uploads only on pull requests: the diff
  findings, one alert per changed-behavior spot.
- **Upload RIPR repo seams** uploads every seam in the repository and runs
  only on a manual (`workflow_dispatch`) run. On a pull request its alerts on
  the changed lines repeated the diff findings, so a reviewer saw two or three
  code-scanning alerts on one line; the packet no longer renders it there.
  **Explain failed SARIF upload** runs only when
  one of the two upload steps failed and lists the usual causes (private
  repository without GitHub Code Security, code scanning not available, or a
  read-only token), notes it can also be an outage or a rejected SARIF file,
  and points at the failed step's log and the one-line fix.

For a first rollout, treat code-scanning annotations as review guidance. Do not
make the job blocking until the repository has reviewed its initial SARIF
baseline, tuned `ripr.toml`, and decided which configured-warning results should
fail CI. The `cargo xtask sarif-policy` baseline modes shown above are
repo-local automation today; a public package-level policy command is a future
adoption surface.

The generated workflow always uploads `target/ripr` and `target/ci` as a
`ripr-reports` artifact when files exist. When `RIPR_GATE_BASELINE` is set and gate evaluation writes
`target/ripr/reports/gate-decision.json`, the workflow also runs
`ripr baseline diff`, then `ripr zero status`, and includes:

- `target/ripr/reports/baseline-debt-delta.json`;
- `target/ripr/reports/baseline-debt-delta.md`;
- `target/ripr/reports/ripr-zero-status.json`;
- `target/ripr/reports/ripr-zero-status.md`.

The baseline debt delta is advisory debt-movement evidence. It feeds the RIPR
Zero status report, but `ripr gate evaluate` remains the only
generated-workflow pass/fail authority. The RIPR Zero report lists visible unresolved debt, new policy-eligible debt,
acknowledgements, suppressions, baseline metadata health, top debt area, top
repair route, and trend availability as advisory progress evidence. Use
[RIPR Zero reporting workflow](RIPR_ZERO_REPORTING_WORKFLOW.md) for how to read
the status, refresh stale baseline metadata, and route repair packets. The repo
badge files in that artifact are:

- `target/ripr/reports/repo-ripr-badge.json`, the native public badge payload
  using the actionable canonical repair basis;
- `target/ripr/reports/repo-ripr-badge-shields.json`, the Shields projection.

Seam-native inventory is not the public badge headline. Use `cargo xtask
badge-basis --include-seam-classes` or repo-exposure reports when internal seam
pressure is needed.

The generated workflow sets `RIPR_UPLOAD_SARIF` to `"true"` so first-run
repositories get code-scanning guidance. Set it to `"false"` in the copied
workflow to keep the report artifact path while skipping SARIF rendering and
upload. This is useful for repositories that do not want GitHub code scanning
permissions or want to review the report artifacts before enabling annotations.

Calibrated gates are opt-in. Leave `RIPR_GATE_MODE` unset for the default
advisory posture. The generated workflow already reads repository variables, so
teams should adopt gates by setting variables rather than editing the workflow
for each mode.

### Gate Adoption Examples

Use these repository-variable examples with the generated workflow.

Default advisory mode:

```text
# Leave both repository variables unset.
RIPR_GATE_MODE=
RIPR_GATE_BASELINE=
```

This preserves first-run behavior: PR guidance, SARIF when enabled, badges,
agent packets, review packets, and artifacts remain advisory.

Visible decision report:

```text
RIPR_GATE_MODE=visible-only
RIPR_GATE_BASELINE=
```

`visible-only` writes `target/ripr/reports/gate-decision.{json,md}` and shows
the gate mode and status in the job summary without making a RIPR finding block
the PR. Decision counts and reasons are in `gate-decision.md`, and the labels
and calibration inputs are in `gate-decision.json`, both in the `ripr-reports`
artifact. If `RIPR_GATE_BASELINE` is
also set and the gate decision exists, the workflow writes
`target/ripr/reports/baseline-debt-delta.{json,md}` as a non-blocking debt
movement report.

On pull requests where `ripr review-comments` writes
`target/ripr/review/comments.json`, generated CI also writes and uploads
`target/ripr/reports/pr-evidence-ledger.json` and
`target/ripr/reports/pr-evidence-ledger.md`. The ledger joins PR guidance,
optional gate decision, baseline debt delta, RIPR Zero status, recommendation
calibration, agent receipt, optional coverage summary, labels, and optional
history into one advisory PR movement card, `pr-evidence-ledger.md` in the
`ripr-reports` artifact. It shows new policy-eligible gaps, baseline debt still present, baseline debt resolved,
acknowledged and suppressed counts, blocking candidates, visible unresolved
gaps, the top repair route, verify command, agent command, coverage/grip
frontier status, and history trend when available. The ledger is evidence only;
`ripr gate evaluate` remains the pass/fail authority for configured gate modes.
See [PR evidence ledger workflow](PR_EVIDENCE_LEDGER_WORKFLOW.md) for how to
read the ledger as waiver aging, baseline burn-down, repair receipts, and
coverage/grip frontier evidence.

When the PR evidence ledger exists, generated CI also writes and uploads
`target/ripr/reports/waiver-aging.json` and
`target/ripr/reports/waiver-aging.md`. The report is advisory only: repeated
waiver remains a visible signal for focused-test or suppression review, not a
failure and not an automatic durable exception.

Generated CI also writes and uploads
`target/ripr/reports/suppression-health.{json,md}` and
`target/ripr/reports/policy-readiness.{json,md}` as advisory readiness
projection artifacts. The suppression-health report names metadata gaps, and
policy readiness composes existing gate, baseline, calibration,
waiver-aging, and suppression-health reports when present, then summarizes the
safest current policy mode. It does not run a gate, change baseline state, post
comments, create required checks, or add pass/fail authority beyond an
explicitly configured `ripr gate evaluate`.

When policy readiness exists, generated CI also writes and uploads
`policy-operations.{json,md}`, `policy-history.{json,md}`,
`policy-promotion-*.{json,md}`, and configured preview-language
`preview-promotion-*.{json,md}` packets. These reports are advisory operator
packets: they summarize the current policy ceiling, history trend, manual
promotion readiness, and preview-promotion evidence gaps. They do not mutate
`ripr.toml`, baselines, suppressions, workflows, branch protection, CI defaults,
history ledgers, or preview-language eligibility.

See [Test-oracle assistant proof report](TEST_ORACLE_ASSISTANT_PROOF_REPORT.md)
for how to read the proof report, warnings, static movement, optional CI
projection, and advisory limits.

When the full assistant-loop artifact chain is present, generated CI also
writes and uploads `target/ripr/reports/test-oracle-assistant-proof.json` and
`target/ripr/reports/test-oracle-assistant-proof.md`. This step is advisory and
runs only after PR guidance, the editor/agent brief, before/after static
evidence, the agent receipt, and the PR evidence ledger already exist. The job
summary appends the proof report and an at-a-glance card with the selected seam,
missing discriminator, placement state, static movement, receipt path, optional
gate input, optional coverage/grip frontier input, and warning count. If the
required inputs are absent, generated CI skips the proof projection instead of
printing a placeholder or changing pass/fail behavior.

When the proof report exists, generated CI also writes and uploads
`target/ripr/reports/assistant-loop-health.json` and
`target/ripr/reports/assistant-loop-health.md`. This step reads the existing
proof artifact only. It summarizes proof completeness, missing required and
optional inputs, static movement, warning groups, and repair queue counts as
advisory operating health over assistant-loop proof packets. It does not rerun
analysis, grade an agent, or change pass/fail authority.

See [Assistant loop health workflow](ASSISTANT_LOOP_HEALTH_WORKFLOW.md) for how
maintainers and coding agents read completeness, missing inputs, unchanged
movement, repair queue entries, and advisory limits.

For the artifact composition commands `ripr pr-summary`, `ripr first-action`,
`ripr pr-review front-panel`, and `ripr reports index`, `--root <path>` names
the selected repository; its default is the current working directory.
`pr-summary` reads its fixed artifact locations and a relative `--baseline`
under that root, and writes its three summary outputs there. The other three
commands retain their explicit artifact and output path conventions: relative
paths resolve from the process working directory. From a foreign directory,
pass absolute artifact/output paths to those commands alongside `--root`.
These commands compose existing artifacts rather than establishing new
analysis or release qualification.

On Windows, `pr-summary` accepts ordinary relative paths and fully qualified
absolute paths for `--root` and `--baseline`, including UNC and verbatim paths.
It rejects partially qualified paths such as `C:repo` or `\repo`, whose Windows
join semantics can replace the selected root. This restriction applies only
on Windows; colon-containing relative filenames remain valid on other systems.

The at-a-glance job-summary sections described for these packets appear when
guidance is missing, on non-PR runs, or in
`ripr reports ci-summary --root . --full`. The Markdown reports are named there,
not inlined; read them in the `ripr-reports` artifact. On a pull request with
readable guidance, the default summary lists the report paths instead.

Generated CI also projects the first useful action when at least one explicit
input artifact is already present. It runs `ripr first-action --root .` with
existing PR guidance, assistant proof, PR evidence ledger, baseline delta,
agent receipt, gate decision, coverage/grip frontier, and editor context
inputs when those files exist, then writes and uploads
`target/ripr/reports/first-useful-action.json` and
`target/ripr/reports/first-useful-action.md` with the normal report packet. The
job summary appends a first-run status card near the top of the advisory
summary, then the recommended next test at a glance plus the Markdown report.
The first-run card names the selected gap or no-action fallback, repair target,
agent packet command, verify command, receipt command, artifact paths, and the
advisory gate boundary. If no inputs exist, the step logs that no
first-useful-action inputs were available, the summary shows the regeneration
command, and CI pass/fail behavior is unchanged.

See [First useful action workflow](FIRST_USEFUL_ACTION_WORKFLOW.md) for how
developers, reviewers, and coding agents should read that summary, act on the
selected action, verify static movement, and emit receipts.

Generated CI also renders the first-run start-here packet. It first renders
`target/ripr/reports/gap-decision-ledger.{json,md}` from
`repo-exposure.json` when that snapshot exists, then runs `ripr first-pr --root
.` with the gap ledger, first useful action, PR repair cards, agent packet, and
gate decision paths. The command writes and uploads
`target/ripr/reports/start-here.json` and
`target/ripr/reports/start-here.md`. The job summary opens with this packet,
showing status, top gap or no-action/blocked state, canonical gap identity,
language/status, repair route, repair target, related test, static limit,
verify command, receipt command, receipt state, next regeneration command,
artifacts, and the gate authority boundary. If the packet is missing, the
summary shows the exact `ripr first-pr` regeneration command and leaves CI
pass/fail behavior unchanged.

Generated CI also projects the PR review front panel when at least one explicit
front-panel input artifact is already present. It runs
`ripr pr-review front-panel --root .` with existing PR guidance, first useful
action, assistant proof, assistant-loop health, PR evidence ledger, baseline
delta, RIPR Zero status, gate decision, recommendation calibration, imported
mutation calibration, coverage/grip frontier, and receipt inputs when those
files exist, then writes and uploads
`target/ripr/reports/pr-review-front-panel.json` and
`target/ripr/reports/pr-review-front-panel.md` with the normal report packet.
The job summary appends the PR review at-a-glance fields plus the Markdown
report. If no inputs exist, the step logs that no PR review front-panel inputs
were available and leaves CI pass/fail behavior unchanged.

See [PR review front panel workflow](PR_REVIEW_FRONT_PANEL_WORKFLOW.md) for how
reviewers, maintainers, developers, and coding agents should read the
first-screen PR story, follow repair routes, inspect receipts, and preserve
the advisory gate boundary.

Generated CI also projects the report packet index when at least one indexed
artifact is already present. It runs `ripr reports index --root .` with the
explicit report, review, receipt, workflow, agent, pilot, and CI artifact
directories, then writes and uploads `target/ripr/reports/index.json` and
`target/ripr/reports/index.md` with the normal report packet. The job summary
renders index status, available and missing expected counts, start-here path,
gate authority path, missing surfaces, warning kinds, and the Markdown index.
If no indexed artifacts exist, the step logs that no report-packet index
inputs were available and leaves CI pass/fail behavior unchanged.
See [Report packet index workflow](REPORT_PACKET_INDEX_WORKFLOW.md) for how to
read the grouped packet map, regenerate missing surfaces, and preserve gate
authority.

For every configured gate mode, the generated workflow behavior is as follows.
On a pull request with readable guidance, the sections these steps render are
not in the default job summary; `ripr reports ci-summary --full` shows the
at-a-glance sections. Where a step says `append`, the current summary only names
the report file in the `ripr-reports` artifact.

1. capture active PR labels into `target/ci/labels.json`;
2. render `target/ripr/review/comments.json` before gate evaluation;
3. run `ripr gate evaluate` only when `RIPR_GATE_MODE` is set;
4. run `ripr baseline diff` only when `RIPR_GATE_BASELINE` is set and
   `gate-decision.json` exists;
5. run `ripr zero status` only when `baseline-debt-delta.json` exists;
6. render the at-a-glance gate section from `gate-decision.json`;
7. render the baseline debt movement section from
   `baseline-debt-delta.json` when present;
8. render the RIPR Zero at-a-glance section from `ripr-zero-status.json` and
   append `ripr-zero-status.md` when present;
9. run `ripr pr-ledger record` on pull requests when `comments.json` exists;
10. render the PR movement section from `pr-evidence-ledger.json` and append
   `pr-evidence-ledger.md` when present;
11. run `ripr assistant-loop proof` only when the required assistant-loop
   artifacts exist;
12. render the assistant proof section from `test-oracle-assistant-proof.json`
   and append `test-oracle-assistant-proof.md` when present;
13. run `ripr assistant-loop health` when `test-oracle-assistant-proof.json`
   exists;
14. render the assistant-loop-health section from `assistant-loop-health.json`
   and append `assistant-loop-health.md` when present;
15. run `ripr reports gap-ledger` from `repo-exposure.json` when present;
16. run `ripr first-action` when explicit first-action inputs exist;
17. render the First Useful Action section from `first-useful-action.json` and
   append `first-useful-action.md` when present;
18. run `ripr pr-review front-panel` when explicit front-panel inputs exist;
19. run `ripr first-pr` to compose `start-here.{json,md}` from explicit
   artifacts;
20. render the start-here packet first in the job summary when present;
21. render the PR review front-panel section from
   `pr-review-front-panel.json` and append `pr-review-front-panel.md` when
   present;
22. run `ripr reports index` when explicit indexed artifacts exist;
23. render the report-packet index section from `index.json` and append
   `index.md` when present;
24. append the detailed `gate-decision.md`, `baseline-debt-delta.md`, and
   `ripr-zero-status.md` reports when present;
25. upload gate, baseline delta, RIPR Zero, PR evidence ledger,
   test-oracle assistant proof, assistant-loop health, first useful action, and
   PR review front-panel plus start-here and report-packet index artifacts with
   the normal `ripr-reports` artifact packet;
26. fail only when the explicit gate mode returns `blocked` or `config_error`.

The generated workflow reads the configured baseline for gate, delta, and RIPR
Zero reports only. It must not run `ripr baseline update`, pass
`--remove-resolved`, accept or synthesize `--adopt-new`, or write the configured
baseline path. Baseline changes are repository changes that require a reviewed
PR.

Acknowledgeable policy:

```text
RIPR_GATE_MODE=acknowledgeable
RIPR_GATE_BASELINE=
```

`acknowledgeable` requires a visible acknowledgement such as the `ripr-waive`
label for policy-eligible findings. The finding stays in the gate decision; the
label records an acknowledged outcome rather than hiding the recommendation.

Baseline-aware policy:

```text
RIPR_GATE_MODE=baseline-check
RIPR_GATE_BASELINE=.ripr/gate-baseline.json
```

`baseline-check` is for repos with an explicit checked-in baseline. Use it only
after reviewing the baseline file; missing baseline input is reported as a
configuration problem instead of being treated as clean evidence. When the
baseline is readable and the gate decision is produced, generated CI also
uploads `baseline-debt-delta.json` and `baseline-debt-delta.md`, with
still-present, resolved, new policy-eligible, acknowledged, suppressed, stale,
invalid, and missing-input counts. The delta report remains
advisory movement evidence; `ripr gate evaluate` is still the pass/fail owner.
When the baseline delta exists, generated CI also writes and uploads
`ripr-zero-status.json` and `ripr-zero-status.md`. Read the counts, RIPR 0
state, visible unresolved debt, metadata health, top debt area, and top repair
route from those files in the `ripr-reports` artifact; the default job summary
does not include them.

Calibrated gate:

```text
RIPR_GATE_MODE=calibrated-gate
RIPR_GATE_BASELINE=.ripr/gate-baseline.json
```

`calibrated-gate` is the narrowest stricter mode. Use it only when the repo has
reviewed baseline behavior and the available recommendation or imported
mutation-calibration inputs support the same candidate class. Missing or
ambiguous calibration stays visible as unknown confidence; it must not be
treated as high confidence.

The SARIF baseline policy implementation still lives in `cargo xtask`. The
generated workflow above does not block pull requests by default; gate blocking
requires an explicit `RIPR_GATE_MODE` configuration.

See [Calibrated gate policy](CALIBRATED_GATE_POLICY.md) for the operating model
covering modes, waivers, baseline inputs, calibration evidence, generated CI
behavior, and static/runtime vocabulary boundaries.

### Waiver And Label Workflows

Use waiver labels when a team wants a visible PR-time acknowledgement, not when
it wants to hide a finding. The default waiver label is `ripr-waive`, and the
generated workflow already captures pull-request labels into
`target/ci/labels.json` before running `ripr gate evaluate`.

Label setup:

```text
Label: ripr-waive
Meaning: acknowledge a soft RIPR static exposure finding for this PR
Effect: changes an eligible blocking candidate into an acknowledged decision
Scope: this PR only
```

In this repository, `.github/settings.yml` manages the label name, color, and
description. In another repository using the generated workflow, create the
same label before enabling `acknowledgeable` mode so reviewers do not have to
guess which label the gate evaluator expects.

Recommended acknowledgement workflow:

1. Start with `RIPR_GATE_MODE=visible-only` until reviewers are familiar with
   `gate-decision.md`.
2. Move to `RIPR_GATE_MODE=acknowledgeable` when the team wants policy-eligible
   gaps to require either a focused test or an explicit PR label.
3. When the gate reports a policy-eligible gap, review the job summary,
   `target/ripr/reports/gate-decision.md`, and the PR guidance packet. A
   blocking decision is stated twice where the author looks first: the failing
   `Run RIPR` step's error annotation, and a `### RIPR gate: blocked` block at
   the top of the job summary. Both give the mode, the number of blocking
   gaps and the first blocking reason. A `config_error` decision and an
   unknown `RIPR_GATE_MODE` value are stated the same way
   (`### RIPR gate: configuration error`, `### RIPR gate: unknown
   RIPR_GATE_MODE`), with the gate's own message. A decision that does not
   fail adds no block.
4. If the finding is acceptable for this PR, add `ripr-waive`.
5. The generated workflow triggers on `labeled` and `unlabeled` pull-request
   events, so adding the label reruns it. The next gate decision should say
   `Decision: acknowledged`, list `ripr-waive`, and keep the candidate visible.
6. If a focused test is added instead, remove `ripr-waive`; the `unlabeled`
   event reruns the gate so the receipt records the current evidence without an
   acknowledgement label. Any label change reruns the job, and the workflow's
   concurrency group cancels the superseded run.

The expected acknowledged summary looks like:

```text
Decision: acknowledged
Mode: acknowledgeable
Blocking: 0
Acknowledged: 1

Acknowledged:
- src/pricing.rs:88 weakly_gripped - policy-eligible gap acknowledged by ripr-waive
```

The machine-readable report keeps the same fact trail:

```json
{
  "status": "acknowledged",
  "mode": "acknowledgeable",
  "inputs": {
    "labels": ["ripr-waive"],
    "labels_json": "target/ci/labels.json"
  },
  "summary": {
    "acknowledged": 1,
    "blocking": 0
  }
}
```

Reviewers should be able to audit an acknowledgement from artifacts alone:

- `target/ci/labels.json` records the PR labels observed by the workflow.
- `target/ripr/reports/gate-decision.json` records the matching label and
  candidate decision.
- `target/ripr/reports/gate-decision.md` keeps the acknowledged finding in the
  `ripr-reports` artifact.
- `target/ripr/review/comments.json` keeps the underlying recommendation
  packet when PR guidance was produced.

Waivers and suppressions are separate controls:

| Control | Where it lives | Use for | Visibility |
| --- | --- | --- | --- |
| `ripr-waive` | PR label | Accept this visible PR-time finding for this review. | The finding remains in gate decision JSON/Markdown as `acknowledged`. |
| `.ripr/suppressions.toml` | Repository policy file | Record accepted debt or a durable exception before PR-time policy. | Suppressed/configured-off candidates cannot block and should be counted as suppressed or not applicable when present in inputs. |
| Baseline | Checked-in gate baseline | Avoid punishing historical debt while identifying new gaps. | Baseline state remains policy evidence; it does not hide new policy-eligible findings. |

Do not use `ripr-waive` as a substitute for adding a focused test when the
recommendation is correct and the PR is still changing the relevant behavior.
Do not add a suppression just to make one PR pass; suppressions are durable
repository policy and should carry owner, reason, and review intent.

### Gate Baseline Workflow

Use a gate baseline when a repository wants to adopt RIPR policy without
punishing historical behavioral test debt on every pull request. A baseline is
a checkpoint of visible existing findings. It is not a suppression file, not a
waiver label, and not evidence that the finding is acceptable forever.

The full command-by-command adoption workflow lives in
[Baseline ledger workflow](BASELINE_LEDGER_WORKFLOW.md). This section keeps the
generated-CI summary and repository-variable shape close to the workflow
reference.

The adoption model is:

```text
show the full RIPR picture
-> checkpoint existing policy-eligible gaps as baseline debt
-> block or acknowledge only new policy-eligible gaps
-> add focused tests
-> remove resolved identities from the baseline
-> move toward RIPR 0 under the configured scope
```

`RIPR 0` means there are no visible unresolved behavioral test-grip gaps under
the configured scope and policy. It does not mean the test suite is perfect or
that RIPR has runtime mutation confirmation.

Recommended baseline creation workflow:

1. Run the generated workflow with `RIPR_GATE_MODE=visible-only`.
2. Download or inspect `target/ripr/reports/gate-decision.json` and
   `target/ripr/reports/gate-decision.md`.
3. Review the visible recommendations. Do not baseline malformed inputs,
   suppressed findings, configured-off findings, or items the team plans to fix
   in the same adoption PR.
4. Create `.ripr/gate-baseline.json` from reviewed current findings.
5. Commit the baseline in its own PR with the generated CI mode still
   `visible-only` or `baseline-check`.
6. Switch to `RIPR_GATE_MODE=baseline-check` only after the baseline PR is
   reviewed and merged.

Baseline ledger shape:

```json
{
  "schema_version": "0.1",
  "kind": "gate_baseline",
  "reviewed": false,
  "summary": {
    "entries": 1
  },
  "entries": [
    {
      "identity": {
        "seam_id": "8f7fa8644fd12280",
        "source_id": "ripr-review-8f7fa8644fd12280"
      },
      "decision": "advisory",
      "review": {
        "reviewed": false,
        "reason": "initial adoption baseline"
      }
    }
  ]
}
```

Use the stable identities already present in `gate-decision.json`. `ripr
baseline create` checkpoints current advisory, acknowledged, and blocking
decisions into a candidate file for review and refuses to overwrite an existing
baseline unless `--force` is passed:

```bash
ripr baseline create \
  --from target/ripr/reports/gate-decision.json \
  --out target/ripr/reports/gate-baseline.candidate.json
```

Review that candidate before copying it into `.ripr/gate-baseline.json`.
Baselining everything blindly makes the file less useful as a debt ledger.

After the baseline is reviewed, compare it with current gate evidence to see
debt movement before changing policy:

```bash
ripr baseline diff \
  --baseline .ripr/gate-baseline.json \
  --current target/ripr/reports/gate-decision.json \
  --out target/ripr/reports/baseline-debt-delta.json \
  --out-md target/ripr/reports/baseline-debt-delta.md
```

The delta report is advisory. It shows still-present baseline debt, resolved
entries, new policy-eligible findings, acknowledged findings, suppressed
findings, stale baseline entries, invalid baseline entries, and missing current
inputs. Generated CI writes the same
`target/ripr/reports/baseline-debt-delta.{json,md}` artifacts automatically
when `RIPR_GATE_BASELINE` is set and a gate decision exists. `ripr gate
evaluate` remains the pass/fail authority.

Generated CI never adopts new baseline entries. It does not invoke
`ripr baseline update`, it does not pass `--remove-resolved`, and it does not
write `.ripr/gate-baseline.json`. New policy-eligible debt must stay visible as
new debt until a maintainer repairs it, acknowledges it for the PR, or creates a
separate reviewed baseline change.

`ripr gate evaluate` indexes identities from the new `entries[].identity`
ledger shape. For compatibility with existing fixtures and reviewed hand-built
baselines, it also accepts identities from `decisions`, `comments`,
`summary_only`, and `suppressed` arrays when those fields are present in the
baseline file. For each entry, it indexes `seam_id`, `id`, and `dedupe_key`
when present. A baseline file with none of those arrays, a JSON array, or a
`kind` other than `gate_baseline` (or a `gate_baseline` without `entries`) is
rejected as a `config_error` instead of acting as an empty baseline. Keep the
baseline small and reviewable; do not check in an uninspected copy of every PR
guidance artifact.

Baseline review checklist:

- Every entry came from current `gate-decision.json` or PR guidance evidence.
- The entry represents existing debt, not a finding introduced by the adoption
  PR.
- The finding remains visible in summaries or artifacts after being baselined.
- The baseline PR explains the configured scope and why blocking is not enabled
  yet, if the repo is still in `visible-only`.
- The baseline PR explains the adoption date, reviewed artifact source, and
  owner for future refreshes.
- The baseline file is checked in at the same path configured by
  `RIPR_GATE_BASELINE`.

After the baseline PR is reviewed, set repository variables:

```text
RIPR_GATE_MODE=baseline-check
RIPR_GATE_BASELINE=.ripr/gate-baseline.json
```

Expected behavior:

```text
Existing baseline identity: visible and non-blocking
New policy-eligible identity: blocking in baseline-check
Missing or invalid baseline: config_error
```

Refresh the baseline after focused tests move static evidence. The safe refresh
rule is remove identities that no longer appear in current gate output; do not
add new identities during a shrink refresh. New identities should go through the
normal review path as new policy-eligible debt.

Refresh workflow:

1. Add one or more focused tests.
2. Rerun PR guidance and gate evaluation.
3. Confirm the agent receipt or targeted-test outcome shows the expected static
   movement when those artifacts are available.
4. Compare the old `.ripr/gate-baseline.json` to the new
   `gate-decision.json`.
5. Remove baseline entries that no longer appear.
6. Keep the gate summary visible so reviewers can see which debt was removed.

Policy modes with a baseline:

| Mode | Baseline role |
| --- | --- |
| `visible-only` | Baseline is optional context; findings stay advisory. |
| `baseline-check` | Existing baseline identities stay visible and non-blocking; new policy-eligible identities can block. |
| `calibrated-gate` | Baseline identity must be new, policy-eligible, and supported by calibration before it can block. |

Baseline, waiver, and suppression controls have different jobs:

| Control | Good use | Bad use |
| --- | --- | --- |
| Baseline | Mark reviewed historical debt so stricter modes can focus on new gaps. | Add every new blocking finding to avoid fixing or acknowledging it. |
| `ripr-waive` | Acknowledge a visible finding for one PR. | Make a recurring gap disappear across future PRs. |
| `.ripr/suppressions.toml` | Record durable accepted debt or configured-off policy with owner and reason. | Replace baseline review or PR acknowledgement for convenience. |

Do not use a baseline to hide new findings. Do not move an uncomfortable
recommendation from a PR into the baseline without review. If the team accepts
one PR-time exception, use `ripr-waive`; if the team accepts durable debt, use
the baseline or a reasoned suppression depending on whether the finding should
remain part of the burn-down ledger.

When moving from `baseline-check` to `calibrated-gate`, keep the same baseline
discipline. Calibration can raise confidence for new, matching candidates; it
does not make stale baseline entries stronger or turn missing calibration into a
blocking signal.

### Blocking Readiness

Use [RIPR blocking readiness](BLOCKING_READINESS.md) before promoting a gate
mode. The guide explains when to stay advisory, when to require `ripr-waive`,
when a reviewed baseline is enough for `baseline-check`, and when
`calibrated-gate` has enough local evidence to block. Its
[Gate Adoption Checklist](BLOCKING_READINESS.md#gate-adoption-checklist) should
be complete before a repository moves from visible evidence to optional
blocking. Default generated CI still stays non-blocking unless
`RIPR_GATE_MODE` is explicitly configured.

The security workflow currently runs:

```bash
cargo-deny check advisories licenses bans sources
```

The coverage and Test Analytics workflows run on `ubuntu-latest`. Both lanes
remain advisory, but release candidates need an observable green boundary; these
lanes must not depend on self-hosted runner availability just to prove that the
current workspace can produce coverage and JUnit artifacts. Both workflows
accept explicit `workflow_dispatch` only; their PR, main-push and daily schedule subscriptions
are retired. Codecov upload remains non-blocking.

The `future-clippy` job runs on `ubuntu-latest` with installation and invocation
pinned to Rust `1.100.0`. Selected lint findings remain advisory warnings. A
missing component, compilation failure, failed log capture, or absent Cargo
artifact/completion evidence fails that job instead of appearing as a completed
scan. Its always-run summary and artifact retain the source SHA, run ID and
attempt, requested toolchain, native Cargo and log-capture exits, and successful
scan completion. The summary rejects evidence from another SHA, run, or attempt.
This advisory lane has no new branch-protection requirement. Completion shows
that the scan ran; planned lints still have the support/configuration limits
recorded in [Clippy policy](CLIPPY_POLICY.md).

The same workflow's separate `stable-repo-policy` job executes the marked
[focused toolchain-upgrade recipe](ci/coverage.md#validate-locally) after running
its workflow controls. It starts with the stable SDK first on `PATH` and an
absolute stable `RUSTC`, so the recipe must switch to the previous 1.95.0
baseline and back to stable. The recipe explicitly installs that baseline,
refreshes stable, and selects matching LLVM tools. The job requires ordered successful baseline/stable diagnostics,
stable `frontdoor` fixtures and strict package Clippy, with nonempty test summaries,
genuine profile observations, and completion tied to the current run. Missing or
malformed recipe boundaries, omitted checks, native failures and stale evidence
fail this advisory job. Compiler and LLVM identities remain in the native log;
the repository pin, MSRV, 15-minute budget and required merge gates are unchanged.

The security workflow's hosted `cargo-deny` job installs `cargo-deny` as a
normal command-line binary before running the check; it does not require Docker. The job also installs the Rust toolchain because `cargo-deny` shells
out to `cargo metadata` while evaluating the workspace. It uses `deny.toml` to
enforce RustSec advisories, license policy, banned crates, and approved
dependency sources. A crate built at two versions fails `bans` unless it is in
the reasoned `[bans] skip` baseline in `deny.toml` (#17933); the job pins
cargo-deny 0.20.2.

The security workflow also supplies GitHub Dependency Review for high-severity
vulnerability alerts and denied license families. These security jobs remain
advisory to the repository's required-check set. A failed or missing security
result does not satisfy a candidate's separate security acceptance, including
the exact-head cargo-deny and Dependency Review requirements under #9067.
Dependency Review retains the pinned action's default `runtime` dependency
scope; this capability does not expand its policy to development dependencies.

For an explicit candidate comparison, dispatch `security.yml` from the reviewed
workflow ref with both `base_sha` and `head_sha` set to distinct full 40-character
commit IDs in this repository. Both jobs reject a partial pair or mutable ref.
The cargo-deny checkout is bound to `head_sha`; Dependency Review compares
`base_sha` to that same head using the existing high-severity and denied-license
settings. Each job verifies its checkout and records its subject in the run
summary. Missing commits and dependency API errors fail the affected job; the
selected inputs alone are not a passing security receipt. Inspect both job
results and any dependency-snapshot warnings: the pinned provider can report
incomplete snapshot data without failing, so missing coverage remains unproven.
Retain the exact pair, workflow revision and run URL with the candidate's evidence.
For manual requests, Actions records the workflow ref as the run's native head.
Use the verified selected SHAs and both consumer results for candidate evidence;
that record does not change the run's native identity.

Dispatch without either input retains the ordinary cargo-deny scan of the
workflow event's immutable commit and does not select Dependency Review. The
daily main scan and its deny-red tracker keep their separate advisory-monitoring
purpose. Neither is a substitute for an exact-candidate comparison. This manual
capability remains available when auxiliary PR/push subscriptions are retired
under #12973; it adds no automatic event, queue obligation or required check.

## GitHub Actions Runtime Policy

GitHub-hosted action majors should use Node-24-backed releases where official
releases exist. `cargo xtask check-workflows` rejects old action refs such as
`actions/checkout@v4`, `actions/setup-node@v4`, artifact v4 actions, and
`codecov/codecov-action@v4`.

`actions/dependency-review-action@v4` is temporarily allowlisted in
`policy/workflow_action_runtime_allowlist.txt` because the official Dependency
Review action still declares a Node 20 runtime and no Node-24-backed major is
available. The action pin fixes the implementation revision. Dependency Review
executes through the explicit base/head manual route described above; this
restores neither a PR subscription nor required-check membership.

The same cargo-deny check can be run locally with:

```bash
cargo xtask check-supply-chain
```

Dependabot is configured in `.github/dependabot.yml` for Cargo dependencies,
the VS Code extension npm package, and GitHub Actions. Routine version-update
PRs are limited to minor and patch updates. Major updates should be deliberate,
scoped PRs because they often change toolchain, release, or runtime behavior.
Dependabot PRs are not auto-merged; they must pass the normal CI, coverage,
security, and `xtask` checks before merge.
Candidate admission accepts a same-repository PR authored by `dependabot[bot]`
on a `dependabot/` branch without the template claim lines: the claim is this
dependency policy and the acceptance delta is the update branch. Any other PR
still has to state its own claim.

A security update that bumps a lockfile inside a blind-journey installed
fixture (`fixtures/blind_journey_installed_*`) trips the fixture bindings: file
digests, snapshot commit/tree ids and the scripted corpus's candidate
identities are all recorded. Check out the update branch and run
`cargo xtask fixtures refresh-identity <typescript|python>`. It re-derives the
digests from the bytes, the ids from the manifest's own `construction_recipe`
(the rebuild `check-fixture-contracts` verifies with), rebinds the same ids in
`fixtures/blind_journey_execute/corpus.json`, and moves the TypeScript
`runner_identity` to the vitest version the head lockfile selects. It refuses
to add or drop a bound file and does not touch prose. It lists the lines that
still name the old runner version; those, the frozen transcripts and the
journeys themselves are re-checked by hand under the new runner
(`cargo xtask check-fixture-contracts`, `cargo xtask blind-journey-execute`)
before the update lands.

The routed admission job checks out its executable bundle (the composite action
wrapper and admission interpreters) separately at the PR preview base SHA,
the protected queue anchor, or the manual event SHA. For a queue group, the
event base can itself be an unmerged predecessor. Admission compares that
commit to main and pins the earlier of the two on the same chain. All members
use this one accepted commit for admission code, the hard-cut packet and
generated-path exemptions. Missing or divergent comparisons refuse admission.
The final eligibility check also requires the exact native queue ref to still
name the tested commit. An unavailable final read cannot authorize landing.

The candidate checkout remains the input tree. The reserved `.admission-trusted` destination must be
absent from that tree; before invoking either action mode the job verifies the
trusted checkout's exact HEAD and the executable bundle blobs. Missing or
modified trusted bytes refuse admission without falling back to candidate code.
Candidate `.gitattributes` declarations are still checked as data by the trusted
interpreter, and generated exemptions come only from the pinned admission source.

This bundle pin does not authenticate a candidate-edited caller or its supplied
thresholds and parameters. It does not establish reviewed-head/merge-group
identity, same-head succession, atomic eligibility, or merge-queue activation.
Those remain separate qualification and rollout obligations.

The ordinary size envelope (files and changed lines) counts only what a human
has to review. Generated files are declared once, with `linguist-generated` in
`.gitattributes` (dependency lockfiles, blessed `expected/` rows and goldens,
public-proof metrics, the canonical DX scoreboard report `metrics/dx-scoreboard/baseline.json`, verdict-corpus producer fact packets, honesty-corpus repo-exposure captures), and their lines and files are not counted. The
declaration is read from the PR's base commit, so a PR cannot label its own
files; a `.gitattributes` edit is itself counted in full. Three guards keep the
label from hiding hand-written code: only declarable shapes count (lockfiles,
`fixtures/**/expected/**`, `fixtures/<language>-verdict-corpus/packets/**`,
`metrics/public-proof/**`, the canonical `metrics/dx-scoreboard/baseline.json` report, and the `rust-inherent-*.json` and `rust-repo-exposure-*.json` captures in `fixtures/evidence-promotion-honesty-corpus/reports/`, which `check-evidence-promotion-honesty` binds by name: each must be the `source_report` of a case that regenerates it from a Cargo subject, or a full capture pinned in `report_cache_schema_pins`, so a hand-written file cannot borrow the name; a new family is added to
`GENERATED_DECLARATION_ALLOWED` in reviewed code, and any other declaration is
ignored and fails admission with `generated_declaration_invalid`); only data
file types (`.json`, `.jsonl`, `.lock`, `.md`, `.txt`, `.stdout`) are ever
exempt (corpus packets and honesty captures: `.json` only), and a file must change at least one line; and the exempt lines have their
own cap of 40000 (`generated_scope_oversized`), so a regeneration is separated
from the hand-written change. A truncated file listing exempts nothing.

Past its diff budget (roughly 700 KB of patch text) GitHub lists the remaining
files with no line counts while the PR totals still include them. Their lines are
the PR total minus the listed lines. The generated files among them are exempt
only after each hand-written file in that group, of any status, is bounded by its
own line count at the merge base (under its previous name for a rename) plus the
head; a file or merge base that cannot be read (error, 30 s timeout, over 2 MB, not UTF-8 text) keeps the whole residual counted. The files listing is read after the PR snapshot, so the head is re-read afterward; if it moved or cannot be read, no generated-file discount applies and the full GitHub totals are counted.

### Admission refusal clearing actions

Every refusal must name the action that clears it, not only the measurement that
caused it. Keep this inventory in sync with `candidate_admission.py`, the
composite action's `refuse_early` calls, and the hard-cut decision. Reason codes
and machine-readable fields are stable contracts; new refusals must add their
clearing action here and in their detail text.

| Reason code | Message | Clearing action |
| --- | --- | --- |
| `expected_head_missing` | Expected head is absent or not a full 40-character SHA. | Supply the exact PR head and retry the explicit admission event. |
| `candidate_head_moved` | Live PR head differs from the requested head. | Refresh the PR evidence, use the current full head, and retry. |
| `candidate_not_open_ready` | PR is not open and non-draft. | Open the PR and mark Ready before requesting qualification. |
| `claim_identity_missing` | Governing claim or acceptance delta is missing or a placeholder. | Copy the named PR-template lines into the body with a real claim and acceptance delta. |
| `competing_candidate` | Trusted candidates share a claim and delta. | Record the accepted winner/losing disposition or a proposed replacement in the winning PR body before qualification. |
| `generated_scope_oversized` | Declared generated lines exceed 40,000. | Split oversized regeneration from the hand-written change while preserving both caps. |
| `qualification_scope_oversized` | Counted hand-written files/lines exceed 160/3,700 (the values `routed-rust.yml` passes). | Shrink or recompose handwritten scope, or add the exact data family declaration to both `.gitattributes` and `GENERATED_DECLARATION_ALLOWED`, validate with `--check-attributes`, and land that policy separately. After green qualification, re-apply `merge-ready` and enqueue through the native queue. |
| `generated_declaration_invalid` | `.gitattributes` declares an unsupported shape. | Remove the declaration, or add the exact data-only family and producer to `GENERATED_DECLARATION_ALLOWED`; run `--check-attributes` on the corrected file. |
| `token_missing` | Read-only GitHub token is absent. | Supply the read-only token and retry. |
| `repository_missing` | Repository identity is absent. | Supply `<owner>/<repository>` and retry. |
| `base_ref_missing` | PR evidence has no base ref. | Refresh the exact PR evidence with its base ref and retry. |
| `base_sha_unresolved` | Live base SHA cannot be resolved. | Resolve the tip of the named base and retry with the exact evidence. |
| `cut_packet_read_failed` | Base hard-cut packet cannot be read except for confirmed absence. | Restore the base packet read and retry; confirmed absence alone uses the inactive template. |
| `cut_packet_invalid` | Base hard-cut packet or its PR snapshot is invalid. | Repair the base packet with a packet-only control update that lands inactive (`cut_packet_repair`), or correct the PR snapshot/expected head named in the detail, then retry. |
| `generated_paths_read_failed` | Base `.gitattributes` cannot be read. | Restore that file's read path and retry with exact base evidence. |
| `base_moved_during_evaluation` | Base moves during admission, except two verified inactive packets. | Re-read the current base and PR head and retry with immutable identities. |
| `candidate_result_invalid` | Candidate decision is missing or malformed. | Refresh PR/head inputs and retry the explicit event; do not reinterpret the invalid result. |
| `candidate_status_exit_mismatch` | Candidate status and process exit disagree. | Refresh PR/head inputs and retry the explicit event. |
| `cut_result_invalid` | Hard-cut decision is missing or malformed. | Refresh the exact base evidence and retry. |
| `cut_status_exit_mismatch` | Hard-cut status and process exit disagree. | Refresh the exact base evidence and retry. |
| `cut_packet_transition_invalid` | Proposed packet is malformed or has an invalid cut transition. | Correct the proposed packet to reopen the cut or freeze a new exact-main generation, then retry with a packet-only change. |
| `cut_candidate_head_moved` | Head differs during a hard-cut evaluation. | Refresh the exact PR/head evidence and retry. |
| `cut_commit_missing` | Active cut commit cannot be read. | Restore that commit from exact base evidence and retry. |
| `cut_sha_mismatch` | Packet `observed_main.sha` differs from the read cut commit. | Align `observed_main.sha` with the exact active cut commit and retry. |
| `cut_tree_mismatch` | Packet `observed_main.tree` differs from the cut tree. | Align `observed_main.tree` with the exact active cut tree and retry. |
| `cut_main_moved` | Base first parent differs from the active cut. | Reconcile the control history by revert, or reopen and freeze a successor cut (#5114/#2768). |
| `cut_frozen` | Active freeze blocks ordinary PRs. | Reopen or pin the cut only with a packet-only control update before qualifying. |

`history-sync` uses one `rejected` status rather than separate reason codes. Its
detail also names the recovery path:

| Rejected condition | Clearing action |
| --- | --- |
| Event is not a merge-ready `pull_request` | Apply `history-sync` through that event; the merge queue cannot honor it. |
| Forked head or base | Put both head and base in this repository. |
| Missing/malformed body declarations | Supply one exact source and one destination-base line in the required formats. |
| Wrong source repository | Declare the other repository in the `ripr`/`ripr-swarm` pair. |
| PR head, number, or live base tip unavailable | Restore the exact PR snapshot and retry; no replacement identity is inferred. |
| Label events unreadable | Restore API read access to the events and retry. |
| Latest labeling lacks admin/maintain | An admin or maintainer removes and re-applies the label, or the PR proceeds without history-sync. |
| Default branch unreadable | Restore that repository read and verify its default branch. |
| Source is not on its default branch | Point the declaration at the actual source commit on the default branch. |
| Source is not an ancestor of PR head | Recompose the head to include the declared source. |
| Destination base is not an ancestor of PR head or live base | Merge the declared base into the branch and verify its ancestry before retrying. |
| Source is already contained in destination base | Choose an older base lacking the source, or drop history-sync and qualify ordinarily. |
| Head moves during fact reads | Retry with the refreshed immutable head. |

Workflow notices follow the same rule. `#14567` already owns the dark/conflict
strings, so this audit does not duplicate those two files.

| Surface | Clearing action |
| --- | --- |
| Merge-ready dark/conflict notices | Resolve any conflict, re-apply `merge-ready` for qualification, then enqueue through the native queue (#14567). |
| Hosted formatting-only re-bless completes | Re-apply `merge-ready` to request admission/qualification on the new head, then enqueue through the native queue. |
| Judged re-bless refusal | Correct the classified generated outputs with their producer and re-dispatch; nothing is blessed by hand. |

For `qualification_scope_oversized`, the count-only decision cannot identify the
specific generated-but-undeclared paths. Naming such a file requires the PR file
inventory with each path and its producer, labeled by the counted family. Until
that inventory is available, the detail must offer both valid remedies instead
of prescribing an invented file edit. Read failures likewise require the named
API evidence to be restored before retrying, not a fabricated replacement.

GitHub-hosted security settings are tracked in
[Repository settings](REPO_SETTINGS.md). Dependency Graph, Dependabot alerts,
Dependabot security updates, secret scanning, push protection, and private
vulnerability reporting are settings, not workflow files. Keep that document
updated when repository settings change.

Release workflows handle extension publishing and server binary releases.

## Capability Producer Inventory

`cargo xtask check-capability-producers [--registry-json <path>]
[--no-default-features] [--features <lang-*,...>]` compares the
binary-resident language capability registry (`ripr capabilities --json`, #5531)
with repository inventory the in-crate tests cannot enumerate. It builds `ripr`
and fails when:

- a `LanguageId` variant declared in `domain/language.rs` is not exported by the
  registry (an omitted `LanguageId::ALL` entry);
- a registered language has no cell, or a cell names an unregistered language;
- a `lang-*` Cargo feature, a registry `required_feature` and an adapter
  directory under `analysis/language/` do not name the same producer set;
- a cell `proof_refs` entry has no `docs/specs/RIPR-SPEC-NNNN-*.md`;
- a language's `adapter_compiled` is absent, not boolean, or differs from the
  selected Cargo language features (including a disabled adapter reported present).
- a language claims another language's `required_feature`, even when swapped
  availability flags agree with those forged assignments.

It is separate from `check-capabilities`, which validates
`metrics/capabilities.toml` against `docs/CAPABILITY_MATRIX.md` and joins explicit
`cells` identities to the source-built whole registry. Product status and cell
support remain separate authorities. The producer inventory does not check cell
states, tier ceilings or docs text
(in-crate tests and `check-support-tiers`), framework-level producers (the
per-language disposition tests), the registry's relation to
`metrics/capabilities.toml`. One selected feature combination is checked per
invocation. Defaults come from the real `crates/ripr/Cargo.toml`; explicit
`--features` are additive unless `--no-default-features` is supplied. Only declared
`lang-*` names are accepted. JavaScript and TypeScript share `lang-typescript`.
`lang-rust` is mandatory, as enforced by the product's `lib.rs`; unsupported
Rust-disabled selections are rejected before building or reading offline input.
`--registry-json` reads a saved registry without building and can be stale; the
report says so. The same feature flags specify its expected build, independently
of the JSON's availability flags.

Focused controls (run serially, after resource admission):

```bash
cargo xtask check-capability-producers --no-default-features --features lang-rust
cargo xtask check-capability-producers --no-default-features --features lang-rust,lang-perl
```

The first requires Rust present and every preview producer absent; the second
requires Rust and Perl present. Add `lang-python` or `lang-typescript` to the
Rust-only selection (the latter requires both TypeScript and JavaScript) for
individual optional-language controls.
These extra invocations are opt-in; the existing hosted default invocation does
not run a feature matrix. Unit controls pin all four language-feature cases and
reject either direction of a changed availability flag.
The producer inventory is not part of `precommit` or `check-pr`; those paths
run the separate identity join through `check-capabilities`, which reads a
source-built registry with default features. Producer inventory is hosted:
`rust-gates.yml` runs it as the
unconditional `capability_producers` step after `fixtures` (the `ripr` build is
already warm), and the `routed-rust.yml` docs gate runs it when its frozen
qualification inventory contains `docs/specs/**`,
`docs/status/SUPPORT_TIERS.md` or `docs/LANGUAGE_ADAPTER_PREVIEW.md`. Removed
and renamed specifications remain in that inventory.

Markdown contract tests (#14986, #14998): the docs-gate always runs the `xtask`
test binaries that pin agent/public-guide markdown. When its frozen inventory contains
`README.md`, a top-level `docs/*.md`, `docs/interop/*.md`, `docs/status/*.md`,
`docs/how-to/first-rust-test.md` or `docs/ci/coverage.md`, it also runs the
`ripr` binaries `cli_reference_doc`, `troubleshooting_guide`, `user_journeys`,
`documented_commands` and `generated_review_workflow` (which pins this file's
`Run RIPR` step) and the `repo-policy` binary `future_clippy`. A `docs/CI.md` change also
requires the exact passing libtest results of
`generated_workflow_env_comments_match_the_gate_contract` and
`ci_doc_describes_only_what_the_generated_workflow_has`, which read the settings
embedded at compile time. That one command runs last and sets
`RIPR_LIB_TEST_AREAS=cli`, because the whole `ripr` lib test target can need more
memory than the 16 GB runner has (#20606). Inventories without those paths skip those
test builds.

## Changelog Fold

`cargo xtask fold-changelog [--dry-run | --write] [--limit <N>]
[--keep-fragments] [--release-cut]` (#5114) folds `changelog.d/` fragments into
the first matching `### <Section>` under `## Unreleased` at the release cut, in
file-name order, and deletes them with `--write`. The default is a dry run.
Advance folds use fold-and-delete batches (`--write --limit 149` so each batch
PR touches at most 150 changed files including `CHANGELOG.md`);
`--keep-fragments` is for local inspection only because
`check-changelog-fragments` rejects fragments duplicating `Unreleased` entries.
It runs the whole `check-changelog-fragments` check before it folds and
refuses with nothing written when that fails, refuses malformed fragments by
file name and is not part of `precommit`. `changelog.d/README.md`
has the batch procedure.

## Install Receipt

`cargo xtask install-receipt [--check] | (--cells <dir> --run-id <id>)... [--write]`
(#13064, #12909) records the per-platform, per-channel install seconds behind the
R0 install row in `docs/METRICS.md`. `published-install-matrix.yml` (cargo, PyPI,
npm, binstall) and `first-run-archive.yml` (release archive) upload one JSON file
per cell (`install-cell-<channel>-<os>`). Download each run's artifacts into its
own directory and pass one `--cells <dir> --run-id <id>` pair per run; a cell may
appear in several runs but only once per run. The command merges them with the
hand-kept `metrics/install/dispositions.json` (channels no workflow installs: the
editor extension, generated CI and Homebrew) and refuses a missing, repeated or
unknown cell.

Each cell is judged on all its samples. A failed or broken sample fails it; a
cell that is a documented gap in every run is `not_established`. A working cell
is timed by the median of its working samples of the newest version it reports
(older-release samples stay listed but are not judged): prebuilt channels (archive,
binstall, PyPI, npm) against the 300 s first-value bar, and `cargo install`,
which compiles from source on a runner whose speed varies run to run, against
900 s on the median of at least three samples. The 900 s source-build bar was
requested by the release ladder owner, who reconciles the R0 row in
`docs/METRICS.md`. The archive cell records `failed` when the binary does not
report the resolved release. `--write` writes
`metrics/install/receipt.json` and `receipt.md`; `--check` is the default and
re-derives the whole checked-in receipt from its own samples offline. It is not
part of `precommit`. The binstall cells stay `known_gap` until a release carries
the binstall metadata (0.11.0); they install only our own release archive, never
a third-party prebuilt or a source build.

After a publication, dispatch `published-install-matrix.yml` with
`release_version` set to the exact release (for example `0.11.0`). That pins
cargo, PyPI and npm to it and fails any non-gap cell whose `ripr --version` is
not `ripr <release_version>` (an appended build commit, `(<40 hex>[-dirty])`, is
accepted; a gap cell that installs the wrong version is
reported with a warning), so one run answers "does every channel serve the
version we announced". Record it with `cargo xtask install-receipt --cells <matrix-dir> --run-id
<matrix-run> --cells <archive-dir> --run-id <archive-run> --write`, adding the
artifacts of a `first-run-archive.yml` run because the receipt needs every
archive cell too. Set it instead of `cargo_version`; if both are set, `cargo_version`
wins for the install and the version check then fails the cargo cells. A scheduled run leaves it empty and checks whatever is latest.

## Capability Registry Docs Block

`cargo xtask capability-docs [--check | --write] [--markdown-file <path>]` keeps
the generated `<!-- capability-registry:begin ... end -->` block in
`docs/status/SUPPORT_TIERS.md` and in `docs/LANGUAGE_ADAPTER_PREVIEW.md` equal
to the registry (#5531). Both documents embed the same rendering; a marker
pair missing from either is a failure, and `--write` validates and splices every
document in memory before writing any (an I/O error mid-write can leave a
partial state that a re-run converges). The preview guide's remaining prose is checked by the
`language_capability_drift` test: it may not state a `usable alpha` tier (the
block owns per-cell tiers) and may say `<cell id> is not_proven` only of a cell
the registry lacks or holds at `not_proven` (backticks, emphasis, hard wraps
and the verbs is/are/remains/stays are normalized). There is one
renderer, in the `ripr` library; `ripr capabilities --markdown` prints it and
the command builds `ripr`, runs that, and compares or splices the exact text.
The in-crate `language_capability_drift` test checks the same renderer, but a
Rust test does not run on a Markdown-only PR (`routed-rust.yml` classifies it
`docs_only`), so a hand edit of the block was previously caught only by a Rust
run.

- `--check` (default) fails when the block differs, when the begin/end markers
  are missing, duplicated or reversed, or when the rendering is empty or has no
  cell rows.
- `--write` rewrites only the text from the begin marker to the end marker and
  refuses on the same conditions, so a failed run writes nothing.
- `--markdown-file` reads a saved rendering instead of building (offline, can be
  stale; the report says so).

Hosted wiring (#5531): `rust-gates.yml` runs `capability-docs --check` as the
unconditional `capability_docs` step after `fixtures` on every non-docs-only
lane, so registry drift (an edit to `domain/language_capability.rs`) fails the
required `Ripr Rust Small Result`. The `routed-rust.yml` docs gate runs it
when its frozen qualification inventory contains `docs/status/SUPPORT_TIERS.md`,
`docs/LANGUAGE_ADAPTER_PREVIEW.md` or `docs/specs/**`, including outstanding
prefix changes. A hand edit of the block fails the same required result;
inventories without those paths add no build for this step. Both are existing jobs of the
existing `pull_request`/`merge_group` workflow: no new trigger, permission,
secret or `pull_request_target`, and candidate code runs only where
`cargo xtask precommit` already ran it. A hosted run of the new step is not
proof the wiring works; the local negative experiment is (hand-edit the block,
`cargo xtask capability-docs --check` exits non-zero), and the workflow
contract tests pin the step shape. It stays out of `precommit` and `check-pr`
because producing the rendering needs a `ripr` build. It does not check tier
prose or row bindings (`check-support-tiers` and the drift test).

## Principles

- Fast gates first: formatting, check, clippy, and tests should fail early.
- Packaging gates matter: crates.io packaging catches missing files and metadata
  drift.
- Extension gates stay separate: Node setup should not slow Rust-only PRs.
- Policy gates should be mechanical and allowlisted while existing debt is paid
  down.
- Rust-first file policy keeps repo automation in `xtask` instead of ad hoc
  scripts.
- Blocking `ripr` findings remain opt-in. Use `cargo xtask sarif-policy` with
  an explicit baseline and failure mode only after the repository has adopted
  that gate.
- CI changes require documentation updates.

## Future Improvements

Planned CI work:

- cache Cargo and npm dependencies without hiding stale-lockfile failures
- decide whether CI should call `check-pr` directly or keep the current
  explicit workflow steps
- add markdown/link checks for docs-heavy PRs
- add README capability snapshot consistency checks
- add README state and Markdown link checks
- ratchet Codecov project and patch status requirements after the first stable
  coverage baseline
- add SARIF schema validation for generated artifacts
- decide when to promote the opt-in SARIF baseline policy into repository
  workflows

## Merge Criteria

A branch is ready to merge when:

- required gates for touched areas pass on a committed tree
- the exact head has a `REVIEW_READY` review and a green
  `Ripr Rust Small Result`, and it lands through the merge queue
  ([merge flow](MERGE_FLOW.md)); a behind-only branch needs no update
  ([Merge freshness and watcher policy](MERGE_WATCH_POLICY.md))
- docs and changelog are updated for user-visible changes
- static output language rules are preserved
- spec-test-code traceability is present for behavior changes

Local `--allow-dirty` packaging checks are useful during review but are not a
substitute for `cargo package -p ripr --list` and `cargo xtask publish-dry-run`
on the final committed branch.

## Invocation-local policy preparation

The file-policy coverage producer records which explicit `--lib`, `--bin` and
`--test` selectors belong to each existing package-set combined build. A successful
combined build supplies preparation for those members during the same
invocation. Native Cargo listings still execute with the original selector
arguments, flags and host scope and remain the acceptance evidence. Failed,
timed-out or unavailable combined builds fall back to individual preparation;
targetless and unsupported selectors retain their own preparation. This shares
no executable between jobs, stores no reusable successful result, and changes
no package grouping, test selection, listing deadline or required test command.

An earlier retained allowlist command trace removes twelve redundant preparation
invocations (18 to 6) and preserves all 33 ordered listings. Native small-Cargo
controls establish the three-to-one preparation reduction for two explicit
integration targets, including missing-subject and compiler-failure refusals.
These trace and native controls ran against earlier candidates of this change
and were not re-measured on the current implementation; they do not establish
Cargo or process execution of the current implementation, product compilation
savings or complete-lane timing.

Explicit-library follow-through also reuses a library-only selector when that
library target is in the combined build. A native library/binary/integration-test
fixture reduces preparation from two invocations to one and retains all three
original listings. Changing the launch context during preparation or before
sibling reuse restores individual preparation; missing selectors and compiler
failures still refuse. Targetless and feature-changing selectors keep their own
builds. These controls establish eliminated redundant Cargo invocations, not a
measured whole-repo CPU, memory, storage or wall-time reduction.

The reuse boundary and its test mapping are specified in
[RIPR-SPEC-0280](specs/RIPR-SPEC-0280-covered-by-instrument-failure-contract.md#invocation-local-preparation-reuse).
The retained native fixtures use one package; they do not establish freshness
after cross-package builds or headroom within the five-minute listing budget.
Package-set isolation remains in place after the Windows rebuild findings in
#12245. Cargo still checks freshness during every native listing, so matching a
preparation identity alone is not evidence that the listing performs no
compilation.
