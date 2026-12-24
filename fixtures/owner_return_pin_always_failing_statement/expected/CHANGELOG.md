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

## Pending — owner_return_pin_always_failing_statement (3)

Reason:
RIPR-SPEC-0197: always-failing statement next step names the test defect (#19186)

Command:
`cargo xtask goldens bless owner_return_pin_always_failing_statement --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — owner_return_pin_always_failing_statement (4)

Reason:
RIPR-SPEC-0197: the repo seam grip reads the always-failing pin as check does (#19208), so repair sees the same gap and no longer reports a check/repair evidence conflict

Command:
`cargo xtask goldens bless owner_return_pin_always_failing_statement --reason "..."`

Updated:
- `expected/human.txt`

## Pending — owner_return_pin_always_failing_statement (5)

Reason:
RIPR-SPEC-0122: the no-related-test headline says in plain words that ripr found no test that checks the change (#12907)

Command:
`cargo xtask goldens bless owner_return_pin_always_failing_statement --reason "..."`

Updated:
- `expected/human.txt`
