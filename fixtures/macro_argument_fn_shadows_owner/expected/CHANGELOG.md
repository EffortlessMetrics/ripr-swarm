# Golden Output Changes

## Pending — macro_argument_fn_shadows_owner (1)

Reason:
New case for RIPR-SPEC-0175 (#20180): a fn named like the owner declared inside a macro argument is what the call runs.

Command:
`cargo xtask goldens bless macro_argument_fn_shadows_owner --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — macro_argument_fn_shadows_owner (2)

Reason:
RIPR-SPEC-0175: full human output for the honesty corpus rows (#20180)

Command:
`cargo xtask goldens bless macro_argument_fn_shadows_owner --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — macro_argument_fn_shadows_owner (3)

Reason:
RIPR-SPEC-0175: history-sync join names the uncredited linkage; class unchanged

Command:
`cargo xtask goldens bless macro_argument_fn_shadows_owner --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
