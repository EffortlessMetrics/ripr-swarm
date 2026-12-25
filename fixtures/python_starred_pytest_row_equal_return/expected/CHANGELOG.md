# Golden Output Changes

## Pending — python_starred_pytest_row_equal_return (2)

Reason:
RIPR-SPEC-0311: the generic no-repair-card reason no longer denies a Missing check the finding prints (#19532)

Command:
`cargo xtask goldens bless python_starred_pytest_row_equal_return --reason "..."`

Updated:
- `expected/human.txt`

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
RIPR-SPEC-0028: a Python finding a base would not start says it has no startable repair packet instead of pointing at --base (#17401)

Command:
`cargo xtask goldens bless python_starred_pytest_row_equal_return --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_starred_pytest_row_equal_return (3)

Reason:
RIPR-SPEC-0122: Python verify confidence moves outside the executable Bash command for #17363.

Operation:
Scoped mechanical transformation of only the retired verify-confidence line; unrelated active wording migrations were not swept.

Updated:
- `expected/human.txt`
- `expected/human-full.txt`
