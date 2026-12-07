# Golden Output Changes

## Pending — python_constant_arithmetic_fstring_path_control (1)

Reason:
RIPR-SPEC-0028: #16973 an f-string replacement field that calls the owner keeps the change exposed

Command:
`cargo xtask goldens bless python_constant_arithmetic_fstring_path_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
