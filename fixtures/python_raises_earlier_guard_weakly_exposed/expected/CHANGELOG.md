# Golden Output Changes

## Pending — python_raises_earlier_guard_weakly_exposed (1)

Reason:
RIPR-SPEC-0224: #17974 over-credit fixtures

Command:
`cargo xtask goldens bless python_raises_earlier_guard_weakly_exposed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_raises_earlier_guard_weakly_exposed (2)

Reason:
RIPR-SPEC-0224: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless python_raises_earlier_guard_weakly_exposed --reason "..."`

Updated:
- `expected/human.txt`
