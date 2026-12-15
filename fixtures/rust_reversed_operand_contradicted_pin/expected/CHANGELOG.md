# Golden Output Changes

## Pending — rust_reversed_operand_contradicted_pin (1)

Reason:
RIPR-SPEC-0233/0443: literal-first assert_eq reads like call-first (#18248)

Command:
`cargo xtask goldens bless rust_reversed_operand_contradicted_pin --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_reversed_operand_contradicted_pin (2)

Reason:
RIPR-SPEC-0233: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless rust_reversed_operand_contradicted_pin --reason "..."`

Updated:
- `expected/human.txt`
