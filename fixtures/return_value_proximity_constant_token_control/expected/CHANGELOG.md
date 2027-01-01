# Golden Output Changes

## Pending — return_value_proximity_constant_token_control (1)

Reason:
RIPR-SPEC-0094: #18943 control: a direct caller asserting the owner result keeps exposed

Command:
`cargo xtask goldens bless return_value_proximity_constant_token_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — return_value_proximity_constant_token_control (2)

Reason:
RIPR-SPEC-0094: #18943 control: a direct caller asserting the owner result keeps exposed

Command:
`cargo xtask goldens bless return_value_proximity_constant_token_control --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — return_value_proximity_constant_token_control (3)

Reason:
RIPR-SPEC-0094: a same-file test that calls only std names lends no oracle to an inherent owner (#17469 over #18943)

Command:
`cargo xtask goldens bless return_value_proximity_constant_token_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human-full.txt`
