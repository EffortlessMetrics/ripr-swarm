# Golden Output Changes

## Pending — return_value_bound_shared_field_name_control (1)

Reason:
RIPR-SPEC-0094: #17327 a shared name confirms a return value only when the assertion carries the owner call's value

Command:
`cargo xtask goldens bless return_value_bound_shared_field_name_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — return_value_bound_shared_field_name_control (2)

Reason:
RIPR-SPEC-0094: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless return_value_bound_shared_field_name_control --reason "..."`

Updated:
- `expected/human.txt`
