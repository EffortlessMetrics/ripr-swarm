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
