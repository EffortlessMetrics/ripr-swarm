# Golden Output Changes

## Pending — python_constructor_raise_error_compared_after_block (1)

Reason:
RIPR-SPEC-0028: a comparison after the with block is not part of the exception body (#19746)

Command:
`cargo xtask goldens bless python_constructor_raise_error_compared_after_block --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
