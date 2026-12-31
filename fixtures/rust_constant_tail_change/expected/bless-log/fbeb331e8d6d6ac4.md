# Golden output change: rust_constant_tail_change

Reason:
RIPR-SPEC-0197: a constant or whole true or false body earns credit only through the pin (#21004, #21084)

Command:
`cargo xtask goldens bless rust_constant_tail_change --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
