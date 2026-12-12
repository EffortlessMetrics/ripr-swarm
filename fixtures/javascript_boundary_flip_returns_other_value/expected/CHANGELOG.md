# Golden Output Changes

## Pending — javascript_boundary_flip_returns_other_value (1)

Reason:
RIPR-SPEC-0027: strictness flip whose guarded branch returns a compared operand (#17779)

Command:
`cargo xtask goldens bless javascript_boundary_flip_returns_other_value --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — javascript_boundary_flip_returns_other_value (2)

Reason:
RIPR-SPEC-0027: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless javascript_boundary_flip_returns_other_value --reason "..."`

Updated:
- `expected/human.txt`
