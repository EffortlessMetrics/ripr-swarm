# Golden Output Changes

## Pending — typescript_vitest_ternary_boundary_whole_call (1)

Reason:
RIPR-SPEC-0243: an exact assertion on an input the changed return evaluates differently witnesses a conditional that gains a comparison; an input both versions agree on does not (#16325)

Command:
`cargo xtask goldens bless typescript_vitest_ternary_boundary_whole_call --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
