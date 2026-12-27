# Golden Output Changes

## Pending — owner_pin_guard_and_tail_mixed_pin (1)

Reason:
RIPR-SPEC-0197: a bare-call pin reads the old owner, not the old line over the new owner

Command:
`cargo xtask goldens bless owner_pin_guard_and_tail_mixed_pin --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — owner_pin_guard_and_tail_mixed_pin (2)

Reason:
RIPR-SPEC-0197: add the human-full golden for the bare-call old-owner fixtures

Command:
`cargo xtask goldens bless owner_pin_guard_and_tail_mixed_pin --reason "..."`

Updated:
- `expected/human-full.txt`
