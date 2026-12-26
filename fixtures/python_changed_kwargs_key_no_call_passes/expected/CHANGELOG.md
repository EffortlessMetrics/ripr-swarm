# Golden Output Changes

## Pending — python_changed_kwargs_key_no_call_passes (1)

Reason:
RIPR-SPEC-0238: One `weakly_exposed` finding whose missing check asks for a call with the keyword `pad` or `margin`.

Command:
`cargo xtask goldens bless python_changed_kwargs_key_no_call_passes --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
