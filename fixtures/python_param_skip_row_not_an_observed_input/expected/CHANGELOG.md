# Golden Output Changes

## Pending — python_param_skip_row_not_an_observed_input (1)

Reason:
RIPR-SPEC-0028: an unconditionally skipped pytest.param row is not an observed input (#17845)

Command:
`cargo xtask goldens bless python_param_skip_row_not_an_observed_input --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
