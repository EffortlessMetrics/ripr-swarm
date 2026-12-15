# Golden Output Changes

## Pending — python_predicate_parameter_token_owner_call_control (1)

Reason:
RIPR-SPEC-0238: #17434 an owner parameter name on a changed predicate is an input operand, not observation of the branch

Command:
`cargo xtask goldens bless python_predicate_parameter_token_owner_call_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_predicate_parameter_token_owner_call_control (2)

Reason:
RIPR-SPEC-0238: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless python_predicate_parameter_token_owner_call_control --reason "..."`

Updated:
- `expected/human.txt`
