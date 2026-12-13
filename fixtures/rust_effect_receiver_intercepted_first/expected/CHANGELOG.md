# Golden Output Changes

## Pending — rust_effect_receiver_intercepted_first (1)

Reason:
RIPR-SPEC-0108: refuse intercepted first observer; native correct and wrong payload controls both pass, preserving weak evidence

Command:
`cargo xtask goldens bless rust_effect_receiver_intercepted_first --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_effect_receiver_intercepted_first (2)

Reason:
RIPR-SPEC-0108: retain composed producer refusal of intercepted first observers with native correct/wrong controls; no exposure promotion

Command:
`cargo xtask goldens bless rust_effect_receiver_intercepted_first --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_effect_receiver_intercepted_first (3)

Reason:
RIPR-SPEC-0108 For rust_effect_receiver_intercepted_first, preserve structured evidence stages from RIPR-SPEC-0423.

Command:
`cargo xtask goldens bless rust_effect_receiver_intercepted_first --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_effect_receiver_intercepted_first (4)

Reason:
RIPR-SPEC-0108: The notifier.send call remains present on both sides. Describe the changed argument in the full human view rather than claiming removal (#15364).

Command:
`cargo xtask goldens bless rust_effect_receiver_intercepted_first --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — rust_effect_receiver_intercepted_first (5)

Reason:
RIPR-SPEC-0108: compose PR #16016 history-sync with protected swarm main (baaaa92024)

Command:
`cargo xtask goldens bless rust_effect_receiver_intercepted_first --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_effect_receiver_intercepted_first (6)

Reason:
RIPR-SPEC-0108: merge swarm main 14e4b0caf9 (#16429 legend wording and #15526 composed fixtures) on Linux 1.95.0

Command:
`cargo xtask goldens bless rust_effect_receiver_intercepted_first --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_effect_receiver_intercepted_first (7)

Reason:
RIPR-SPEC-0108: merge swarm main 4badffabd0 (#16460 Terms wording and 1.217 composed tree) on Linux 1.95.0

Command:
`cargo xtask goldens bless rust_effect_receiver_intercepted_first --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — rust_effect_receiver_intercepted_first (8)

Reason:
the merged tree renders the current legend for a weakly gripped row; the
imported expectation carried the older legend. The finding's class, stage
values and evidence are unchanged.

Command:
`cargo xtask goldens bless rust_effect_receiver_intercepted_first --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_effect_receiver_intercepted_first (9)

Reason:
RIPR-SPEC-0001: history-sync join of public ripr 17006048 with swarm main cbf02183 (#17103)

Command:
`cargo xtask goldens bless rust_effect_receiver_intercepted_first --reason "..."`

Updated:
- `expected/human.txt`
