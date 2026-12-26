# Golden Output Changes

## Pending — whole_value_earlier_let_old_pin (1)

Reason:
RIPR-SPEC-0225: #19190 the old whole-value field reading takes its earlier lets from the old owner

Command:
`cargo xtask goldens bless whole_value_earlier_let_old_pin --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — whole_value_earlier_let_old_pin (2)

Reason:
RIPR-SPEC-0225: #19190 add the human-full golden for the whole-value earlier-let fixtures

Command:
`cargo xtask goldens bless whole_value_earlier_let_old_pin --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — whole_value_earlier_let_old_pin (3)

Reason:
RIPR-SPEC-0225: #19190 main's refusal of an old-value pin is kept (decision 14, review round 12)

Command:
`cargo xtask goldens bless whole_value_earlier_let_old_pin --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — whole_value_earlier_let_old_pin (4)

Reason:
RIPR-SPEC-0225 decision 14: honest old-value pin reads exposed (#19572)

Command:
`cargo xtask goldens bless whole_value_earlier_let_old_pin --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — whole_value_earlier_let_old_pin (5)

Reason:
RIPR-SPEC-0225: #19572 whole-old pin credits exposed field in default human triage

Command:
`cargo xtask goldens bless whole_value_earlier_let_old_pin --reason "..."`

Updated:
- `expected/human.txt`

## Pending — whole_value_earlier_let_old_pin (6)

Reason:
RIPR-SPEC-0157: a changed let read only on covered changed lines has no finding of its own (#21212)

Command:
`cargo xtask goldens bless whole_value_earlier_let_old_pin --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
