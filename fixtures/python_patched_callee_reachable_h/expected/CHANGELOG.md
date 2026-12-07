# Golden Output Changes

## Pending

Reason:
RIPR-SPEC-0429: #16963 heuristic-only related test uses heuristic_related_test_only cap instead of no_related_test

Command:
`cargo xtask goldens bless python_patched_callee_reachable_h --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_patched_callee_reachable_unrevealed (1)

Reason:
RIPR-SPEC-0108 python patched-callee reachable_unrevealed honesty control

Command:
`cargo xtask goldens bless python_patched_callee_reachable_unrevealed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_patched_callee_reachable_unrevealed (2)

Reason:
RIPR-SPEC-0108 python patched-callee reachable_unrevealed honesty control human-full

Command:
`cargo xtask goldens bless python_patched_callee_reachable_unrevealed --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending - python_patched_callee_reachable_h (3)

Reason:
RIPR-SPEC-0108 rename to avoid collision with the standalone reachable_unrevealed golden; root paths only, classification unchanged

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_patched_callee_reachable_h (4)

Reason:
RIPR-SPEC-0122: the Summary names findings whose reach is a test link ripr could not confirm (#15295)

Command:
`cargo xtask goldens bless python_patched_callee_reachable_h --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_patched_callee_reachable_h (5)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless python_patched_callee_reachable_h --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_patched_callee_reachable_h (6)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless python_patched_callee_reachable_h --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_patched_callee_reachable_h (7)

Reason:
RIPR-SPEC-0028: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge e38fcc5615e033a138a8ac1383232c29258a6900; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47789628079); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge e38fcc56

Command:
`cargo xtask goldens bless python_patched_callee_reachable_h --reason "..."`

Updated:
- `expected/human.txt`
