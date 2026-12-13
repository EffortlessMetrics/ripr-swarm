# Golden Output Changes

## Pending — rust_effect_derived_clone_receipt (1)

Reason:
RIPR-SPEC-0094: pin the distinguished receipt after a proven derived clone transfer (#18000)

Command:
`cargo xtask goldens bless rust_effect_derived_clone_receipt --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_effect_derived_clone_receipt (2)

Reason:
RIPR-SPEC-0094: history-sync join keeps the oracle-identity gate; direct owner call reads weakly_exposed until #17712 restores it

Command:
`cargo xtask goldens bless rust_effect_derived_clone_receipt --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
