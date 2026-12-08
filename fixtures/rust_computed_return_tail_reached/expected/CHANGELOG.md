# Golden Output Changes

## Pending — rust_computed_return_tail_reached (1)

Reason:
RIPR-SPEC-0443: a reached computed tail is observed by its exact pin; the other branch's pin is not (#13037)

Command:
`cargo xtask goldens bless rust_computed_return_tail_reached --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_computed_return_tail_reached (2)

Reason:
RIPR-SPEC-0443: add the human-full projection; identity and constant-scope gates (#13037)

Command:
`cargo xtask goldens bless rust_computed_return_tail_reached --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — rust_computed_return_tail_reached (3)

Reason:
RIPR-SPEC-0122: #15313 Summary names shared candidate lines and says No test gap when State reads no test gap found

Command:
`cargo xtask goldens bless rust_computed_return_tail_reached --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_computed_return_tail_reached (4)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless rust_computed_return_tail_reached --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_computed_return_tail_reached (5)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless rust_computed_return_tail_reached --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — rust_computed_return_tail_reached (6)

Reason:
RIPR-SPEC-0443: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless rust_computed_return_tail_reached --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_computed_return_tail_reached (7)

Reason:
RIPR-SPEC-0443: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless rust_computed_return_tail_reached --reason "..."`

Updated:
- `expected/human.txt`
