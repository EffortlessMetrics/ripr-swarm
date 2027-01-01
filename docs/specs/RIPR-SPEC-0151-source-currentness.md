# RIPR-SPEC-0151: Finding source currentness

Status: proposed

Issue: #3280 (parent #3212)

## Problem

A diff finding records a source location but not which revision owns the
actionable source. A removed-line probe carries only a projected new-side
coordinate: deleted-side evidence is presented with a coordinate that
reads as a candidate position — pointing at whatever line the projection
lands on, with no revision semantics and no way for a consumer to stop
treating it as a candidate edit target. Downstream surfaces re-derive
that judgment differently (the #3212 incident: guidance and aggregate
counts disagreed about the same deleted-side records).

## Behavior

Every finding carries a producer-owned `source_currentness` disposition:

```text
candidate_current   the source expression is present in the candidate
                     (head-side) source at the recorded location; the
                     location is a candidate edit target
base_deleted        the expression was removed on the candidate side; the
                     finding is base-side evidence, not a candidate edit
                     target
moved_or_renamed    the same expression re-appears elsewhere in the
                     candidate file, but the producer cannot establish
                     the exact candidate identity; not a candidate edit
                     target
unresolved_subject  the producing surface does not resolve currentness;
                     the explicit unknown, and the value read back from
                     artifacts written before this field existed
```

