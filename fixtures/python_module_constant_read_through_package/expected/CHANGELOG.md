# Golden Output Changes

## Pending — python_module_constant_read_through_package (1)

Reason:
RIPR-SPEC-0028: a test uses a name of the changed module (#20580)

Command:
`cargo xtask goldens bless python_module_constant_read_through_package --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
