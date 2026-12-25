# Golden Output Changes

## Pending — typescript_asserted_name_redeclared (1)

Reason:
RIPR-SPEC-0243: an assertion whose sides share the owner call, or whose name is redeclared, earns no exact credit

Command:
`cargo xtask goldens bless typescript_asserted_name_redeclared --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
