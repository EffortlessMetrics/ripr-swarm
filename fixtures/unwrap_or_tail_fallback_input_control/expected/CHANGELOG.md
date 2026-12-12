# Golden Output Changes

## Pending — unwrap_or_tail_fallback_input_control (1)

Reason:
RIPR-SPEC-0197: an exact pin on the unwrap_or fallback value does not confirm a receiver change (#17345)

Command:
`cargo xtask goldens bless unwrap_or_tail_fallback_input_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — unwrap_or_tail_fallback_input_control (2)

Reason:
RIPR-SPEC-0197: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless unwrap_or_tail_fallback_input_control --reason "..."`

Updated:
- `expected/human.txt`
