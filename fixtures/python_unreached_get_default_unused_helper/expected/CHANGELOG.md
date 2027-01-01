# Golden Output Changes

## Pending — python_unreached_get_default_unused_helper (1)

Reason:
RIPR-SPEC-0260: a helper no test calls is not setup, so the unreached .get default stays weakly_exposed (#19567)

Command:
`cargo xtask goldens bless python_unreached_get_default_unused_helper --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_unreached_get_default_unused_helper (2)

Reason:
RIPR-SPEC-0260: a helper no test calls is not setup, so the unreached .get default stays weakly_exposed (#19567)

Command:
`cargo xtask goldens bless python_unreached_get_default_unused_helper --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_unreached_get_default_unused_helper (3)

Reason:
RIPR-SPEC-0122: Python verify confidence moves outside the executable Bash command for #17363.

Operation:
Scoped mechanical transformation of only the retired verify-confidence line; unrelated active wording migrations were not swept.

Updated:
- `expected/human.txt`
- `expected/human-full.txt`
