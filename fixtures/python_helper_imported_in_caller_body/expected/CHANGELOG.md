# Golden Output Changes

## Pending — python_helper_imported_in_caller_body (1)

Reason:
RIPR-SPEC-0028: new fixture for #19926 in-body import cross-module caller

Command:
`cargo xtask goldens bless python_helper_imported_in_caller_body --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_helper_imported_in_caller_body (2)

Reason:
RIPR-SPEC-0122: the no-related-test headline says in plain words that ripr found no test that checks the change (#12907)

Command:
`cargo xtask goldens bless python_helper_imported_in_caller_body --reason "..."`

Updated:
- `expected/human.txt`
