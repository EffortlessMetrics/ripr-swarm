# Golden Output Changes

## Pending — python_approx_default_band_keyword_absorbs (1)

Reason:
RIPR-SPEC-0238: approx(expected=...) keeps pytest's default band (#17641 review)

Command:
`cargo xtask goldens bless python_approx_default_band_keyword_absorbs --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_approx_default_band_keyword_absorbs (2)

Reason:
RIPR-SPEC-0238: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless python_approx_default_band_keyword_absorbs --reason "..."`

Updated:
- `expected/human.txt`
