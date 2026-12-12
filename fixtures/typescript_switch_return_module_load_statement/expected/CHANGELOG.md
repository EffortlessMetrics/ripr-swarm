# Golden Output Changes

## Pending — typescript_switch_return_module_load_statement (1)

Reason:
RIPR-SPEC-0243: #18074 switch-return witness reads the owner inside a module with inert siblings

Command:
`cargo xtask goldens bless typescript_switch_return_module_load_statement --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_switch_return_module_load_statement (2)

Reason:
RIPR-SPEC-0243: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless typescript_switch_return_module_load_statement --reason "..."`

Updated:
- `expected/human.txt`
