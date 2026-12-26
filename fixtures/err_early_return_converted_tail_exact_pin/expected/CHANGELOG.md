# Golden Output Changes

## Pending — err_early_return_converted_tail_exact_pin (1)

Reason:
RIPR-SPEC-0197: initial golden for the #15274 converted-error exits beside an early error return

Command:
`cargo xtask goldens bless err_early_return_converted_tail_exact_pin --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — err_early_return_converted_tail_exact_pin (2)

Reason:
RIPR-SPEC-0197: full human golden for the #15274 converted-error exits beside an early error return

Command:
`cargo xtask goldens bless err_early_return_converted_tail_exact_pin --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — err_early_return_converted_tail_exact_pin (3)

Reason:
RIPR-SPEC-0197: the inserted text guard reads exposed with its pinned return (#5305)

Command:
`cargo xtask goldens bless err_early_return_converted_tail_exact_pin --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
