# Golden output change: rust_trait_inherent_twin

Reason:
RIPR-SPEC-0240: the rust_implicit_call_unresolved sentence now also covers a value that a function returns to the test (#22116)

Command:
`cargo xtask goldens bless rust_trait_inherent_twin --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
