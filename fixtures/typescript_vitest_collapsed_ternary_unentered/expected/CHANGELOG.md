# Golden Output Changes

## Pending — typescript_vitest_collapsed_ternary_unentered (1)

Reason:
RIPR-SPEC-0243: #17759 collapsed conditional needs a tested input selecting the removed arm

Command:
`cargo xtask goldens bless typescript_vitest_collapsed_ternary_unentered --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_vitest_collapsed_ternary_unentered (2)

Reason:
RIPR-SPEC-0243: a collapsed conditional names no target shape, since the needed input selects the removed arm (#20456)

Command:
`cargo xtask goldens bless typescript_vitest_collapsed_ternary_unentered --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
