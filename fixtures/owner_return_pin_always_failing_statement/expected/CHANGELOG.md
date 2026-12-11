# Golden Output Changes

## Pending — owner_return_pin_always_failing_statement (1)

Reason:
RIPR-SPEC-0197: an always-failing top-level literal statement beside an owner pin keeps the pin uncredited (#19186)

Command:
`cargo xtask goldens bless owner_return_pin_always_failing_statement --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_return_pin_always_failing_statement (2)

Reason:
RIPR-SPEC-0197: add the full human golden for the always-failing-statement control (#19186)

Command:
`cargo xtask goldens bless owner_return_pin_always_failing_statement --reason "..."`

Updated:
- `expected/human-full.txt`
