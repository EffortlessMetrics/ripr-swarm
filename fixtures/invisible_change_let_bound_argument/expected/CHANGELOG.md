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

## Pending — invisible_change_let_bound_argument (2)

Reason:
RIPR-SPEC-0122: no stub block when repair finds the bound seam gripped whole (#19534)

Command:
`cargo xtask goldens bless invisible_change_let_bound_argument --reason "..."`

Updated:
- `expected/human.txt`
