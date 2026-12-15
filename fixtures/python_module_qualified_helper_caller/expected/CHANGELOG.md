# Golden Output Changes

## Pending — python_module_qualified_helper_caller (1)

Reason:
RIPR-SPEC-0028: new fixture for #17854 module-qualified helper call

Command:
`cargo xtask goldens bless python_module_qualified_helper_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_module_qualified_helper_caller (2)

Reason:
RIPR-SPEC-0028: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless python_module_qualified_helper_caller --reason "..."`

Updated:
- `expected/human.txt`
