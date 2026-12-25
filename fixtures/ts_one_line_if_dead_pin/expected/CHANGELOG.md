# Golden Output Changes

## Pending — ts_one_line_if_dead_pin (1)

Reason:
RIPR-SPEC-0027: new fixture for a dead pin at the boundary of a one-line changed if (#10776); the scan read the enclosing block's returns and called the pin live

Command:
`cargo xtask goldens bless ts_one_line_if_dead_pin --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_one_line_if_dead_pin (2)

Reason:
RIPR-SPEC-0122: plain-language wording for the default and human-full check views (#10691); human text only, check.json unchanged

Command:
`cargo xtask goldens bless ts_one_line_if_dead_pin --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_one_line_if_dead_pin (3)

Reason:
RIPR-SPEC-0088: TypeScript preview check JSON states top-level canonical_gap_id (#10709)

Command:
`cargo xtask goldens bless ts_one_line_if_dead_pin --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_one_line_if_dead_pin (4)

Reason:
RIPR-SPEC-0026: additive confidence_basis and Why capped line for TypeScript/JavaScript preview findings (#10700)

Command:
`cargo xtask goldens bless ts_one_line_if_dead_pin --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_one_line_if_dead_pin (5)

Reason:
RIPR-SPEC-0122: #11229 script-file ObservationUnconfirmed wording names the preview adapter (wording only; verdict and credit unchanged)

Command:
`cargo xtask goldens bless ts_one_line_if_dead_pin --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_one_line_if_dead_pin (6)

Reason:
RIPR-SPEC-0122: script unconfirmed-observation wording names the changed behavior, not a branch

Command:
`cargo xtask goldens bless ts_one_line_if_dead_pin --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_one_line_if_dead_pin (7)

Reason:
RIPR-SPEC-0122: script unconfirmed-observation wording says the adapter cannot confirm observation, not reach

Command:
`cargo xtask goldens bless ts_one_line_if_dead_pin --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_one_line_if_dead_pin (8)

Reason:
RIPR-SPEC-0122: script unconfirmed-observation wording states the adapter could not confirm observation without a causal claim

Command:
`cargo xtask goldens bless ts_one_line_if_dead_pin --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_one_line_if_dead_pin (9)

Reason:
RIPR-SPEC-0122: no-gap-ID refusal wording re-blessed now that the goldens gate compares it verbatim (#12003)

Command:
`cargo xtask goldens bless ts_one_line_if_dead_pin --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_one_line_if_dead_pin (10)

Reason:
RIPR-SPEC-0118 / #10692: plain wording for seam and discriminator in default check and repair-start text; verdicts, identity and JSON fields unchanged

Command:
`cargo xtask goldens bless ts_one_line_if_dead_pin --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_one_line_if_dead_pin (11)

Reason:
RIPR-SPEC-0122: explain missing input or assertion honestly

Command:
`cargo xtask goldens bless ts_one_line_if_dead_pin --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_one_line_if_dead_pin (12)

Reason:
RIPR-SPEC-0122: drill-in and repair-start command lines carry consumer labels naming their id domain (#12431)

Command:
`cargo xtask goldens bless ts_one_line_if_dead_pin --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_one_line_if_dead_pin (13)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; human rendering unchanged

Command:
`cargo xtask goldens bless ts_one_line_if_dead_pin --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_one_line_if_dead_pin (14)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; no test attribution; human rendering unchanged

Command:
`cargo xtask goldens bless ts_one_line_if_dead_pin --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_one_line_if_dead_pin (15)

Reason:
RIPR-SPEC-0122: one blank line, not two, separates the More block from a trailing Note (#14318)

Command:
`cargo xtask goldens bless ts_one_line_if_dead_pin --reason "..."`

Updated:
- `expected/human.txt`

## Pending — ts_one_line_if_dead_pin (16)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless ts_one_line_if_dead_pin --reason "..."`

Updated:
- `expected/human.txt`

## Pending — ts_one_line_if_dead_pin (17)

Reason:
RIPR-SPEC-0311: check names the preview packet state instead of claiming the finding has no gap ID (#16326)

Command:
`cargo xtask goldens bless ts_one_line_if_dead_pin --reason "..."`

Updated:
- `expected/human.txt`

## Pending — ts_one_line_if_dead_pin (18)

Reason:
RIPR-SPEC-0027: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless ts_one_line_if_dead_pin --reason "..."`

Updated:
- `expected/human.txt`

## Pending — ts_one_line_if_dead_pin (19)

Reason:
RIPR-SPEC-0088: one combined re-bless of five reviewed wording changes, so each fixture changes once: the no-related-test headline in plain words (#12907), sentence-separated annotations and static guard wording (#17342), the TypeScript gap id on every surface (#17796), the preview limits line that names no runner (#19729), JavaScript named in the withheld repair-start reason (#17731)

Command:
`cargo xtask goldens bless ts_one_line_if_dead_pin --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
