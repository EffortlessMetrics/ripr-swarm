# Golden Output Changes

## Pending — invisible_change_let_bound_argument (1)

Reason:
RIPR-SPEC-0197: #17956 a let-bound integer literal argument is folded like the literal

Command:
`cargo xtask goldens bless invisible_change_let_bound_argument --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
