# Golden output change: rival_method_trait_method_by_value

Reason:
RIPR-SPEC-0114: #18010 a trait method that takes the receiver by value runs before the inherent method, so the rival chain does not bind the call

Command:
`cargo xtask goldens bless rival_method_trait_method_by_value --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
