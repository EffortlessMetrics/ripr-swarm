# Golden Output Changes

## Pending — python_error_message_repair_skips_uncatchable_class_test (1)

Reason:
RIPR-SPEC-0028: error-path repair skips a test whose expected class cannot catch the raise (#19813)

Command:
`cargo xtask goldens bless python_error_message_repair_skips_uncatchable_class_test --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_error_message_repair_skips_uncatchable_class_test (2)

Reason:
RIPR-SPEC-0122: Python verify confidence moves outside the executable Bash command for #17363.

Operation:
Scoped mechanical transformation of only the retired verify-confidence line; unrelated active wording migrations were not swept.

Updated:
- `expected/human.txt`

## Pending — python_error_message_repair_skips_uncatchable_class_test (3)

Reason:
RIPR-SPEC-0224: a test that asserts only another behavior shows that assertion ungraded, with a matching confidence cap and repair wording (#20254)

Command:
`cargo xtask goldens bless python_error_message_repair_skips_uncatchable_class_test --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
