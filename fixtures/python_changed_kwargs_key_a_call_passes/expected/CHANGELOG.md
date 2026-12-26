# Golden Output Changes

## Pending — python_changed_kwargs_key_a_call_passes (1)

Reason:
RIPR-SPEC-0238: One `exposed` finding: a strong call supplies the old key.

Command:
`cargo xtask goldens bless python_changed_kwargs_key_a_call_passes --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
