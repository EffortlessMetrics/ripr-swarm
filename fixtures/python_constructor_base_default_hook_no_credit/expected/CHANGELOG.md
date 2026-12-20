# Golden Output Changes

## Pending — python_constructor_base_default_hook_no_credit (1)

Reason:
RIPR-SPEC-0028: #19895 review a base method default that installs __new__ keeps the rows abstaining

Command:
`cargo xtask goldens bless python_constructor_base_default_hook_no_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
