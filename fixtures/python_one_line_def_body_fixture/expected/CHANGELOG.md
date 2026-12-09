# Golden Output Changes

## Pending — python_one_line_def_body_fixture (1)

Reason:
RIPR-SPEC-0238 and RIPR-SPEC-0108: a one-line def body uses its fixture, so the boundary stays static_unknown (#10685)

Command:
`cargo xtask goldens bless python_one_line_def_body_fixture --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_one_line_def_body_fixture (2)

Reason:
RIPR-SPEC-0122: plain-language wording for the default and human-full check views (#10691); human text only, check.json unchanged

Command:
`cargo xtask goldens bless python_one_line_def_body_fixture --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_one_line_def_body_fixture (3)

Reason:
RIPR-SPEC-0238: name the blocking pytest fixture in Why unknown (#10979)

Command:
`cargo xtask goldens bless python_one_line_def_body_fixture --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_one_line_def_body_fixture (4)

Reason:
RIPR-SPEC-0122: no-gap-ID refusal wording re-blessed now that the goldens gate compares it verbatim (#12003)

Command:
`cargo xtask goldens bless python_one_line_def_body_fixture --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_one_line_def_body_fixture (5)

Reason:
RIPR-SPEC-0182: Python finding ids move to the versioned v1- namespace (#11368); classification and finding count unchanged; fixture diff and input made consistent so source context is verifiable

Command:
`cargo xtask goldens bless python_one_line_def_body_fixture --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_one_line_def_body_fixture (6)

Reason:
RIPR-SPEC-0118 / #10692: plain wording for seam and discriminator in default check and repair-start text; verdicts, identity and JSON fields unchanged

Command:
`cargo xtask goldens bless python_one_line_def_body_fixture --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_one_line_def_body_fixture (7)

Reason:
RIPR-SPEC-0122: explain missing input or assertion honestly

Command:
`cargo xtask goldens bless python_one_line_def_body_fixture --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_one_line_def_body_fixture (8)

Reason:
RIPR-SPEC-0122: drill-in and repair-start command lines carry consumer labels naming their id domain (#12431)

Command:
`cargo xtask goldens bless python_one_line_def_body_fixture --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_one_line_def_body_fixture (9)

Reason:
RIPR-SPEC-0026: Python preview findings carry per-finding confidence_basis (#12419)

Command:
`cargo xtask goldens bless python_one_line_def_body_fixture --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_one_line_def_body_fixture (10)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; human rendering unchanged

Command:
`cargo xtask goldens bless python_one_line_def_body_fixture --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_one_line_def_body_fixture (11)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; no test attribution; human rendering unchanged

Command:
`cargo xtask goldens bless python_one_line_def_body_fixture --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_one_line_def_body_fixture (12)

Reason:
RIPR-SPEC-0122: one blank line, not two, separates the More block from a trailing Note (#14318)

Command:
`cargo xtask goldens bless python_one_line_def_body_fixture --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_one_line_def_body_fixture (13)

Reason:
human-full: one blank line, not two, separates the last finding from a trailing Note (#14318)

Command:
`cargo xtask goldens bless python_one_line_def_body_fixture --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_one_line_def_body_fixture (14)

Reason:
RIPR-SPEC-0238: explain the unresolved fixture input and expected value in plain language (#14846)

Command:
`cargo xtask goldens bless python_one_line_def_body_fixture --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_one_line_def_body_fixture (15)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless python_one_line_def_body_fixture --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_one_line_def_body_fixture (16)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless python_one_line_def_body_fixture --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_one_line_def_body_fixture (17)

Reason:
RIPR-SPEC-0311: Python preview findings without a canonical gap name the packet state and Safe next action instead of claiming no gap ID (#17046)

Command:
`cargo xtask goldens bless python_one_line_def_body_fixture --reason "RIPR-SPEC-0311: Python preview findings without a canonical gap name the packet state and Safe next action instead of claiming no gap ID (#17046)"`

Updated:
- `expected/human.txt`

## Pending — python_one_line_def_body_fixture (18)

Reason:
RIPR-SPEC-0238: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless python_one_line_def_body_fixture --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_one_line_def_body_fixture (19)

Reason:
RIPR-SPEC-0238: formatting-only re-bless; human text names a static limitation in plain words instead of its wire token

Command:
`cargo xtask goldens bless python_one_line_def_body_fixture --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_one_line_def_body_fixture (20)

Reason:
RIPR-SPEC-0238: hosted formatting-only re-bless (renderer prose drift; PR #18418 merge 634b9c34baee15240a139d092bfe5d2d0cb2cc12; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/48418678811); note: RIPR-SPEC-0122: print the selected preview verdict on the first State line

Command:
`cargo xtask goldens bless python_one_line_def_body_fixture --reason "..."`

Updated:
- `expected/human.txt`
