# Golden Output Changes

## Pending — python_uncredited_bool_assert_on_boundary (1)

Reason:
RIPR-SPEC-0028: new fixture for #17344 (uncredited assertFalse on the changed boundary withholds the Python repair card)

Command:
`cargo xtask goldens bless python_uncredited_bool_assert_on_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_uncredited_bool_assert_on_boundary (2)

Reason:
RIPR-SPEC-0028: #17344 a truthiness assertion that already calls the owner on the changed boundary withholds the Python repair card; the finding stays weakly_exposed and names that assertion

Command:
`cargo xtask goldens bless python_uncredited_bool_assert_on_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_uncredited_bool_assert_on_boundary (3)

Reason:
RIPR-SPEC-0122: #17344 Start here asks to run the existing on-boundary test first instead of adding a new one

Command:
`cargo xtask goldens bless python_uncredited_bool_assert_on_boundary --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_uncredited_bool_assert_on_boundary (4)

Reason:
RIPR-SPEC-0085: a withheld on-boundary Python card names the run-first step on the repair-start line instead of a printed verify command (#17344)

Command:
`cargo xtask goldens bless python_uncredited_bool_assert_on_boundary --reason "..."`

Updated:
- `expected/human.txt`
