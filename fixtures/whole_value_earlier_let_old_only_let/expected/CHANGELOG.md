# Golden Output Changes

## Pending — whole_value_earlier_let_old_only_let (1)

Reason:
RIPR-SPEC-0225: #19190 an old-only let on an unshown old owner refuses the whole-value pin

Command:
`cargo xtask goldens bless whole_value_earlier_let_old_only_let --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — whole_value_earlier_let_old_only_let (2)

Reason:
RIPR-SPEC-0225: #19190 add the human-full golden for the old-only let fixture

Command:
`cargo xtask goldens bless whole_value_earlier_let_old_only_let --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — whole_value_earlier_let_old_only_let (3)

Reason:
RIPR-SPEC-0225: main added a binding_return_relation evidence line; class unchanged

Command:
`cargo xtask goldens bless whole_value_earlier_let_old_only_let --reason "..."`

Updated:
- `expected/check.json`

## Pending — whole_value_earlier_let_old_only_let (4)

Reason:
RIPR-SPEC-0157: a changed let read only on covered changed lines has no finding of its own (#21212)

Command:
`cargo xtask goldens bless whole_value_earlier_let_old_only_let --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
