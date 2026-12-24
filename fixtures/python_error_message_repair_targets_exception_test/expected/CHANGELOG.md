# Golden Output Changes

## Pending — python_error_message_repair_targets_exception_test (1)

Reason:
RIPR-SPEC-0028: error-path repair targets the test that asserts an exception (#17436)

Command:
`cargo xtask goldens bless python_error_message_repair_targets_exception_test --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_error_message_repair_targets_exception_test (2)

Reason:
RIPR-SPEC-0224: a test that asserts only another behavior shows that assertion ungraded, with a matching confidence cap and repair wording (#20254)

Command:
`cargo xtask goldens bless python_error_message_repair_targets_exception_test --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
