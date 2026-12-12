# Golden Output Changes

## Pending — match_arm_expected_side_trap (1)

Reason:
RIPR-SPEC-0093: new fixture (#5432) - the only owner call selects Kind::Alpha, so a Kind::Beta token on the expected side no longer confirms the changed Kind::Beta arm

Command:
`cargo xtask goldens bless match_arm_expected_side_trap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_expected_side_trap (2)

Reason:
RIPR-SPEC-0229: selection outranks tokens; the expected-side Kind::Beta token no longer confirms the unselected arm

Command:
`cargo xtask goldens bless match_arm_expected_side_trap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_expected_side_trap (3)

Reason:
RIPR-SPEC-0229 merged with RIPR-SPEC-0224 (#5424): the named unselected arm and weak infection now carry into the examined-test miss reason

Command:
`cargo xtask goldens bless match_arm_expected_side_trap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_expected_side_trap (4)

Reason:
RIPR-SPEC-0229 with RIPR-SPEC-0224: an unselected arm is a missing input (no test input selects the arm), not a missing exact assertion

Command:
`cargo xtask goldens bless match_arm_expected_side_trap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_expected_side_trap (5)

Reason:
RIPR-SPEC-0002: merge of origin/main onto the #5996 workspace-relative location owner — expected files regenerate with main's match-arm verdict updates and the shared root-relative location form (issue #5996)
RIPR-SPEC-0045: combined-tree re-bless after merging #5432/#5638 - the Rust canonical gap members (#5268) join the match-arm verdict re-bless on these fixtures; golden-drift.json shows zero semantic flips

Command:
`cargo xtask goldens bless match_arm_expected_side_trap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_expected_side_trap (6)

Reason:
RIPR-SPEC-0002: merge of origin/main (#5268 canonical_gap for Rust and sibling updates) onto the #5996 workspace-relative location owner — expected files regenerate through the merged tree

Command:
`cargo xtask goldens bless match_arm_expected_side_trap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_expected_side_trap (7)

Reason:
RIPR-SPEC-0116: the check drill-in binds --root to the resolved repository (#3948); goldens carry the <cwd>/ placeholder

Command:
`cargo xtask goldens bless match_arm_expected_side_trap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_expected_side_trap (8)

Reason:
RIPR-SPEC-0122 #5471: stub route printed only when the resolver yields a stub, with --kind; refusal or nothing otherwise (merge re-bless)

Command:
`cargo xtask goldens bless match_arm_expected_side_trap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_expected_side_trap (9)

Reason:
RIPR-SPEC-0002: re-bless human render copy/grammar fixes #7755 (double-colon labels), #7752 (a/an oracle articles), #7756 (trailing-period rule); formatting-only drift

Command:
`cargo xtask goldens bless match_arm_expected_side_trap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_expected_side_trap (10)

Reason:
RIPR-SPEC-0122: default human output speaks plain language (#8165)

Command:
`cargo xtask goldens bless match_arm_expected_side_trap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_expected_side_trap (11)

Reason:
RIPR-SPEC-0122: #8729 names the repair-route refusal on the bounded check drill-down

Command:
`cargo xtask goldens bless match_arm_expected_side_trap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_expected_side_trap (12)

Reason:
RIPR-SPEC-0122: explain bounded Evidence stage and state meanings for #9373 item 1; retain full-human and JSON contracts

Command:
`cargo xtask goldens bless match_arm_expected_side_trap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_expected_side_trap (13)

Reason:
RIPR-SPEC-0122: #9373 item 1 review repair; missing discriminators include absent assertions as well as inputs

Command:
`cargo xtask goldens bless match_arm_expected_side_trap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_expected_side_trap (14)

Reason:
RIPR-SPEC-0122: #9373 item 1 observation-gloss repair; report independent related test/assertion evidence without implying that the changed arm executes.

Operation:
Manual edit: replaced only the observation clause in the existing five-line bounded Evidence legend with `observation = related test/assertion evidence`.

Execution:
Source-only reviewed edit; no native fixture or goldens-bless command executed because local storage admission is unavailable.

Updated:
- `expected/human.txt`

## Pending — match_arm_expected_side_trap (15)

Reason:
RIPR-SPEC-0122: bounded evidence legend defines the Summary count terms (#9244 item 4)

Command:
`cargo xtask goldens bless match_arm_expected_side_trap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_expected_side_trap (16)

Reason:
RIPR-SPEC-0122: state that no seam binds the finding and name the Next step instead of routing back to the gate (#9244)

Command:
`cargo xtask goldens bless match_arm_expected_side_trap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_expected_side_trap (17)

Reason:
RIPR-SPEC-0122: define finding, unsuppressed, unknown, base-side and candidate line in the evidence legend (#9244)

Command:
`cargo xtask goldens bless match_arm_expected_side_trap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_expected_side_trap (18)

Reason:
RIPR-SPEC-0122: plain-language wording for the default and human-full check views (#10691); human text only, check.json unchanged

Command:
`cargo xtask goldens bless match_arm_expected_side_trap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_expected_side_trap (19)

Reason:
RIPR-SPEC-0229: unselected match arm next step asks for a selecting input (#11024)

Command:
`cargo xtask goldens bless match_arm_expected_side_trap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_expected_side_trap (20)

Reason:
RIPR-SPEC-0122 plain wording: non-Rust terminal says spot list / missing check, Python preview next step says missing check (#11619)

Command:
`cargo xtask goldens bless match_arm_expected_side_trap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_expected_side_trap (21)

Reason:
RIPR-SPEC-0118 / #10692: plain wording for seam and discriminator in default check and repair-start text; verdicts, identity and JSON fields unchanged

Command:
`cargo xtask goldens bless match_arm_expected_side_trap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_expected_side_trap (22)

Reason:
RIPR-SPEC-0122: explain missing input or assertion honestly

Command:
`cargo xtask goldens bless match_arm_expected_side_trap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_expected_side_trap (23)

Reason:
RIPR-SPEC-0122: drill-in and repair-start command lines carry consumer labels naming their id domain (#12431)

Command:
`cargo xtask goldens bless match_arm_expected_side_trap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_expected_side_trap (24)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; human rendering unchanged

Command:
`cargo xtask goldens bless match_arm_expected_side_trap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_expected_side_trap (25)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; no test attribution; human rendering unchanged

Command:
`cargo xtask goldens bless match_arm_expected_side_trap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_expected_side_trap (26)

Reason:
RIPR-SPEC-0001: head-only match-arm rows and their propagation sink name the arm's same-line result (#14420)

Command:
`cargo xtask goldens bless match_arm_expected_side_trap --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — match_arm_expected_side_trap (27)

Reason:
RIPR-SPEC-0122: the top-gap Safe next action points at the Next step the digest prints (#14173)

Command:
`cargo xtask goldens bless match_arm_expected_side_trap --reason "..."`

Updated:
- `expected/human.txt`

## Pending — match_arm_expected_side_trap (28)

Reason:
RIPR-SPEC-0229 (#12078): the repo seam reads check's arm selection, so an arm no test input selects is weakly gripped there too and the check-versus-repair conflict advisory becomes the missing-input refusal

Command:
`cargo xtask goldens bless match_arm_expected_side_trap --reason "..."`

Updated:
- `expected/human.txt`

## Pending — match_arm_expected_side_trap (29)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless match_arm_expected_side_trap --reason "..."`

Updated:
- `expected/human.txt`

## Pending — match_arm_expected_side_trap (30)

Reason:
RIPR-SPEC-0229: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless match_arm_expected_side_trap --reason "..."`

Updated:
- `expected/human.txt`

## Pending — match_arm_expected_side_trap (31)

Reason:
RIPR-SPEC-0229: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless match_arm_expected_side_trap --reason "..."`

Updated:
- `expected/human.txt`
