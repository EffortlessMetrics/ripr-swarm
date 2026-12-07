# Golden Output Changes

## Pending — javascript_tap_registration (1)

Reason:
RIPR-SPEC-0085 and RIPR-SPEC-0108: #9187 named registration, native runner controls and independent oracle pins

Command:
`cargo xtask goldens bless javascript_tap_registration --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — javascript_tap_computed_string_names (2)

Reason:
RIPR-SPEC-0085: regenerate expected output after merging main (evidence_stages and preview note format)

Command:
`cargo xtask goldens bless javascript_tap_computed_string_names --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — javascript_tap_computed_string_names (3)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless javascript_tap_computed_string_names --reason "..."`

Updated:
- `expected/human.txt`

## Pending — javascript_tap_computed_string_names (4)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless javascript_tap_computed_string_names --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — javascript_tap_computed_string_names (5)

Reason:
#15325: JavaScript findings added on main name JavaScript in human output

Command:
`cargo xtask goldens bless javascript_tap_computed_string_names --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — javascript_tap_computed_string_names (6)

Reason:
#16581 (RIPR-SPEC-0088): Retain the source digest for this JavaScript finding without changing exposure, repair eligibility, or human output.

Command:
`cargo xtask goldens bless javascript_tap_computed_string_names --reason "..."`

Updated:
- `expected/check.json`

## Pending — javascript_tap_computed_string_names (7)

Reason:
RIPR-SPEC-0088 (#16710). The computed-name TAP tests use stringify from a destructured CommonJS require. The existing output oracle remains exposed. This binding provides no proved ES import declaration for a call-based repair.

Command:
`cargo xtask goldens bless javascript_tap_computed_string_names --reason "..."`

Updated:
- `expected/check.json`

## Pending — javascript_tap_computed_string_names (8)

Reason:
RIPR-SPEC-0224: project the selected related-test observer or disclose that no eligible row identifies one (#15347).

Command:
`cargo xtask goldens bless javascript_tap_computed_string_names --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
