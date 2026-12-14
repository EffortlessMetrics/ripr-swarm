# Golden Output Changes

## Pending — typescript_assigned_param_field_read_by_test (1)

Reason:
RIPR-SPEC-0098: #17555 a field write a test reads back keeps its credit

Command:
`cargo xtask goldens bless typescript_assigned_param_field_read_by_test --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_assigned_param_field_read_by_test (2)

Reason:
RIPR-SPEC-0098: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless typescript_assigned_param_field_read_by_test --reason "..."`

Updated:
- `expected/human.txt`
