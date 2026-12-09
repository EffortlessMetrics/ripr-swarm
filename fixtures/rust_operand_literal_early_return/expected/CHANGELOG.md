# Golden Output Changes

## Pending — rust_operand_literal_early_return (1)

Reason:
RIPR-SPEC-0094 #18046: an operand literal of a changed value (101 in x > 101, 100 in 100 - .. * 90 / len) no longer confirms observation; class unchanged except the new fixture's tail stays weakly_exposed

Command:
`cargo xtask goldens bless rust_operand_literal_early_return --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
