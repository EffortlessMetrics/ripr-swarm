# Golden Output Changes

## Pending — python_inherited_mark_inert (1)

Reason:
RIPR-SPEC-0238 rule 24 (#17963) covers the inherited `pytestmark` inert case.

Command:
`cargo xtask goldens bless python_inherited_mark_inert --reason "Check the inherited inert control"`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
