# Golden Output Changes

## Pending — returned_comparison_panic_guard_control (1)

Reason:
RIPR-SPEC-0186: new fixture, a guard behind a process exit is no boundary check (#20216)

Command:
`cargo xtask goldens bless returned_comparison_panic_guard_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
