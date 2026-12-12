# Golden Output Changes

## Pending — python_message_pin_local_control (1)

Reason:
RIPR-SPEC-0238: pin the #9185 two-step message-only raise control where a literal match pattern rejects the old message

Command:
`cargo xtask goldens bless python_message_pin_local_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_message_pin_local_control (2)

Reason:
RIPR-SPEC-0182: Python finding ids move to the versioned v1- namespace (#11368); classification and finding count unchanged

Command:
`cargo xtask goldens bless python_message_pin_local_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_message_pin_local_control (3)

Reason:
RIPR-SPEC-0026: Python preview findings carry per-finding confidence_basis (#12419)

Command:
`cargo xtask goldens bless python_message_pin_local_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_message_pin_local_control (4)

Reason:
RIPR-SPEC-0238: a plain local value edit is presented as a value, not a predicate (#13587); gap id, family and delta only, class and evidence unchanged

Command:
`cargo xtask goldens bless python_message_pin_local_control --reason "..."`

Updated:
- `expected/check.json`

## Pending — python_message_pin_local_control (5)

Reason:
union-head re-bless after main merge: additive evidence_stages rows (RIPR-SPEC-0429)

Command:
`cargo xtask goldens bless python_message_pin_local_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_message_pin_local_control (6)

Reason:
RIPR-SPEC-0122: one blank line, not two, separates the More block from a trailing Note (#14318)

Command:
`cargo xtask goldens bless python_message_pin_local_control --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_message_pin_local_control (7)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless python_message_pin_local_control --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_message_pin_local_control (8)

Reason:
RIPR-SPEC-0238: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless python_message_pin_local_control --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_message_pin_local_control (9)

Reason:
RIPR-SPEC-0238: hosted formatting-only re-bless (renderer prose drift; PR #18418 merge 634b9c34baee15240a139d092bfe5d2d0cb2cc12; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/48418678811); note: RIPR-SPEC-0122: print the selected preview verdict on the first State line

Command:
`cargo xtask goldens bless python_message_pin_local_control --reason "..."`

Updated:
- `expected/human.txt`
