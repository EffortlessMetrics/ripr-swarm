# RIPR-SPEC-0010: Agent Working-Set Brief

Status: proposed

## Problem

`ripr` can already produce repo exposure reports, agent seam packets, targeted
test receipts, SARIF, badges, and editor actions. Those surfaces are useful
when a human has already selected a seam, but an actively coding agent usually
starts from a smaller question:

```text
I am editing these files or lines. Which seams matter right now, what test
should I imitate, what discriminator is missing, and what command proves
whether my patch improved the static evidence?
```

The existing agent seam packet is the full work order for one seam. The
working-set brief is the router that chooses the top few relevant seam packets
for the current edit. Without this contract, future CLI, LSP, or MCP surfaces
would risk dumping the full repo inventory into agent context or inventing
inconsistent ranking rules.

## Behavior

`ripr agent brief` should emit a small JSON brief that ranks the seams most
relevant to a supplied working set.

Command forms:

```bash
ripr agent brief --root . --diff change.diff --json
ripr agent brief --root . --base main --json
ripr agent brief --root . --files src/pricing.rs --json
ripr agent brief --root . --seam-id f3c9e4d21a0b7c88 --json
```

Related packet expansion:

```bash
ripr agent packet --root . --seam-id f3c9e4d21a0b7c88 --json
```

