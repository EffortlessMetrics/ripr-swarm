# Golden Output Changes

## Pending — call_wrapped_clamp_separating_input_exposed (1)

Reason:
RIPR-SPEC-0197: a clamp passed through a shared call wrapper is read through the call; equal arguments are not exposed (#17347)

Command:
`cargo xtask goldens bless call_wrapped_clamp_separating_input_exposed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
