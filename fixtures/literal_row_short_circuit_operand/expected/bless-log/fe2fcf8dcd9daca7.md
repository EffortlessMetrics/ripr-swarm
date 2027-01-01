# Golden output change: literal_row_short_circuit_operand

Reason:
RIPR-SPEC-0197: unwrapped bool owner read by the table-row reader (#21148)

Command:
`cargo xtask goldens bless literal_row_short_circuit_operand --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
