# Golden Output Changes

## Pending — compile_error_build_time (1)

Reason:
RIPR-SPEC-0411: #15933 a changed compile_error! line, one-line or the message line of a split invocation, is one static_unknown finding with compile_time_invariant

Command:
`cargo xtask goldens bless compile_error_build_time --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — compile_error_build_time (2)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless compile_error_build_time --reason "..."`

Updated:
- `expected/human.txt`

## Pending — compile_error_build_time (3)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless compile_error_build_time --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — compile_error_build_time (4)

Reason:
RIPR-SPEC-0411:conditional-compile-time-wording

Command:
`cargo xtask goldens bless compile_error_build_time --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — compile_error_build_time (5)

Reason:
RIPR-SPEC-0411: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge e38fcc5615e033a138a8ac1383232c29258a6900; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47789628079); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge e38fcc56

Command:
`cargo xtask goldens bless compile_error_build_time --reason "..."`

Updated:
- `expected/human.txt`
