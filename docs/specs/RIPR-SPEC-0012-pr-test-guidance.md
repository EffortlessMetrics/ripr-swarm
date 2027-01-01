# RIPR-SPEC-0012: PR Test Guidance Annotations

Status: proposed

## Problem

CI-first users should not have to download RIPR artifacts before they can see
the next useful test target. The generated GitHub workflow already produces
pilot, agent, cockpit, SARIF, badge, verify, and receipt artifacts. The missing
surface is a small PR-facing projection that points to changed code when RIPR's
static evidence says a focused test would be useful.

This spec defines that projection. RIPR decides which changed-code seams have
weak static test evidence. Humans and LLM agents receive a bounded brief that
explains why a focused test is useful and how to verify the result.

This started as the Campaign 12 design contract for implementation planning.
Campaign 13 now uses it as the implementation contract: the pure
`review-comments` renderer exists and generated workflows run it before the
summary and check-annotation consumers. The placement and suppression fixture
matrix exists, and dedicated PR guidance documentation now pins the user-facing
command, CI, placement, and inline-comment boundaries. Optional comment
publishing remains future work and must preserve the boundaries below.

## Product Contract

PR test guidance annotations are advisory review hints derived from existing
RIPR evidence. They must not become an LLM reviewer that freely inspects a diff
and decides what matters.

The contract is:

- RIPR selects the seam and changed line from static evidence.
- RIPR explains the missing discriminator or evidence stage when it can.
- RIPR provides the smallest useful test intent, assertion shape, related test,
  and agent brief command available from existing packets.
- The LLM handoff is bounded to one focused test and a verification command.
- GitHub annotations and summaries are advisory and non-blocking by default.

This contract is pinned before implementation so that generated workflow
posting behavior has a fixed boundary. The first implementation slice may add
the pure report renderer and generated workflow projection, but it must preserve
the defaults here: job summary and check annotations first, inline PR review
comments only by explicit opt-in, and no CI failure policy by default.

## Behavior

`ripr review-comments` is a read-only report command. It joins the pull-request
diff, repo exposure, agent brief fields, related-test evidence, changed
production files, changed test files, configured severity, and suppression
policy. The default diff path reviews changed production files plus bounded
immediate caller files and reports that narrowed basis as
`analysis_scope.run_status = "limited_diff_scope"` rather than full-repo truth.
Within that scope, seams on changed lines and in changed owner functions are
evaluated first. Only those seams can take the two highest selection
priorities, so when they already fill every review slot the rest of the scope
is not evaluated: `analysis_scope.unevaluated_seams` and a warning give the
skipped count, `classified_seams_considered` counts only the seams evaluated,
and the brief-cap warning reads "at least N". When they do not
fill the slots, the rest of the scope is evaluated next, on its own share of
the budget (see "Cooperative analysis budget"). Past the first ten hidden matching
seams, omission warnings are counted per reason instead of named.
It writes review-ready JSON and Markdown without posting to GitHub.

When a base/head diff includes Python, the Markdown header explains that line
annotations cover Rust seams and gives a committed-diff `ripr check` command
for advisory Python analysis. If the review considered no Rust production
files, that explanation replaces the large-repo repair route in Markdown.

Generated CI should publish that report through the least intrusive useful
surfaces first: job summary and check annotations by default, optional inline PR
review comments only when explicitly enabled.

### Guidance input admission

Before changed-line owner attribution builds an index or canonical inventory
loads source files, the diff route measures the union of the analyzable Rust
workspace corpus and present changed owner-attribution inputs. Generated or
excluded changed inputs are still counted when attribution reads them; each
path is counted once. Missing changed paths remain available to the existing
absent-file disclosure. A file already observed by corpus discovery that then
disappears fails closed, even if the diff also names it. Census reuses
`GeneratedRustSources`, including handwritten-file declarations and stronger
header/vendor/pattern exclusions. This classification may read bounded headers
and vendor markers; byte totals use metadata without materializing the corpus
or computing its cache fingerprint. The owned cancellation token is checked
before classification and metadata operations. A deadline records
`limited_timeout` in `language_facts`, before owner indexing. It never truncates
the inputs or the guidance silently.

When admission cannot inspect an unchanged directory, review guidance stops
before owner attribution. The failed run receipt records
`language_scope_unsupported` and names the missing evidence in its repair
route. An unreadable scan root or directory covering a changed owner retains
the discovery error.

