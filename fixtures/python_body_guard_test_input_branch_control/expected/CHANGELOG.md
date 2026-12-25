# Golden Output Changes

## Pending — python_body_guard_test_input_branch_control (1)

Reason:
RIPR-SPEC-0028: new fixture for #17881 item 4 (body guard the test does not set)

Command:
`cargo xtask goldens bless python_body_guard_test_input_branch_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_body_guard_test_input_branch_control (2)

Reason:
RIPR-SPEC-0108: add the full human surface the honesty corpus reads (#17881)

Command:
`cargo xtask goldens bless python_body_guard_test_input_branch_control --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_body_guard_test_input_branch_control (3)

Reason:
RIPR-SPEC-0028: #17881 control now asserts only under a branch on a parametrize argument, so it discriminates the parameter rule (review on #18189)

Command:
`cargo xtask goldens bless python_body_guard_test_input_branch_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
