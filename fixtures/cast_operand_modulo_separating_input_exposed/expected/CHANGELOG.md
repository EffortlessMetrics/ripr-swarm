# Golden Output Changes

## Pending — cast_operand_modulo_separating_input_exposed (1)

Reason:
RIPR-SPEC-0197: a parenthesized cast operand is read at its parameters' width (#17347)

Command:
`cargo xtask goldens bless cast_operand_modulo_separating_input_exposed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — cast_operand_modulo_separating_input_exposed (2)

Reason:
RIPR-SPEC-0197: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless cast_operand_modulo_separating_input_exposed --reason "..."`

Updated:
- `expected/human.txt`
