# Golden Output Changes

## Pending — literal_row_short_circuit_operand (1)

Reason:
RIPR-SPEC-0197: literal-row honesty fixture for the evidence-promotion honesty corpus (#19523)

Command:
`cargo xtask goldens bless literal_row_short_circuit_operand --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — literal_row_short_circuit_operand (2)

Reason:
RIPR-SPEC-0197: literal-row honesty fixture for the evidence-promotion honesty corpus, adds the human-full golden (#19523)

Command:
`cargo xtask goldens bless literal_row_short_circuit_operand --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — literal_row_short_circuit_operand (3)

Reason:
RIPR-SPEC-0197: the fold tries the integers the owner spells, so it sees that over2(10, 10) is false on both versions (#21289)

Command:
`cargo xtask goldens bless literal_row_short_circuit_operand --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
