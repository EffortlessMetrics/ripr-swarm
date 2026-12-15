# Golden Output Changes

## Pending — python_isinstance_guard_container_input_no_exposed_credit (1)

Reason:
RIPR-SPEC-0260: #17393 an isinstance guard a container input never satisfies keeps a guarded edit off exposed

Command:
`cargo xtask goldens bless python_isinstance_guard_container_input_no_exposed_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_isinstance_guard_container_input_no_exposed_credit (2)

Reason:
RIPR-SPEC-0260: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless python_isinstance_guard_container_input_no_exposed_credit --reason "..."`

Updated:
- `expected/human.txt`
