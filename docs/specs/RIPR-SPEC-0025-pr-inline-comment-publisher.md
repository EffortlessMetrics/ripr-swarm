# RIPR-SPEC-0025: PR Inline Comment Publisher

Status: proposed

## Problem

`ripr review-comments` already writes bounded PR guidance and generated CI
already emits job summaries plus changed-line check annotations. Inline PR
review comments remain deliberately absent from default workflows because they
create durable review-thread noise when placement, permissions, caps, or
deduplication are wrong.

Some teams will still want an explicit inline-comment mode after they trust the
summary, annotation, and report-packet surfaces. That mode needs a reviewable
contract before any workflow posts comments.

This spec defines a read-only publish plan and the later opt-in publisher
boundary. The plan is the artifact reviewers and workflow authors inspect
before a GitHub API write happens.

## Product Contract

The PR inline comment publisher is an opt-in projection over existing
`ripr review-comments` output. It consumes explicit artifacts and produces a
bounded publish plan before any comment is posted.

The publisher path must:

- consume `target/ripr/review/comments.json` as the guidance source;
- post only from `comments[]`;
- never post `summary_only[]` guidance as inline comments;
- use only the changed-line placement already present on a `comments[]` item;
- cap publishable comments to three by default;
- deduplicate and upsert by `dedupe_key`;
- preserve advisory language and static-evidence limits;
- make disabled, missing-permission, missing-token, fork, and missing-input
  states visible as no-op or blocked plan entries;
- keep generated workflows comment-free by default.

It must not rerun hidden analysis, inspect source to invent placement, change
analyzer behavior, change recommendation ranking, change gate policy, change
LSP/editor behavior, edit source, generate tests, call providers, run mutation
testing, change branch protection, introduce `pull_request_target` defaults, or
make CI blocking by default.

## Behavior

The canonical flow is:

```text
review-comments JSON
-> optional existing RIPR comment metadata
-> explicit comment mode and permission context
-> read-only publish plan
-> optional publisher consumes safe plan operations
```

The plan producer is pure. It must not call GitHub, write PR comments, mutate
source files, or change gate decisions. The later publisher may call GitHub
only when an explicit workflow mode enables inline comments and the permission
context is safe.

## Inputs

The publish-plan producer should accept explicit paths and context:

```text
ripr pr-comments plan \
  --root . \
  --pr-guidance target/ripr/review/comments.json \
  --existing-comments target/ripr/review/existing-comments.json \
  --mode plan \
  --event-name pull_request \
  --pull-request 123 \
  --head-repo EffortlessMetrics/ripr \
  --base-repo EffortlessMetrics/ripr \
  --out target/ripr/review/comment-publish-plan.json \
  --out-md target/ripr/review/comment-publish-plan.md
```

The exact CLI name may be adjusted during implementation, but the public
behavior must preserve the explicit-input, read-only plan boundary. Generated
CI must not post comments directly from `review-comments` without first
materializing the plan.

Input artifacts and context:

| Input | Required? | Purpose |
| --- | --- | --- |
| `target/ripr/review/comments.json` | yes for useful plans | Source `comments[]`, `summary_only[]`, `suppressed[]`, `dedupe_key`, limits, and advisory text. |
| Existing RIPR comments metadata | optional | Identifies prior RIPR comments by `dedupe_key` for upsert, replace, or delete decisions. |
| Comment mode | yes | `off`, `plan`, or `inline`; default is `off`. |
| Pull request number | required for posting | Identifies the PR thread for later publisher operations. |
| Event name | required for permission decisions | Distinguishes `pull_request`, `workflow_dispatch`, and other contexts. |
| Head and base repository | required for fork checks | Keeps untrusted fork PRs from silently posting comments. |
| Token or permission availability | required for posting | Missing write permission produces visible blocked operations. |

The producer should still render a useful no-op plan when the guidance input is
missing or the mode is `off`.

