# Golden Output Changes

## Pending — owner_pin_collapsing_step_before_fallback_control (1)

Reason:
RIPR-SPEC-0197: a value-collapsing step before an unwrap_or fallback refuses the exact pin (#17872)

Command:
`cargo xtask goldens bless owner_pin_collapsing_step_before_fallback_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
