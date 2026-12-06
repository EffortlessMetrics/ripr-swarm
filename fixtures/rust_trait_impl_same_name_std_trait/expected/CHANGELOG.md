# Golden Output Changes

## Pending — rust_trait_impl_same_name_std_trait (1)

Reason:
RIPR-SPEC-0108: a workspace trait that shares a standard trait's name gets no exemption from the standard-name refusal (#15956)

Command:
`cargo xtask goldens bless rust_trait_impl_same_name_std_trait --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_trait_impl_same_name_std_trait (2)

Reason:
RIPR-SPEC-0108: human captures follow main's wording for a related test with no established call path; check.json is unchanged (#15956)

Command:
`cargo xtask goldens bless rust_trait_impl_same_name_std_trait --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_trait_impl_same_name_std_trait (3)

Reason:
RIPR-SPEC-0108: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 4eb64309561a980b9bb7204482f30b32552b1d0c; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47607298989); note: Evidence legend prints once after the top finding (DX default-output layout); re-dispatch on merged-main head

Command:
`cargo xtask goldens bless rust_trait_impl_same_name_std_trait --reason "..."`

Updated:
- `expected/human.txt`
