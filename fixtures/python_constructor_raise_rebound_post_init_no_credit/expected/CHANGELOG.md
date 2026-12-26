# Golden Output Changes

## Pending — python_constructor_raise_rebound_post_init_no_credit (1)

Reason:
RIPR-SPEC-0028: a rebound or decorated __post_init__ gets no constructor raise credit (#20167)

Command:
`cargo xtask goldens bless python_constructor_raise_rebound_post_init_no_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
