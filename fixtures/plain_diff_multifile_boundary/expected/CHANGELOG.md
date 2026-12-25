# Golden Output Changes

## Pending

Reason:
new fixture for RANK-2 fix: plain unified diff with two file sections now correctly produces changed_rust_files=2 with probes on src/a.rs and src/b.rs, no phantom path-marker probe

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
P2: honest no-static-path messaging (RIPR-SPEC-0113)

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
P2: all-no-path scope counts

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
bound default human output to start-here triage; human-full preserves exhaustive evidence

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
#2103: additive changed_files_by_language field and changed_rust_files now Rust-only count

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
Issue #2598: default human output now exposes bounded explain and context follow-up commands for the selected finding.

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
Issue #2659: finding navigation commands now preserve the analyzed root, diff or artifact scope and shell-safe identity.

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0001: wrap long human advisory prose at a fixed 100-column boundary for #2784

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0147: publish typed analysis outcome in human and JSON output.

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0147: align fixture outputs with the typed incomplete-outcome and unquoted human outcome contract.

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0023: classification hint added to digest (#2614)

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0151: additive per-finding source_currentness disposition (#3280); removed-only Rust probes record the base-side line coordinate

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0152: preview findings resolve candidate_current from head-side delta evidence; base-deleted findings gain the human revision label and leave actionable projections

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0152: hidden-count denominator keeps non-current findings; mutation candidates and review-comment authority require candidate_current

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0160: the additive git_candidate_subject identity field (null for ordinary runs) in the check JSON identity block

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — plain_diff_multifile_boundary (1)

Reason:
RIPR-SPEC-0084: CheckInput default base is now None (was origin/main); --diff fixture envelopes honestly omit the inapplicable top-level base and record base_revision null. Only base/base_revision changed; findings, counts, and input_identity byte-identical.

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — plain_diff_multifile_boundary (2)

Reason:
RIPR-SPEC-0082/RIPR-SPEC-0122 wording owner change (PR #3978): Why lines re-derived from reach/observe stage state, preview notes use language display names with singular file counts, recovery detail lines end with exactly one period; mechanical re-render of unchanged fixture evidence

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — plain_diff_multifile_boundary (3)

Reason:
RIPR-SPEC-0122: omit zero-count languages, keep the empty-result caveat to empty runs, cut digest lines at word boundaries

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — plain_diff_multifile_boundary (4)

Reason:
RIPR-SPEC-0122: digest Next step wraps instead of cutting the remedy; stop reasons carry a gloss; boxed-wrapper limitation text has no whitespace runs (#4323)
RIPR-SPEC-0122: bounded human check output leads the exposure line with the plain word the summary uses (weak, no path, unknown) before the schema value

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — plain_diff_multifile_boundary (5)

Reason:
RIPR-SPEC-0122: the analysis outcome and state lines lead with plain words; the id stays in parentheses

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — plain_diff_multifile_boundary (6)

Reason:
RIPR-SPEC-0122: bounded human surfaces disclose their windows - related-test and observed-value caps, digest missing-discriminator and related-test totals, Hidden block names omitted findings by file:line (class) with the all-base-side distinction (#4320); RIPR-SPEC-0152: all-base-side runs name base-side evidence instead of a lower-priority framing

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — plain_diff_multifile_boundary (7)

Reason:
#4324 / RIPR-SPEC-0122: the bounded digest names all five stage states on one compact Evidence line (reach, infection, propagation, observation, discriminator) instead of letting the positional 2-line detail window hide the decisive stages behind a bare count; the detail window keeps its two lines and the remainder line now reads `N more detail line(s) in --format human-full`. JSON output is unchanged.

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/human.txt`

## Pending — plain_diff_multifile_boundary (8)

Reason:
RIPR-SPEC-0122: #4322 summary header names all seven classes with canonical tokens and a shown/total denominator

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## #5051 plain no-path guidance

Only the selected untyped no-path safe-action sentence changes. Static-limited state, selection, classification, full output and JSON remain unchanged.

## Pending — plain_diff_multifile_boundary (9)

Reason:
RIPR-SPEC-0122: check names the one-step ripr agent stub route for Rust value gaps (#5355)

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — plain_diff_multifile_boundary (10)

Reason:
RIPR-SPEC-0002: issue #5996 routes finding locations through the shared workspace-relative owner (analysis::finding_location_text); the fixture-input root prefix (fixtures/<name>/input/...) no longer appears in check.json/human location fields, matching the root-relative form the LSP and MCP surfaces already emitted. The three inherited config_identity drifts in wrapper_seam_callee_call_attribution reproduce on the base and are not part of this blessing.

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — plain_diff_multifile_boundary (11)

Reason:
RIPR-SPEC-0002: issue #5996 routes finding locations through the shared workspace-relative owner (analysis::finding_location_text); the fixture-input root prefix (fixtures/<name>/input/...) no longer appears in check.json/human location fields, matching the root-relative form the LSP and MCP surfaces already emitted.
RIPR-SPEC-0045: the Rust producer now populates Finding.canonical_gap and canonical_gap_id (#5268) with the gap:rust identity shape; additive output members only - golden-drift.json shows zero semantic flips (no added/removed findings, no class/oracle/stop-reason changes) across all 388 drifted surfaces

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — plain_diff_multifile_boundary (12)

Reason:
RIPR-SPEC-0002: merge of origin/main (#5268 canonical_gap for Rust and sibling updates) onto the #5996 workspace-relative location owner — expected files regenerate through the merged tree

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — plain_diff_multifile_boundary (13)

Reason:
RIPR-SPEC-0116: the check drill-in binds --root to the resolved repository (#3948); goldens carry the <cwd>/ placeholder

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — plain_diff_multifile_boundary (14)

Reason:
RIPR-SPEC-0122 #5471: stub route printed only when the resolver yields a stub, with --kind; refusal or nothing otherwise (merge re-bless)

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — plain_diff_multifile_boundary (15)

Reason:
RIPR-SPEC-0001, issue #7807: exact equal-sized replacement reconciliation removes only represented base_deleted duplicates; independently verified surviving finding IDs/classes and distinct family/constructor obligations.

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — plain_diff_multifile_boundary (16)

Reason:
RIPR-SPEC-0002: re-bless human render copy/grammar fixes #7755 (double-colon labels), #7752 (a/an oracle articles), #7756 (trailing-period rule); formatting-only drift

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — plain_diff_multifile_boundary (17)

Reason:
RIPR-SPEC-0122: default human output speaks plain language (#8165)

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — plain_diff_multifile_boundary (18)

Reason:
RIPR-SPEC-0122: #8729 names the repair-route refusal on the bounded check drill-down

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — plain_diff_multifile_boundary (19)

Reason:
RIPR-SPEC-0122: no_static_path Weakness list no longer restates the Evidence block (#9033)

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — plain_diff_multifile_boundary (20)

Reason:
RIPR-SPEC-0122: route-not-ready refusal names its missing evidence (#9604 batch C)

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — plain_diff_multifile_boundary (21)

Reason:
RIPR-SPEC-0122: explain bounded Evidence stage and state meanings for #9373 item 1; retain full-human and JSON contracts

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — plain_diff_multifile_boundary (22)

Reason:
RIPR-SPEC-0122: #9373 item 1 review repair; missing discriminators include absent assertions as well as inputs

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — plain_diff_multifile_boundary (23)

Reason:
RIPR-SPEC-0122: #9373 item 1 observation-gloss repair; report independent related test/assertion evidence without implying that the changed arm executes.

Operation:
Manual edit: replaced only the observation clause in the existing five-line bounded Evidence legend with `observation = related test/assertion evidence`.

Execution:
Source-only reviewed edit; no native fixture or goldens-bless command executed because local storage admission is unavailable.

Updated:
- `expected/human.txt`

## Pending — plain_diff_multifile_boundary (24)

Reason:
RIPR-SPEC-0122: bounded evidence legend defines the Summary count terms (#9244 item 4)

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — plain_diff_multifile_boundary (25)

Reason:
RIPR-SPEC-0122: state the missing evidence and the rerun for a not-ready repair route instead of routing back to the gate (#9244)

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — plain_diff_multifile_boundary (26)

Reason:
RIPR-SPEC-0122: define finding, unsuppressed, unknown, base-side and candidate line in the evidence legend (#9244)

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — plain_diff_multifile_boundary (25)

Reason:
RIPR-SPEC-0118 / docs/OUTPUT_SCHEMA.md: #10192 displays hidden finding kind/reason, exact ambiguous seam choices, and evidence-specific unresolved-edge guidance; verdict, stage, identity and oracle fields stay unchanged (independently compared against actual JSON).

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/human.txt`

## Pending — plain_diff_multifile_boundary (27)

Reason:
RIPR-SPEC-0122: plain-language wording for the default and human-full check views (#10691); human text only, check.json unchanged

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — plain_diff_multifile_boundary (28)

Reason:
RIPR-SPEC-0122: #9373 hidden rows name the unknown stage and gloss listed classes

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — plain_diff_multifile_boundary (29)

Reason:
RIPR-SPEC-0122 plain wording for the check screen's whole-seam/untied-spot refusals, the stub chooser and the no-static-path Next step (#11619)

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — plain_diff_multifile_boundary (30)

Reason:
RIPR-SPEC-0118 / #10692: plain wording for seam and discriminator in default check and repair-start text; verdicts, identity and JSON fields unchanged

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — plain_diff_multifile_boundary (31)

Reason:
RIPR-SPEC-0122: explain missing input or assertion honestly

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — plain_diff_multifile_boundary (32)

Reason:
RIPR-SPEC-0122: drill-in and repair-start command lines carry consumer labels naming their id domain (#12431)

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — plain_diff_multifile_boundary (33)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; human rendering unchanged
Reach summary of a workspace-unreferenced owner now ends '(unreferenced in workspace)' (RIPR-SPEC-0219, #12766); class unchanged

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — plain_diff_multifile_boundary (34)

Reason:
RIPR-SPEC-0423: merge of origin/main union re-bless; additive evidence_stages rows combined with main-side bless entries and wording updates

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — plain_diff_multifile_boundary (35)

Reason:
RIPR-SPEC-0219/#14919: an unreferenced changed owner is a test gap on the human surface, matching the agent format

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/human.txt`

## Pending — plain_diff_multifile_boundary (36)

Reason:
RIPR-SPEC-0122: the top-gap Safe next action points at the Next step the digest prints (#14173)

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/human.txt`

## Pending — plain_diff_multifile_boundary (37)

Reason:
RIPR-SPEC-0122: one blank line, not two, separates the More block from a trailing Note (#14318)

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/human.txt`

## Pending — plain_diff_multifile_boundary (38)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/human.txt`

## Pending — plain_diff_multifile_boundary (39)

Reason:
RIPR-SPEC-0076: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/human.txt`

## Pending — plain_diff_multifile_boundary (40)

Reason:
RIPR-SPEC-0113: give an ordinary Rust change with an empty test inventory a concrete first-test action.

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — plain_diff_multifile_boundary (41)

Reason:
RIPR-SPEC-0122: the check screen names the boundary cases ripr cannot judge (#20297)

Command:
`cargo xtask goldens bless plain_diff_multifile_boundary --reason "..."`

Updated:
- `expected/human.txt`
