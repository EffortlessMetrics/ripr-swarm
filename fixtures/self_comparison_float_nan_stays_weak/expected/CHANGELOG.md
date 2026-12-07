# Golden Output Changes

## Pending — self_comparison_float_nan_stays_weak (1)

Reason:
RIPR-SPEC-0094: contrast for the #13037 self-comparison heuristic; a NaN-capable float copy comparison stays weak (#16227)

Command:
`cargo xtask goldens bless self_comparison_float_nan_stays_weak --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — self_comparison_float_nan_stays_weak (2)

Reason:
RIPR-SPEC-0094: #13037 review 7111459915, a self-comparison row says static analysis did not establish discrimination instead of 'too weak'; next step names verification or an independent expected value. Wording only; class and strength unchanged.

Command:
`cargo xtask goldens bless self_comparison_float_nan_stays_weak --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — self_comparison_float_nan_stays_weak (3)

Reason:
RIPR-SPEC-0122: merge of main, adopt main's Summary candidate-line and Terms gloss wording (#15313, #15336) in this PR's new fixtures; no class, strength or row change

Command:
`cargo xtask goldens bless self_comparison_float_nan_stays_weak --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — self_comparison_float_nan_stays_weak (4)

Reason:
RIPR-SPEC-0122: merge of main, adopt main's weak legend gloss wording in this PR's new fixture; no class, strength or row change

Command:
`cargo xtask goldens bless self_comparison_float_nan_stays_weak --reason "..."`

Updated:
- `expected/human.txt`

## Pending — self_comparison_float_nan_stays_weak (5)

Reason:
RIPR-SPEC-0094: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge e38fcc5615e033a138a8ac1383232c29258a6900; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47789628079); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge e38fcc56

Command:
`cargo xtask goldens bless self_comparison_float_nan_stays_weak --reason "..."`

Updated:
- `expected/human.txt`
