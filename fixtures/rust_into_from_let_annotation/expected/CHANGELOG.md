# Golden Output Changes

## Pending — rust_into_from_let_annotation (1)

Reason:
RIPR-SPEC-0001: an annotated .into() runs the From impl of its target type through the blanket Into (#15277)

Command:
`cargo xtask goldens bless rust_into_from_let_annotation --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_into_from_let_annotation (2)

Reason:
RIPR-SPEC-0001: summary wording from main; no classification change

Command:
`cargo xtask goldens bless rust_into_from_let_annotation --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_into_from_let_annotation (3)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless rust_into_from_let_annotation --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_into_from_let_annotation (4)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless rust_into_from_let_annotation --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — rust_into_from_let_annotation (5)

Reason:
RIPR-SPEC-0001: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless rust_into_from_let_annotation --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_into_from_let_annotation (6)

Reason:
RIPR-SPEC-0108: merge swarm main 4badffabd0 (#16460 Terms wording and 1.217 composed tree) on Linux 1.95.0

Command:
`cargo xtask goldens bless rust_into_from_let_annotation --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — rust_into_from_let_annotation (7)

Reason:
RIPR-SPEC-0001: history-sync join of public ripr 17006048 with swarm main cbf02183 (#17103)

Command:
`cargo xtask goldens bless rust_into_from_let_annotation --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_into_from_let_annotation (8)

Reason:
RIPR-SPEC-0001: an assertion that holds the changed function's own value supplies the oracle identity again, as before the public history sync (#17712)

Command:
`cargo xtask goldens bless rust_into_from_let_annotation --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
