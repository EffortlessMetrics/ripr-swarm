# Golden Output Changes

## Pending — python_param_named_skip (1)

Reason:
RIPR-SPEC-0238 rule 24, #17963. Pytest skips the only case on both versions. The finding names `pytest.mark.skip` as the reason the test never runs.

Command:
`ripr check --root fixtures/python_param_named_skip/input --diff fixtures/python_param_named_skip/diff.patch --mode fast` with the JSON, human and full human formats.

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
