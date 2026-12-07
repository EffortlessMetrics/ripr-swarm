# Golden Output Changes

## Pending — python_guarded_field_value_untaken (1)

Reason:
RIPR-SPEC-0260 / #13621: new fixture; the only test never enters total < 0, so the changed field value is weakly_exposed

Command:
`cargo xtask goldens bless python_guarded_field_value_untaken --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_guarded_field_value_untaken (2)

Reason:
RIPR-SPEC-0108 / #13621: produce the required full human classification projection for the new guarded field-value fixture

Command:
`cargo xtask goldens bless python_guarded_field_value_untaken --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_guarded_field_value_untaken (3)

Reason:
RIPR-SPEC-0422: additive evidence_stages rows (#13443); fixture landed after the 905-fixture bless, main-health recovery

Command:
`cargo xtask goldens bless python_guarded_field_value_untaken --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_guarded_field_value_untaken (4)

Reason:
RIPR-SPEC-0122: one blank line, not two, separates the More block from a trailing Note (#14318)

Command:
`cargo xtask goldens bless python_guarded_field_value_untaken --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_guarded_field_value_untaken (5)

Reason:
human-full: one blank line, not two, separates the last finding from a trailing Note (#14318)

Command:
`cargo xtask goldens bless python_guarded_field_value_untaken --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_guarded_field_value_untaken (6)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless python_guarded_field_value_untaken --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_guarded_field_value_untaken (7)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless python_guarded_field_value_untaken --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_guarded_field_value_untaken (8)

Reason:
RIPR-SPEC-0260: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge e38fcc5615e033a138a8ac1383232c29258a6900; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47789628079); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge e38fcc56

Command:
`cargo xtask goldens bless python_guarded_field_value_untaken --reason "..."`

Updated:
- `expected/human.txt`
