# Golden Output Changes

## Pending — python_predicate_parameter_token_passthrough_field_no_exposed_credit (3)

Reason:
RIPR-SPEC-0311: the generic no-repair-card reason no longer denies a Missing check the finding prints (#19532)

Command:
`cargo xtask goldens bless python_predicate_parameter_token_passthrough_field_no_exposed_credit --reason "..."`

Updated:
- `expected/human.txt`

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
RIPR-SPEC-0238: #17850 reads DecodeError("bad", doc, 1) as a constructor boundary row; pos 1 < len(doc) under both versions, so the stop reason is boundary_input_not_matched; class stays weakly_exposed

Command:
`cargo xtask goldens bless python_predicate_parameter_token_passthrough_field_no_exposed_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_predicate_parameter_token_passthrough_field_no_exposed_credit (4)

Reason:
RIPR-SPEC-0108: constructor rows abstain when __init__ passes self to a call (ValueError.__init__(self, ...)); reading returns to main's weakly_exposed without the unmatched cap

Command:
`cargo xtask goldens bless python_predicate_parameter_token_passthrough_field_no_exposed_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_predicate_parameter_token_passthrough_field_no_exposed_credit (5)

Reason:
RIPR-SPEC-0028: #19864 abstaining constructor rows fail closed on unread inputs (class unchanged)

Command:
`cargo xtask goldens bless python_predicate_parameter_token_passthrough_field_no_exposed_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_predicate_parameter_token_passthrough_field_no_exposed_credit (6)

Reason:
RIPR-SPEC-0122: Python verify confidence moves outside the executable Bash command for #17363.

Operation:
Scoped mechanical transformation of only the retired verify-confidence line; unrelated active wording migrations were not swept.

Updated:
- `expected/human.txt`
- `expected/human-full.txt`
