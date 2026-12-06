# Golden Output Changes

## Pending — python_boundary_unresolved_case_id (1)

Reason:
RIPR-SPEC-0028: an unread case ID prevents pytest collection from being established

Command:
`cargo xtask goldens bless python_boundary_unresolved_case_id --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_boundary_unresolved_case_id (2)

Reason:
RIPR-SPEC-0028: pin the uncertain collection verdict in full human output

Command:
`cargo xtask goldens bless python_boundary_unresolved_case_id --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_boundary_unresolved_case_id (3)

Reason:
RIPR-SPEC-0028: withhold the undecorated sibling and explain how to establish pytest collection

Command:
`cargo xtask goldens bless python_boundary_unresolved_case_id --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_boundary_unresolved_case_id (4)

Reason:
RIPR-SPEC-0028: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 4eb64309561a980b9bb7204482f30b32552b1d0c; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47607298989); note: Evidence legend prints once after the top finding (DX default-output layout); re-dispatch on merged-main head

Command:
`cargo xtask goldens bless python_boundary_unresolved_case_id --reason "..."`

Updated:
- `expected/human.txt`
