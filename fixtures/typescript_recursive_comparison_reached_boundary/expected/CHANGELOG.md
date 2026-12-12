# Golden Output Changes

## Pending — typescript_recursive_comparison_reached_boundary (1)

Reason:
RIPR-SPEC-0246 rule 11: #17885 review, a recursive owner keeps the ladder result and the operand form says comparison

Command:
`cargo xtask goldens bless typescript_recursive_comparison_reached_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_recursive_comparison_reached_boundary (2)

Reason:
RIPR-SPEC-0246: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless typescript_recursive_comparison_reached_boundary --reason "..."`

Updated:
- `expected/human.txt`
