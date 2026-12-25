# Golden Output Changes

## Pending — rust_tuple_guard_other_branch (1)

Reason:
RIPR-SPEC-0443: the only input wraps 2, so the edited addition guarded by a.0 > 100 is skipped

Command:
`cargo xtask goldens bless rust_tuple_guard_other_branch --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_tuple_guard_other_branch (2)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless rust_tuple_guard_other_branch --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_tuple_guard_other_branch (3)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless rust_tuple_guard_other_branch --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — rust_tuple_guard_other_branch (4)

Reason:
RIPR-SPEC-0443: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless rust_tuple_guard_other_branch --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_tuple_guard_other_branch (5)

Reason:
RIPR-SPEC-0443: #18328 skip-reading summaries now say every related test that can run the owner, since tests linked only by file or name are dropped

Command:
`cargo xtask goldens bless rust_tuple_guard_other_branch --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_tuple_guard_other_branch (6)

Reason:
RIPR-SPEC-0108: history-sync join of public ripr 58944b24 with swarm main f50e3192 keeps the public oracle-identity reading (#17712)

Command:
`cargo xtask goldens bless rust_tuple_guard_other_branch --reason "..."`

Updated:
- `expected/check.json`

## Pending — rust_tuple_guard_other_branch (7)

Reason:
RIPR-SPEC-0001: an assertion that holds the changed function's own value supplies the oracle identity again, as before the public history sync (#17712)

Command:
`cargo xtask goldens bless rust_tuple_guard_other_branch --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
