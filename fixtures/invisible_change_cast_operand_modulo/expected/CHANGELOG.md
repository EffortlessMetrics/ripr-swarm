# Golden Output Changes

## Pending — invisible_change_cast_operand_modulo (1)

Reason:
RIPR-SPEC-0197: a parenthesized cast operand is read at its parameters' width (#17347)

Command:
`cargo xtask goldens bless invisible_change_cast_operand_modulo --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
