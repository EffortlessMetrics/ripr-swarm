# Golden Output Changes

## Pending — rust_generic_instantiation_owner_receiver (1)

Reason:
RIPR-SPEC-0001: #17959 a receiver written as the owner's instantiation keeps credit beside a sibling instantiation

Command:
`cargo xtask goldens bless rust_generic_instantiation_owner_receiver --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_generic_instantiation_owner_receiver (2)

Reason:
RIPR-SPEC-0108: history-sync join of public ripr 58944b24 with swarm main f50e3192 keeps the public oracle-identity reading (#17712)

Command:
`cargo xtask goldens bless rust_generic_instantiation_owner_receiver --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_generic_instantiation_owner_receiver (3)

Reason:
RIPR-SPEC-0108: a compared method call on the owner's receiver carries sink identity, restoring the pre-join exposed reading (#17712)

Command:
`cargo xtask goldens bless rust_generic_instantiation_owner_receiver --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
