# Golden Output Changes

## Pending — python_error_message_repair_skips_uncatchable_class_test (1)

Reason:
RIPR-SPEC-0028: error-path repair skips a test whose expected class cannot catch the raise (#19813)

Command:
`cargo xtask goldens bless python_error_message_repair_skips_uncatchable_class_test --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
