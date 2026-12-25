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
RIPR-SPEC-0088: one combined re-bless of five reviewed wording changes, so each fixture changes once: the no-related-test headline in plain words (#12907), sentence-separated annotations and static guard wording (#17342), the TypeScript gap id on every surface (#17796), the preview limits line that names no runner (#19729), JavaScript named in the withheld repair-start reason (#17731)

Command:
`cargo xtask goldens bless owner_return_pin_always_failing_statement --reason "..."`

Updated:
- `expected/human.txt`
