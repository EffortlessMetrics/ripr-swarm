# Golden Output Changes

## Pending — typescript_test_local_value_helper_off_boundary (1)

Reason:
RIPR-SPEC-0243: #17569 a value helper with a non-discriminating literal stays weak

Command:
`cargo xtask goldens bless typescript_test_local_value_helper_off_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_test_local_value_helper_off_boundary (2)

Reason:
RIPR-SPEC-0243: #20697 the only call leaves the changed arm untaken, so the finding is reachable_unrevealed

Command:
`cargo xtask goldens bless typescript_test_local_value_helper_off_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
