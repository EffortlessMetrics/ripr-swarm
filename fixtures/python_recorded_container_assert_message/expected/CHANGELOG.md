# Golden Output Changes

## Pending — python_recorded_container_assert_message (1)

Reason:
RIPR-SPEC-0238: a private recorded-value reader in an assert failure message observes neither passing version (#16569)

Command:
`cargo xtask goldens bless python_recorded_container_assert_message --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_recorded_container_assert_message (2)

Reason:
RIPR-SPEC-0108: retain the full human projection for the expected weakly_exposed recorded-container finding (#16569)

Command:
`cargo xtask goldens bless python_recorded_container_assert_message --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_recorded_container_assert_message (3)

Reason:
RIPR-SPEC-0238: the passing assertion and discarded reader-name string do not observe the changed recorded value (#16569)

Command:
`cargo xtask goldens bless python_recorded_container_assert_message --reason "..."`

Updated:
- `expected/check.json`
