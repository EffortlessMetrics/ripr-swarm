# Golden Output Changes

## Pending — typescript_effect_owner_return_local (1)

Reason:
RIPR-SPEC-0098: #17392 a local bound to the owner call reads the return, not the effect

Command:
`cargo xtask goldens bless typescript_effect_owner_return_local --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
