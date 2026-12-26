# Golden Output Changes

## Pending — rust_let_bound_assertion_macro (1)

Reason:
RIPR-SPEC-0120: same-file let-bound assertion wrappers report unproven admission without changing the verdict (#17945)

Command:
`cargo xtask goldens bless rust_let_bound_assertion_macro --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_let_bound_assertion_macro (2)

Reason:
RIPR-SPEC-0122 (#20283): the Write a test for it block names the inputs its stub already holds, on one added line above the command; no class, route or JSON change. The bless also writes the Evidence terms block at its current place above Start here (#17835), which the comparison already accepted.

Command:
`cargo xtask goldens bless rust_let_bound_assertion_macro --reason "..."`

Updated:
- `expected/human.txt`
