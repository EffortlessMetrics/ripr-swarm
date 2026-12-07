# Golden Output Changes

## Pending — python_multiline_def_boundary_control (1)

Reason:
RIPR-SPEC-0028 and RIPR-SPEC-0108 (#15292): capture the multi-line def header boundary control case

Command:
`cargo xtask goldens bless python_multiline_def_boundary_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_multiline_def_boundary_control (2)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless python_multiline_def_boundary_control --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_multiline_def_boundary_control (3)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless python_multiline_def_boundary_control --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_multiline_def_boundary_control (4)

Reason:
RIPR-SPEC-0028: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge e38fcc5615e033a138a8ac1383232c29258a6900; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47789628079); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge e38fcc56

Command:
`cargo xtask goldens bless python_multiline_def_boundary_control --reason "..."`

Updated:
- `expected/human.txt`
