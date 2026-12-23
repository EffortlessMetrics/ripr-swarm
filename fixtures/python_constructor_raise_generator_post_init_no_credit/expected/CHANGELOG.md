# Golden Output Changes

## Pending — python_constructor_raise_generator_post_init_no_credit (1)

Reason:
RIPR-SPEC-0028: a __post_init__ that does not run on construction gets no raise credit (#19746)

Command:
`cargo xtask goldens bless python_constructor_raise_generator_post_init_no_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
