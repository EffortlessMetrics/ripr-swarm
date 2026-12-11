# Golden Output Changes

## Pending — python_builtin_name_operand_not_changed_sink (1)

Reason:
RIPR-SPEC-0028: #19068 a builtin name on a control-flow line is not the changed sink

Command:
`cargo xtask goldens bless python_builtin_name_operand_not_changed_sink --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
