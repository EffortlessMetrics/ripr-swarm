# Golden Output Changes

## Pending — typescript_boolean_projection_exact_control (1)

Reason:
RIPR-SPEC-0243: a boolean projection compared with true/false is not an exact check on the owner value (#18871)

Command:
`cargo xtask goldens bless typescript_boolean_projection_exact_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_boolean_projection_exact_control (2)

Reason:
RIPR-SPEC-0088: #17796 a TypeScript preview gap id is named on human, GitHub and SARIF as in check JSON

Command:
`cargo xtask goldens bless typescript_boolean_projection_exact_control --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`