`--pull-request` and `--max-inline-comments` take a positive integer;
other values, including 0, are refused and echoed (#15259).
`--token-available` with `--no-token`, or `--write-permission` with
`--no-write-permission`, is refused as `conflicting_flags` instead of letting
the last flag win silently.

## Comment Modes

`mode` must be one of:

- `off`: default. No comments are posted. The plan may report that publishing
  is disabled, but generated CI is not required to produce a plan in this mode.
- `plan`: render and upload the read-only publish plan. Do not post comments.
- `inline`: render the publish plan and allow a separate publisher step to
  execute operations marked `safe_to_publish = true`.

Generated workflows must keep `off` as the default. A repository must opt in
explicitly, for example with:

```yaml
env:
  RIPR_COMMENT_MODE: plan # off | plan | inline
```

`inline` mode must not imply gate authority. Gate decisions remain governed by
`ripr gate evaluate` and `gate-decision.{json,md}` when configured.

## Permission Boundary

The default generated workflow must not use `pull_request_target`.

Inline publishing is safe only when all of these are true:

1. mode is `inline`;
2. the event context supplies a pull request number;
3. the workflow has pull-request write permission;
4. the PR is same-repository, or a future explicitly documented fork policy is
   enabled and proven safe;
5. the plan operation comes from a `comments[]` item with changed-line
   placement;
6. the operation is within the configured cap;
7. the operation has a `dedupe_key`.

If any required condition is absent, the plan must record a visible no-op or
blocked operation instead of silently succeeding or posting through another
surface.

## Publish Operation Vocabulary

Each publishable or stale-comment operation in `operations[]` must have one
`operation`:

- `create`: no existing RIPR comment matches the `dedupe_key`; create a new
  inline comment when publishing is enabled and safe.
- `update`: an existing RIPR comment with the same `dedupe_key` exists and the
  body or placement should be refreshed. Also used when no comment has the key
  but a RIPR comment that is not outdated sits on the same path, line and side,
  and no recommendation in this run names its key: the key carries the seam's
  line, so code that only moved (a line inserted above it) gets a new key while
  GitHub moves the old comment with the code. The update rewrites that
  comment's body and marker instead of posting a second comment beside it.
- `keep`: an existing RIPR comment with the same `dedupe_key` already matches
  the planned body and placement.
- `resolve`: an existing RIPR comment that is not outdated has no matching
  recommendation, and this run no longer reports its gap (#17596). The plan
  carries a one-line body, the earlier lead struck through and
  `No longer reported.`, with `source_collection` `existing_comments` and
  placement mode `resolved_existing`. In `inline` mode with safe
  same-repository permissions the publisher rewrites that comment in place,
  adds the head commit it checked, and closes the marker with
  `presentation=resolved-v1` so the `dedupe_key` stays readable. A later run
  reads that comment back with `resolved: true` and plans `keep` for it with
  the same placement mode and no request. If the gap is reported again under
  that key or on that line, the ordinary `update` restores its card. Nothing
  is deleted. The rewrite is a statement about what RIPR reports, so it fails
  closed: it is planned only when the guidance `status` is not `incomplete`,
  no `comments[]`, `summary_only[]` or `suppressed[]` item names the
  comment's `dedupe_key` or sits on its path, line and side, and the guidance
  `analysis_scope` passes the baseline delta's rule for reading absence as
  resolved for the comment's file (#9301), in its form for a reported gap: a
  diff-scoped disclosure with `cap_omitted_seams` present and 0,
  `omitted_by_policy` present, no `unevaluated_seams` or
  `budget_stopped_seams`, no unjudged seam that may sit in the comment's own
  function, and the file listed in
  `changed_production_files` and neither parser-declined nor absent.
  `omitted_by_policy` may be above 0: once the test is added, the seam on the
  changed line is judged, found not actionable and counted there, so that
  count is the fixed gap itself. Seams ripr could not judge are counted in
  `static_limited_omitted_seams`, which covers the whole diff scope. When it
  is present, the comment's line must be inside a function listed in
  `fully_judged_changed_functions`: a changed function whose span holds no
  unjudged seam and overlaps no function that holds one (#20321). An unjudged
  seam in a function the pull request did not change, or in another changed
  function, therefore does not hold the comment. An unjudged seam in the
  comment's own function does, and so does a guidance document without the
  list, or a comment outside every listed function. A listed key is also compared
  by its `file:line` tail, so a summary-only item with no placement still
  holds a comment whose seam got a new id on the same line. A gap class the
  repository configures off is likewise no longer reported, and its comment
  is rewritten; the line states what RIPR reports, not that a test was
  added. Guidance
  with no `analysis_scope` never yields `resolve`. A recommendation that is
  still listed but not posted inline (over the cap, summary-only, suppressed,
  no test to suggest, too large) leaves its comment a `delete`, and a
  rewritten comment whose key or line is listed again without being posted
  inline becomes a review-only `delete` instead of `keep`. The publisher
  recognises a rewritten comment only by the `presentation=resolved-v1`
  marker on its last line.
- `delete`: an existing RIPR comment is stale, no longer corresponds to a
  publishable `comments[]` item, and does not qualify for `resolve` (it is
  outdated, or RIPR still lists its gap, or the analysis was incomplete).
  Deletion is review-only: the plan records the stale state and the generated
  publisher never deletes.
Skipped and blocked candidates are recorded in the sibling `skipped[]` and
`blocked[]` arrays with bounded reasons rather than being posted or converted
into publishable operations.

Operation and reason values are plan semantics, not CI pass/fail outcomes.

## Skip And Block Reasons

`skip_reason` and `blocked_reason` must use bounded vocabulary.

Skip reasons:

- `mode_off`
- `summary_only`
- `suppressed`
- `inline_comment_cap_reached` (SPEC-0068 renamed the historical `cap_reached` token)
- `comment_body_too_large`
- `unchanged_tests`
- `not_publishable` (a `comments[]` item whose `gap_state` is anything other than `actionable`, including none)
- `already_current`

Blocked reasons:

- `missing_pr_guidance`
- `malformed_pr_guidance`
- `missing_pull_request`
- `missing_token`
- `missing_write_permission`
- `fork_untrusted`
- `unsafe_event`
- `missing_dedupe_key`
- `missing_changed_line_placement`
- `unsupported_mode`
- `unknown`

`summary_only` guidance should be counted and visible, but never converted into
a line comment.

## Required Evidence

The publish-plan contract is proven only when the implementation can show:

- a `comment-publish-plan.json` report with schema version `0.1`;
- a Markdown sibling suitable for GitHub job summaries and uploaded artifacts;
- explicit input recording for PR guidance, existing-comment metadata, comment
  mode, PR context, repository trust context, and permission state;
- `off`, `plan`, and `inline` mode handling with `off` as the generated-CI
  default;
- operation vocabulary coverage for `create`, `update`, `keep`, `delete`, and
  `resolve`, plus skipped and blocked reason coverage;
- summary-only guidance recorded as skipped, never inline-publishable;
- cap behavior that defaults to three publishable comments;
- dedupe/upsert behavior keyed by `dedupe_key`;
- visible blocked states for missing input, malformed input, missing PR
  context, missing token, missing write permission, untrusted fork context,
  unsafe event context, missing dedupe key, and missing changed-line placement;
- generated-CI fixture coverage proving comments remain disabled by default;
- output schema, traceability, capability, and campaign entries that point to
  the behavior.

## JSON Shape

The plan writes:

```text
target/ripr/review/comment-publish-plan.json
target/ripr/review/comment-publish-plan.md
```

The JSON report uses schema version `0.1`:

```json
{
  "schema_version": "0.1",
  "tool": "ripr",
  "kind": "pr_inline_comment_publish_plan",
  "status": "advisory",
  "root": ".",
  "generated_at": "2026-05-10T12:00:00Z",
  "mode": "plan",
  "inputs": {
    "pr_guidance": "target/ripr/review/comments.json",
    "existing_comments": "target/ripr/review/existing-comments.json",
    "pull_request": 123,
    "event_name": "pull_request",
    "head_repo": "EffortlessMetrics/ripr",
    "base_repo": "EffortlessMetrics/ripr"
  },
  "limits": {
    "max_inline_comments": 3,
    "advisory": true,
    "comments_default": "off"
  },
  "summary": {
    "guidance_comments": 4,
    "summary_only": 1,
    "suppressed": 1,
    "publishable": 3,
    "planned_create": 2,
    "planned_update": 1,
    "planned_keep": 0,
    "planned_delete": 0,
    "planned_resolve": 0,
    "skipped": 2,
    "blocked": 0,
    "safe_to_publish": false
  },
  "operations": [
    {
      "operation": "create",
      "safe_to_publish": false,
      "dry_run": true,
      "source_collection": "comments",
      "source_id": "ripr-review-67fc764ba37d77bd",
      "dedupe_key": "ripr:67fc764ba37d77bd:src/pricing.rs:88",
      "placement": {
        "path": "src/pricing.rs",
        "line": 88,
        "side": "RIGHT",
        "mode": "exact_seam_line"
      },
      "body": "RIPR advisory: static evidence says this seam misses `amount == discount_threshold`. Add one focused boundary assertion and verify with `ripr agent verify`.",
      "existing_comment_id": null,
      "skip_reason": null,
      "blocked_reason": null
    }
  ],
  "skipped": [
    {
      "source_collection": "summary_only",
      "source_id": "ripr-review-summary-1",
      "dedupe_key": "ripr:summary:67fc764ba37d77bd",
      "skip_reason": "summary_only",
      "message": "Summary-only guidance is visible in comments.md but is not eligible for inline publishing."
    }
  ],
  "blocked": [],
  "warnings": [],
  "limits_note": "Advisory inline-comment publish plan only; default workflows do not post comments, summary-only guidance is never published inline, and gate decisions remain separate."
}
```

Field contract:

- `schema_version` is `0.1` until the plan shape changes.
- `kind` is always `pr_inline_comment_publish_plan`.
- `status` is `advisory`; this report is not gate authority.
- `mode` is `off`, `plan`, or `inline`.
- `inputs.pr_guidance` records the explicit review-comments source.
- `inputs.existing_comments` records optional existing-comment metadata when
  supplied.
- `inputs.event_name`, `inputs.head_repo`, and `inputs.base_repo` preserve the
  permission context used for plan decisions.
- `limits.max_inline_comments` defaults to three.
- `limits.comments_default` is `off`.
- `summary.guidance_comments`, `summary.summary_only`, and
  `summary.suppressed` mirror the input collections when available.
- `summary.cap_omitted_seams` and `summary.unevaluated_seams` are present only
  when nonzero. They carry the guidance's findings left out at the item limit
  (`analysis_scope.cap_omitted_seams`) and the seams it never evaluated
  (`unevaluated_seams` plus `budget_stopped_seams`). A cap that dropped only
  unchanged code (`cap_omitted_seams_may_include_changed_lines: false`) is not
  carried, as in the summary comment. The review text must state
  the left-out findings apart from the recommendations that remain in the
  report, because no report lists them (#20325). It names the report files by
  their path in the `ripr-reports` artifact, not by the runner's `target/` path.
- `summary.publishable` counts `comments[]` items eligible under placement,
  cap, permission, and dedupe rules.
- `summary.safe_to_publish` is `true` only when mode is `inline`, every
  planned publishing operation satisfies the permission boundary, and the plan
  has a publishable comment or a safe `resolve`.
- `summary.planned_resolve` counts `resolve` operations.
- `operations[]` records candidate comment operations sourced from
  `comments[]`, and stale-comment operations sourced from existing-comment
  metadata.
- `operations[].source_collection` is `comments` for `create`, `update` and
  `keep`, and `existing_comments` for `delete`, `resolve` and the `keep` of an
  already rewritten comment.
- `operations[].dedupe_key` is required for `create`, `update`, `keep`,
  `delete`, and `resolve`.
- `operations[].placement` is copied from the source `comments[]` item, or
  from the existing comment for a stale-comment operation; the plan must not
  invent placement.
- `operations[].body` must preserve advisory static-evidence language and must
  not claim runtime mutation results.
- `skipped[]` records capped, summary-only, suppressed, disabled, and
  already-current items.
- `blocked[]` records hard safety blockers such as missing permissions,
  untrusted forks, missing PR context, unsafe events, missing dedupe keys, or
  malformed inputs.
- `warnings[]` records malformed optional inputs, stale existing comments,
  unsupported optional metadata, and other non-authoritative context.
- `limits_note` preserves the default-off, advisory, no-summary-only-inline,
  and separate-gate-authority boundaries.

## Comment Card

A reviewer without ripr installed has only the comment to act on. The card's
`Test to add` section, and the visible lead above the folded card, name what
the source `comments[]` item carries (#20324): the function (`owner`, without
the file the comment sits on), the test file
(`suggested_test.recommended_file`, or the repair route's `target_file` on a
gap-ledger card), the related test to follow with its location
(`suggested_test.related_test`) and the assertion shape
(`suggested_test.assertion_shape`, unless the Repair line already is that
text). Each is one bounded code span on its own line. A fact the item does not
carry adds no line; the publisher infers none.

## Markdown Shape

Comment-card `why_this_matters`, `repair`, and fallback `reason` are Markdown
prose. Parse the assembled comment body, including the labels that can share a
paragraph with field text. Preserve emphasis, links, paragraphs, and actual
code spans or blocks. Preserve the destination and title of recognized inline
and reference links, including angle-bracket destination delimiters; these are
link syntax, not visible prose. Continue neutralizing raw HTML and mentions in
visible link labels without removing their emphasis or code formatting.
Reference definitions and explicit reference identifiers use the same
code-sensitive neutralization as visible labels, so shortcut and collapsed
references containing code still resolve. Prose outside that code remains
neutralized in both the use and definition.
Definitions shared with reference images must retain their existing resolution,
including images nested in links.
Neutralize raw HTML and mentions outside code or link destination/title syntax.
Backtick runs in different
CommonMark blocks or GFM table cells do not form one code span; a soft newline
inside one paragraph may belong to a span. Preserve the bytes of code that
remains literal in the rendered context, including fenced and indented blocks.
Escape other backticks
so neutralizing an HTML block cannot create a new accidental span. Re-rendering
the result must be idempotent. Reparse after neutralization until no further
edits are needed: escaping an HTML block can turn immediately following
indented code into prose. A blank line before the indented code preserves its
literal block. Heading/list fields continue to use their single-line
projection; this does not turn all prose into literal text.

The Markdown sibling should be short enough for a GitHub job summary and clear
enough for review:

```md
# RIPR Inline Comment Publish Plan

Mode: plan
Status: advisory

Summary:
- publishable comments: 3
- skipped: 2
- blocked: 0
- default: inline comments are off

Planned operations:
- create src/pricing.rs:88 `ripr:67fc764ba37d77bd:src/pricing.rs:88`
  - missing discriminator: `amount == discount_threshold`
  - action: add one focused equality-boundary assertion

Skipped:
- summary_only: 1 recommendation remains in `comments.md`
- inline_comment_cap_reached: 1 recommendation was kept out of inline comments

Limits:
- Advisory publish plan only.
- Does not post comments unless explicit inline mode is configured.
- Never publishes summary-only guidance inline.
- Gate decision remains separate pass/fail authority.
```

When the plan cannot safely publish, the Markdown should put the reason first:

```md
# RIPR Inline Comment Publish Plan

Mode: inline
Status: advisory

Blocked:
- missing_write_permission: workflow token cannot write PR comments

Next:
- this run's token cannot write pull-request comments (Dependabot runs are
  always read-only). For other pull requests, give the job
  `pull-requests: write`, as the generated workflow does.
```

`Next:` names one step per blocked cause. A fork pull request
(`fork_untrusted`) is told there is nothing to configure, because no setting
in the base repository lets a fork's token write; it is not told to configure
permissions.

## Existing Comment Metadata

Existing-comment metadata is optional and implementation-defined until the
publisher exists, but the plan should support this stable minimal shape:

```json
{
  "schema_version": "0.1",
  "tool": "ripr",
  "kind": "pr_inline_comment_existing_comments",
  "comments": [
    {
      "comment_id": 987654321,
      "dedupe_key": "ripr:67fc764ba37d77bd:src/pricing.rs:88",
      "path": "src/pricing.rs",
      "line": 88,
      "side": "RIGHT",
      "body_hash": "sha256:...",
      "outdated": false
    }
  ]
}
```

An entry for a comment the publisher already rewrote as no longer reported
also carries `"resolved": true`.

The plan may use metadata to decide `create`, `update`, `keep`, `delete`, or
`resolve`.
It must not require live GitHub reads during read-only planning when metadata
is absent; absent metadata means the plan cannot prove update or keep
operations.

## Generated CI Projection

Generated CI may add a publish-plan step only when explicit configuration
requests it. The default generated workflow must stay:

```text
job summary + check annotations + uploaded artifacts
```

When `RIPR_COMMENT_MODE=plan`, generated CI may:

1. run the plan producer after `ripr review-comments`;
2. upload `comment-publish-plan.{json,md}` with the normal review/report
   artifact packet;
3. append the compact publish-plan summary to `$GITHUB_STEP_SUMMARY`;
4. post no comments.

When `RIPR_COMMENT_MODE=inline`, generated CI may execute safe plan operations
only after the plan is written and permission checks are visible in the plan.
Publishing must not change gate pass/fail authority. If publishing fails, the
workflow should keep the lower-level RIPR reports uploaded and should not hide
the publish-plan failure reason.

Generated CI must not add `pull_request_target` by default, publish comments
from forks without an explicit proven policy, post summary-only guidance, or
make comment publishing required for merge.

## Acceptance Examples

- `mode=off` records disabled state or skips planning; no comments are posted.
- `mode=plan` with three line-placeable `comments[]` items renders three
  planned operations and posts nothing.
- More than three `comments[]` items renders at most three publishable
  operations and records the rest as `inline_comment_cap_reached`.
- `summary_only[]` entries are listed as skipped with `summary_only`, not
  converted to line comments.
- A missing `dedupe_key` blocks the item instead of creating a duplicate-prone
  comment.
- Existing comment metadata with the same `dedupe_key` yields `update` or
  `keep` instead of another `create`.
- Stale existing RIPR comments are visible as stale or delete candidates.
- An existing RIPR comment still on its line whose gap is no longer reported
  yields `resolve`; a rerun over the rewritten comment yields `keep` and no
  request; a gap that is still listed, or an incomplete analysis, yields
  `delete` instead.
- Same-repository `inline` mode with write permission marks safe operations
  publishable.
- Fork PR context without an explicitly proven safe policy records
  `fork_untrusted` and posts nothing.
- Missing token or missing PR write permission records a visible blocker and
  leaves check annotations, job summaries, and artifacts as the PR surface.

## Test Mapping

`ripr pr-comments plan` resolves the workspace root the way `ripr check` does when `--root` is
omitted, and writes the default and relative `--out` / `--out-md` paths under
that root, never the invocation directory (#18181). Supplied input paths are
read as typed.

- `crates/ripr/tests/cli_smoke/root_anchored_outputs.rs::pr_comments_plan_and_assistant_loop_proof_anchor_outputs_to_the_resolved_root` (#18181)
- `crates/ripr/src/output/pr_inline_comment_publish_plan/tests.rs::inline_comment_publish_plan_matches_fixture_corpus`
- `crates/ripr/src/output/pr_inline_comment_publish_plan/tests.rs::inline_comment_publish_plan_blocks_missing_dedupe_and_placement`
- `xtask/src/tests.rs::pr_inline_comment_publisher_fixture_corpus_guard_reports_contract_drift`

The test plan also covers the following publisher cases.

- publishable changed-line comments;
- summary-only exclusion;
- cap overflow;
- missing `dedupe_key`;
- dedupe update and keep behavior;
- stale existing comments;
- disabled mode;
- plan mode;
- inline mode without token;
- inline mode without write permission;
- untrusted fork PR context;
- missing `comments.json`;
- malformed `comments.json`;
- Markdown summary for safe, skipped, blocked, and missing-input cases;
- generated workflow default-off behavior;
- generated workflow plan-mode artifact and summary behavior.

## Implementation Mapping

- `crates/ripr/src/output/pr_inline_comment_publish_plan.rs` builds the
  plan without posting a comment.

Campaign 26 separated the plan from publication.

- `fixtures/pr-inline-comment-publisher-corpus` pins the publishable,
  summary-only, capped, dedupe/upsert, stale-existing, fork or no-token, and
  missing-input cases before producer changes.
- `report/pr-inline-comment-publish-plan` adds the read-only plan producer and
  JSON/Markdown renderers without posting to GitHub.
- `ci/pr-inline-comment-publisher` keeps generated CI default-off, adds
  plan-mode artifacts and summary projection, and posts only in explicit inline
  mode with safe permissions.
- `docs/pr-inline-comment-publisher-workflow` explains opt-in use, publish-plan
  interpretation, forks, permissions, caps, dedupe, and advisory boundaries.
- `dogfood/pr-inline-comment-publisher-receipts` records repo-local publish-plan
  receipts without posting real PR comments.
- `campaign/pr-inline-comment-publisher-closeout` records final audit,
  validation, and default-off proof.

No follow-up may change analyzer behavior, recommendation ranking, gate
semantics, LSP/editor behavior, provider behavior, source files, generated
tests, mutation execution, branch protection, `pull_request_target` defaults,
or default CI blocking as part of this campaign.

## Metrics

The plan should make these counts available to later metrics surfaces:

- `pr_inline_comment_publish_plans`;
- `pr_inline_comment_publish_plan_off`;
- `pr_inline_comment_publish_plan_plan_mode`;
- `pr_inline_comment_publish_plan_inline_mode`;
- `pr_inline_comment_publishable`;
- `pr_inline_comment_planned_create`;
- `pr_inline_comment_planned_update`;
- `pr_inline_comment_planned_keep`;
- `pr_inline_comment_planned_delete`;
- `pr_inline_comment_skipped`;
- `pr_inline_comment_blocked`;
- `pr_inline_comment_summary_only_skipped`;
- `pr_inline_comment_cap_reached`;
- `pr_inline_comment_dedupe_matches`;
- `pr_inline_comment_permission_blocked`;
- `pr_inline_comment_fork_blocked`.

## Non-Goals

- No analyzer behavior changes.
- No recommendation ranking changes.
- No gate policy semantic changes.
- No LSP or editor behavior changes.
- No generated workflow changes in this spec PR.
- No default inline comments.
- No default CI blocking.
- No `pull_request_target` default.
- No source edits.
- No generated tests.
- No provider or API calls from the plan producer.
- No mutation execution.
- No implicit source inspection or hidden analysis reruns.
- No free-form LLM review comments.
- No broad GitHub review bot behavior.

## Validation

The spec PR should run:

```bash
cargo xtask check-spec-format
cargo xtask check-doc-index
cargo xtask markdown-links
cargo xtask check-static-language
cargo xtask check-traceability
cargo xtask check-capabilities
cargo xtask check-pr
git diff --check
```
