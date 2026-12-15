# Golden Output Changes

## Pending — python_inherited_mark_skip (1)

Reason:
RIPR-SPEC-0238 rule 24 (#17963) covers the inherited `pytestmark` skip case.

Command:
`cargo xtask goldens bless python_inherited_mark_skip --reason "Check the inherited skip control"`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
