# Golden Output Changes

## Pending — rust_multi_line_dropped_conjunct (1)

Reason:
RIPR-SPEC-0001: a conjunct dropped from a multi-line predicate reads infection_unknown against its whole old chain (#7945)

Command:
`cargo xtask goldens bless rust_multi_line_dropped_conjunct --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_multi_line_dropped_conjunct (2)

Reason:
RIPR-SPEC-0001: add the human-full projection of the multi-line dropped-conjunct refusal (#7945)

Command:
`cargo xtask goldens bless rust_multi_line_dropped_conjunct --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_multi_line_dropped_conjunct (3)

Reason:
RIPR-SPEC-0003: the unknown-class next-step hedge is shorter and keeps its runner and may-remain-unknown caveats (#14308)

Command:
`cargo xtask goldens bless rust_multi_line_dropped_conjunct --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_multi_line_dropped_conjunct (4)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless rust_multi_line_dropped_conjunct --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_multi_line_dropped_conjunct (5)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless rust_multi_line_dropped_conjunct --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — rust_multi_line_dropped_conjunct (6)

Reason:
RIPR-SPEC-0001: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 4eb64309561a980b9bb7204482f30b32552b1d0c; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47607298989); note: Evidence legend prints once after the top finding (DX default-output layout); re-dispatch on merged-main head

Command:
`cargo xtask goldens bless rust_multi_line_dropped_conjunct --reason "..."`

Updated:
- `expected/human.txt`
