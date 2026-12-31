# Golden output change: owner_return_pin_uncalled_closure

Reason:
RIPR-SPEC-0197 and #21834: an assertion that never runs earns nothing in the surrounding code either, so the finding no longer reports conflicting evidence

Command:
`cargo xtask goldens bless owner_return_pin_uncalled_closure --reason "..."`

Updated:
- `expected/human.txt`
