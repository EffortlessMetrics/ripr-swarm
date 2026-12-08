# Golden Output Changes

## Pending — observation_unverified_return_value (1)

Reason:
RIPR-SPEC-0094: ReturnValue probe with no token_match now emits weakly_exposed/observation_unverified (was exposed/1.00 via single-assertion escape hatch); initial golden for the escape-hatch proof fixture

Command:
`cargo xtask goldens bless observation_unverified_return_value --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — observation_unverified_return_value (2)

Reason:
bound default human output to start-here triage; human-full preserves exhaustive evidence

Command:
`cargo xtask goldens bless observation_unverified_return_value --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — observation_unverified_return_value (3)

Reason:
#2103: additive changed_files_by_language field and changed_rust_files now Rust-only count

Command:
`cargo xtask goldens bless observation_unverified_return_value --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — observation_unverified_return_value (4)

Reason:
#2567: default human render no longer prints a 'Hidden: 0 lower-priority finding(s) omitted' block when nothing was omitted; the format pointers now sit under a 'More:' heading. Formatting-only drift; no evidence, class, or JSON change.

Command:
`cargo xtask goldens bless observation_unverified_return_value --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — observation_unverified_return_value (5)

Reason:
Issue #2598: default human output now exposes bounded explain and context follow-up commands for the selected finding.

Command:
`cargo xtask goldens bless observation_unverified_return_value --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — observation_unverified_return_value (6)

Reason:
Issue #2659: finding navigation commands now preserve the analyzed root, diff or artifact scope and shell-safe identity.

Command:
`cargo xtask goldens bless observation_unverified_return_value --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — observation_unverified_return_value (7)

Reason:
RIPR-SPEC-0147: publish typed analysis outcome in human and JSON output.

Command:
`cargo xtask goldens bless observation_unverified_return_value --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — observation_unverified_return_value (8)

Reason:
RIPR-SPEC-0147: align fixture outputs with the typed incomplete-outcome and unquoted human outcome contract.

Command:
`cargo xtask goldens bless observation_unverified_return_value --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — observation_unverified_return_value (9)

