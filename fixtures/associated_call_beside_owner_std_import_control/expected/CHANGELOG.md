# Golden Output Changes

## Pending — associated_call_beside_owner_std_import_control (1)

Reason:
RIPR-SPEC-0197: #17892 an associated call from a test beside the type in the owner file pins the return value

Command:
`cargo xtask goldens bless associated_call_beside_owner_std_import_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — associated_call_beside_owner_std_import_control (2)

Reason:
RIPR-SPEC-0197: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless associated_call_beside_owner_std_import_control --reason "..."`

Updated:
- `expected/human.txt`
