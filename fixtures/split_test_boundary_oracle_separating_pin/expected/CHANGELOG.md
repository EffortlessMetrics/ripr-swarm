# Golden Output Changes

## Pending — split_test_boundary_oracle_separating_pin (1)

Reason:
RIPR-SPEC-0186: new #19481 discriminating positive control; the asserted whole-return pin on the separating intermediate input gate(101) (true under input>100, false under input>102) keeps return_value exposed, while the predicate stays below exposed on the missing input==102 equality-boundary check

Command:
`cargo xtask goldens bless split_test_boundary_oracle_separating_pin --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
