# Golden Output Changes

## Pending — rust_computed_return_tail_crate_qualified (1)

Reason:
RIPR-SPEC-0443: an own-crate qualified exact pin on a reached computed tail is read as the bare owner call; a rebound crate name is not (#13037)

Command:
`cargo xtask goldens bless rust_computed_return_tail_crate_qualified --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_computed_return_tail_crate_qualified (2)

Reason:
RIPR-SPEC-0443: add the human-full projection for the crate-qualified pin cases (#13037)

Command:
`cargo xtask goldens bless rust_computed_return_tail_crate_qualified --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — rust_computed_return_tail_crate_qualified (3)

Reason:
RIPR-SPEC-0122: #15313 Summary names shared candidate lines and says No test gap when State reads no test gap found

Command:
`cargo xtask goldens bless rust_computed_return_tail_crate_qualified --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_computed_return_tail_crate_qualified (4)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless rust_computed_return_tail_crate_qualified --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_computed_return_tail_crate_qualified (5)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless rust_computed_return_tail_crate_qualified --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — rust_computed_return_tail_crate_qualified (6)

Reason:
RIPR-SPEC-0443: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 4eb64309561a980b9bb7204482f30b32552b1d0c; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47607298989); note: Evidence legend prints once after the top finding (DX default-output layout); re-dispatch on merged-main head

Command:
`cargo xtask goldens bless rust_computed_return_tail_crate_qualified --reason "..."`

Updated:
- `expected/human.txt`
