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

## Pending — invisible_change_cast_operand_modulo (2)

Reason:
RIPR-SPEC-0197: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless invisible_change_cast_operand_modulo --reason "..."`

Updated:
- `expected/human.txt`
