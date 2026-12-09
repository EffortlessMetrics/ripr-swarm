# Golden Output Changes

## Pending — python_raises_earlier_guard_control (1)

Reason:
RIPR-SPEC-0224: #17974 exception pin on an earlier guard does not observe a later non-raising line

Command:
`cargo xtask goldens bless python_raises_earlier_guard_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
