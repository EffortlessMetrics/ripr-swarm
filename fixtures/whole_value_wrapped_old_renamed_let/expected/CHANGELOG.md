# Golden Output Changes

## Pending — whole_value_wrapped_old_renamed_let (1)

Reason:
RIPR-SPEC-0225: #19190 a wrapped old initializer over a renamed let refuses the whole-value pin

Command:
`cargo xtask goldens bless whole_value_wrapped_old_renamed_let --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — whole_value_wrapped_old_renamed_let (2)

Reason:
RIPR-SPEC-0157: a changed let read only on covered changed lines has no finding of its own (#21212)

Command:
`cargo xtask goldens bless whole_value_wrapped_old_renamed_let --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
