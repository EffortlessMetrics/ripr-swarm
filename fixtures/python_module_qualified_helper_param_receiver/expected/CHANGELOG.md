# Golden Output Changes

## Pending — python_module_qualified_helper_param_receiver (1)

Reason:
RIPR-SPEC-0028: new fixture for #17854 module-qualified helper call

Command:
`cargo xtask goldens bless python_module_qualified_helper_param_receiver --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_module_qualified_helper_param_receiver (2)

Reason:
RIPR-SPEC-0028: re-bless after main changed the no_static_path next-step wording

Command:
`cargo xtask goldens bless python_module_qualified_helper_param_receiver --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_module_qualified_helper_param_receiver (3)

Reason:
RIPR-SPEC-0028: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless python_module_qualified_helper_param_receiver --reason "..."`

Updated:
- `expected/human.txt`
