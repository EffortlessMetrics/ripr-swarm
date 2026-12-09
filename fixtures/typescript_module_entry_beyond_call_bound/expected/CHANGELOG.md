# Golden Output Changes

## Pending — typescript_module_entry_beyond_call_bound (1)

Reason:
RIPR-SPEC-0243: owner reached past the three-call bound reads unknown (#17562)

Command:
`cargo xtask goldens bless typescript_module_entry_beyond_call_bound --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
