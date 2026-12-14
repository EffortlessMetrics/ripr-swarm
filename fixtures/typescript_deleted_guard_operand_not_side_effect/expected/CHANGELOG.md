# Golden Output Changes

## Pending — typescript_deleted_guard_operand_not_side_effect (1)

Reason:
RIPR-SPEC-0243: #18982 a deleted condition operand is a predicate fragment, not a side effect

Command:
`cargo xtask goldens bless typescript_deleted_guard_operand_not_side_effect --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_deleted_guard_operand_not_side_effect (2)

Reason:
RIPR-SPEC-0243: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless typescript_deleted_guard_operand_not_side_effect --reason "..."`

Updated:
- `expected/human.txt`
