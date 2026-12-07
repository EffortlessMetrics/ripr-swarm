# Golden Output Changes

## Pending — python_constant_arithmetic_discriminating_control (1)

Reason:
RIPR-SPEC-0028: #16973 a changed numeric literal no related input separates reads weakly_exposed; one separating input keeps it exposed

Command:
`cargo xtask goldens bless python_constant_arithmetic_discriminating_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
