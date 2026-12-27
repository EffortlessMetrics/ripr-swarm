# Golden Output Changes

## Pending — match_arm_proximity_confirmation_not_credited (1)

Reason:
RIPR-SPEC-0094: a same-file test that names a match arm's variant, and calls nothing reaching the owner, cannot confirm the arm while another related test reaches the owner (#6297)

Command:
`cargo xtask goldens bless match_arm_proximity_confirmation_not_credited --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_proximity_confirmation_not_credited (2)

Reason:
RIPR-SPEC-0094: fixture patch trailing blank context line removed (#6297); input identity only

Command:
`cargo xtask goldens bless match_arm_proximity_confirmation_not_credited --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_proximity_confirmation_not_credited (3)

Reason:
RIPR-SPEC-0002: issue #5996 routes finding locations through the shared workspace-relative owner (analysis::finding_location_text); the fixture-input root prefix (fixtures/<name>/input/...) no longer appears in check.json/human location fields, matching the root-relative form the LSP and MCP surfaces already emitted.
RIPR-SPEC-0045: the Rust producer now populates Finding.canonical_gap and canonical_gap_id (#5268) with the gap:rust identity shape; additive output members only - golden-drift.json shows zero semantic flips (no added/removed findings, no class/oracle/stop-reason changes) across all 388 drifted surfaces

Command:
`cargo xtask goldens bless match_arm_proximity_confirmation_not_credited --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_proximity_confirmation_not_credited (4)

Reason:
RIPR-SPEC-0002: merge of origin/main (#5268 canonical_gap for Rust and sibling updates) onto the #5996 workspace-relative location owner — expected files regenerate through the merged tree

Command:
`cargo xtask goldens bless match_arm_proximity_confirmation_not_credited --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_proximity_confirmation_not_credited (5)

Reason:
RIPR-SPEC-0116: the check drill-in binds --root to the resolved repository (#3948); goldens carry the <cwd>/ placeholder

Command:
`cargo xtask goldens bless match_arm_proximity_confirmation_not_credited --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_proximity_confirmation_not_credited (6)

Reason:
RIPR-SPEC-0122 #5471: stub route printed only when the resolver yields a stub, with --kind; refusal or nothing otherwise (merge re-bless)

Command:
`cargo xtask goldens bless match_arm_proximity_confirmation_not_credited --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_proximity_confirmation_not_credited (7)

Reason:
RIPR-SPEC-0002: re-bless human render copy/grammar fixes #7755 (double-colon labels), #7752 (a/an oracle articles), #7756 (trailing-period rule); formatting-only drift

Command:
`cargo xtask goldens bless match_arm_proximity_confirmation_not_credited --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_proximity_confirmation_not_credited (8)

Reason:
RIPR-SPEC-0122: default human output speaks plain language (#8165)

Command:
`cargo xtask goldens bless match_arm_proximity_confirmation_not_credited --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_proximity_confirmation_not_credited (9)

Reason:
RIPR-SPEC-0002: #8386 drop a bare unwrap/expect setup row listed beside the same test's real assertion row; classification unchanged

Command:
`cargo xtask goldens bless match_arm_proximity_confirmation_not_credited --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_proximity_confirmation_not_credited (10)

Reason:
RIPR-SPEC-0122: #8729 names the repair-route refusal on the bounded check drill-down

Command:
`cargo xtask goldens bless match_arm_proximity_confirmation_not_credited --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_proximity_confirmation_not_credited (11)

Reason:
RIPR-SPEC-0001: diff-check reach evidence names only tests whose relation establishes reach (#9033)

Command:
`cargo xtask goldens bless match_arm_proximity_confirmation_not_credited --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_proximity_confirmation_not_credited (12)

Reason:
RIPR-SPEC-0122: human output drops the observation_unverified token

Command:
`cargo xtask goldens bless match_arm_proximity_confirmation_not_credited --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_proximity_confirmation_not_credited (13)

Reason:
RIPR-SPEC-0122: explain bounded Evidence stage and state meanings for #9373 item 1; retain full-human and JSON contracts

Command:
`cargo xtask goldens bless match_arm_proximity_confirmation_not_credited --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_proximity_confirmation_not_credited (14)

Reason:
RIPR-SPEC-0122: #9373 item 1 review repair; missing discriminators include absent assertions as well as inputs

Command:
`cargo xtask goldens bless match_arm_proximity_confirmation_not_credited --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_proximity_confirmation_not_credited (15)

Reason:
RIPR-SPEC-0122: #9373 item 1 observation-gloss repair; report independent related test/assertion evidence without implying that the changed arm executes.

Operation:
Manual edit: replaced only the observation clause in the existing five-line bounded Evidence legend with `observation = related test/assertion evidence`.

Execution:
Source-only reviewed edit; no native fixture or goldens-bless command executed because local storage admission is unavailable.

Updated:
- `expected/human.txt`

## Pending — match_arm_proximity_confirmation_not_credited (16)

Reason:
RIPR-SPEC-0122: a head-only match-arm after row tells the reader to open the arm at its head line to read the new body (#9244)

Command:
`cargo xtask goldens bless match_arm_proximity_confirmation_not_credited --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_proximity_confirmation_not_credited (17)

Reason:
RIPR-SPEC-0122: bounded evidence legend defines the Summary count terms (#9244 item 4)

Command:
`cargo xtask goldens bless match_arm_proximity_confirmation_not_credited --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_proximity_confirmation_not_credited (18)

Reason:
RIPR-SPEC-0122: state that no seam binds the finding and name the Next step instead of routing back to the gate (#9244)

Command:
`cargo xtask goldens bless match_arm_proximity_confirmation_not_credited --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_proximity_confirmation_not_credited (19)

Reason:
RIPR-SPEC-0122: define finding, unsuppressed, unknown, base-side and candidate line in the evidence legend (#9244)

Command:
`cargo xtask goldens bless match_arm_proximity_confirmation_not_credited --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_proximity_confirmation_not_credited (20)

Reason:
RIPR-SPEC-0122: plain-language wording for the default and human-full check views (#10691); human text only, check.json unchanged

Command:
`cargo xtask goldens bless match_arm_proximity_confirmation_not_credited --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_proximity_confirmation_not_credited (21)

Reason:
RIPR-SPEC-0122: #10691 plain wording for the default digest's missing-assertion entry and the catch-all change type

Command:
`cargo xtask goldens bless match_arm_proximity_confirmation_not_credited --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_proximity_confirmation_not_credited (22)

Reason:
RIPR-SPEC-0122 plain wording for the check screen's whole-seam/untied-spot refusals (#11619)

Command:
`cargo xtask goldens bless match_arm_proximity_confirmation_not_credited --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_proximity_confirmation_not_credited (23)

Reason:
RIPR-SPEC-0118 / #10692: plain wording for seam and discriminator in default check and repair-start text; verdicts, identity and JSON fields unchanged

Command:
`cargo xtask goldens bless match_arm_proximity_confirmation_not_credited --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_proximity_confirmation_not_credited (24)

Reason:
RIPR-SPEC-0122: explain missing input or assertion honestly

Command:
`cargo xtask goldens bless match_arm_proximity_confirmation_not_credited --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_proximity_confirmation_not_credited (25)

Reason:
RIPR-SPEC-0122: render the missing check in plain language

Command:
`cargo xtask goldens bless match_arm_proximity_confirmation_not_credited --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_proximity_confirmation_not_credited (26)

Reason:
RIPR-SPEC-0122: drill-in and repair-start command lines carry consumer labels naming their id domain (#12431)

Command:
`cargo xtask goldens bless match_arm_proximity_confirmation_not_credited --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_proximity_confirmation_not_credited (27)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; human rendering unchanged

Command:
`cargo xtask goldens bless match_arm_proximity_confirmation_not_credited --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_proximity_confirmation_not_credited (28)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; no test attribution; human rendering unchanged

Command:
`cargo xtask goldens bless match_arm_proximity_confirmation_not_credited --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_proximity_confirmation_not_credited (29)

Reason:
RIPR-SPEC-0001: head-only match-arm rows and their propagation sink name the arm's same-line result (#14420)

Command:
`cargo xtask goldens bless match_arm_proximity_confirmation_not_credited --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_proximity_confirmation_not_credited (30)

Reason:
RIPR-SPEC-0122: the top-gap Safe next action points at the Next step the digest prints (#14173)

Command:
`cargo xtask goldens bless match_arm_proximity_confirmation_not_credited --reason "..."`

Updated:
- `expected/human.txt`

## Pending — match_arm_proximity_confirmation_not_credited (31)

Reason:
RIPR-SPEC-0259: #13037 amendment, a weak finding whose related test already asserts an exact value names the unestablished link instead of the strengthen template; static class unchanged

Command:
`cargo xtask goldens bless match_arm_proximity_confirmation_not_credited --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_proximity_confirmation_not_credited (32)

Reason:
RIPR-SPEC-0259: #13037 review repair, the match_arm and field_construction exact-oracle steps add an if-it-does branch naming the unconfirmed observation link; static class unchanged

Command:
`cargo xtask goldens bless match_arm_proximity_confirmation_not_credited --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_proximity_confirmation_not_credited (33)

Reason:
RIPR-SPEC-0259: #13037 review repair, the match_arm exact-oracle step names an arm whose result is replaced before the assertion; static class unchanged

Command:
`cargo xtask goldens bless match_arm_proximity_confirmation_not_credited --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — match_arm_proximity_confirmation_not_credited (34)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless match_arm_proximity_confirmation_not_credited --reason "..."`

Updated:
- `expected/human.txt`

## Pending — match_arm_proximity_confirmation_not_credited (35)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless match_arm_proximity_confirmation_not_credited --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — match_arm_proximity_confirmation_not_credited (36)

Reason:
RIPR-SPEC-0224: project the selected related-test observer or disclose that no eligible row identifies one (#15347).

Command:
`cargo xtask goldens bless match_arm_proximity_confirmation_not_credited --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_proximity_confirmation_not_credited (37)

Reason:
RIPR-SPEC-0094: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless match_arm_proximity_confirmation_not_credited --reason "..."`

Updated:
- `expected/human.txt`

## Pending — match_arm_proximity_confirmation_not_credited (38)

Reason:
RIPR-SPEC-0311: untied-spot count retained when match-arm owner identity is unestablished (#12241)(#16016)

Command:
`cargo xtask goldens bless match_arm_proximity_confirmation_not_credited --reason "..."`

Updated:
- `expected/human.txt`

## Pending — match_arm_proximity_confirmation_not_credited (39)

Reason:
RIPR-SPEC-0122: the imported bounded match-arm owner receipt withholds a repair start when the producer does not establish owner identity (#11515); the classification rows are unchanged

Command:
`cargo xtask goldens bless match_arm_proximity_confirmation_not_credited --reason "..."`

Updated:
- `expected/human.txt`
