# Golden Output Changes

## Pending — python_approx_default_band_absorbs

Reason:
RIPR-SPEC-0238: a bare pytest.approx uses the default band (#17641); human text re-blessed for the #17477 analysis-limit wording

Command:
`cargo xtask goldens bless python_approx_default_band_absorbs --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_approx_default_band_absorbs (1)

Reason:
RIPR-SPEC-0238 includes both pytest defaults. The unsupported_syntax message now names abs=1e-12 alongside rel=1e-6 (#19328).

Command:
`cargo xtask goldens bless python_approx_default_band_absorbs --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
