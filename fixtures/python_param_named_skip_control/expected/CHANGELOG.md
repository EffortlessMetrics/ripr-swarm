# Golden Output Changes

## Pending — python_param_named_skip_control (1)

Reason:
RIPR-SPEC-0238 rule 24, #17963. The condition is false. Pytest runs the test, which passes on the old expression and fails on the new one.

Command:
`ripr check --root fixtures/python_param_named_skip_control/input --diff fixtures/python_param_named_skip_control/diff.patch --mode fast` with the JSON, human and full human formats.

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