`RIPR_REVIEW_GUIDANCE_MAX_INDEX_FILES` defaults to 5000 (#12940). It was 1200
while the guidance second stage evaluated every caller-file seam; with that
stage bounded, ripr-swarm (2,646 indexed files) peaks at 0.99 to 1.87 GB for
diffs of 3 to 238 files, and the default admits about twice that workspace.
`RIPR_REVIEW_GUIDANCE_MAX_PAYLOAD_BYTES` defaults to 268435456 (256 MiB) and
covers that source-byte total plus changed diff text. Exact equality is
admitted. Both overrides must be positive integers for a real dispatch;
`--help` and `-h` bypass runtime override validation.

Either exceeded limit returns `review_guidance_oversized` before owner
indexing. The existing run-receipt vocabulary is preserved: `status = failed`,
`active_phase = language_facts`, `last_completed_phase = diff_discovery`, and a
`limitations` entry with category `review_guidance_oversized` plus the repair
route. No guidance JSON or Markdown is published by the refused dispatch.

`language_facts` runs three passes in order: `corpus_admission`,
`test_change_detection` and `owner_attribution`. The run receipt carries an
optional `active_step` naming the pass in progress, so a `limited_timeout`
receipt says which pass spent the budget. The field is absent when no pass is
active and is cleared when the phase advances or the run completes (#1604).
A budget spent inside `canonical_analysis` adds
`canonical_analysis_evaluated_seams` (seams classified so far, a count of work
done) and the non-claim that this work is not persisted, so an unchanged retry
restarts the phase and no reuse is claimed. The field is absent for timeouts in
other phases and for failures, and cleared when the phase advances or the run
completes. Persisting partial classifications is deliberately not built: the
analyzer does not expose the exact source set one classification read, so a
stored entry could not be bound to its inputs, and a missed dependency would
serve stale evidence (#11107; see also #11108).
The standalone `run-receipt.json` carries `phase_timings`: one wall-time row per
phase in transition order, each with `elapsed_ms`, `completed`, and the named steps
that ran inside it. A phase or step still active at a terminal state is
recorded with `completed: false` and its partial elapsed time, so a timeout
shows where the budget went instead of only naming the last active phase.
Step rows subdivide their phase row; consumers must not add both (#1604).
Each `in_progress` checkpoint the producer writes also carries the phase and
step still running as `completed: false` rows, with
`phase_timings_measured_through_unix_ms` naming the instant they were measured
through. If the producer is terminated before it closes that phase, the wrapper's
timeout receipt keeps those rows and that instant; wall time after it is
unattributed, not credited to any phase. Terminal receipts omit the instant.
The guidance JSON omits this observed history and its instant from its embedded receipt so its
bytes remain reproducible across equivalent runs.
The xtask wrapper preserves the named category and incomplete/non-all-clear
semantics, rather than turning refusal into clean guidance or a real gap. It
matches the exact colon-terminated error tag line-wise (after removing an
optional reporter prefix consisting of `ripr:` followed by one space), retaining
classification when warnings precede the guard while rejecting bare or lookalike
category prefixes.

The repair route may raise the owning limit on a measured, sufficiently
resourced runner or reduce the actual workspace inputs. Narrowing only the
diff cannot shrink a whole-workspace file census. These limits are admission
budgets, not an RSS bound or a guarantee that admitted analysis completes.
They do not prove hosted replay acceptance (#4693), remove the second index
(#4692), or bound the earlier Git diff capture (#5000). Bounded evidence
windows retain their independent contract; a refusal alone does not deliver
completed guidance for a large downstream workspace.

### Cooperative analysis budget

`--timeout-ms` defaults to 600000ms, matching `ripr check`'s analysis
budget (#12940). The default diff route consumes one
monotonic budget: Git diff discovery uses the remaining duration, and canonical
inventory observes the existing analysis cancellation token at safe boundaries.
Evidence context construction checks between helper-map stages and in its test
loops. Cancellation after evidence construction must be rejected before the
vector is classified; a partial vector is not a complete inventory.

The second stage of the scope (seams outside changed lines and changed owner
functions, matched through related tests or a changed file) runs on a
sub-budget that ends 60 seconds, or a fifth of the time left when that is
shorter, before the caller's deadline (#12940). Workers notice the expiry
between seams, so the seams in flight finish first; the reserve covers them. When only that sub-budget runs
out, the stage stops and the run still completes: the guidance lists only the
seams on changed lines and in changed owner functions, ranked as usual. This
is the first-stage selection, not a claim about the complete one: a
changed-owner seam whose why-now reason is a related test can rank level with
second-stage matches. First-stage candidates are therefore never evicted by
second-stage seams while that stage runs. Second-stage picks made before the
stop are dropped, because unevaluated seams could outrank them; when no
first-stage seam matched, nothing is listed. The gate treats a nonzero or
malformed `budget_stopped_seams` as a warning, so a stopped review never reads
`pass`. `analysis_scope.budget_stopped_seams` counts the
seams the stage did not evaluate, a `review_guidance_budget_partial` warning
names the `ripr check` and narrower-diff routes, the Markdown scope line says
the result is not an all-clear for the rest, and the run receipt stays
`complete` with a `review_guidance_budget_partial` limitation and a non-claim.
Baseline diff treats a nonzero `budget_stopped_seams` like
`unevaluated_seams`: absence is not resolution. A caller abort or deadline
during the stage still ends the attempt.

The guidance lists at most ten seams. `analysis_scope.cap_omitted_seams`
counts the ranked seams the cap dropped, and
`cap_omitted_seams_may_include_changed_lines` says whether one of them may be
a seam that would be placed on a changed line: its own line changed, or
another line of its function did. `false` is a guarantee; `true` is
conservative. The gate judges only the listed seams, so it treats a
nonzero or malformed count as a warning, unless that statement is `false`, and
`calibrated-gate` blocks on it (#21204). In the other modes the dropped seams
are still unjudged: the warning is a disclosure, not a decision about them.

The diff is the committed `--base`/`--head` range, but owners, tests and
evidence are read from the files on disk. After diff discovery the command
compares the tracked files under `--root` with the resolved `head_sha`
(#19023). When they differ, because of an uncommitted tracked edit or a
checkout of another commit, the run still produces guidance and the receipt
stays on its ordinary status, but it carries a `worktree_differs_from_head`
limitation whose repair route names the head commit and `ripr check`, a
non-claim, and a `null` `reusable_cache_identity`; the guidance `warnings`
and stderr say the same. When the comparison cannot be made the limitation is
`worktree_head_unverified`, with the same `null` identity: an unanswered
comparison is never read as a match. A receipt without the identity is not a
completed producer receipt for readers that require one. When the tracked
files match, the command also lists the source files this run reads from disk
that no commit holds: an untracked file an enabled language adapter reads,
including a gitignored one when the ignore rule leaves it inside a directory
the workspace walk still enters. Any such file is evidence the head commit
does not contain, so the run records the same `worktree_differs_from_head`
limitation, with a repair route that names the files (at most five, then a
count), and stderr names them too (#20354). A file the run does not read is
not listed: notes and data, a link, a file in a language the run did not
enable, what the Python and TypeScript adapters refuse (an installed
environment, their output and dependency folders, generated and minified
names, configured exclusions), and anything under a directory the Rust walk
skips, such as a gitignored directory no Cargo target or module declaration
points into. Git does not report files added inside a submodule, so those are
not listed either. The tracked
comparison is
git's own: paths git was told to skip
(`assume-unchanged`, `skip-worktree`) or normalizes (line endings) read as
unchanged. Edits to files inside a submodule are also not compared: only the
submodule commit the superproject records is, so a submodule with uncommitted
edits at that commit reads as unchanged. The comparison waits no longer than
what is left of the run's `--timeout-ms` budget; one that runs out of time is
`worktree_head_unverified` (#19107). A `--head` that never resolved to a
commit id has no commit to compare with, so it is `worktree_head_unverified`
too, with a `null` identity. A receipt that ends as `failed` or
`limited_timeout` before the comparison found a match also has a `null`
identity; it adds no limitation of its own, and readers take it as
`worktree_head_unverified` by the rule below. A CI checkout of a pull
request's merge ref with `--head` naming the pull request's head commit is
such a difference whenever the base has moved; the workflow that
`ripr init --ci github` generates for a user's repository checks out the head
commit.
Readers of `base_sha` and `head_sha` carry the limitation through (#19107).
The gate's `producer_subject` keeps the shas, which name the diff range, and
adds `worktree_limitation` plus a decision warning, so the status is not
`pass`. `pr-ledger record` adds the same warning to its record, from the gate
decision or from the guidance document. The PR summary comment's last line
says the evidence was read from a working tree that differs from the head
commit (or was not confirmed to match it) instead of calling it evidence for
that commit. A receipt with a `null` `reusable_cache_identity` and neither
limitation reads as `worktree_head_unverified`.

A propagated `DeadlineExceeded` finalizes the run receipt as `limited_timeout`
with the active phase. An ordinary source error remains `failed`, even if a
later clock observation would expire. Default LSP tokens remain deadline-free,
and scoped command contexts restore the caller's token.

Index parse workers install the owning request's captured cancellation context
for each job and restore the prior pool-thread context afterward, including
unwind. They check before/after each file; the caller checks before cache stores,
index insertion, and post-parse role phases. At a parallel batch join, the first
collected error in input order (source failure or worker cancellation) is
preserved before observing a later deadline; successful siblings are not stored
or inserted after that failed batch. Source-role normalization checks
per file and function, including whole-index identity-map construction. A
cancelled partial index is returned as an error, never as complete guidance.
Already completed per-file cache entries remain reusable parser facts, not
run-level completion receipts.

The opt-in `RIPR_REPO_EXPOSURE_LATENCY_TRACE` stream names cached/plain parsing,
parameterized-test promotion, test-style normalization, role composition and
harness-registration phases. This separates stage attribution from inference
based only on process RSS.

This is cooperative cancellation, not preemption. One parser call, filesystem
operation, syscall, or classification operation can still overrun the budget;
there is no hard allocator ceiling. An outer wrapper is required for a hard
process bound. The wider phase/shutdown contract remains under
#1778/#1699/#1604; this index-boundary repair does not complete those issues.

### Qualified-helper candidate work

After lexical cleaning, a call without `::` has no qualified-module candidate:
all existing direct-path and module-alias spellings require that separator.
Context preparation skips the corpus-wide qualified-helper module walk for
those calls. This is only candidate generation; existing path boundaries,
alias scopes and owner membership still decide every retained relation.
Direct/unqualified helper routes, analyzed tests, ranking and coverage are
unchanged. The work control requires zero module candidates for an unqualified
call even when thousands of modules exist, with old-traversal parity for
qualified and aliased positives and comment/string/boundary negatives.

## Surfaces

The default GitHub surface is:

- GitHub job summary for the top recommendations;
- check annotations for line-level guidance when a safe changed-line placement
  exists;
- uploaded JSON and Markdown artifacts for reviewers and agents.

Inline PR review comments are opt-in. A generated or copied workflow may enable
them with an explicit setting such as:

```yaml
env:
  RIPR_PR_COMMENTS: "true"
```

Opt-in review comments need pull-request write permission and must upsert or
replace prior RIPR comments instead of posting duplicates.

## Selection Rules

Only produce PR guidance when all of these are true:

1. Production Rust changed in the pull request.
2. RIPR finds an actionable seam tied to the changed region or owning function.
3. No nearby test changed in the same pull request.
4. The seam is visible under configured severity and suppression policy.
5. The seam has enough guidance to make the annotation useful.

Default included seam classes:

- `weakly_gripped`
- `ungripped`
- `reachable_unrevealed`
- `activation_unknown`
- `propagation_unknown`
- `observation_unknown`
- `discrimination_unknown`

Skip by default:

- `strongly_gripped`
- `intentional`
- `suppressed`
- configured-off seams
- `opaque` seams when no useful test guidance is available

Selection never drops a changed gap silently. A seam on a changed line or in a
changed owner whose class is `activation_unknown`, `propagation_unknown`,
`observation_unknown`, `discrimination_unknown` or `opaque`, or whose evidence
is a static limitation, is not offered as repair guidance; it is listed in
`suppressed[]` with reason `static_limitation`. With `--check-output`, a
non-`exposed` Rust finding of that run that no other row covers is listed there
too. The job summary and PR comment count the changed-line rows and do not print
a clean result while any exists, and the gate lists them as non-blocking
suppressed decisions (#13892, #20315). `ripr gate check` runs without
`--check-output`, so it lists the seam rows only.

The highest-value comments are seams with a missing discriminator, changed
expression, related test target, suggested assertion shape, or candidate values.

## Ranking And Caps

Rank candidate comments by:

1. changed line is the seam line;
2. changed line is inside the seam owner function;
3. missing discriminator exists;
4. suggested assertion exists;
5. related test exists;
6. seam class priority: `weakly_gripped`, `ungripped`,
   `reachable_unrevealed`, then unknown-stage classes;
7. stable tie-break: path, line, seam ID.

Default caps:

- `max_inline_comments = 3`
- `max_summary_items = 10`

The summary may list more recommendations than inline comments, but it should
still stay bounded enough for a reviewer to scan in the GitHub UI.

## Placement Rules

GitHub review comments and check annotations should only point at changed lines.

Placement order:

1. exact changed seam line;
2. nearest changed line in the same owner function;
3. nearest changed line inside the seam owner's span that owner attribution
   bound to a nested function (`same_file_changed_line`);
4. summary-only recommendation when no safe changed-line placement exists.

Do not force a line-level comment onto an unrelated changed line. Bad placement
is noisier than a summary-only recommendation. Sharing a file with the diff is
not a placement: a seam whose own line and owner span sit outside every hunk
(for example, an unchanged function above a newly added one) is summary-only
with `summary_reason = no_safe_changed_line_placement`. When owner spans for
the changed lines are unknown, rule 3 does not apply and the seam is
summary-only as well.

Consumers inherit this decision. Check annotations read only `comments[]`.
`ripr gate evaluate` keeps a `no_safe_changed_line_placement` summary item
advisory at the seam's own location, gives the reason that the seam is outside
the pull request's changed lines, and names its owner and behavior without the
"Changed" label. Seams placed by rules 1-3 stay block-eligible as before.

A card placed by rule 2 or 3 sits on a changed line other than its gap, so its
reviewer-facing text names the gap's own line and expression (#14303). Check
annotations from `ripr reports ci-summary` and `ripr annotations` begin with
"Gap at line N (expression) of this function: ". The inline comment body adds
"Gap at line N of this function: expression. This comment sits on the nearest
changed line." after its heading and keeps it in the visible lead of the
compact body. The note is absent for rule 1 and whenever the gap line equals
the placed line or is unknown (line 0).
`review_comments/placement.rs::displaced_seam_location` owns that decision.

## JSON Shape

The renderer writes:

```text
target/ripr/review/comments.json
target/ripr/review/comments.md
```

The JSON report uses schema version `0.1`:

```json
{
  "schema_version": "0.1",
  "tool": "ripr",
  "status": "advisory",
  "root": ".",
  "base": "origin/main",
  "head": "HEAD",
  "mode": "draft",
  "analysis_scope": {
    "scope": "diff_scoped_changed_files",
    "run_status": "limited_diff_scope",
    "basis": "changed_production_files_plus_immediate_callers",
    "changed_files": ["src/pricing.rs"],
    "changed_lines": 1,
    "changed_owner_functions": 1,
    "changed_production_files": ["src/pricing.rs"],
    "immediate_caller_files": ["src/checkout.rs"],
    "scoped_production_files": ["src/pricing.rs", "src/checkout.rs"],
    "total_rust_files": 412000,
    "total_production_files": 411000,
    "production_files_considered": 2,
    "classified_seams_considered": 7,
    "downstream_consumable": true,
    "limitation": "review_comments_diff_scope_only",
    "repair_route": "analysis/diff-scoped-large-repo-review-fast-path"
  },
  "limits": {
    "max_inline_comments": 3,
    "max_summary_items": 10
  },
  "summary": {
    "comments": 2,
    "summary_only": 1,
    "suppressed": 1,
    "unchanged_tests": true
  },
  "comments": [
    {
      "id": "ripr-review-67fc764ba37d77bd",
      "seam_id": "67fc764ba37d77bd",
      "dedupe_key": "ripr:67fc764ba37d77bd:src/pricing.rs:88",
      "placement": {
        "path": "src/pricing.rs",
        "line": 88,
        "side": "RIGHT",
        "mode": "exact_seam_line"
      },
      "kind": "predicate_boundary",
      "grip_class": "weakly_gripped",
      "severity": "warning",
      "source_location": {
        "file": "src/pricing.rs",
        "limitation": null,
        "line": 88,
        "repair_route": null,
        "span": null,
        "status": "resolved"
      },
      "reason": "Related tests reach and observe the owner but miss the equality boundary.",
      "missing_discriminator": "amount == discount_threshold",
      "suggested_test": {
        "intent": "Add an equality-boundary test.",
        "candidate_values": ["amount == discount_threshold"],
        "assertion_shape": "Assert the returned discount behavior directly.",
        "assertion_kind": "exact_value",
        "recommended_file": "tests/pricing.rs",
        "recommended_name": "discounted_total_boundary",
        "near_test": "applies_discount_above_threshold"
      },
      "llm_guidance": {
        "prompt": "Write one focused Rust test for the missing equality boundary. Place it near tests/pricing.rs::applies_discount_above_threshold. Do not change production code. Preserve existing fixture style. Verify with ripr agent verify.",
        "command": "ripr agent brief --root . --seam-id 67fc764ba37d77bd --json > target/ripr/workflow/agent-brief.json",
        "verify_command": "ripr agent verify --root . --before target/ripr/workflow/before.repo-exposure.json --after target/ripr/workflow/after.repo-exposure.json --json"
      }
    }
  ],
  "summary_only": [],
  "suppressed": [],
  "warnings": [],
  "limits_note": "Advisory static evidence only; no automatic edits, generated tests, runtime mutation execution, or CI blocking."
}
```

## Field Contract

- `schema_version` - currently `"0.1"`.
- `status` - always `"advisory"`; this report is review guidance, not a CI
  policy.
- `root`, `base`, `head`, and `mode` - the workspace root, compared revisions,
  and RIPR analysis mode used to render the report.
- `analysis_scope` - optional scoped-input metadata for renderer paths that
  run analysis. The default diff renderer emits changed files, changed
  production files, bounded immediate caller files, total production-file
  counts when known, and the `review_comments_diff_scope_only` limitation
  route so reviewers do not mistake a large-repo fast path for full-repo
  evidence. Gap-ledger rendering may omit this field because the supplied
  ledger artifact is the authority.
- `limits.max_inline_comments` - default cap for changed-line annotations.
- `limits.max_summary_items` - default cap for total recommendations.
- `summary.comments` - count of line-placeable comments.
- `summary.summary_only` - count of recommendations without a safe changed-line
  placement.
- `summary.suppressed` - candidate recommendations hidden by configured
  severity, suppression, caps, or missing guidance.
- `summary.unchanged_tests` - `true` when the pull request did not change a
  nearby test for the selected recommendations. Diff-backed disclosure includes
  removals in default Cargo test layouts and edits inside locally resolved direct/inline
  Rust test/helper function spans, including an added module-level `#[crate::test]`
  function whose wrapper alias lives in an unchanged crate root and path-bound
  proc-macro crate (#10141). Companion crate-root and wrapper functions loaded
  for alias authority do not match changed-file line numbers; wrapper identity
  is the consumer `Cargo.toml` blob at the requested head. Added lines use
  head-source spans; removed lines use reconstructed old-source spans and old
  coordinates. These disclosure paths
  never become current-line placement targets or evidence of discrimination.
  Resolved diff attribution owns this flag, including a resolved empty test set;
  filename-based display grouping cannot add changed tests to that result.
  Callers without diff attribution retain the existing fallback behavior.
  Unavailable source, exhausted disclosure budget, or unresolved attribution
  within this bounded classifier withholds `true` and
  emits a warning; it does not alter the causal analysis status or hide an open
  recommendation. Whole-file deletions currently retain a shared deletion count
  without old-side test-role attribution, so any whole-file deletion (including
  production or documentation files) conservatively takes this unresolved path.
  No confirmed test path is inferred from that count.
  External module composition and broader test-role resolution
  remain separate work (#3213).
- `comments[].id` - stable report-local ID.
- `comments[].dedupe_key` - stable key based on seam ID, path, and seam line.
- `comments[].placement` - GitHub-compatible changed-line placement.
- `comments[].placement.mode` - `"exact_seam_line"`,
  `"owner_function_changed_line"`, or `"same_file_changed_line"` (a changed
  line inside the seam owner's span, attributed to a nested function; never
  merely a changed line elsewhere in the same file). A displaced card whose
  changed line is a later line of its multi-line seam expression counts as a
  changed-line card in the job summary and PR comment (#20315).
- `comments[].source_location` - canonical source coordinate rendered next to
  the seam ID in Markdown. If source resolution is unavailable, the row must
  render `unknown:unknown` with `source_location_unresolved` and
  `analysis/source-location-resolution` rather than omitting the coordinate.
- `comments[].reason` - short static-evidence explanation for why the focused
  test would be useful.
- `comments[].missing_discriminator` - missing value, branch, or observation
  when available.
- `comments[].suggested_test` - bounded test intent from the seam packet or
  related evidence.
- `comments[].llm_guidance` - bounded handoff prompt and command. It is not a
  request for free-form diff review.
- `summary_only[]` - same item shape without a `placement` object when the seam
  cannot be safely attached to a changed line. Summary-only rows still carry
  `source_location` for navigable Markdown and JSON parity.
- `suppressed[]` - records for recommendations hidden by caps or nearby test
  changes, and for changed findings withheld as `static_limitation`. Neither
  the array nor the notice annotations for its changed-line rows have an item
  cap; both grow with the diff.
- `warnings[]` - selection warnings from the agent brief selection path.
- `limits_note` - static-evidence boundary text for downstream summaries.

## GitHub Projection

Generated CI should publish this report in two default levels:

1. Append a concise Markdown summary to `$GITHUB_STEP_SUMMARY`.
2. Emit GitHub check annotations from `comments[]`.

Check annotations are the default line-level surface because they provide file
and line guidance without adding persistent review-thread noise.

The generated workflow encodes each `comments[]` row as one workflow command
inside jq. Property values escape `%`, CR, LF, `:`, and `,`. The message
escapes `%`, CR, and LF. The encoder must not round-trip those bytes through
TSV: `@tsv` rewrites backslash, tab, CR, and LF before the workflow-command
escapes run, so the annotation would name a different path and display
transport text instead of the comment (#4089).

GitHub decodes only `%25`, `%0D`, `%0A`, `%3A`, and `%2C` in a property
value, so a path holding a control or bidi character (CR and LF excepted)
cannot be named faithfully in `file=`. Every annotation emitter (`ripr
annotations`, `ripr reports ci-packet`, the check renderer, and `cargo xtask
ripr-annotations`) omits `file=` and `line=` for such a path and leads the
message with `Location (file name has control characters, so not placed):
<escaped path>:<line>.` The escaped form prints each character as `\u{XX}`
(#6309). A path with non-UTF-8 bytes (stable `%XX` text, which GitHub does
not decode) is treated the same way and leads with `Location (file name is not
valid UTF-8, so not placed): <stable path>:<line>.` (#13961).

The `ripr annotations` comments loader determines file presence with one
direct read (#1958): a `NotFound` outcome is the intended optional-comments
state, and every other I/O failure (permission denied, directory input,
invalid UTF-8) remains an explicit fail-closed error. No separate existence
pre-check may re-enter the loader.

A custom inline review-comment publisher may be added by a repository as an
explicit opt-in. Inline review comments must:

- post at most three comments by default;
- target only changed lines;
- use `dedupe_key` to update or replace prior RIPR comments;
- never invent placement for `summary_only[]` guidance;
- remain advisory and non-blocking.

## LLM Guidance Boundary

The prompt or command embedded in a comment must ask for one focused test. It
should include:

- seam kind;
- changed expression when known;
- missing discriminator;
- candidate values;
- assertion shape;
- recommended test file;
- related test to imitate;
- patterns to avoid when available;
- verification command.

The prompt must not ask the LLM to freely choose important diff regions, rewrite
production code, generate broad snapshots, run mutation testing, or claim
runtime confirmation.

## Implementation Mapping

The pure renderer is:

```text
ripr review-comments --root . --base <sha> --head <sha> --out target/ripr/review/comments.json
```

It reads existing evidence and writes JSON plus Markdown. It must not post to
GitHub by itself.

The generated GitHub workflow can then:

- run `ripr review-comments` for pull requests;
- upload `target/ripr/review/comments.{json,md}`;
- emit check annotations from the JSON;
- leave inline PR review comments disabled by default.

Campaign 11 workflow manifests and shared command templates provide the
artifact paths and agent commands linked from comments, so this surface does
not create another command-template source of truth.

## Required Evidence

The first implementation slice requires:

- a `review-comments` JSON report with schema version `0.1`;
- scoped analysis metadata for default diff rendering, including the explicit
  limited diff-scope run status and limitation route;
- Markdown summary output for GitHub job summaries;
- changed-line placement rules with summary-only fallback;
- selection tests for production changes, nearby test changes, configured-off
  seams, suppressed seams, and missing-guidance seams;
- deterministic ranking and cap tests;
- stable dedupe keys;
- output schema, traceability, capability, and campaign entries that point to
  the behavior;
- generated CI documentation showing annotations by default and inline review
  comments as opt-in.

## Non-Goals

PR test guidance must not:

- add analyzer families;
- run mutation testing;
- edit source files;
- generate tests;
- enable unsaved-buffer overlays;
- make CI blocking by default;
- post inline PR review comments by default;
- ask an LLM to decide which diff regions matter;
- change SARIF or badge schemas;
- split the public crate surface.

## Acceptance Examples

- A pull request with one changed predicate and a visible `weakly_gripped` seam
  gets at most one line annotation when the seam line is changed.
- A pull request with an actionable seam outside the diff gets summary-only
  guidance, not a misplaced line annotation.
- A pull request that changes a nearby focused test does not receive a duplicate
  "write a test" recommendation for that seam.
- A large-repo pull request can render default review guidance from changed
  production files plus bounded immediate callers while reporting the scoped
  basis as limited diff-scope evidence.
- Inline review comments are absent unless the workflow explicitly opts in.
- The generated JSON contains enough bounded guidance for a human or LLM agent
  to draft one focused test and then run `ripr agent verify`.
- The report remains advisory; a failing or empty report does not block CI by
  default.

## Test Mapping

- `crates/ripr/src/output/review_comments/tests.rs::unresolved_test_edits_do_not_claim_unchanged_or_hide_recommendations`
- `crates/ripr/src/output/review_comments/tests.rs::comments_markdown_keeps_backtick_text_inside_code_spans`

`review_test_changes::review_comments_discloses_removed_and_inline_test_edits`
uses twelve real Git fixtures to pin separate/inline assertion deletion and
replacement, shifted old coordinates, production-only controls, and unchanged
recommendation classification/placement. The renderer test
`unresolved_test_edits_do_not_claim_unchanged_or_hide_recommendations` pins the
conservative unavailable-attribution warning without hiding the card.
`review_comments_disclosure_bounds_head_blobs_beyond_dirty_worktree` uses real
Git history and a smaller dirty worktree to pin byte/file disclosure budgets,
the affirmative production-only control, and unchanged cards/causal receipts.
`review_comments_disclosure_keeps_test_named_production_source_in_its_role`
pins that a production file's test-shaped name does not establish a test role.
`review_comments_preserves_unchanged_tests_for_test_named_production` follows
separate and inline production-only edits through real Git diffs to final JSON;
`resolved_production_edits_do_not_become_test_edits_from_filename` pins producer
precedence for both Rust test-shaped suffixes. The Git regression also retains
whole-test deletion with a surviving related test and shifted-coordinate controls.
`review_comments_marks_whole_file_deletions_unresolved` separately pins complete
test-file and production-file deletions: uncertainty is explicit, the surviving
recommendation and complete causal receipt remain, and the fourteen surviving-file
controls above continue to require resolved attribution.
`crates/ripr/src/analysis/test_changes/tests.rs::added_module_crate_test_is_a_test_edit` pins an added
module-level `#[crate::test]` wrapper-alias function as a test edit; the sibling
controls refuse a missing alias, a `#[crate::tests]` lookalike, and a foreign
import, while ordinary `#[test]` still credits without companions.
`overlapping_companion_test_line_does_not_credit_production_edit` refuses
false credit from an unchanged crate-root test at the same line number.
`dirty_worktree_missing_path_still_credits_head_wrapper` and
`dirty_worktree_valid_path_does_not_credit_when_head_path_missing` pin
head-blob wrapper identity against a dirty worktree manifest.

`a_card_placed_on_another_changed_line_names_the_gap_line` (CI summary
annotations), `a_displaced_card_annotation_names_the_gap_line`
(`ripr annotations`), `inline_comment_body_names_the_gap_line_when_placed_elsewhere`
and `a_displaced_card_names_its_gap_line_in_the_visible_lead` pin the
displaced-gap note.

The original test plan covered the following cases.

- changed-line placement and summary-only fallback, including an unchanged
  seam in a changed file that stays summary-only and non-blocking while a
  changed seam in the same file still anchors and blocks;
- selection rules for production changes, nearby test changes, configured-off
  seams, and suppressed seams;
- ranking and cap behavior;
- dedupe key stability;
- Markdown and annotation-safe escaping;
- default diff-scope metadata and immediate-caller inclusion;
- generated workflow annotation emission;
- optional review-comment upsert behavior if a future publisher is implemented.

## Implementation Mapping

- `crates/ripr/src/cli/commands/review_comments.rs` runs the command.
- `crates/ripr/src/output/review_comments/mod.rs` owns the report.

The original plan separated these responsibilities.

- `crates/ripr/src/cli/commands/review_comments.rs` for the
  `review-comments` command;
- an app/use-case module that joins existing repo exposure, agent packet, diff,
  config, and suppression evidence;
- an output module that renders JSON and Markdown without GitHub side effects;
- generated workflow wiring that emits job-summary and check-annotation output;
- optional GitHub review-comment publishing only after the pure renderer and
  annotation projection are fixture-backed.

## Metrics

- `pr_test_guidance_comments`
- `pr_test_guidance_summary_only`
- `pr_test_guidance_suppressed`
- `pr_test_guidance_opt_in_review_comments`
