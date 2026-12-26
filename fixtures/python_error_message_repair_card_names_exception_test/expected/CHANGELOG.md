# Golden Output Changes

## Pending — python_error_message_repair_card_names_exception_test (1)

Reason:
RIPR-SPEC-0028: the error-path repair card names the test that asserts an exception, on an input whose message stays unpinned (#17436)

Command:
`cargo xtask goldens bless python_error_message_repair_card_names_exception_test --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
