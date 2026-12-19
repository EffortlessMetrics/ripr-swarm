# Golden Output Changes

## Pending — rust_method_owner_call_beside_sibling_assertion (1)

Reason:
RIPR-SPEC-0108: new fixture, an owner call beside an assertion on a sibling receiver supplies no sink identity (#17712)

Command:
`cargo xtask goldens bless rust_method_owner_call_beside_sibling_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
