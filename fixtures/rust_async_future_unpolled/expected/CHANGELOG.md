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
RIPR-SPEC-0240: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless rust_async_future_unpolled --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_async_future_unpolled (6)

Reason:
RIPR-SPEC-0122: a gap the admission policy withheld (gap_evidence_unresolved) prints no test stub or hand-written test route; its limitation guidance is the only next action (#17360)

Command:
`cargo xtask goldens bless rust_async_future_unpolled --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_async_future_unpolled (7)

Reason:
RIPR-SPEC-0240: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless rust_async_future_unpolled --reason "..."`

Updated:
- `expected/human.txt`
