# Golden Output Changes

## Pending — typescript_test_local_value_helper (1)

Reason:
RIPR-SPEC-0243: #17569 a same-file value helper is read through its returned expression

Command:
`cargo xtask goldens bless typescript_test_local_value_helper --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_test_local_value_helper (2)

Reason:
RIPR-SPEC-0243: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless typescript_test_local_value_helper --reason "..."`

Updated:
- `expected/human.txt`
