# Golden Output Changes

## Pending — rust_async_future_unpolled (1)

Reason:
RIPR-SPEC-0240 #13702: initial bless; a future created but never polled is a named limit (rust_future_never_polled)

Command:
`cargo xtask goldens bless rust_async_future_unpolled --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_async_future_unpolled (2)

Reason:
union-head re-bless after main merge: additive evidence_stages rows (RIPR-SPEC-0429)

Command:
`cargo xtask goldens bless rust_async_future_unpolled --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_async_future_unpolled (3)

Reason:
RIPR-SPEC-0122: one blank line, not two, separates the More block from a trailing Note (#14318)

Command:
`cargo xtask goldens bless rust_async_future_unpolled --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_async_future_unpolled (4)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless rust_async_future_unpolled --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_async_future_unpolled (5)

Reason:
RIPR-SPEC-0240: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge e38fcc5615e033a138a8ac1383232c29258a6900; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47789628079); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge e38fcc56

Command:
`cargo xtask goldens bless rust_async_future_unpolled --reason "..."`

Updated:
- `expected/human.txt`
