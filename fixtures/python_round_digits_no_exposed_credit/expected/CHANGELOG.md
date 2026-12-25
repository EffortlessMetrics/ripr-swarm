# Golden Output Changes

## Pending — python_round_digits_no_exposed_credit (1)

Reason:
RIPR-SPEC-0028: a round digit count edit whose related calls stay within the smaller count reads weakly_exposed (#16203)

Command:
`cargo xtask goldens bless python_round_digits_no_exposed_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_round_digits_no_exposed_credit (2)

Reason:
RIPR-SPEC-0028: the call-variant gate's messages say only that no related call is seen to pass the separating input

Command:
`cargo xtask goldens bless python_round_digits_no_exposed_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_round_digits_no_exposed_credit (3)

Reason:
RIPR-SPEC-0028: #16203 the missing check names a value the two counts round differently, with an example the rule finds

Command:
`cargo xtask goldens bless python_round_digits_no_exposed_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_round_digits_no_exposed_credit (4)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless python_round_digits_no_exposed_credit --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_round_digits_no_exposed_credit (5)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless python_round_digits_no_exposed_credit --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_round_digits_no_exposed_credit (6)

Reason:
RIPR-SPEC-0028: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless python_round_digits_no_exposed_credit --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_round_digits_no_exposed_credit (7)

Reason:
RIPR-SPEC-0122: a patch-only (--diff, no --base) check names the missing base as the reason no gap-bound repair start is offered, instead of the Rust-only seam inventory or an incomplete packet (#17363)

Command:
`cargo xtask goldens bless python_round_digits_no_exposed_credit --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_round_digits_no_exposed_credit (8)

Reason:
RIPR-SPEC-0122: Python verify confidence moves outside the executable Bash command for #17363.

Operation:
Scoped mechanical transformation of only the retired verify-confidence line; unrelated active wording migrations were not swept.

Updated:
- `expected/human.txt`
- `expected/human-full.txt`
