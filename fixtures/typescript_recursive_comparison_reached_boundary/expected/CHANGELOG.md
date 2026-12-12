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
RIPR-SPEC-0088: #17796 a TypeScript preview gap id is named on human, GitHub and SARIF as in check JSON

Command:
`cargo xtask goldens bless typescript_recursive_comparison_reached_boundary --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`
