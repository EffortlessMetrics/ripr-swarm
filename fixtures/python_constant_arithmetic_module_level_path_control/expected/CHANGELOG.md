# Golden Output Changes

## Pending — python_constant_arithmetic_module_level_path_control (1)

Reason:
RIPR-SPEC-0028: #16973 a related test file that reaches the owner outside its test functions keeps the change exposed

Command:
`cargo xtask goldens bless python_constant_arithmetic_module_level_path_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
