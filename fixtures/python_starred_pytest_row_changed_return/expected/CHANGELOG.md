# Golden Output Changes

## Pending — python_starred_pytest_row_changed_return (1)

Reason:
RIPR-SPEC-0108: the starred pytest row accepts only one of the two selected returns (#16974)

Command:
`cargo xtask goldens bless python_starred_pytest_row_changed_return --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_starred_pytest_row_changed_return (2)

Reason:
RIPR-SPEC-0028: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless python_starred_pytest_row_changed_return --reason "..."`

Updated:
- `expected/human.txt`
