# Golden Output Changes

## Pending — python_module_call_reaches_changed_default (1)

Reason:
RIPR-SPEC-0238: verdict row 5 reads module and alias calls and every other route to the changed default (#20448)

Command:
`cargo xtask goldens bless python_module_call_reaches_changed_default --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
