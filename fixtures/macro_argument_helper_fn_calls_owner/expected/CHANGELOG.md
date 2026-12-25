# Golden Output Changes

## Pending — macro_argument_helper_fn_calls_owner (1)

Reason:
New control for RIPR-SPEC-0175 (#20180): an unrelated fn inside a macro argument must not withhold exposed.

Command:
`cargo xtask goldens bless macro_argument_helper_fn_calls_owner --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — macro_argument_helper_fn_calls_owner (2)

Reason:
RIPR-SPEC-0175: full human output for the honesty corpus rows (#20180)

Command:
`cargo xtask goldens bless macro_argument_helper_fn_calls_owner --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — macro_argument_helper_fn_calls_owner (3)

Reason:
RIPR-SPEC-0122: the check screen names the boundary cases ripr cannot judge (#20297)

Command:
`cargo xtask goldens bless macro_argument_helper_fn_calls_owner --reason "..."`

Updated:
- `expected/human.txt`
