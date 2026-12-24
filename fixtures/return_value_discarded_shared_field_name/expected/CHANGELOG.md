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
RIPR-SPEC-0122: the no-related-test headline says in plain words that ripr found no test that checks the change (#12907)

Command:
`cargo xtask goldens bless return_value_discarded_shared_field_name --reason "..."`

Updated:
- `expected/human.txt`
