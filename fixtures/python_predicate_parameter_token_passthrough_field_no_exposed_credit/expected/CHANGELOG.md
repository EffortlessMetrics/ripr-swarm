# Golden Output Changes

## Pending — python_predicate_parameter_token_passthrough_field_no_exposed_credit (1)

Reason:
RIPR-SPEC-0238: #17434 an owner parameter name on a changed predicate is an input operand, not observation of the branch

Command:
`cargo xtask goldens bless python_predicate_parameter_token_passthrough_field_no_exposed_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_predicate_parameter_token_passthrough_field_no_exposed_credit (2)

Reason:
RIPR-SPEC-0238: #17434 rebased over #17329; the operand reader keeps len(doc), so no boundary input is named and the weakly_exposed finding carries no repair card

Command:
`cargo xtask goldens bless python_predicate_parameter_token_passthrough_field_no_exposed_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_predicate_parameter_token_passthrough_field_no_exposed_credit (3)

Reason:
RIPR-SPEC-0238: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless python_predicate_parameter_token_passthrough_field_no_exposed_credit --reason "..."`

Updated:
- `expected/human.txt`
