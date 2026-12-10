# Golden Output Changes

## Pending — err_tuple_payload_raw_identifier_enumerate_control (1)

Reason:
RIPR-SPEC-0197: workspace enumerate refuses index evidence (#17227 review)

Command:
`cargo xtask goldens bless err_tuple_payload_raw_identifier_enumerate_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — err_tuple_payload_raw_identifier_enumerate_control (2)

Reason:
RIPR-SPEC-0197: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless err_tuple_payload_raw_identifier_enumerate_control --reason "..."`

Updated:
- `expected/human.txt`

## Pending — err_tuple_payload_raw_identifier_enumerate_control (3)

Reason:
RIPR-SPEC-0197: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless err_tuple_payload_raw_identifier_enumerate_control --reason "..."`

Updated:
- `expected/human.txt`