The MCP gap document adds one read-time value that no producer
or stored artifact carries: `not_checked` replaces `candidate_current` where the
server has no recorded bytes to compare one of the item's files with
(RIPR-SPEC-0211, #20432). It never replaces another value.

For Rust diff findings the disposition is resolved from the diff evidence
that seeded the probe: `after`-carrying probes are `candidate_current`;
removed-only probes are `base_deleted`, or `moved_or_renamed` when the same
trimmed expression text appears among the file's added lines. Repo-mode
findings are `candidate_current` by construction. Preview-language findings
are `unresolved_subject` unless their producer resolves currentness: Python and
TypeScript resolve it from the probe delta, and Perl from the rule below.

Perl fact-packet findings (#6586) resolve from what ripr observed, not from
producer claims: a finding is `candidate_current` only when its source file
is on disk under the analysis root after resolving symlinks, the bytes ripr
reads for the comparison (once per file, through the bounded input reader)
still hash to the packet's declared digest, and the diff adds at least one
line inside the packet change's range with every such line's text matching
the verified source at that line (#6849). A diff whose in-range added text
differs from the source on any line, including one where only a trivial line
such as `}` or `1;` happens to match, cannot promote a finding. A source that exists but cannot be read rejects the packet at
ingestion, so it never counts as verified. A fixture-only packet, or a change
the diff does not add a line to, stays `unresolved_subject`. Such a change
still yields its finding, but its file is not a changed file: the diff-mode
changed-file count includes only packet files the diff adds a line to (#8661). Candidate-current
Perl findings pass the same `is_candidate_actionable` filters as Python and
TypeScript preview findings: SARIF results, GitHub annotations,
`finding_alignment` items and the diff badge's exposure-gap count. The gap
ledger keeps Perl ineligible for gates, agent packets, PR comments and
RIPR 0/RIPR+ counts.

Beyond the `is_candidate_actionable` filters above, the disposition is
informational for consumers and the probe's recorded location coordinate is
unchanged: a removed-only probe
keeps the projected new-side coordinate that the new-file index, the flow
and value classifiers, and IDE navigation already read (#1222 RANK-1).
Re-coordinating deleted-side evidence — base-side identity, consumer
projections, and edit-target suppression — is the #3212 projection
slice.

A finding on removed code also carries `base_line`, the old-file line of the
removed source (#15335). The location coordinate above is shared by every
line of one removed run, so it cannot tell two removed statements apart;
`base_line` can. Rust reads it from the diff: the removed line at the probe's
coordinate whose trimmed text is the probe's `before`. When two removed lines
of one run have the same text, the probes of one family are produced in
removed-line order, so the nth identical-text probe takes the nth identical
removed line (#18014), but only when the count of those probes equals the
count of identical removed lines; otherwise the position does not determine
the pairing and `base_line` is absent, never guessed. Python and TypeScript deleted-line
records set it from the removed line they were built from. A
`candidate_current` finding never carries it. `base_line` counts lines in the
base revision of the file. The finding's path is always the candidate path,
so in a renamed file the base revision lived at the old path. When the diff
states the rename (`rename from`/`rename to` lines that agree with the section
header), a finding that carries `base_line` also carries that old path as
`base_file`, and every prose surface below prints
``(old line N of `old/path`)`` (#18014). Without a stated rename `base_file` is
absent, never guessed, and the text stays `(old line N)`. Check JSON, the
context packet and the MCP gap document emit `base_file` directly beside
`base_line`. Check JSON emits `base_line` as an
optional integer directly before `source_currentness`; the removal-only rows
of the human check output print it as `(old line N)` (RIPR-SPEC-0122). The
shared source sentence (`Finding::source_currentness_disclosure`) ends with
`(old line N)` when the finding carries one, so `--format human-full`, LSP
hover and the agent format's `stop=` reason name the old line too. Removed
lines of one run share one current-file position, so their diagnostics
overlap and hover describes one finding: it lists the other removed findings
at that position under `Other removed code at this position`, each with its
old line, at most five. Each listed expression is a CommonMark code span fenced by a backtick
run longer than any run inside it, so a TypeScript template literal cannot end
the span early (#18014); code without backticks keeps its single-backtick span. The MCP
gap document carries `base_line` beside the unchanged `location`, and its
brief text prints `source: base_deleted (old line N)`. The context
packet JSON carries `base_line` directly after `source_currentness` under the
same presence rule, with `probe.line` unchanged (#18014). The agent gap packet
is projected from the gap decision ledger, which never projects a
`base_deleted` or `moved_or_renamed` finding into an agent packet (the
findings path forms no record for one, and `projection_eligible` requires
`candidate_current` for `agent_packet`; pinned by
`base_deleted_findings_project_to_no_gap_records` and
`authority_projections_require_proven_candidate_currentness`), so it never
has a removed-code finding to carry the field. SARIF,
GitHub annotations, LSP diagnostics and `--at FILE:LINE` selection keep using
the location coordinate, which names a line that exists in the candidate.

## Required Evidence

- The check JSON findings array carries `source_currentness` on every
  finding with the controlled vocabulary above (registered in
  `policy/output_contracts.txt`, `SOURCE_CURRENTNESS_VALUES`).
- `docs/OUTPUT_SCHEMA.md` documents the field, the vocabulary, and the
  deferred re-coordination of deleted-side evidence.
- Producer tests pin each disposition: deleted-tail `base_deleted`,
  moved-expression `moved_or_renamed`, added seam `candidate_current`, and
  the explicit unknown for evidence-less shapes.
- A reused line number with a different expression does not inherit base
  identity (content-addressed ids).

## Required guards

- No producer may emit a disposition it cannot prove from its own
  evidence; the unknown is explicit, never guessed.
- This slice changes no classification, stage, confidence, gate, count,
  actionability, repair-readiness, or location-coordinate outcome: the
  golden corpus diff is exactly the additive field. The later Perl rule
  (#6586) changes only which Perl findings pass the `is_candidate_actionable`
  filters described above.
- Deserializing artifacts written before this field yields
  `unresolved_subject`, not a fabricated disposition.

## Acceptance Examples

- Accept: a removed-only Rust probe whose expression has no added-line
  match yields `base_deleted` while keeping its recorded coordinate
  unchanged.
- Accept: the same removed expression re-appearing among the file's added
  lines yields `moved_or_renamed`.
- Accept: an added or replacement probe yields `candidate_current` at the
  new-side coordinate.
- Reject: guessing currentness for a preview-language finding or an
  evidence-less shape; those stay `unresolved_subject`.
- Accept: two statements removed together report the same `probe.line` and
  different `base_line` values, each the statement's old-file line.
- Reject: a `base_line` on a `candidate_current` finding. It is withheld on a
  Rust removed line that shares its text with another line of the same removed
  run unless position determines the pairing (the probe count matches the
  identical-line count). Identical removed lines whose probe count
  matches each take their own `base_line` by position (#18014). Python and
  TypeScript build one record per removed line, so identical removed lines
  there each keep their own `base_line`.
- Accept: a removed line in a file the diff states as renamed carries
  `base_file`, the old path (#18014).
- Reject: a `base_file` without `base_line`, for a file that kept its path, or
  for a diff that names two paths without stating a rename.

## Test Mapping

`crates/ripr/src/analysis/probes/diff/source_currentness_tests.rs` tests pin
the deleted-tail, moved-expression, added-seam, unresolved, and
coordinate-stability shapes plus the content-addressed-id guard.
`crates/ripr/src/analysis/language/perl/tests.rs`
`perl_finding_is_candidate_current_only_for_an_observed_changed_line` pins
the Perl rule: only an on-disk source with an added line inside the change
is `candidate_current`;
`perl_finding_through_a_symlink_out_of_the_root_stays_unresolved` pins that a
source reached through a symlink out of the root is not;
`perl_changed_file_count_ignores_packet_changes_in_untouched_files` pins that
the changed-file count includes only files the diff adds a line to. The
re-blessed golden corpus (176 fixtures) carries the field on every
finding with no other behavioral delta.

`removed_probe_base_line_is_the_old_file_line`,
`base_line_is_withheld_when_it_cannot_be_singled_out` and
`identical_removed_lines_are_named_by_position_only_when_it_determines_them`
in the same module pin the Rust `base_line` rule, and
`rust_identical_removed_statements_name_their_own_old_lines` and
`rust_identical_removed_lines_each_report_their_own_old_line` pin the
identical-text pairing through the binary. `crates/ripr/tests/cli_smoke/removed_base_line.rs`
drives the real binary over a two-statement removal in Rust, Python and
TypeScript and reads `base_line` from check JSON, the human rows and the
`--format human-full` `source:` line.
`rust_context_packet_carries_the_old_line_of_removed_code` and
`rust_context_packet_of_added_code_has_no_base_line` in the same file pin the
context packet's `base_line` and its absence on a candidate-current finding.
`rust_removed_statement_in_a_renamed_file_names_the_old_file` in the same file
pins `base_file` through check JSON, human, human-full and the context packet,
with the same diff stating no rename as its control.
`only_a_candidate_current_finding_is_actionable_and_others_disclose_why`
(`crates/ripr-contract/src/domain/probe/decision_helper_tests.rs`) pins the
shared sentence with and without an old line,
`hover_names_the_old_line_of_a_finding_on_removed_code`
(`crates/ripr/src/lsp/hover/top_limitation_parity_tests.rs`) pins hover,
`hover_over_removed_lines_sharing_a_position_names_every_old_line`
(`crates/ripr/src/lsp/backend/delivery_selection_parity_tests.rs`) pins the hover handler over two
overlapping removed findings,
`explain_agent_stop_names_the_old_line_of_removed_code`
(`crates/ripr/src/output/human/agent_tests.rs`) pins the agent `stop=` line,
`evidence_core_carries_the_old_line_of_a_finding_on_removed_code`
(`crates/ripr/src/mcp/gaps/tests.rs`) pins the MCP gap document and
`brief_gap_text_names_the_old_line_of_removed_code`
(`crates/ripr/src/mcp/protocol/tests.rs`) pins its brief text.

## Non-Goals

This slice does not change gate, ledger, diagnostic, or repair actionability
policy; does not change any recorded location coordinate (deleted-side
re-coordination is the #3212 projection slice); does not retain rename maps
in the diff parser (pure renames stay excluded with disclosure); does not
re-coordinate preview-language probes (a Perl probe keeps its owner's start
line in the digest-verified source); and does not bump the check schema
version.

## Implementation Mapping

- `crates/ripr-contract/src/domain/probe.rs` owns `SourceCurrentness`,
  `SOURCE_CURRENTNESS_VALUES`, the serde contract, and the
  backward-compatible `Finding` field.
- `crates/ripr/src/analysis/probes/diff.rs` resolves the disposition from
  diff evidence while retaining the projected new-side coordinate for
  removed-only probes; the disposition carries base-side semantics until
  #3281 re-coordinates consumer surfaces.
- `crates/ripr/src/analysis/language/rust/mod.rs` wires the resolution into the
  diff loop and marks repo-mode findings candidate-current.
- `crates/ripr/src/output/json/report.rs` emits the field;
  `docs/OUTPUT_SCHEMA.md` and `policy/output_contracts.txt` carry the wire
  contract.

## Metrics

The finding summary counts are unchanged; the disposition is per-finding
evidence, not a rate. This slice adds no coverage, mutation, adequacy, or
promotion metric; consumer-side metrics belong to the #3212 projection
slice.
