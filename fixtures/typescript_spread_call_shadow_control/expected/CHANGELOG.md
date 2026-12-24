# Golden Output Changes

## Pending — typescript_spread_call_shadow_control (1)

Reason:
RIPR-SPEC-0243: #18991 a spread operand is a use of the name, so a body-local declaration shadows the import

Command:
`cargo xtask goldens bless typescript_spread_call_shadow_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
