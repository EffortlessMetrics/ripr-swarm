# Golden Output Changes

## Pending — typescript_effect_unrelated_state_assertion (1)

Reason:
RIPR-SPEC-0243: an exact assertion credits a side-effect edit only when it reads state the changed statement writes (#18059)

Command:
`cargo xtask goldens bless typescript_effect_unrelated_state_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
