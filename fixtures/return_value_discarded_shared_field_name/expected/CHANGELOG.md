# Golden Output Changes

## Pending — return_value_discarded_shared_field_name (1)

Reason:
RIPR-SPEC-0094: #17327 a shared name confirms a return value only when the assertion carries the owner call's value

Command:
`cargo xtask goldens bless return_value_discarded_shared_field_name --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — return_value_discarded_shared_field_name (2)

Reason:
RIPR-SPEC-0088: one combined re-bless of five reviewed wording changes, so each fixture changes once: the no-related-test headline in plain words (#12907), sentence-separated annotations and static guard wording (#17342), the TypeScript gap id on every surface (#17796), the preview limits line that names no runner (#19729), JavaScript named in the withheld repair-start reason (#17731)

Command:
`cargo xtask goldens bless return_value_discarded_shared_field_name --reason "..."`

Updated:
- `expected/human.txt`
