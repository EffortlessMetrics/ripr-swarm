# Golden Output Changes

## Pending — self_comparison_float_nan_stays_weak (cwd placeholders)

Reason:
Replace machine-specific absolute paths in human goldens with `<cwd>/` placeholders for hosted golden comparison.

Command:
`cargo xtask goldens bless self_comparison_float_nan_stays_weak --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — self_comparison_float_nan_stays_weak (#16227)

Reason:
#16227: non-reflexive `f64` push on `side_effect` admits the copy self-comparison through owner-side authority (`exposed`); `call_deletion` stays `weakly_exposed`.

Command:
`cargo xtask goldens bless self_comparison_float_nan_stays_weak --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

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
RIPR-SPEC-0094: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless self_comparison_float_nan_stays_weak --reason "..."`

Updated:
- `expected/human.txt`

## Pending — self_comparison_float_nan_stays_weak (6)

Reason:
RIPR-SPEC-0094: normalize check.json formatting; human paths use <cwd>/ without machine-specific config line

Command:
`cargo xtask goldens bless self_comparison_float_nan_stays_weak --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
