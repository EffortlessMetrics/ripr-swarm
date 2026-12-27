# Golden Output Changes

## Pending — whole_value_earlier_let_mixed_pin (1)

Reason:
RIPR-SPEC-0225: #19190 the old whole-value field reading takes its earlier lets from the old owner

Command:
`cargo xtask goldens bless whole_value_earlier_let_mixed_pin --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — whole_value_earlier_let_mixed_pin (2)

Reason:
RIPR-SPEC-0225: #19190 add the human-full golden for the whole-value earlier-let fixtures

Command:
`cargo xtask goldens bless whole_value_earlier_let_mixed_pin --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — whole_value_earlier_let_mixed_pin (3)

Reason:
RIPR-SPEC-0225: main added a binding_return_relation evidence line; class unchanged

Command:
`cargo xtask goldens bless whole_value_earlier_let_mixed_pin --reason "..."`

Updated:
- `expected/check.json`

## Pending — whole_value_earlier_let_mixed_pin (4)

Reason:
RIPR-SPEC-0225 #7894: the repo reading no longer credits a field the pinned record contradicts, so the repair line names the missing field assertion; verdicts unchanged

Command:
`cargo xtask goldens bless whole_value_earlier_let_mixed_pin --reason "..."`

Updated:
- `expected/human.txt`