Reason:
RIPR-SPEC-0023: classification hint added to digest (#2614)

Command:
`cargo xtask goldens bless observation_unverified_return_value --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — observation_unverified_return_value (10)

Reason:
RIPR-SPEC-0151: rebless check JSON for the additive source_currentness field; classifications, stages, confidence, counts, and recorded coordinates remain unchanged.

Command:
`cargo xtask goldens bless observation_unverified_return_value --reason "..."`

Updated:
- `expected/check.json`

## Pending — observation_unverified_return_value (11)

Reason:
RIPR-SPEC-0160: the additive git_candidate_subject identity field (null for ordinary runs) in the check JSON identity block

Command:
`cargo xtask goldens bless observation_unverified_return_value --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — observation_unverified_return_value (12)

Reason:
RIPR-SPEC-0001: #3161 PR-B production witness gate upgrades complete direct-flow propagate evidence and fails incomplete flows closed

Command:
`cargo xtask goldens bless observation_unverified_return_value --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — observation_unverified_return_value (13)

Reason:
RIPR-SPEC-0084: CheckInput default base is now None (was origin/main); --diff fixture envelopes honestly omit the inapplicable top-level base and record base_revision null. Only base/base_revision changed; findings, counts, and input_identity byte-identical.

Command:
`cargo xtask goldens bless observation_unverified_return_value --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — observation_unverified_return_value (14)

Reason:
RIPR-SPEC-0122: bounded human check output leads the exposure line with the plain word the summary uses (weak, no path, unknown) before the schema value

Command:
`cargo xtask goldens bless observation_unverified_return_value --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — observation_unverified_return_value (15)

Reason:
RIPR-SPEC-0122: the analysis outcome and state lines lead with plain words; the id stays in parentheses

Command:
`cargo xtask goldens bless observation_unverified_return_value --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — observation_unverified_return_value (16)

Reason:
#4324 / RIPR-SPEC-0122: the bounded digest names all five stage states on one compact Evidence line (reach, infection, propagation, observation, discriminator) instead of letting the positional 2-line detail window hide the decisive stages behind a bare count; the detail window keeps its two lines and the remainder line now reads `N more detail line(s) in --format human-full`. JSON output is unchanged.

Command:
`cargo xtask goldens bless observation_unverified_return_value --reason "..."`

Updated:
- `expected/human.txt`

## Pending — observation_unverified_return_value (17)

Reason:
RIPR-SPEC-0122: #4322 summary header names all seven classes with canonical tokens and a shown/total denominator

Command:
`cargo xtask goldens bless observation_unverified_return_value --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
## Pending — observation_unverified_return_value (18)

Reason:
RIPR-SPEC-0122: check names the one-step ripr agent stub route for Rust value gaps (#5355)

Command:
`cargo xtask goldens bless observation_unverified_return_value --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
## Pending — observation_unverified_return_value (19)

Reason:
RIPR-SPEC-0224: related tests ripr examined stay listed and each names why it misses the change (#5344); verdicts unchanged

Command:
`cargo xtask goldens bless observation_unverified_return_value --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — observation_unverified_return_value (20)

Reason:
RIPR-SPEC-0002: issue #5996 routes finding locations through the shared workspace-relative owner (analysis::finding_location_text); the fixture-input root prefix (fixtures/<name>/input/...) no longer appears in check.json/human location fields, matching the root-relative form the LSP and MCP surfaces already emitted. The three inherited config_identity drifts in wrapper_seam_callee_call_attribution reproduce on the base and are not part of this blessing.

Command:
`cargo xtask goldens bless observation_unverified_return_value --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — observation_unverified_return_value (21)

Reason:
RIPR-SPEC-0002: issue #5996 routes finding locations through the shared workspace-relative owner (analysis::finding_location_text); the fixture-input root prefix (fixtures/<name>/input/...) no longer appears in check.json/human location fields, matching the root-relative form the LSP and MCP surfaces already emitted.
RIPR-SPEC-0045: the Rust producer now populates Finding.canonical_gap and canonical_gap_id (#5268) with the gap:rust identity shape; additive output members only - golden-drift.json shows zero semantic flips (no added/removed findings, no class/oracle/stop-reason changes) across all 388 drifted surfaces

Command:
`cargo xtask goldens bless observation_unverified_return_value --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — observation_unverified_return_value (22)

Reason:
RIPR-SPEC-0002: merge of origin/main (#5268 canonical_gap for Rust and sibling updates) onto the #5996 workspace-relative location owner — expected files regenerate through the merged tree

Command:
`cargo xtask goldens bless observation_unverified_return_value --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — observation_unverified_return_value (23)

Reason:
RIPR-SPEC-0116: the check drill-in binds --root to the resolved repository (#3948); goldens carry the <cwd>/ placeholder

Command:
`cargo xtask goldens bless observation_unverified_return_value --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — observation_unverified_return_value (24)

Reason:
RIPR-SPEC-0122 #5471: stub route printed only when the resolver yields a stub, with --kind; refusal or nothing otherwise (merge re-bless)

Command:
`cargo xtask goldens bless observation_unverified_return_value --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — observation_unverified_return_value (25)

Reason:
RIPR-SPEC-0002: re-bless human render copy/grammar fixes #7755 (double-colon labels), #7752 (a/an oracle articles), #7756 (trailing-period rule); formatting-only drift

Command:
`cargo xtask goldens bless observation_unverified_return_value --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — observation_unverified_return_value (26)

Reason:
RIPR-SPEC-0122: default human output speaks plain language (#8165)

Command:
`cargo xtask goldens bless observation_unverified_return_value --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — observation_unverified_return_value (27)

Reason:
RIPR-SPEC-0122: #8729 names the repair-route refusal on the bounded check drill-down

Command:
`cargo xtask goldens bless observation_unverified_return_value --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — observation_unverified_return_value (28)

Reason:
RIPR-SPEC-0122: route-not-ready refusal names its missing evidence (#9604 batch C)

Command:
`cargo xtask goldens bless observation_unverified_return_value --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — observation_unverified_return_value (29)

Reason:
RIPR-SPEC-0122: explain bounded Evidence stage and state meanings for #9373 item 1; retain full-human and JSON contracts

Command:
`cargo xtask goldens bless observation_unverified_return_value --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — observation_unverified_return_value (30)

Reason:
RIPR-SPEC-0122: #9373 item 1 review repair; missing discriminators include absent assertions as well as inputs

Command:
`cargo xtask goldens bless observation_unverified_return_value --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — observation_unverified_return_value (31)

Reason:
RIPR-SPEC-0122: #9373 item 1 observation-gloss repair; report independent related test/assertion evidence without implying that the changed arm executes.

Operation:
Manual edit: replaced only the observation clause in the existing five-line bounded Evidence legend with `observation = related test/assertion evidence`.

Execution:
Source-only reviewed edit; no native fixture or goldens-bless command executed because local storage admission is unavailable.

Updated:
- `expected/human.txt`

## Pending — observation_unverified_return_value (32)

Reason:
RIPR-SPEC-0122: bounded evidence legend defines the Summary count terms (#9244 item 4)

Command:
`cargo xtask goldens bless observation_unverified_return_value --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — observation_unverified_return_value (33)

Reason:
RIPR-SPEC-0122: state the missing evidence and the rerun for a not-ready repair route instead of routing back to the gate (#9244)

Command:
`cargo xtask goldens bless observation_unverified_return_value --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — observation_unverified_return_value (34)

Reason:
RIPR-SPEC-0122: define finding, unsuppressed, unknown, base-side and candidate line in the evidence legend (#9244)

Command:
`cargo xtask goldens bless observation_unverified_return_value --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — observation_unverified_return_value (35)

Reason:
RIPR-SPEC-0122: plain-language repair-route refusal names the missing evidence without internal fact codes (#10644)

Command:
`cargo xtask goldens bless observation_unverified_return_value --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — observation_unverified_return_value (36)

Reason:
RIPR-SPEC-0122: plain-language wording for the default and human-full check views (#10691); human text only, check.json unchanged

Command:
`cargo xtask goldens bless observation_unverified_return_value --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — observation_unverified_return_value (37)

Reason:
RIPR-SPEC-0122: #10701 a weak assertion on a changed return value or error with a direct caller test now reaches a repair start

Command:
`cargo xtask goldens bless observation_unverified_return_value --reason "..."`

Updated:
- `expected/human.txt`

## Pending — observation_unverified_return_value (38)

Reason:
RIPR-SPEC-0197: #10916 relational sibling downgrade now fires for this fixture; infection reads weak (0.84) with the truth-value summary instead of yes (0.92)

Command:
`cargo xtask goldens bless observation_unverified_return_value --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — observation_unverified_return_value (39)

Reason:
RIPR-SPEC-0122: #10691 plain wording for the default digest's missing-assertion entry and the catch-all change type

Command:
`cargo xtask goldens bless observation_unverified_return_value --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — observation_unverified_return_value (40)

Reason:
RIPR-SPEC-0118 / #10692: plain wording for seam and discriminator in default check and repair-start text; verdicts, identity and JSON fields unchanged

Command:
`cargo xtask goldens bless observation_unverified_return_value --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — observation_unverified_return_value (41)

Reason:
RIPR-SPEC-0122: explain missing input or assertion honestly

Command:
`cargo xtask goldens bless observation_unverified_return_value --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — observation_unverified_return_value (42)

Reason:
RIPR-SPEC-0122: render the missing check in plain language

Command:
`cargo xtask goldens bless observation_unverified_return_value --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — observation_unverified_return_value (43)

Reason:
RIPR-SPEC-0122: drill-in and repair-start command lines carry consumer labels naming their id domain (#12431)

Command:
`cargo xtask goldens bless observation_unverified_return_value --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — observation_unverified_return_value (44)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; human rendering unchanged

Command:
`cargo xtask goldens bless observation_unverified_return_value --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — observation_unverified_return_value (45)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; no test attribution; human rendering unchanged

Command:
`cargo xtask goldens bless observation_unverified_return_value --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — observation_unverified_return_value (46)

Reason:
RIPR-SPEC-0122: the top-gap Safe next action points at the Next step the digest prints (#14173)

Command:
`cargo xtask goldens bless observation_unverified_return_value --reason "..."`

Updated:
- `expected/human.txt`

## Pending — observation_unverified_return_value (47)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless observation_unverified_return_value --reason "..."`

Updated:
- `expected/human.txt`

## Pending — observation_unverified_return_value (48)

Reason:
RIPR-SPEC-0318: the fixture input root sits below the checkout's Git top-level, where the repair attempt refuses, so check names the top-level instead of printing a start (#16428, #16498)

Command:
`cargo xtask goldens bless observation_unverified_return_value --reason "..."`

Updated:
- `expected/human.txt`

## Pending — observation_unverified_return_value (49)

Reason:
RIPR-SPEC-0094: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless observation_unverified_return_value --reason "..."`

Updated:
- `expected/human.txt`

## Pending — observation_unverified_return_value (50)

Reason:
RIPR-SPEC-0094: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless observation_unverified_return_value --reason "..."`

Updated:
- `expected/human.txt`
