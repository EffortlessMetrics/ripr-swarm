# Golden Output Changes

## Pending — typescript_result_overwritten_by_test (1)

Reason:
RIPR-SPEC-0243: a changed line no assertion runs, or a result the test rewrites, earns no exact credit (#20873, #21124, #21125)

Command:
`cargo xtask goldens bless typescript_result_overwritten_by_test --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
