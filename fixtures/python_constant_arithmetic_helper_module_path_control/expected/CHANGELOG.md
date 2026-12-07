# Golden Output Changes

## Pending — python_constant_arithmetic_helper_module_path_control (1)

Reason:
RIPR-SPEC-0028: #16973 the gate fails closed on imports; an alias, a helper module or conftest keeps the change exposed

Command:
`cargo xtask goldens bless python_constant_arithmetic_helper_module_path_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
