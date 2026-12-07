# Golden Output Changes

## Pending — ts_typeof_arms_diverge (1)

Reason:
RIPR-SPEC-0027: a typeof guard is judged on the branch each asserted input takes before and after the edit; converging arms withhold exposed and a kind-name edit credits an input of the old or new kind (#12296)

Command:
`cargo xtask goldens bless ts_typeof_arms_diverge --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_typeof_arms_diverge (2)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; human rendering unchanged

Command:
`cargo xtask goldens bless ts_typeof_arms_diverge --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_typeof_arms_diverge (3)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; no test attribution; human rendering unchanged

Command:
`cargo xtask goldens bless ts_typeof_arms_diverge --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — ts_typeof_arms_diverge (4)

Reason:
RIPR-SPEC-0122: one blank line, not two, separates the More block from a trailing Note (#14318)

Command:
`cargo xtask goldens bless ts_typeof_arms_diverge --reason "..."`

Updated:
- `expected/human.txt`

## Pending — ts_typeof_arms_diverge (5)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless ts_typeof_arms_diverge --reason "..."`

Updated:
- `expected/human.txt`

## Pending — ts_typeof_arms_diverge (6)

Reason:
RIPR-SPEC-0027: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge e38fcc5615e033a138a8ac1383232c29258a6900; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47789628079); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge e38fcc56

Command:
`cargo xtask goldens bless ts_typeof_arms_diverge --reason "..."`

Updated:
- `expected/human.txt`
