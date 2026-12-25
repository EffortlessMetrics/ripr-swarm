# Golden Output Changes

## Pending — python_method_call_on_test_module_class_owner_test_control (1)

Reason:
RIPR-SPEC-0028: a method call on a test-module class does not relate a same-named owner method (#17644)

Command:
`cargo xtask goldens bless python_method_call_on_test_module_class_owner_test_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
