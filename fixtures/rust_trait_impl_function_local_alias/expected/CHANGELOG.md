# Golden Output Changes

## Pending — rust_trait_impl_function_local_alias (1)

Reason:
RIPR-SPEC-0108: an inherent method written under a function-local alias of the receiver type may take the call (#15956)

Command:
`cargo xtask goldens bless rust_trait_impl_function_local_alias --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
