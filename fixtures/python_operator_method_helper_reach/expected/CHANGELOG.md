# Golden Output Changes

## Pending — python_operator_method_helper_reach

Reason:
RIPR-SPEC-0028: a module helper is reached through an operator of its calling method's class (#17472)

Command:
`cargo xtask goldens bless python_operator_method_helper_reach --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_operator_method_helper_reach (1)

Reason:
RIPR-SPEC-0028: main's helper-only reach wording and #17855 call chain (through compare); class unchanged

Command:
`cargo xtask goldens bless python_operator_method_helper_reach --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_operator_method_helper_reach (2)

Reason:
RIPR-SPEC-0028: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless python_operator_method_helper_reach --reason "..."`

Updated:
- `expected/human.txt`
