# Golden output change: same_line_call_inputs_nested

Reason:
RIPR-SPEC-0122 (#20283): the Write a test for it block names the inputs its stub already holds, on one added line above the command; no class, route or JSON change. Second sweep, after PR #21813. The bless also moves the Evidence terms block to its current place where it was stale and takes current wording the comparison already accepted.

Command:
`cargo xtask goldens bless same_line_call_inputs_nested --reason "..."`

Updated:
- `expected/human.txt`