The packet command expands a brief `packet_ref` into the existing
`agent-seam-packets-json` envelope filtered to one visible seam. It is not a
second packet schema. Every seam the brief selects is packet-expandable; an
explicitly named static-limitation seam (opaque or an `*_unknown` class)
renders an `inspect_static_limitation` packet rather than a repair packet
(#6775). Both surfaces apply the same configured-off policy.

The expanded packet may also carry the shared repair-loop handoff: a
`next.before_snapshot_command` for the initial snapshot, an after-snapshot
command, a verify command that writes
the verify artifact, and a seam-scoped receipt command when the envelope
selects exactly one actionable seam. A packet's `suggested_test_command` is a
proposed Cargo name filter, not evidence that the named test already exists or
has run; consumers must preserve that distinction.

The working-set brief's nested `verification.*` and `next.*` fields are brief
projection names. When `packet_ref` expands to the `agent-seam-packets-json`
contract, the shared handoff is projected into the top-level `next` object as
`before_snapshot_command`, `after_snapshot_command`, `verify_after_edit`, and
`receipt_after_verify`; the packet contract is authoritative for those emitted
field names.

Related verification receipt:

```bash
ripr agent receipt --root . --verify-json target/ripr/workflow/agent-verify.json --seam-id f3c9e4d21a0b7c88 --json
```

The receipt command consumes the JSON emitted by `ripr agent verify` and
narrows it to the seam the agent worked on. It may record optional handoff
metadata such as a focused test name and commands the agent already ran, but it
must not run those commands or generate tests.

The command should:

- default to at most three seams;
- reject or clamp requests above the hard cap of ten seams;
- avoid dumping the full repo seam inventory by default;
- respect configured severity, suppressions, and explicit `off` policy;
- select repair targets from gap classes only (`weakly_gripped`,
  `ungripped`, `reachable_unrevealed`); omit static-limitation classes
  (opaque and the `*_unknown` classes) with a named warning, matching
  pilot's ranking population (#6775);
- include `why_now` evidence explaining why each seam was selected;
- include the nearest test to imitate when the static evidence can name one;
- include missing discriminator, candidate value, and assertion-shape summaries
  when those fields exist in the underlying seam packet;
- include verification commands that help the agent capture before/after
  static evidence;
- remain advisory and static;
- refuse `--diff` and `--base` input when the shared diff parser reports
  combined hunks, unresolved conflict regions, malformed hunks, or truncated
  textual file sections, including
  mixed ordinary/refused input; exit `2` through the JSON refusal envelope
  with identity `diff_input_unsupported` before selecting any seams;
- use that same brief refusal identity for shared-parser admission errors,
  including changed-file-count and path-depth bounds, without changing the
  parser's limits or the existing `check` budget-refusal contract;
- apply path-depth admission to actual path headers after hunk-boundary
  decisions; added or removed source text that resembles a path header
  remains hunk payload, including slash-heavy raw-string content;
- retain successful empty selection and the documented repository fallback
  for a valid empty patch; neither is a test-adequacy claim;
- avoid automatic edits, generated tests, runtime mutation execution, cache
  policy changes, LSP refresh changes, and editor protocol changes.

The brief should use already-computed repo seam evidence and agent seam packet
fields. It should not classify seams itself.

### Selected root in generated commands

The native-root spelling rule for `next.inspect_packet`,
`next.verify_after_edit`, and each selected seam's
`next.before_snapshot_command` and `next.after_snapshot_command` is owned by
[RIPR-SPEC-0291](RIPR-SPEC-0291-agent-brief-root-display.md).
`verification.suggested_test_command` remains a rootless advisory Cargo filter
and is outside that rule.

### Ranking

The first implementation should use a deterministic ranking policy:

1. `changed_line_intersects_seam`
2. `changed_owner_function`
3. `changed_test_for_related_seam`
4. `changed_assertion_near_related_test`
5. `same_file_seam`
6. `explicit_seam_id`
7. `repo_actionable_fallback`

Tie-breakers (among retained repair targets; static-limitation seams are
omitted before ranking and neither rank nor count toward the cap):

1. configured severity (`warning`, then `info`, then `note`);
2. grip class priority (`weakly_gripped`, `ungripped`, then
   `reachable_unrevealed`);
3. related-test confidence;
4. file path;
5. line;
6. same-line seam kind (`error_variant` before every other kind);
7. seam ID.

A `return_value` seam over a `return Err(..)` statement folds into the
visible `error_variant` seam for the same `Err(..)` constructor in the same
file, line and owner function. The producer stores the `return_value` seam
as the whole statement and the `error_variant` seam as the bare constructor;
the comparison drops the `return` keyword and trailing `;` from both. A folded seam is not shown, does not count as
visible or toward the cap, and the brief adds a warning naming the fold
count. Seams of other kinds never fold. The streamed selector keeps unmatched
twins past the cap, at most twice the cap, so it selects the same seams as
the complete selector unless that bound drops a candidate. When the bound
drops a candidate and a fold happens, it adds a warning that lower-ranked
visible seams may be missing.

`--seam-id` is an explicit lookup and should return that seam first when it is
a selectable repair target under current config. Other seams may be included
only when the caller also asks for more than one result. A requested seam
that is not selectable (a static limitation, a strongly-gripped,
intentional, or suppressed seam, or a configured-off class) yields an empty
brief with a named omission warning instead.

When `changed_test_for_related_seam` comes from a file-only request, it is
broader than a line-level `changed_assertion_near_related_test` match and
should sort after that assertion-near match. A line-level related-test match
for the test declaration remains the stronger `changed_test_for_related_seam`
case.

A related-test match (`changed_test_for_related_seam` or
`changed_assertion_near_related_test`) needs a relation that ties the test to
the seam: a proximity-only relation (`same_test_file`, `same_module`,
`weak_token_substring`) never raises one, for any caller (#12940). On a large
module one edited test is proximity-related to every seam beside it, which is
noise, not a reason to look at those seams now. Seams in an edited file still
match `same_file_seam`.

The file-level `changed_test_for_related_seam` match ("working set includes
related test") credits only a related test the diff edited when the caller
knows which functions the diff edited and the test's file has changed lines
(#12940). `review-comments`, and the PR comment and CI packet paths built on
it, supply that attribution: a test is edited when a changed line falls
inside its span or inside the attribute and comment prefix above its `fn`
token (including an argument line of a multi-line attribute such as
`#[cfg(all(...))]`, and line or block comments). When that prefix cannot
be placed (unbalanced brackets, a raw string, or a prefix longer than 256
lines), or the edit is an inner attribute or an attribute of a `mod` item
(which can gate every test in it), every test in that file counts as edited,
so an unattributable edit never prunes a related seam. An untouched test that merely shares a file with an edit is
not a reason to surface a seam, and crediting it made review guidance on a
large workspace evaluate every caller-file seam related to any test in a
changed test file. A file named without changed lines (a file-only request),
or a caller without edit attribution, keeps the file-wide match. Because a
seam can then reach a related-test match only through an edited test or a
changed line on or just after a test header, the bounded review selector
evaluates a second-stage seam only when the seam itself can match (a changed
line or owner, or a working-set file) or it relates, by a relation that is not
proximity-only, to such a test, checked against that small test pool with the
same relation rules evidence uses.

### JSON Shape

The brief should use schema version `0.2`:

```json
{
  "schema_version": "0.2",
  "tool": "ripr",
  "scope": "working_set",
  "root": ".",
  "mode": "draft",
  "config": {
    "state": "loaded",
    "path": "ripr.toml",
    "fingerprint": "sha256:..."
  },
  "working_set": {
    "source": "diff",
    "files": ["src/pricing.rs"],
    "changed_lines": [
      {
        "file": "src/pricing.rs",
        "line": 88
      }
    ],
    "base": "main",
    "diff": "change.diff",
    "seam_id": null
  },
  "limits": {
    "requested": 3,
    "returned": 1,
    "default": 3,
    "hard_cap": 10
  },
  "top_seams": [
    {
      "seam_id": "f3c9e4d21a0b7c88",
      "owner": "src/pricing.rs::discounted_total",
      "seam_kind": "predicate_boundary",
      "file": "src/pricing.rs",
      "line": 88,
      "expression": "amount >= discount_threshold",
      "grip_class": "weakly_gripped",
      "severity": "warning",
      "headline_eligible": true,
      "why_now": {
        "reason": "changed_line_intersects_seam",
        "confidence": "high",
        "evidence": "changed line 88 intersects the seam origin"
      },
      "evidence": {
        "reach": "yes",
        "activate": "yes",
        "propagate": "yes",
        "observe": "yes",
        "discriminate": "weak"
      },
      "recommended_test": {
        "name": "discounted_total_boundary_test",
        "file": "tests/pricing.rs",
        "reason": "place the new targeted test next to the nearest strong related test"
      },
      "nearest_strong_test_to_imitate": {
        "name": "below_threshold_has_no_discount",
        "file": "tests/pricing.rs",
        "line": 12,
        "oracle_kind": "exact_value",
        "oracle_strength": "strong",
        "relation_reason": "direct_owner_call",
        "relation_confidence": "high"
      },
      "candidate_values": [
        {
          "value": "discount_threshold (equality boundary)",
          "reason": "observed values do not include the equality-boundary case"
        }
      ],
      "missing_discriminators": [
        {
          "value": "discount_threshold (equality boundary)",
          "reason": "observed values do not include the equality-boundary case"
        }
      ],
      "assertion_shape": {
        "kind": "exact_return_value",
        "example": "assert_eq!(discounted_total(/* discount_threshold (equality boundary) */), /* expected */)"
      },
      "packet_ref": {
        "format": "agent-seam-packets-json",
        "seam_id": "f3c9e4d21a0b7c88"
      },
      "verification": {
        "suggested_test_command": "cargo test discounted_total_boundary_test"
      }
    }
  ],
  "next": {
    "inspect_packet": "ripr check --root . --mode draft --format agent-seam-packets-json > target/ripr/workflow/agent-seam-packets.json",
    "before_snapshot_command": "ripr check --root . --mode draft --format repo-exposure-json > target/ripr/workflow/before.repo-exposure.json",
    "after_snapshot_command": "ripr check --root . --mode draft --format repo-exposure-json > target/ripr/workflow/after.repo-exposure.json",
    "verify_after_edit": "ripr agent verify --root . --before target/ripr/workflow/before.repo-exposure.json --after target/ripr/workflow/after.repo-exposure.json --json > target/ripr/workflow/agent-verify.json",
    "write_receipt": "ripr agent receipt --root . --verify-json target/ripr/workflow/agent-verify.json --seam-id f3c9e4d21a0b7c88 --json --out target/ripr/reports/agent-receipt.json"
  },
  "warnings": []
}
```

Field contract:

- `schema_version` — currently `"0.2"`.
- `scope` — always `"working_set"`.
- `mode` — effective analysis mode after CLI flags and repo config.
- `config.state` — `"loaded"` or `"missing"`.
- `config.path` — repo config path when loaded; otherwise `null`.
- `config.fingerprint` — stable fingerprint of effective config when
  available. It must not include config source text or secrets.
- `working_set.source` — `"diff"`, `"base"`, `"files"`, or `"seam_id"`.
- `working_set.files` — normalized repo-relative paths considered by the
  brief.
- `working_set.changed_lines` — normalized file/line records when line data is
  available. File-only requests may leave this empty.
- `working_set.base` — base ref when the caller supplied `--base`; otherwise
  `null`.
- `working_set.diff` — diff path when the caller supplied `--diff`; otherwise
  `null`.
- `working_set.seam_id` — requested seam ID when the caller supplied
  `--seam-id`; otherwise `null`.
- `limits.default` — always `3`.
- `limits.hard_cap` — always `10`.
- Successful empty file, diff and base briefs include `limits.cap_omitted_seams`,
  `limits.omitted_by_policy`, and `limits.static_limited_omitted_seams`.
  The static-limited count is included in the policy count. Zero describes
  the inventory seen by selection. Assessed scope completeness remains unknown.
  These measurements are absent on explicit-ID lookups, populated briefs and refusals.
- `top_seams[]` — ranked seam summaries. Each entry is intentionally smaller
  than a full agent seam packet.
- `top_seams[].why_now.reason` — one of the ranking reasons above.
- `top_seams[].why_now.confidence` — `high`, `medium`, `low`, or `unknown`.
- `top_seams[].packet_ref` — stable pointer to the full packet shape.
- `top_seams[].verification.suggested_test_command` — the proposed Cargo name
  filter for that seam's focused test, or `null`. The snapshot and verify
  commands are identical for every seam, so schema `0.2` states them once under
  `next` instead of repeating them per seam (#13673).
- `next.before_snapshot_command` and `next.after_snapshot_command` — the
  commands that capture static evidence before and after a focused test. Each,
  like `next.inspect_packet`, is one plain command with one redirect into
  `target/ripr/workflow`, with no `mkdir -p` or `&&` (#20656). A shell
  redirect creates no parent directories, so the brief creates that directory
  under the analyzed root and each command runs when pasted first in a fresh
  checkout (#4592, #7289).
- When `top_seams` is empty, every `next` command (`inspect_packet`,
  `before_snapshot_command`, `after_snapshot_command`, `verify_after_edit`)
  is `null`: no seam names a packet to inspect or a focused test whose effect
  the snapshot pair would measure. `warnings[]` carries the route instead,
  such as the diff-first `ripr check` for preview-language code (#17072).
- `next.write_receipt` — optional handoff command that narrows the verify JSON
  to the selected seam. It records review metadata but does not run tests.
- `warnings[]` — advisory warnings, such as hidden seams due to configured
  `off` severity, missing repo exposure artifacts, or missing line data.

## Static Examples

These examples are static contract examples, not generated fixture outputs.
They use the same vocabulary as repo exposure and agent seam packet artifacts,
but intentionally stay smaller than a full packet.

### Diff-scoped touched seam

When a diff touches the seam origin, the touched seam should rank first with a
high-confidence `changed_line_intersects_seam` reason:

```json
{
  "schema_version": "0.2",
  "working_set": {
    "source": "diff",
    "files": ["src/pricing.rs"],
    "changed_lines": [{ "file": "src/pricing.rs", "line": 88 }],
    "diff": "change.diff"
  },
  "limits": { "requested": 3, "returned": 1, "default": 3, "hard_cap": 10 },
  "top_seams": [
    {
      "seam_id": "f3c9e4d21a0b7c88",
      "owner": "src/pricing.rs::discounted_total",
      "seam_kind": "predicate_boundary",
      "file": "src/pricing.rs",
      "line": 88,
      "expression": "amount >= discount_threshold",
      "grip_class": "weakly_gripped",
      "severity": "warning",
      "why_now": {
        "reason": "changed_line_intersects_seam",
        "confidence": "high",
        "evidence": "changed line 88 intersects the seam origin"
      },
      "missing_discriminators": [
        {
          "value": "discount_threshold (equality boundary)",
          "reason": "observed values do not include the equality-boundary case"
        }
      ],
      "assertion_shape": {
        "kind": "exact_return_value",
        "example": "assert_eq!(discounted_total(/* boundary value */), /* expected */)"
      },
      "packet_ref": {
        "format": "agent-seam-packets-json",
        "seam_id": "f3c9e4d21a0b7c88"
      },
      "verification": {
        "suggested_test_command": "cargo test discounted_total_boundary_test"
      }
    }
  ],
  "warnings": []
}
```

### File-scoped capped brief

A file-only request may have many matching seams. The default brief remains
capped at three and reports that cap explicitly:

```json
{
  "schema_version": "0.2",
  "working_set": {
    "source": "files",
    "files": ["src/pricing.rs"],
    "changed_lines": []
  },
  "limits": { "requested": 3, "returned": 3, "default": 3, "hard_cap": 10 },
  "top_seams": [
    {
      "seam_id": "f3c9e4d21a0b7c88",
      "file": "src/pricing.rs",
      "line": 88,
      "grip_class": "weakly_gripped",
      "why_now": { "reason": "same_file_seam", "confidence": "medium" }
    },
    {
      "seam_id": "a4c733e1d9ef0220",
      "file": "src/pricing.rs",
      "line": 101,
      "grip_class": "ungripped",
      "why_now": { "reason": "same_file_seam", "confidence": "medium" }
    },
    {
      "seam_id": "c2f1b5d0a8ee9b41",
      "file": "src/pricing.rs",
      "line": 119,
      "grip_class": "reachable_unrevealed",
      "why_now": { "reason": "same_file_seam", "confidence": "medium" }
    }
  ],
  "warnings": ["7 additional visible seams were omitted by the brief cap"]
}
```

### Seam-ID lookup

An explicit seam lookup should return the requested visible seam first and keep
the entry small by pointing to the full agent seam packet:

```json
{
  "schema_version": "0.2",
  "working_set": {
    "source": "seam_id",
    "files": ["src/pricing.rs"],
    "changed_lines": [],
    "seam_id": "f3c9e4d21a0b7c88"
  },
  "limits": { "requested": 1, "returned": 1, "default": 3, "hard_cap": 10 },
  "top_seams": [
    {
      "seam_id": "f3c9e4d21a0b7c88",
      "file": "src/pricing.rs",
      "line": 88,
      "grip_class": "weakly_gripped",
      "why_now": { "reason": "explicit_seam_id", "confidence": "high" },
      "packet_ref": {
        "format": "agent-seam-packets-json",
        "seam_id": "f3c9e4d21a0b7c88"
      }
    }
  ],
  "warnings": []
}
```

### Configured-off or suppressed seams

When matching seams are hidden by configured `off` severity or suppressions,
the brief should omit them from `top_seams` and explain the omission without
dumping the hidden seam packet. The first ten hidden matching seams are named;
named seams that share one omission reason share one warning (a single seam
reads `seam <id> at <file>:<line> is ...`, several read
`seams <id> at <file>:<line>, <id> at <file>:<line> are ...`, so the reason
sentence is stated once, #13673). Hidden matches past the first ten are
counted in one warning per reason, so a large diff cannot flood `warnings`:

```json
{
  "schema_version": "0.2",
  "working_set": {
    "source": "files",
    "files": ["src/pricing.rs"],
    "changed_lines": []
  },
  "limits": { "requested": 3, "returned": 0, "default": 3, "hard_cap": 10,
              "cap_omitted_seams": 0, "omitted_by_policy": 2, "static_limited_omitted_seams": 0 },
  "top_seams": [],
  "next": { "inspect_packet": null, "before_snapshot_command": null,
            "after_snapshot_command": null, "verify_after_edit": null },
  "warnings": [
    "1 matching seam was hidden because configured severity is off",
    "1 matching seam was hidden by a reasoned suppression"
  ]
}
```

## Required Evidence

Each brief entry must include enough information for an agent to select a
focused next action without reading the full repo report:

- seam ID, file, line, owner, kind, expression, grip class, and severity;
- for a match-arm seam whose expression is only the arm head
  (`Size::Medium =>`), an `arm_result` naming the arm's result when it sits
  on the head's own line (`450`), read under the flow model's fail-closed
  same-line rule (#14683). It is omitted when not read; `expression` stays
  the head;
- `why_now` reason and confidence;
- when any seam is named, one top-level `value_basis` note, in one of two
  wordings. While a changed line reaches every named seam, it says
  `expression` and `arm_result` are read from the changed code, so a new test
  asserts what the change is meant to do, and the code doing otherwise is
  reported instead of asserted (#20247); that an input whose behavior did not
  change keeps its value; and that `candidate_values` are inputs or values to
  assert, not all of one kind (#15361). For any other named seam (a seam
  asked for by its ID, a repository fallback after a comment-only or an
  unrelated change, a seam chosen for its owner, its test or its file), it
  says the values are the current source's behavior, that a seam counts as
  changed code there only where its `why_now.reason` is
  `changed_line_intersects_seam`, that a test asserts what the code is
  meant to do and reports code that does otherwise (#20247), and the same
  about `candidate_values` (#15361 review). Each note says no more: it is spent against the
  brief's byte ceiling;
- RIPR stage evidence summary;
- recommended test placement when available;
- nearest strong test to imitate when available;
- candidate values and missing discriminators when available;
- assertion shape when available;
- verification commands for before/after static evidence.

The brief must preserve static-output language. Runtime confirmation can be
referenced only as a separate optional calibration step, not as evidence the
brief itself produced.

## Inputs

- `--root <path>` selects the workspace root.
- `--diff <path>` selects a diff file and line-level working set.
- `--base <ref>` derives the working set from a base ref.
- `--files <path>[,<path>...]` selects a file-only working set.
- `--seam-id <id>` selects a specific seam.
- `--json` requests machine-readable output.
- A future `--max-seams <n>` may request fewer or more than the default, up to
  the hard cap.

Exactly one of `--diff`, `--base`, `--files`, or `--seam-id` should be
required.

## Outputs

- JSON on stdout for `--json`.
- A future human summary may be added after the JSON contract is implemented.
- No files are written by default, apart from the analysis cache.
- When the brief selects a seam, it creates the empty `target/ripr/workflow`
  directory under the analyzed root, so the `next` redirects have a parent.
  A failure is reported in `warnings` and does not fail the brief (#20656).
- No source files are edited.

## Non-Goals

This spec does not require:

- code implementation in the spec PR;
- LSP protocol changes;
- cache, hot sidecar, or latency changes;
- runtime calibration fixture changes;
- release or install documentation changes;
- automatic test generation;
- automatic source edits;
- mutation-runtime execution;
- a full repo packet dump by default;
- new analyzer classifications;
- schema changes to existing check, repo-exposure, agent-seam-packet, SARIF,
  badge, LSP, or calibration outputs.

## Acceptance Examples

When two selected seams propose creating the same test function in the same
file, the brief gives them distinct names. Reordering those seams preserves
each name, including when their source lines match. Each suggested Cargo
command uses the corresponding name as a substring filter. A filter can also
select other tests whose names contain it (#14717).

### Diff-scoped brief ranks touched seam first

```text
Given a diff that changes src/pricing.rs line 88,
and a weakly_gripped predicate_boundary seam starts at line 88,
when ripr agent brief --root . --diff change.diff --json runs,
then the first top_seams entry is that seam
and why_now.reason is changed_line_intersects_seam.
```

### File-only brief stays capped

```text
Given src/pricing.rs contains ten actionable seams,
when ripr agent brief --root . --files src/pricing.rs --json runs,
then the brief returns at most three seams by default
and reports limits.default = 3 and limits.hard_cap = 10.
```

### Severity off hides a seam

```text
Given repo config sets the relevant seam class severity to off,
when ripr agent brief selects a working set containing that seam,
then the seam does not appear in top_seams
and the brief may include an advisory warning that configured policy hid
matching seams.
```

### Seam lookup returns one packet pointer

```text
Given seam f3c9e4d21a0b7c88 is visible under current config,
when ripr agent brief --root . --seam-id f3c9e4d21a0b7c88 --json runs,
then the first top_seams entry has that seam ID
and packet_ref points at the full agent seam packet for the same seam.
```

### Brief does not generate edits

```text
Given an actionable seam with an assertion_shape example,
when ripr agent brief emits a JSON brief,
then it includes verification commands and assertion-shape guidance
but does not write source files or generated tests.
```

## Test Mapping

Planned tests:

- `agent_brief_states_workflow_commands_once` (#13673 byte budget and one-copy shape)
- `brief_empty_and_ordinary_patches_keep_successful_selection`
- `brief_parser_refusals_cannot_become_empty_or_fallback_successes`
- `brief_base_uses_the_same_parser_refusal_before_inventory`
- `brief_parser_errors_keep_diff_input_identity_and_budget_guards`
- `brief_truncated_sections_cannot_become_empty_or_partial_successes`
- `brief_path_like_hunk_payload_keeps_real_changed_line_selection`
- `path_like_added_and_removed_lines_stay_hunk_payload`
- `actual_deep_headers_still_refuse_after_hunk_payload`
- `agent_brief_ranks_changed_line_intersection_first`
- `agent_brief_ranks_explicit_seam_id_first`
- `agent_brief_selector_routes_changed_owner_function_to_seam`
- `agent_brief_owner_lines_are_resolved_from_changed_lines`
- `agent_brief_selector_routes_file_scoped_related_test_to_seam`
- `agent_brief_selector_routes_changed_related_test_line_to_seam`
- `agent_brief_selector_routes_changed_assertion_near_related_test_to_seam`
- `agent_brief_selector_ranks_assertion_near_related_test_before_file_only_related_test`
- `agent_brief_caps_default_to_three_seams`
- `agent_brief_rejects_or_clamps_above_hard_cap`
- `agent_brief_respects_configured_off_severity`
- `agent_brief_omits_suppressed_seams`
- `agent_brief_selector_omits_static_limitation_seams_as_repair_targets`
- `agent_brief_selector_warns_when_explicit_seam_is_static_limitation`
- `agent_brief_selector_uses_related_test_confidence_before_path`
- `agent_brief_includes_config_fingerprint_without_source_text`
- `agent_brief_reuses_agent_packet_assertion_shape`
- `agent_brief_includes_verification_commands`
- `agent_brief_json_shape_is_stable`
- `agent_receipt_selects_one_verify_seam`
- `agent_receipt_rejects_verify_json_outside_root`
- `match_arm_seam_result_reads_the_heads_line` (#14683 head-only arm result)
- `brief_names_a_head_only_arm_seam_result` (#14683)
- `agent_brief_renders_arm_result_only_when_read` (#14683)
- `agent_brief_names_seam_values_as_changed_behavior_to_pin` (#12078)

## Implementation Mapping

The first implementation should be CLI-first and JSON-only. It should add a
thin routing layer over existing repo exposure and agent seam packet evidence,
not a new analyzer. The implementation PR should keep these seams separate so
reviewers can verify that ranking, rendering, policy filtering, and command
construction remain behavior-preserving.

### CLI parsing

Planned files:

- `crates/ripr/src/cli/parse.rs`
- `crates/ripr/src/cli/commands.rs`
- `crates/ripr/src/cli/help.rs`

Responsibilities:

- parse `ripr agent brief`;
- parse `ripr agent packet`;
- parse `ripr agent verify`;
- parse `ripr agent receipt`;
- require exactly one of `--diff`, `--base`, `--files`, or `--seam-id`;
- require `--seam-id` for packet expansion;
- require `--verify-json` and `--seam-id` for receipt rendering;
- accept `--json`;
- accept a future `--max-seams <n>` while enforcing `limits.hard_cap = 10`;
- keep the command JSON-only until the schema is implemented and pinned.

Parsing should not run analysis or rank seams. It should produce a typed
request for the app layer.

### App orchestration

Planned files:

- `crates/ripr/src/app.rs` or a narrow `crates/ripr/src/app/agent_brief.rs`
  module if the app layer is already split;
- existing config loading code for effective mode, suppressions, severity, and
  config fingerprint metadata.

Responsibilities:

- load repo config and explicit CLI overrides using the existing precedence
  rules;
- resolve the working set from the selected input mode;
- call existing repo seam exposure and agent seam packet paths;
- pass classified seams and packet summaries into the working-set selector;
- return a render-ready model to the output layer.

The app layer may invoke existing analysis/reporting functions. It must not
change cache invalidation, hot sidecar lifetime, latency reporting, or editor
refresh behavior.

### Working-set selector

Planned file:

- `crates/ripr/src/analysis/agent_brief.rs` or
  `crates/ripr/src/app/agent_brief.rs`, depending on whether the selector is
  kept as pure ranking logic or use-case orchestration.

Responsibilities:

- map `--diff` input to changed file/line records;
- map `--base` input to changed file/line records through existing diff
  helpers;
- map changed file/line records to containing owner functions when syntax facts
  can name them, treating unresolved owner data as a best-effort absence rather
  than a brief failure;
- map `--files` input to normalized repo-relative paths;
- map `--seam-id` input to an explicit seam selector;
- rank visible seams with the reason order from this spec;
- apply stable tie-breakers;
- cap default output at three seams and hard-cap requests at ten;
- produce warning records for capped, hidden, or line-data-limited results.

The selector should use existing seam IDs, owners, line numbers, grip classes,
related tests, observed values, missing discriminators, and packet fields. It
should not classify new seam states or infer new oracle semantics.

### Evidence and packet inputs

Existing sources:

- repo exposure / classified seam output for `seam_id`, `owner`, `seam_kind`,
  `file`, `line`, `expression`, `grip_class`, `headline_eligible`, RIPR stage
  evidence, related tests, observed values, and missing discriminators;
- agent seam packets for `recommended_test`, `nearest_strong_test_to_imitate`,
  `candidate_values`, `assertion_shape`, and full-packet references;
- repo config for severity, suppressions, and config fingerprint metadata.

If a field is not visible in existing evidence, the brief should omit that
field or report `unknown` confidence. It should not fabricate test names,
expected values, or assertion results.

### Policy and suppression filtering

Planned input:

- existing `ripr.toml` severity mapping and suppression handling.

Responsibilities:

- omit configured `off` seams from `top_seams`;
- omit suppressed seams from `top_seams` unless a future explicit mode asks for
  hidden results;
- emit advisory warning strings for hidden matching seams;
- keep suppressed/off seam packets undisclosed in the brief.

This keeps the brief aligned with SARIF and badge visibility rules while still
letting the agent understand that policy affected the routing result.

### JSON renderer

Planned file:

- `crates/ripr/src/output/agent_brief.rs`

Responsibilities:

- render schema version `0.2`;
- preserve the field names and reason vocabulary in this spec;
- render deterministic ordering;
- keep output smaller than full agent seam packets;
- render config fingerprint metadata without config source text;
- preserve static language and avoid runtime mutation result vocabulary.

The renderer should not compute ranking, policy, or evidence. It renders the
model it receives.

### Receipt renderer

Planned file:

- `crates/ripr/src/output/agent_receipt.rs`

Responsibilities:

- parse the already-rendered `ripr agent verify` JSON;
- select exactly one seam by `seam_id` from changed, unchanged, new, or
  resolved buckets;
- render the current agent receipt schema. Campaign 11 bumped the receipt to
  `0.2` with provenance and `0.3` with structured next-action guidance while
  preserving this selected-seam handoff shape;
- record optional caller-supplied focused test and commands-run metadata;
- preserve static language and avoid runtime mutation result vocabulary.

The receipt renderer must not rerun analysis, mutate reports, generate tests,
or interpret SARIF, badges, calibration, cache, or LSP state.

### Verification command construction

Planned file:

- either the app-layer brief module or a small helper near the output model.

Responsibilities:

- include a before snapshot command using `ripr check --format
  repo-exposure-json`;
- include an after snapshot command using the same mode and root;
- include a verify command using `ripr agent verify` before/after static
  evidence comparison;
- ensure before/after verify paths resolve under `--root`;
- include a focused test command only when a recommended or nearest test name is
  visible enough to make the command concrete.

Verification commands are advisory. They must not run automatically and must
not write source files.

### Implementation order

Preferred narrow PR order:

1. CLI parsing and typed request model.
2. Working-set selector over checked-in or unit-test fixtures.
3. JSON render model and renderer.
4. Config/severity/suppression filtering.
5. Verification command construction.
6. Agent verify comparison over before/after repo-exposure JSON.
7. Agent receipt rendering from one saved verify JSON.
8. End-to-end CLI smoke tests.

Each step should preserve the hard boundaries in this spec. Implementation
should wait until the latency and cache-observation lane has settled or
explicitly cleared any shared analysis/cache surfaces.

## Metrics

- `agent_brief_requested_total`
- `agent_brief_top_seams_returned`
- `agent_brief_hidden_by_policy_total`
- `agent_brief_with_nearest_test_total`
- `agent_brief_with_assertion_shape_total`
- `agent_brief_with_verification_commands_total`

## Opt-in lossless line-range profile (#13395)

`--json --line-ranges` emits minified schema 0.2 with the profile marker
`agent-brief-line-ranges-v1`. Only changed-line representation changes: adjacent
records for one displayed file share a group of inclusive `[start,end]` pairs.
Merge only the checked successor of the previous endpoint; preserve duplicates,
order, descending/disjoint records, file re-entry, and empty input. Expanding in
array order must reproduce the full document after removing the marker.
`--line-ranges` without `--json` is a usage error. Default JSON and generated
start artifacts remain byte-identical, and refusal envelopes remain unchanged.

Production-path nonempty fixtures with max-seams 1 cover 1,000 contiguous and
isolated lines plus multiple files, semantic expansion and final-byte counts.
Literal unit controls cover Unicode/path punctuation and integer boundaries.
The schema requires exactly two nonnegative integers per pair and rejects
mixed, missing and unknown profiles. The producer emits pairs with `start <= end`.
The CLI test checks endpoint order within each pair and preserves overlap
between pairs during expansion. Dropped or incorrectly merged ranges fail the
full-document comparison.
No truncation, token dependency, runtime authority change, universal byte/token
savings, provider cost, or complete journey improvement is claimed.
