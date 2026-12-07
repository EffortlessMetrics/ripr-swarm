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

## Pending — rust_trait_impl_function_local_alias (2)

Reason:
RIPR-SPEC-0108: human captures follow main's wording for a related test with no established call path; check.json is unchanged (#15956)

Command:
`cargo xtask goldens bless rust_trait_impl_function_local_alias --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_trait_impl_function_local_alias (3)

Reason:
RIPR-SPEC-0108: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge e38fcc5615e033a138a8ac1383232c29258a6900; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47789628079); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge e38fcc56

Command:
`cargo xtask goldens bless rust_trait_impl_function_local_alias --reason "..."`

Updated:
- `expected/human.txt`
