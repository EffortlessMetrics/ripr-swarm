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

## Pending — typescript_module_entry_beyond_call_bound (2)

Reason:
RIPR-SPEC-0085: #17391 runs the Jest verify command with --coverage=false

Command:
`cargo xtask goldens bless typescript_module_entry_beyond_call_bound --reason "..."`

Updated:
- `expected/check.json`
- `expected/human-full.txt`

## Pending — typescript_module_entry_beyond_call_bound (3)

Reason:
RIPR-SPEC-0243: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless typescript_module_entry_beyond_call_bound --reason "..."`

Updated:
- `expected/human.txt`
