# Golden Output Changes

## Pending

Reason:
RIPR-SPEC-0133: assertion-shaped owner guidance fixtures (new fixture)

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
#2567: default human render no longer prints a 'Hidden: 0 lower-priority finding(s) omitted' block when nothing was omitted; the format pointers now sit under a 'More:' heading. Formatting-only drift; no evidence, class, or JSON change.

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
Issue #2598: default human output now exposes bounded explain and context follow-up commands for the selected finding.

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
Issue #2659: finding navigation commands now preserve the analyzed root, diff or artifact scope and shell-safe identity.

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0147: publish typed analysis outcome in human and JSON output.

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0147: align fixture outputs with the typed incomplete-outcome and unquoted human outcome contract.

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0023: classification hint added to digest (#2614)

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0151: rebless check JSON for the additive source_currentness field; classifications, stages, confidence, counts, and recorded coordinates remain unchanged.

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`

## Pending

Reason:
RIPR-SPEC-0159: the validate_score -> check_score_invariants chain is genuinely resolvable under the typed transfer (unique callee, single caller and site, parameter binding), so the helper-owned probe legitimately relates its test; the SPEC-0133 assertion-shaped guidance story is unchanged

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0160: the additive git_candidate_subject identity field (null for ordinary runs) in the check JSON identity block

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending

Reason:
RIPR-SPEC-0162: the propagation_unknown why-hint stops asserting the propagation the class marks unknown, and unknown-class limitation prose renders under the Analyzer limit label (human-only; the shared decision-layer text is unchanged)

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_shaped_control_production_caller (2)

Reason:
RIPR-SPEC-0084: CheckInput default base is now None (was origin/main); --diff fixture envelopes honestly omit the inapplicable top-level base and record base_revision null. Only base/base_revision changed; findings, counts, and input_identity byte-identical.

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_shaped_control_production_caller (3)

Reason:
RIPR-SPEC-0001: reach is weak when every related test is linked only by file or name-token proximity (weak_token_substring); class unchanged, reach stage yes->weak

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_shaped_control_production_caller (4)

Reason:
RIPR-SPEC-0133: test-name token relations now need whole words and a specific token, so the helper-chain relation (reach yes) is no longer shadowed by a weak name match; class unchanged

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_shaped_control_production_caller (5)

Reason:
RIPR-SPEC-0122: bounded human check output leads the exposure line with the plain word the summary uses (weak, no path, unknown) before the schema value

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_shaped_control_production_caller (6)

Reason:
RIPR-SPEC-0122: the analysis outcome and state lines lead with plain words; the id stays in parentheses

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_shaped_control_production_caller (7)

Reason:
#4324 / RIPR-SPEC-0122: the bounded digest names all five stage states on one compact Evidence line (reach, infection, propagation, observation, discriminator) instead of letting the positional 2-line detail window hide the decisive stages behind a bare count; the detail window keeps its two lines and the remainder line now reads `N more detail line(s) in --format human-full`. JSON output is unchanged.

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/human.txt`

## Pending — assertion_shaped_control_production_caller (8)

Reason:
RIPR-SPEC-0122: #4322 summary header names all seven classes with canonical tokens and a shown/total denominator

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
## Pending — assertion_shaped_control_production_caller (9)

Reason:
RIPR-SPEC-0122: check names the one-step ripr agent stub route for Rust value gaps (#5355)

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_shaped_control_production_caller (10)

Reason:
RIPR-SPEC-0002: issue #5996 routes finding locations through the shared workspace-relative owner (analysis::finding_location_text); the fixture-input root prefix (fixtures/<name>/input/...) no longer appears in check.json/human location fields, matching the root-relative form the LSP and MCP surfaces already emitted. The three inherited config_identity drifts in wrapper_seam_callee_call_attribution reproduce on the base and are not part of this blessing.

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_shaped_control_production_caller (11)

Reason:
RIPR-SPEC-0002: issue #5996 routes finding locations through the shared workspace-relative owner (analysis::finding_location_text); the fixture-input root prefix (fixtures/<name>/input/...) no longer appears in check.json/human location fields, matching the root-relative form the LSP and MCP surfaces already emitted.
RIPR-SPEC-0045: the Rust producer now populates Finding.canonical_gap and canonical_gap_id (#5268) with the gap:rust identity shape; additive output members only - golden-drift.json shows zero semantic flips (no added/removed findings, no class/oracle/stop-reason changes) across all 388 drifted surfaces

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_shaped_control_production_caller (12)

Reason:
RIPR-SPEC-0002: merge of origin/main (#5268 canonical_gap for Rust and sibling updates) onto the #5996 workspace-relative location owner — expected files regenerate through the merged tree

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_shaped_control_production_caller (13)

Reason:
RIPR-SPEC-0116: the check drill-in binds --root to the resolved repository (#3948); goldens carry the <cwd>/ placeholder

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_shaped_control_production_caller (14)

Reason:
RIPR-SPEC-0001 unresolved boundary input (#6674): the operand splitter cannot cut 'let clamped = if value >= 0' cleanly, so the boundary is unresolved (infection_unknown) instead of a garbled missing discriminator; no owner_shape line, standard guidance for the emitted class

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_shaped_control_production_caller (15)

Reason:
RIPR-SPEC-0001: the human 'Why unknown' line for infection_unknown says 'reaches a sink' only when propagation is yes (CodeRabbit review on #6796); propagation is not yes here, so the line no longer claims a sink

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_shaped_control_production_caller (16)

Reason:
RIPR-SPEC-0122 #5471: stub route printed only when the resolver yields a stub, with --kind; refusal or nothing otherwise (merge re-bless)

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_shaped_control_production_caller (17)

Reason:
RIPR-SPEC-0003: #7477 gives reason-specific uncertainty-resolution actions without verdict-change promises or unsupported deep/fixture-config routes; classifications, evidence, and decidable guidance unchanged.

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_shaped_control_production_caller (18)

Reason:
RIPR-SPEC-0003: #7477 conditional assertion inspection and actual configured runner guidance; whole JSON evidence and classifications independently preserved.

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_shaped_control_production_caller (19)

Reason:
RIPR-SPEC-0002: re-bless human render copy/grammar fixes #7755 (double-colon labels), #7752 (a/an oracle articles), #7756 (trailing-period rule); formatting-only drift

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_shaped_control_production_caller (20)

Reason:
RIPR-SPEC-0122: default human output speaks plain language (#8165)

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_shaped_control_production_caller (21)

Reason:
RIPR-SPEC-0122: #8729 names the repair-route refusal on the bounded check drill-down

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_shaped_control_production_caller (22)

Reason:
RIPR-SPEC-0122: #8729 names the repair-route refusal on the bounded check drill-down

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_shaped_control_production_caller (23)

Reason:
RIPR-SPEC-0122: infection_unknown next step names a concrete action (#9244 item 5); wording only, no classification change

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_shaped_control_production_caller (24)

Reason:
RIPR-SPEC-0122: explain bounded Evidence stage and state meanings for #9373 item 1; retain full-human and JSON contracts

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_shaped_control_production_caller (25)

Reason:
RIPR-SPEC-0122: #9373 item 1 review repair; missing discriminators include absent assertions as well as inputs

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_shaped_control_production_caller (26)

Reason:
RIPR-SPEC-0122: #9373 item 1 observation-gloss repair; report independent related test/assertion evidence without implying that the changed arm executes.

Operation:
Manual edit: replaced only the observation clause in the existing five-line bounded Evidence legend with `observation = related test/assertion evidence`.

Execution:
Source-only reviewed edit; no native fixture or goldens-bless command executed because local storage admission is unavailable.

Updated:
- `expected/human.txt`

## Pending — assertion_shaped_control_production_caller (27)

Reason:
RIPR-SPEC-0122: bounded evidence legend defines the Summary count terms (#9244 item 4)

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_shaped_control_production_caller (28)

Reason:
RIPR-SPEC-0122: digest missing-discriminator prose wraps instead of one_line clipping (#4323 parity); the ellipsized cut dropped the operative tail silently

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_shaped_control_production_caller (29)

Reason:
RIPR-SPEC-0122: digest missing-discriminator prose wraps instead of one_line clipping (#4323 parity); the ellipsized cut dropped the operative tail silently

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_shaped_control_production_caller (30)

Reason:
RIPR-SPEC-0122: state that no seam binds the finding and name the Next step instead of routing back to the gate (#9244)

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_shaped_control_production_caller (31)

Reason:
RIPR-SPEC-0122: define finding, unsuppressed, unknown, base-side and candidate line in the evidence legend (#9244)

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_shaped_control_production_caller (32)

Reason:
RIPR-SPEC-0122: plain-language wording for the default and human-full check views (#10691); human text only, check.json unchanged

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_shaped_control_production_caller (33)

Reason:
RIPR-SPEC-0122: clarify test reach inspection before changing tests (#8387); check now prints one hand-written-test step when a gap has neither a repair start nor a stub, and only stub commands that produce a stub (#10710)

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_shaped_control_production_caller (34)

Reason:
RIPR-SPEC-0122: the hand-written step no longer claims no repair route beside a no-binding-seam advisory that points at ripr pilot (#10710)

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_shaped_control_production_caller (35)

Reason:
RIPR-SPEC-0122 plain wording for the check screen's whole-seam/untied-spot refusals (#11619)

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_shaped_control_production_caller (36)

Reason:
RIPR-SPEC-0118 / #10692: plain wording replaces seam in repair-start advisories; verdicts, identity and JSON fields unchanged

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_shaped_control_production_caller (37)

Reason:
RIPR-SPEC-0118 / #10692: plain wording for seam and discriminator in default check and repair-start text; verdicts, identity and JSON fields unchanged

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_shaped_control_production_caller (38)

Reason:
RIPR-SPEC-0122: explain missing input or assertion honestly

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_shaped_control_production_caller (39)

Reason:
RIPR-SPEC-0122: describe classified spots without implying repair eligibility

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_shaped_control_production_caller (40)

Reason:
RIPR-SPEC-0122: drill-in and repair-start command lines carry consumer labels naming their id domain (#12431)

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_shaped_control_production_caller (41)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; human rendering unchanged

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_shaped_control_production_caller (42)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; no test attribution; human rendering unchanged

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_shaped_control_production_caller (43)

Reason:
RIPR-SPEC-0122: the check digest states each fact once (no Why hint the Analyzer limit line repeats; no stage detail that repeats the missing-evidence line)

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_shaped_control_production_caller (44)

Reason:
RIPR-SPEC-0003: the unknown-class next-step hedge is shorter and keeps its runner and may-remain-unknown caveats (#14308)

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — assertion_shaped_control_production_caller (45)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/human.txt`

## Pending — assertion_shaped_control_production_caller (46)

Reason:
RIPR-SPEC-0133: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/human.txt`

## Pending — assertion_shaped_control_production_caller (47)

Reason:
RIPR-SPEC-0133: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless assertion_shaped_control_production_caller --reason "..."`

Updated:
- `expected/human.txt`
