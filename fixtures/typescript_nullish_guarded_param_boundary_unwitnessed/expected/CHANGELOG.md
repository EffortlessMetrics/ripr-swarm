# Golden Output Changes

## Pending — typescript_nullish_guarded_param_boundary_unwitnessed (1)

Reason:
RIPR-SPEC-0243: #18981 rule 18 reads a return past a leading nullish parameter guard

Command:
`cargo xtask goldens bless typescript_nullish_guarded_param_boundary_unwitnessed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_nullish_guarded_param_boundary_unwitnessed (2)

Reason:
RIPR-SPEC-0088: #17796 a TypeScript preview gap id is named on human, GitHub and SARIF as in check JSON

Command:
`cargo xtask goldens bless typescript_nullish_guarded_param_boundary_unwitnessed --reason "..."`

Updated:
- `expected/human.txt`
