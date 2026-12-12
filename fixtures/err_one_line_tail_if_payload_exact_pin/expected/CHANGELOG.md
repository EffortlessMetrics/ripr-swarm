# Golden Output Changes

## Pending — err_one_line_tail_if_payload_exact_pin (1)

Reason:
RIPR-SPEC-0197: #17305 one-line error-variant reroute

Command:
`cargo xtask goldens bless err_one_line_tail_if_payload_exact_pin --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — err_one_line_tail_if_payload_exact_pin (2)

Reason:
RIPR-SPEC-0197: recapture after #17185 moved the evidence legend

Command:
`cargo xtask goldens bless err_one_line_tail_if_payload_exact_pin --reason "..."`

Updated:
- `expected/human.txt`

## Pending — err_one_line_tail_if_payload_exact_pin (3)

Reason:
RIPR-SPEC-0197: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless err_one_line_tail_if_payload_exact_pin --reason "..."`

Updated:
- `expected/human.txt`
