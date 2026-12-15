# Golden Output Changes

## Pending — python_local_test_decorator_forward (1)

Reason:
RIPR-SPEC-0238 and RIPR-SPEC-0108 (#17963) pin a local test decorator that calls the original test.

Command:
`cargo xtask goldens bless python_local_test_decorator_forward --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
