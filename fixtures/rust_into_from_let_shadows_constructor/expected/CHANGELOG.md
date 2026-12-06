# Golden Output Changes

## Pending — rust_into_from_let_shadows_constructor (1)

Reason:
RIPR-SPEC-0001: a let binding named like a braced source struct shadows its call spelling, so .into() keeps its old relation (#15277 review)

Command:
`cargo xtask goldens bless rust_into_from_let_shadows_constructor --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_into_from_let_shadows_constructor (2)

Reason:
RIPR-SPEC-0001: refresh human summary wording after merging main; no classification change (#15277)

Command:
`cargo xtask goldens bless rust_into_from_let_shadows_constructor --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_into_from_let_shadows_constructor (3)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless rust_into_from_let_shadows_constructor --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_into_from_let_shadows_constructor (4)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless rust_into_from_let_shadows_constructor --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — rust_into_from_let_shadows_constructor (5)

Reason:
RIPR-SPEC-0001: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 4eb64309561a980b9bb7204482f30b32552b1d0c; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47607298989); note: Evidence legend prints once after the top finding (DX default-output layout); re-dispatch on merged-main head

Command:
`cargo xtask goldens bless rust_into_from_let_shadows_constructor --reason "..."`

Updated:
- `expected/human.txt`
