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
RIPR-SPEC-0028: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 4eb64309561a980b9bb7204482f30b32552b1d0c; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47607298989); note: Evidence legend prints once after the top finding (DX default-output layout); re-dispatch on merged-main head

Command:
`cargo xtask goldens bless python_boundary_unbound_argument --reason "..."`

Updated:
- `expected/human.txt`
