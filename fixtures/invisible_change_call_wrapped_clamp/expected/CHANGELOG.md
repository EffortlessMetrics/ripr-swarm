# Golden Output Changes

## Pending — invisible_change_call_wrapped_clamp (1)

Reason:
RIPR-SPEC-0197: a clamp passed through a shared call wrapper is read through the call; equal arguments are not exposed (#17347)

Command:
`cargo xtask goldens bless invisible_change_call_wrapped_clamp --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
