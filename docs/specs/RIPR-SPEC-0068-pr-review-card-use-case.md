# RIPR-SPEC-0068: PR Review-Card Use Case

Status: accepted

Owner: product / swarm

Created: 2026-06-06

Linked proposal:

- None yet

Linked ADRs:

- None yet

Linked plan:

- plans/use-case-specs/implementation-plan.md (planned)

Linked issues:

- [#4307](https://github.com/EffortlessMetrics/ripr-swarm/issues/4307):
  persisted working-set card verification and receipt inputs.

Linked PRs:

- None yet

Support-tier impact:

- None. This spec writes the user-facing contract for the existing PR
  review-card surface (`target/ripr/review/comments.json` and the
  inline-comment publish plan). It promotes no language, surface, or
  evidence class to a stronger support tier. Preview-language cards
  (TypeScript/Bun, Perl) stay advisory under their own specs and the
  canonical boundary in [support tiers](../status/SUPPORT_TIERS.md).

Policy impact:

- Register this spec in `policy/doc-artifacts.toml`.
- Nothing new beyond the spec itself: no new crate, binary,
  dependency, parser, runtime executor, artifact type, or workflow.

## Problem

The PR review surface already exists as mechanism: review guidance
JSON/Markdown (`crates/ripr/src/output/review_comments/`) and an
advisory inline-comment publish plan
(`crates/ripr/src/output/pr_inline_comment_publish_plan.rs`). What is
missing is the product contract that says what a single review card
must answer for the reviewer, what it must never imply, and which
states must refuse to render as success.

The user question this surface owns:

```text
Where is the issue, what does it mean,
and what should I do next?
```

Today a card carries placement, seam identity, missing-discriminator
guidance, and verify guidance — but no written rule forces every card
to be navigational (a place the reviewer can click to) rather than
merely descriptive, and no written rule keeps the sparse 3-inline cap
from being treated as a defect instead of the feature it is.

## Behavior

### Surface and artifacts

The review-card surface is produced by `ripr` and consumed by humans
in PR review (directly, or via the advisory publish plan):

- `target/ripr/review/comments.json` — review guidance, schema
  version `0.1` (`REVIEW_COMMENTS_SCHEMA_VERSION`).
- `target/ripr/review/comments.md` — human projection of the same
  guidance.
- `target/ripr/review/comment-publish-plan.json` — advisory inline
  publish plan with operations `create` / `update` / `keep` /
  `delete`, plus `skipped`, `blocked`, and `safe_to_publish`.
- `target/ripr/review/comment-publish-plan.md` — human projection of
  the plan.

Comment mode is a closed vocabulary: `off`, `plan`, `inline`
(`CommentMode` in `pr_inline_comment_publish_plan.rs`). The default
workflow does not post comments; `plan` is dry-run; `inline` posting
remains advisory and permission-gated (`safe_to_publish` plus the
permission context), never a gate decision.

```text
The user should be able to answer:
- Where is the issue?       -> placement path + line on a changed
                               production line, or an explicit
                               summary entry carrying the repair
                               route attached to a named limitation.
- What does it mean?        -> changed owner, changed behavior, and
                               the missing discriminator in plain
                               conservative static language.
- What should I do next?    -> one bounded repair (suggested
                               assertion shape near a named related
                               test) or one named limitation with
                               its repair route, plus the verify and
                               receipt commands when the card is
                               actionable.
```

### Required card fields

Every rendered review card must include:

- `file:line` — the placement (`placement.path`, `placement.line`,
  `placement.mode`) or, when no safe changed-line placement exists,
  an explicit `source_location` with a summary reason. A card with
  neither is invalid.
- `canonical_gap_id` on every card — projected unchanged from the canonical
  domain identity for working-set seams or from `GapRecord.canonical_gap_id`
  for the gap-ledger path. It is `null` when the producing domain has no
  eligible identity; the renderer never synthesizes one from file, line,
  expression, or test navigation. `seam_id` remains the source-locator
  identity whenever a seam identity exists.
- `gap_state` on every card using the canonical actionability vocabulary
  (RIPR-SPEC-0061); cards never invent an alternate state.
- a card repair summary — a projection of the canonical repair
  packet (RIPR-SPEC-0061), never a packet contract of its own:
  changed owner, changed behavior or missing discriminator,
  `suggested_test.assertion_shape`, and the recommended test
  (`suggested_test.recommended_file`,
  `suggested_test.recommended_name`, `suggested_test.near_test`) —
  or a named limitation with a `repair_route` when the repair
  contract cannot be satisfied. The card carries a structured related-test
  object `{name, file, line}` or null, a `suggested_test.proposed_target`
  object or null for a producer-owned new-test proposal, and card-level
  `oracle_kind` / `oracle_strength`; these project existing evidence rather
  than inventing an observer or a test location.
- `verify_command` when the card is actionable; working-set cards write its
  output to the workflow verify artifact consumed by the receipt command.
- a receipt command when the card is actionable.
- `boundary_read_from: "diff"` on an actionable card whose moved comparison
  threshold was read against the reviewed diff (#20561). The brief, verify,
  receipt and repair commands read the head source alone and would name
  another value, so this card replaces brief and verify with `ripr check
  --root <root> --base <base>` and carries no receipt, analysis-outcome or
  repair command.
- `llm_guidance.analysis_outcome_command` on current actionable working-set
  cards: the static-completeness producer writes the analysis outcome beside
  the verify artifact before receipt, using the producing review's selected
  base rather than default branch discovery. Before/after snapshots are
  prerequisites.
  Gate, first-action, first-PR and PR-evidence-ledger projections carry this
  optional command unchanged and omit it for older cards that lack it. It is
  not a new repair-eligibility or gate-completeness rule. Non-actionable cards
  gain no outcome command; GapRecord/editor persistence remains separately
  deferred. No command here establishes project-test execution.
- explicit non-claims (`language_status`, `authority_boundary`) when
  the card is advisory or preview.

Hard rule, verbatim:

```text
No seam ID without file:line or explicit source_location_unresolved.
```

Cards are navigational, not just descriptive. A reviewer must be able
to jump from every card to a concrete location or be told, in a named
state, why no location resolves.

### Sparse by default

The inline cap (`DEFAULT_REVIEW_MAX_INLINE_COMMENTS = 3`) and summary
cap (`DEFAULT_REVIEW_MAX_SUMMARY_ITEMS = 10`) are product features,
not implementation limits. Three high-confidence navigational cards
beat thirty descriptive ones. Selection beyond the caps lands in
summary-only or suppressed collections with a closed-vocabulary
reason. This vocabulary is scoped to the working-set selection path
in `review_comments.rs`; each token is marked existing or planned.
The implementation slice delivers the planned tokens by replacing
today's free-text `summary_reason` strings with machine tokens, so
the rename is traceable string-for-string:

| Reason token | Status | Meaning |
| --- | --- | --- |
| `inline_comment_cap_reached` | implemented for review guidance and the publish-plan cap skip path; tokenizes the former free-text `summary_reason` "inline comment cap reached" and replaces the historical publish-plan skip reason `cap_reached`. The RIPR-SPEC-0025 metric name `pr_inline_comment_cap_reached` names the same condition. | placement existed; the inline cap was already filled. |
| `no_safe_changed_line_placement` | implemented for review guidance; tokenizes the former free-text `summary_reason` "no safe changed-line placement was available for this seam" | no changed production line was a safe anchor; card moves to summary with `source_location`. |
| `navigation_only_cross_language_target` | implemented for review guidance; tokenizes the former free-text `summary_reason` "navigation-only cross-language target limitation; no PR repair comment emitted" | cross-language test target unresolved; navigation context only, no repair comment. |
| `nearby_test_changed` | existing | the recommended test file changed in this PR, and the seam is not headline-eligible. Unresolved headline-eligible recommendations remain visible with their original evidence and limitations: changing a nearby test does not establish discrimination. |
| `summary_cap` | existing | the summary item cap was reached. |
| `static_limitation` | implemented for review guidance (#13892); replaces the warning-only disclosure for these seams | a seam on a changed line or in a changed owner was withheld from repair guidance because its class (`*_unknown`, `opaque`) or, for a gap class, its evidence names a static limitation (#20315) (for example a computed boundary operand on an owner no test calls). The item names the limitation; it grants no repair route and does not mean the gap is resolved. For an unresolved boundary input the producer names the typed `activation_boundary_input_unresolved` kind, and the `ripr check` finding for an owner nothing in the workspace names carries the same `static_limit_kind`, so `check`, the agent header and guidance agree that it is a withheld limit, not a gap (#14951). With `--check-output`, a Rust finding that is not `exposed`, not suppressed and not severity `off`, on a line no other row speaks for, is listed under the same token with its finding `id`, `class` and `on_changed_line: true`; a row about unchanged code (`no_safe_changed_line_placement`, `on_changed_line: false`) does not speak for a changed line (#20315). |
| `suppressed_by_policy` | implemented (#13895) | an explicit `--suppression-policy` file, or a suppression recorded in `--check-output`, matched the seam. The seam leaves `comments` and `summary_only`; `suppressed[].message` names the policy entry. Opt-in only: the default `.ripr/suppressions.toml` is never applied implicitly. |
| `missing_verification_command` | existing (emitted on the gap-ledger path today; the working-set path adopts it in the same slice) | actionable guidance requires a verify command; without one the card is suppressed, not weakened. |

No selection or suppression reason outside this vocabulary may ship
on the working-set selection path without amending this spec. The
gap-ledger projection path (`gap_record_comment_json` in
`review_comments.rs`) carries its own closed suppression-reason set
— `not_pr_comment_eligible`, `not_pr_local_repairable`,
`policy_state_not_commentable`, `missing_anchor`,
`missing_dedupe_fingerprint`, `duplicate_dedupe_fingerprint`,
`missing_repair_route`, `missing_verification_command`, and
`unavailable_typescript_package_root` — and the same closure rule
applies to that set. The last reason means the ledger's nested TypeScript
package directory cannot be resolved safely under the selected root.
Withhold Verify and retain the gap identity. Tell the user to restore the
package directory under the selected root and regenerate the gap ledger.
First-action reports stale evidence and the gate keeps the gap suppressed.

### Scope honesty

The working-set (diff-scoped) guidance artifact carries an
`analysis_scope` with `run_status` (`limited_diff_scope` in
production today; `scoped` exists only in a test helper), `basis`
(for diff-scoped runs:
`changed_production_files_plus_immediate_callers`),
`downstream_consumable`, a named `limitation`, and a `repair_route`.
The gap-ledger guidance artifact
(`render_gap_record_review_comments_json`) carries an
`analysis_scope` with `run_status = "artifact_scope"`, `basis =
"supplied_gap_decision_ledger"`, the supplied ledger anchor files, a named
`review_comments_gap_ledger_artifact_scope_only` limitation, and the
`reports/gap-decision-ledger` repair route. Diff-scoped guidance must never
present itself as a full-repo verdict, and gap-ledger guidance must never imply
that RIPR reran diff or full-repo analysis while rendering supplied records.

### Required and forbidden wording

Required wording examples:

- "This changed boundary has no related test that would notice an
  off-by-one; add a boundary assertion near
  `tests/pricing.rs::discount_above_threshold`."
- "No safe changed-line placement was available; see the summary
  entry for `seam:...` at `src/pricing.rs:88`."
- "Diff-scoped run: changed production files plus immediate callers
  only. Not a full-repo verdict."

Forbidden wording examples:

- "This PR is fully covered." (an empty card set is a scope
  statement, never an all-clear)
- "This mutant would be caught." (runtime mutation vocabulary does
  not belong on a static card)
- Any state outside the conservative static vocabulary enforced by
  `cargo xtask check-static-language`.

## Non-Goals

- No autonomous comment posting by default; `off` stays the default
  and `inline` stays advisory and permission-gated.
- No gate decisions from this surface; gating is a separate contract
  (RIPR-SPEC-0067 lane).
- No new analyzer behavior, mutation execution, generated tests, or
  provider integration.
- No raised caps as a quality fix; card quality work must improve
  selection, not volume.
- No claim of full test adequacy in the runtime sense; cards speak
  only conservative static exposure language.
- No public repair packet from preview-language evidence unless the
  complete actionability/edit/verify/receipt contract is satisfied
  under that language's own spec.

## Required Evidence

- This spec registered in `docs/specs/README.md` and
  `policy/doc-artifacts.toml`.
- Existing unit tests in `review_comments.rs` and
  `pr_inline_comment_publish_plan.rs` mapped to the card-field
  contract as implementation slices land.
- Fixture-backed examples for: an actionable inline card, a
  summary-only card with each closed-vocabulary reason, a suppressed
  card, and a `limited_diff_scope` run.

Fail-closed verifier reject list — the surface must refuse to render
these states as success:

- a card with a `seam_id` but neither `file:line` placement nor an
  explicit `source_location_unresolved` marker;
- an actionable card missing a verify command or receipt command;
- a card presenting a preview-language gap without
  `language_status` and `authority_boundary` non-claims;
- a publish plan with `safe_to_publish = false` (missing token,
  missing write permission, fork head, or non-PR event) rendered as
  publishable;
- a `limited_diff_scope` run rendered without its `run_status`,
  `limitation`, and `repair_route`;
- summary-only guidance published as an inline comment;
- an empty card set rendered as "all clear" instead of a scope
  statement;
- a selection or suppression reason outside the closed vocabularies
  (the working-set selection set or the gap-ledger suppression set).

## Acceptance Examples

- A reviewer opens a PR with three inline cards. Each card names the
  changed owner, the missing discriminator, a suggested assertion
  shape, a related test with file and line, and a copyable verify
  command. Clicking the placement lands on the changed line.
- A card whose `gap_state` is not `actionable` (a named static limitation,
  `already_observed`, `internal_only`, or a card with no `gap_state`) is
  never planned as an inline comment: the publish plan skips it with
  `not_publishable`, and it stays in `comments.md` and the summary comment.
  Slots are filled by gaps first: when the inline or summary cap would drop a
  card, limitation cards are dropped before actionable ones. The annotation
  of a card with a present non-actionable `gap_state` is a `::notice` rather
  than a `::warning`; a card with no `gap_state` is also skipped but keeps the
  `::warning`, because a missing state is not an established limitation. A stale inline comment an older
  run posted for such a card is planned for deletion.
- A fourth qualifying seam appears in the summary, or is skipped by
  the inline-comment publish plan, with reason
  `inline_comment_cap_reached`, keeping the inline surface sparse.
- A cross-language card whose test target does not resolve renders
  as navigation-only with `gap_state = "static_limitation"`,
  `repairability = "no_action"`, and the `repair_route` attached to
  the named limitation — never as a repair instruction.
- A run on a fork PR produces a publish plan with
  `safe_to_publish = false` and a blocked reason; nothing posts.
- A diff-scoped run on a large repo states its basis
  (`changed_production_files_plus_immediate_callers`) and never
  claims full-repo authority.

## Test Mapping

- `crates/ripr/src/output/review_comments/tests.rs::spec0068_reject_seam_id_without_source_location`
  — seam_id always co-occurs with a resolved or unresolved source_location.
- `crates/ripr/src/output/review_comments/tests.rs::spec0068_reject_seam_id_without_source_location_summary_only`
  — same rule on summary-only cards.
- `crates/ripr/src/output/review_comments/tests.rs::spec0068_actionable_card_carries_verify_and_receipt_commands`
  — actionable cards carry non-empty verify_command and receipt_command.
- `crates/ripr/tests/moved_card_commands_20561.rs::a_moved_threshold_card_offers_only_the_check_that_reads_its_diff`
  — a card read against its diff offers only the check that reads that diff,
  and running it names the card's value.
- `crates/ripr/src/output/review_comments/tests.rs::spec0068_every_card_carries_gap_state`
  — every rendered card (inline, summary-only, cross-language) carries gap_state.
- `crates/ripr/src/output/review_comments/tests.rs::spec0068_summary_reason_is_closed_vocabulary`
  — every summary_reason value is a member of the closed vocabulary constants.
- `crates/ripr/src/output/review_comments/tests.rs::review_comments_gap_ledger_renders_only_eligible_repair_cards`
  — gap-ledger review guidance carries `analysis_scope.run_status =
  "artifact_scope"` and the named ledger-artifact limitation.
- `crates/ripr/src/cli/commands/review_comments_tests.rs::review_comments_gap_ledger_writes_repair_cards_without_loading_diff`
  — `ripr review-comments --gap-ledger` writes the same ledger-artifact scope
  without loading the diff.
- `crates/ripr/src/output/pr_inline_comment_publish_plan/tests.rs::inline_comment_publish_plan_uses_spec0068_inline_cap_token`
  — the publish-plan cap skip reason uses `inline_comment_cap_reached`, not
  the historical `cap_reached` token.

**Canonical working-set identity (shipped):** the gap-ledger path preserves
`record.canonical_gap_id`. The working-set renderer projects the ID returned by
`analysis::canonical_gap_identity`; it does not derive a replacement from a path,
line, expression, or test name. The field is required by the review-comments schema
and is `null` only when the domain marks a seam ineligible for canonical identity.

## Implementation Mapping

- docs/specs/RIPR-SPEC-0068-pr-review-card-use-case.md — this document.
- `crates/ripr/src/output/review_comments/mod.rs` assembles each report.
  `render.rs` projects review-card JSON, `guidance.rs` writes repair and
  limitation guidance, and `markdown.rs` renders the report as Markdown.
  The reject-list tests live in `review_comments/tests.rs`.
- `crates/ripr/src/output/evidence_record.rs` — exports
  `gap_state_for`, `actionability_for`, `canonical_receipt_command_for`,
  `static_limitations_for`, `is_static_limited` as `pub(crate)`;
  The review-card JSON projection calls these functions directly.
- `crates/ripr/src/output/pr_inline_comment_publish_plan.rs` — publish plan.
- `schemas/ripr/review-comments.schema.json` — schema updated to allow
  `gap_state`, `receipt_command`, `non_claims`, `why_not_actionable`,
  `canonical_gap_id` on recommendation cards, the structured
  `suggested_test.related_test` object, and the
  `gap_ledger_artifact` / `artifact_scope` analysis-scope tokens.
- `docs/OUTPUT_SCHEMA.md` — card fields documented.
- `.ripr/traceability.toml` — SPEC-0068 mapped to the five reject-list tests.

### Shipped (this slice)

- Hard navigational rule: `source_location` (resolved or unresolved) on every
  working-set card routed through `source_location_json` / `unresolved_source_location_json`.
- Closed selection-reason vocabulary: `inline_comment_cap_reached`,
  `no_safe_changed_line_placement`, `navigation_only_cross_language_target` replace
  the three former free-text strings. Existing tokens `nearby_test_changed`,
  `summary_cap`, and `missing_verification_command` retained unchanged.
- `gap_state` on every working-set card via `gap_state_for(entry, actionability)`.
- `receipt_command` on every `gap_state == "actionable"` working-set card via
  `canonical_receipt_command_for(entry, gap_state)`.
- `why_not_actionable` (first static-limitation reason) on every
  `gap_state == "static_limitation"` card.
- `non_claims` (`language_status`, `authority_boundary`) on every limitation card.
- A withheld Rust static limitation records `on_changed_line` from the resolved
  diff. CI and first-pr can surface it for manual inspection without inventing
  a repair. Summary-only items with no safe placement are repository context.
  Older records without placement evidence cannot establish a changed line.
- `analysis_scope` on gap-ledger review guidance via
  `ReviewCommentsAnalysisScope::gap_ledger_artifact`.
- Five reject-list unit tests (SPEC-0068 prefix).
- Golden fixtures re-blessed for all pr-guidance cases.

### Shipped (related-test object follow-up)

- Structured related-test object `{name, file, line}` on `suggested_test`
  for both card paths: the working-set card projects the nearest strong
  related test (`nearest_strong_test_to_imitate`) via `display_path`; the
  gap-ledger card projects `GapRepairRoute.{related_test, target_file,
  target_line}` through `gap_record_related_test`. The field is always present:
  the working-set card emits a fully navigable object or `null`, while the
  gap-ledger card may emit a name-only object with `file` / `line` set to
  `null` when its source route does not carry a resolved location. The flat
  `recommended_file` / `recommended_name` / `near_test` strings are retained
  alongside it.
- `related_test` registered in `schemas/ripr/review-comments.schema.json`
  (object-or-null with required `name`; `file` / `line` nullable for the
  gap-ledger path) and documented in `docs/OUTPUT_SCHEMA.md`.
- Output-contract test `spec0068_card_carries_structured_related_test` pins
  the navigational object shape against rendered cards.

### Shipped (proposed-target follow-up)

- `suggested_test.proposed_target` on both card paths: `{proposal_kind, file,
  owner, provenance}` projected from producer-owned `new_test_target`, or
  `null` when the producer has no governed proposal. `proposal_kind` is
  `inline_unit` or `integration`; `provenance` is `producer_owned`. This is
  not an existing test. The working-set path reads
  `ClassifiedSeam.evidence.new_test_target.proposal`; the gap-ledger path
  reads `GapRepairRoute.proposed_target` and stays `null` unless that field
  is populated. `recommended_file` is not a proposal.
- `proposed_target` registered in `schemas/ripr/review-comments.schema.json`
  and documented in `docs/OUTPUT_SCHEMA.md`. Gate `repair_target` prefers an
  existing related test over this object (RIPR-SPEC-0067).
- Output-contract tests `working_set_card_emits_proposed_inline_unit_target`,
  `working_set_card_emits_proposed_integration_target`,
  `working_set_card_keeps_related_test_when_a_proposal_is_also_present`, and
  `gap_record_proposed_target_projects_object_or_null` pin the fail-closed
  projection.

### Shipped (card-level oracle follow-up)

- Card-level `oracle_kind` / `oracle_strength` on every working-set card,
  projecting the representative related test's oracle (the nearest strong
  related test, else the top-ranked eligible test) from the closed domain
  vocabulary. A row supplies an oracle or existing test to imitate only when its
  relation establishes reach for this owner and the seam has established reach
  and observed or weak observation evidence. Assertion-target affinity requires
  an indexed non-function owner. When no related test observes the seam they degrade honestly to
  `oracle_kind = "unknown"` / `oracle_strength = "none"`, never a fabricated
  observer. The review card projects the same oracle facts agent briefs and
  seam packets carry; it computes no oracle of its own. The gap-ledger artifact
  path carries no related-test oracle source and does not emit these fields.
- Both fields registered as closed enums on the `recommendation` card in
  `schemas/ripr/review-comments.schema.json` and documented in
  `docs/OUTPUT_SCHEMA.md`.
- Output-contract tests `spec0068_card_carries_oracle_kind_and_strength` and
  `working_set_card_reports_no_oracle_without_related_tests` pin the closed
  vocabulary and the honest no-oracle degradation.

A same-file test can call a changed predicate or return-value owner while
its unconditional assertion compares only an unrelated pure function on
literal inputs. The compact evidence producer retains the direct call and
withholds that assertion's observation and oracle credit. For the same closed
comparison inside a guard, the compact producer also checks canonical assertion
admission for the predicate or return value. An owner-dependent operand or a
function outside the closed primitive grammar retains its existing evidence
(#15807, RIPR-SPEC-0094).

### Canonical working-set identity (shipped)

- Working-set cards carry the exact `canonical_gap_id` supplied by
  `analysis::canonical_gap_identity`; source-line movement may change `seam_id`
  while the canonical gap ID remains stable according to the domain contract.
- The gap-ledger projection remains unchanged and preserves
  `GapRecord.canonical_gap_id`.
- `spec0068_working_set_card_projects_domain_canonical_gap_id` pins the bridge
  between domain identity and the rendered card. It also keeps canonical gap
  identity independent of the nullable, navigation-only `related_test` object.

## Metrics

- Card navigability rate: share of rendered cards with a resolvable
  `file:line` or an explicit unresolved marker (target: 100%, by
  construction once the hard rule is enforced).
- Actionable-card completeness: share of actionable cards carrying
  verify and receipt commands.
- Selection-reason coverage: every summary-only and suppressed item
  carries a closed-vocabulary reason.
- False-actionable rate on review cards, tracked alongside receipt
  closure.
- Promotion rule: move this spec to `accepted` when the hard
  navigational rule, the closed selection vocabulary, and the
  reject-list checks are enforced by tests or output-contract
  gates, and the linked plan slice is complete.

## Failure Modes

- A seam without a safe placement leaks into the inline set — reject
  list plus placement tests make this a named defect.
- The caps get raised to "show more findings" — this spec records
  sparse-by-default as the product position; changing it requires a
  spec change, not a constant edit.
- Preview-language cards drift into repair instructions — non-claim
  fields plus the static-language gate keep them advisory.
- Publish plan posts without permission — `safe_to_publish` and the
  blocked collection fail closed; posting paths must check both.
