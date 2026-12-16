# Golden Output Changes

## Pending — associated_call_beside_owner_exact_pin (1)

Reason:
RIPR-SPEC-0197: #17892 an associated call from a test beside the type in the owner file pins the return value

Command:
`cargo xtask goldens bless associated_call_beside_owner_exact_pin --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
