# Golden Output Changes

## Pending — flow_effect_sink_kinds (1)

Reason:
RIPR-SPEC-0001: disclose the baseline public effect sinks, generic fallback and configuration over event precedence for #3024.

Command:
`cargo xtask goldens bless flow_effect_sink_kinds --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — flow_effect_sink_kinds (2)

Reason:
RIPR-SPEC-0001: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless flow_effect_sink_kinds --reason "..."`

Updated:
- `expected/human.txt`
