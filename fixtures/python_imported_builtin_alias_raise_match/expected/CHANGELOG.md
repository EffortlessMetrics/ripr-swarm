# Golden Output Changes

## Pending — python_imported_builtin_alias_raise_match (1)

Reason:
RIPR-SPEC-0238: new negative fixture; an imported alias of the old builtin under an exact match= context stays weakly_exposed (#15356)

Command:
`cargo xtask goldens bless python_imported_builtin_alias_raise_match --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_imported_builtin_alias_raise_match (2)

Reason:
RIPR-SPEC-0238: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge e38fcc5615e033a138a8ac1383232c29258a6900; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47789628079); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge e38fcc56

Command:
`cargo xtask goldens bless python_imported_builtin_alias_raise_match --reason "..."`

Updated:
- `expected/human.txt`
