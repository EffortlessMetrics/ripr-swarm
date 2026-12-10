# Golden Output Changes

## Pending — infect_value_returned (1)

Reason:
initial golden for fix A control: named binding stays exposed

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — infect_value_returned (2)

Reason:
re-bless after merging origin/main (#1216 observation_unverified): strengthened A control test to reference MULTIPLIER token so the named-binding probe stays exposed/infect=yes

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — infect_value_returned (3)

Reason:
RIPR-SPEC-0109: cap headline confidence by weakest stage's per-stage Confidence (#1219 part D)

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — infect_value_returned (4)

Reason:
bound default human output to start-here triage; human-full preserves exhaustive evidence

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — infect_value_returned (5)

Reason:
Parser-backed reveal analysis avoids confirming call effects from argument-only token matches (#1453)

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — infect_value_returned (6)

Reason:
changed semantic heads use canonical parser expressions and content-addressed probe identities

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — infect_value_returned (7)

Reason:
restrict CallDeletion probes to standalone call statements; refresh affected goldens and record intentional output changes

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — infect_value_returned (8)

Reason:
#2103: additive changed_files_by_language field and changed_rust_files now Rust-only count

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — infect_value_returned (9)

Reason:
Issue #2598: default human output now exposes bounded explain and context follow-up commands for the selected finding.

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — infect_value_returned (10)

Reason:
Issue #2659: finding navigation commands now preserve the analyzed root, diff or artifact scope and shell-safe identity.

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — infect_value_returned (11)

Reason:
RIPR-SPEC-0147: publish typed analysis outcome in human and JSON output.

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — infect_value_returned (12)

Reason:
RIPR-SPEC-0147: align fixture outputs with the typed incomplete-outcome and unquoted human outcome contract.

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — infect_value_returned (13)

Reason:
RIPR-SPEC-0023: classification hint added to digest (#2614)

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — infect_value_returned (14)

Reason:
RIPR-SPEC-0151: rebless check JSON for the additive source_currentness field; classifications, stages, confidence, counts, and recorded coordinates remain unchanged.

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/check.json`

## Pending — infect_value_returned (15)

Reason:
RIPR-SPEC-0160: the additive git_candidate_subject identity field (null for ordinary runs) in the check JSON identity block

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — infect_value_returned (16)

Reason:
RIPR-SPEC-0001: #3161 PR-B production witness gate upgrades complete direct-flow propagate evidence and fails incomplete flows closed

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — infect_value_returned (17)

Reason:
RIPR-SPEC-0084: CheckInput default base is now None (was origin/main); --diff fixture envelopes honestly omit the inapplicable top-level base and record base_revision null. Only base/base_revision changed; findings, counts, and input_identity byte-identical.

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — infect_value_returned (18)

Reason:
RIPR-SPEC-0122: bounded human check output leads the exposure line with the plain word the summary uses (weak, no path, unknown) before the schema value

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — infect_value_returned (19)

Reason:
RIPR-SPEC-0122: the analysis outcome and state lines lead with plain words; the id stays in parentheses

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — infect_value_returned (20)

Reason:
#4324 / RIPR-SPEC-0122: the bounded digest names all five stage states on one compact Evidence line (reach, infection, propagation, observation, discriminator) instead of letting the positional 2-line detail window hide the decisive stages behind a bare count; the detail window keeps its two lines and the remainder line now reads `N more detail line(s) in --format human-full`. JSON output is unchanged.

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/human.txt`

## Pending — infect_value_returned (21)

Reason:
RIPR-SPEC-0122: #4322 summary header names all seven classes with canonical tokens and a shown/total denominator

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — infect_value_returned (22)

Reason:
RIPR-SPEC-0197 (#4478) merged with main: the test's assert_eq pins the free owner's whole return value on its unconditional tail, so the return_value discriminator is confirmed (weakly_exposed to exposed); rendered in main's #4520 exposure-word and Evidence-line format

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — infect_value_returned (23)

Reason:
RIPR-SPEC-0002: issue #5996 routes finding locations through the shared workspace-relative owner (analysis::finding_location_text); the fixture-input root prefix (fixtures/<name>/input/...) no longer appears in check.json/human location fields, matching the root-relative form the LSP and MCP surfaces already emitted. The three inherited config_identity drifts in wrapper_seam_callee_call_attribution reproduce on the base and are not part of this blessing.

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — infect_value_returned (24)

Reason:
RIPR-SPEC-0002: issue #5996 routes finding locations through the shared workspace-relative owner (analysis::finding_location_text); the fixture-input root prefix (fixtures/<name>/input/...) no longer appears in check.json/human location fields, matching the root-relative form the LSP and MCP surfaces already emitted.
RIPR-SPEC-0045: the Rust producer now populates Finding.canonical_gap and canonical_gap_id (#5268) with the gap:rust identity shape; additive output members only - golden-drift.json shows zero semantic flips (no added/removed findings, no class/oracle/stop-reason changes) across all 388 drifted surfaces

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — infect_value_returned (25)

Reason:
RIPR-SPEC-0002: merge of origin/main (#5268 canonical_gap for Rust and sibling updates) onto the #5996 workspace-relative location owner — expected files regenerate through the merged tree

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — infect_value_returned (26)

Reason:
RIPR-SPEC-0116: the check drill-in binds --root to the resolved repository (#3948); goldens carry the <cwd>/ placeholder

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — infect_value_returned (27)

Reason:
RIPR-SPEC-0003: #7477 gives reason-specific uncertainty-resolution actions without verdict-change promises or unsupported deep/fixture-config routes; classifications, evidence, and decidable guidance unchanged.

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — infect_value_returned (28)

Reason:
RIPR-SPEC-0003: #7477 conditional assertion inspection and actual configured runner guidance; whole JSON evidence and classifications independently preserved.

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — infect_value_returned (29)

Reason:
RIPR-SPEC-0002: re-bless human render copy/grammar fixes #7755 (double-colon labels), #7752 (a/an oracle articles), #7756 (trailing-period rule); formatting-only drift

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — infect_value_returned (30)

Reason:
RIPR-SPEC-0001: output contract changed - 7798 collapse tautological unknown-sink flow row when sink text restates the kind label

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — infect_value_returned (31)

Reason:
RIPR-SPEC-0122: default human output speaks plain language (#8165)

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — infect_value_returned (32)

Reason:
RIPR-SPEC-0122: #8729 names the repair-route refusal on the bounded check drill-down

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — infect_value_returned (33)

Reason:
RIPR-SPEC-0224: ungraded oracle reads '<kind> oracle, not graded against this probe' (#8388)

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — infect_value_returned (34)

Reason:
RIPR-SPEC-0122: Start-here selection ranks a decisive production probe above a same-owner unknown probe (#9346)

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — infect_value_returned (35)

Reason:
RIPR-SPEC-0122: independent let-line unknown in score is no longer shadowed by the decisive return-value probe on a different changed line (#9346 review)

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — infect_value_returned (36)

Reason:
RIPR-SPEC-0122: explain bounded Evidence stage and state meanings for #9373 item 1; retain full-human and JSON contracts

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — infect_value_returned (37)

Reason:
RIPR-SPEC-0122: #9373 item 1 review repair; missing discriminators include absent assertions as well as inputs

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — infect_value_returned (38)

Reason:
RIPR-SPEC-0122: #9373 item 1 observation-gloss repair; report independent related test/assertion evidence without implying that the changed arm executes.

Operation:
Manual edit: replaced only the observation clause in the existing five-line bounded Evidence legend with `observation = related test/assertion evidence`.

Execution:
Source-only reviewed edit; no native fixture or goldens-bless command executed because local storage admission is unavailable.

Updated:
- `expected/human.txt`

## Pending — infect_value_returned (39)

Reason:
RIPR-SPEC-0122: bounded evidence legend defines the Summary count terms (#9244 item 4)

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — infect_value_returned (40)

Reason:
RIPR-SPEC-0122: state that no seam binds the finding and name the Next step instead of routing back to the gate (#9244)

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — infect_value_returned (41)

Reason:
RIPR-SPEC-0122: define finding, unsuppressed, unknown, base-side and candidate line in the evidence legend (#9244)

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — infect_value_returned (40)

Reason:
RIPR-SPEC-0118 / docs/OUTPUT_SCHEMA.md: #10192 displays hidden finding kind/reason, exact ambiguous seam choices, and evidence-specific unresolved-edge guidance; verdict, stage, identity and oracle fields stay unchanged (independently compared against actual JSON).

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/human.txt`

## Pending — infect_value_returned (42)

Reason:
RIPR-SPEC-0122: plain-language wording for the default and human-full check views (#10691); human text only, check.json unchanged

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — infect_value_returned (43)

Reason:
RIPR-SPEC-0122: #9373 hidden rows name the unknown stage and gloss listed classes

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — infect_value_returned (44)

Reason:
RIPR-SPEC-0122: #10691 plain wording for the default digest's missing-assertion entry and the catch-all change type

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — infect_value_returned (45)

Reason:
RIPR-SPEC-0122 plain wording for the check screen's whole-seam/untied-spot refusals (#11619)

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — infect_value_returned (46)

Reason:
RIPR-SPEC-0118 / #10692: plain wording for seam and discriminator in default check and repair-start text; verdicts, identity and JSON fields unchanged

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — infect_value_returned (47)

Reason:
RIPR-SPEC-0122: explain missing input or assertion honestly

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — infect_value_returned (48)

Reason:
RIPR-SPEC-0122: describe classified spots without implying repair eligibility

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — infect_value_returned (49)

Reason:
RIPR-SPEC-0122: render the missing check in plain language

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — infect_value_returned (50)

Reason:
RIPR-SPEC-0122: drill-in and repair-start command lines carry consumer labels naming their id domain (#12431)

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — infect_value_returned (51)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; human rendering unchanged

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — infect_value_returned (52)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; no test attribution; human rendering unchanged

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — infect_value_returned (53)

Reason:
RIPR-SPEC-0003: the unknown-class next-step hedge is shorter and keeps its runner and may-remain-unknown caveats (#14308)

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — infect_value_returned (54)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/human.txt`

## Pending — infect_value_returned (55)

Reason:
RIPR-SPEC-0096: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/human.txt`

## Pending — infect_value_returned (56)

Reason:
RIPR-SPEC-0096: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless infect_value_returned --reason "..."`

Updated:
- `expected/human.txt`
