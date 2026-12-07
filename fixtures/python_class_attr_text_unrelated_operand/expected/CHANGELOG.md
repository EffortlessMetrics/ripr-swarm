# Golden Output Changes

## Pending — python_class_attr_text_unrelated_operand (1)

Reason:
RIPR-SPEC-0238: new negative fixture; the old message compared on a literal local stays weakly_exposed (#15646)

Command:
`cargo xtask goldens bless python_class_attr_text_unrelated_operand --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
