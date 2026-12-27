# Golden output change: rust_call_chain_literal_input

Reason:
RIPR-SPEC-0122 (#20283): the Write a test for it block names the inputs its stub already holds, on one added line above the command; no class, route or JSON change. First of two sweeps after PR #20420. The bless also writes the Evidence terms block at its current place (#17835), which the comparison already accepted.

Command:
`cargo xtask goldens bless rust_call_chain_literal_input --reason "..."`

Updated:
- `expected/human.txt`
