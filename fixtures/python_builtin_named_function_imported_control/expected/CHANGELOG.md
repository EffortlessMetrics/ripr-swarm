# Golden Output Changes

## Pending — python_builtin_named_function_imported_control (1)

Reason:
RIPR-SPEC-0238: new fixture for #17858 builtin call relation

Command:
`cargo xtask goldens bless python_builtin_named_function_imported_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_builtin_named_function_imported_control (2)

Reason:
RIPR-SPEC-0238: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless python_builtin_named_function_imported_control --reason "..."`

Updated:
- `expected/human.txt`
