# Golden output change: predicate_oracle_execution_shadowed

Reason:
RIPR-SPEC-0122 (#20283): the Write a test for it block names the inputs its stub already holds, on one added line above the command; no class, route or JSON change. First of two sweeps after PR #20420. The bless also writes the Evidence terms block at its current place (#17835), which the comparison already accepted.

Command:
`cargo xtask goldens bless predicate_oracle_execution_shadowed --reason "..."`

Updated:
- `expected/human.txt`
