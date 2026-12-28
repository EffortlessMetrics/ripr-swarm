# Golden output change: javascript_rounding_wrap_whole_input

Reason:
RIPR-SPEC-0087: the packet no longer repeats a call the related test already checks, or that is not shown to reach the boundary (#22231)

Command:
`cargo xtask goldens bless javascript_rounding_wrap_whole_input --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
