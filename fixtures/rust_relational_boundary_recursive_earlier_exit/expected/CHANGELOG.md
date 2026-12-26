# Golden Output Changes

## Pending — rust_relational_boundary_recursive_earlier_exit (1)

Reason:
RIPR-SPEC-0164: #19487 a recursive owner whose exit path never names itself keeps the earlier-exit withdrawal

Command:
`cargo xtask goldens bless rust_relational_boundary_recursive_earlier_exit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_relational_boundary_recursive_earlier_exit (2)

Reason:
RIPR-SPEC-0122: no stub block when repair finds the bound seam gripped whole (#19534)

Command:
`cargo xtask goldens bless rust_relational_boundary_recursive_earlier_exit --reason "..."`

Updated:
- `expected/human.txt`
