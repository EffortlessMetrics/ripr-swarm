# Golden Output Changes

## Pending — python_starred_pytest_row_equal_return (1)

Reason:
RIPR-SPEC-0108: both length branches render the same expected text for this row (#16974)

Command:
`cargo xtask goldens bless python_starred_pytest_row_equal_return --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_starred_pytest_row_equal_return (2)

Reason:
RIPR-SPEC-0028: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless python_starred_pytest_row_equal_return --reason "..."`

Updated:
- `expected/human.txt`
