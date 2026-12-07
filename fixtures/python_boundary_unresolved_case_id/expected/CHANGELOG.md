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
RIPR-SPEC-0311: Python preview findings without a canonical gap name the packet state and Safe next action instead of claiming no gap ID (#17046)

Command:
`cargo xtask goldens bless python_boundary_unresolved_case_id --reason "RIPR-SPEC-0311: Python preview findings without a canonical gap name the packet state and Safe next action instead of claiming no gap ID (#17046)"`

Updated:
- `expected/human.txt`

## Pending — python_boundary_unresolved_case_id (5)

Reason:
RIPR-SPEC-0028: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge e38fcc5615e033a138a8ac1383232c29258a6900; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47789628079); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge e38fcc56

Command:
`cargo xtask goldens bless python_boundary_unresolved_case_id --reason "..."`

Updated:
- `expected/human.txt`
