# Golden Output Changes

## Pending — typescript_expected_side_same_owner_call (1)

Reason:
RIPR-SPEC-0243: an assertion whose sides share the owner call, or whose name is redeclared, earns no exact credit

Command:
`cargo xtask goldens bless typescript_expected_side_same_owner_call --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
