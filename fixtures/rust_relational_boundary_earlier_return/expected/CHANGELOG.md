# Golden Output Changes

## Pending — rust_relational_boundary_earlier_return (1)

Reason:
RIPR-SPEC-0164: #17955 a call whose literal arguments take an earlier return is no boundary row for a changed relational comparison

Command:
`cargo xtask goldens bless rust_relational_boundary_earlier_return --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
