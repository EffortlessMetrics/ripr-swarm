# Golden Output Changes

## Pending — python_uncredited_bool_assert_off_boundary (1)

Reason:
RIPR-SPEC-0028: new fixture for #17344 (uncredited assertFalse on the changed boundary withholds the Python repair card)

Command:
`cargo xtask goldens bless python_uncredited_bool_assert_off_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_uncredited_bool_assert_off_boundary (2)

Reason:
RIPR-SPEC-0108: #17329 sign fix (#17349) names the negative boundary n == -1 on the off-boundary control

Command:
`cargo xtask goldens bless python_uncredited_bool_assert_off_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
