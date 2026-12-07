# Golden Output Changes

## Pending — python_boundary_unbound_argument (1)

Reason:
RIPR-SPEC-0028: an undefined sibling argument prevents the owner call on both Python versions

Command:
`cargo xtask goldens bless python_boundary_unbound_argument --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_boundary_unbound_argument (2)

Reason:
RIPR-SPEC-0028: pin the missing argument verdict in full human output

Command:
`cargo xtask goldens bless python_boundary_unbound_argument --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_boundary_unbound_argument (3)

Reason:
RIPR-SPEC-0028: show the unresolved argument before owner entry and advise binding it

Command:
`cargo xtask goldens bless python_boundary_unbound_argument --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_boundary_unbound_argument (4)

Reason:
RIPR-SPEC-0311: Python preview findings without a canonical gap name the packet state and Safe next action instead of claiming no gap ID (#17046)

Command:
`cargo xtask goldens bless python_boundary_unbound_argument --reason "RIPR-SPEC-0311: Python preview findings without a canonical gap name the packet state and Safe next action instead of claiming no gap ID (#17046)"`

Updated:
- `expected/human.txt`

## Pending — python_boundary_unbound_argument (5)

Reason:
RIPR-SPEC-0028: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge e38fcc5615e033a138a8ac1383232c29258a6900; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47789628079); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge e38fcc56

Command:
`cargo xtask goldens bless python_boundary_unbound_argument --reason "..."`

Updated:
- `expected/human.txt`
