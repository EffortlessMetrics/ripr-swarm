# Golden Output Changes

## Pending — typescript_spread_call_shadow (1)

Reason:
RIPR-SPEC-0243: #18991 a spread operand is a use of the name, so a body-local declaration shadows the import

Command:
`cargo xtask goldens bless typescript_spread_call_shadow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_spread_call_shadow (2)

Reason:
RIPR-SPEC-0243: #18991 a spread operand is a use of the name, so a body-local declaration shadows the import

Command:
`cargo xtask goldens bless typescript_spread_call_shadow --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — typescript_spread_call_shadow (3)

Reason:
RIPR-SPEC-0088: one combined re-bless of five reviewed wording changes, so each fixture changes once: the no-related-test headline in plain words (#12907), sentence-separated annotations and static guard wording (#17342), the TypeScript gap id on every surface (#17796), the preview limits line that names no runner (#19729), JavaScript named in the withheld repair-start reason (#17731)

Command:
`cargo xtask goldens bless typescript_spread_call_shadow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
