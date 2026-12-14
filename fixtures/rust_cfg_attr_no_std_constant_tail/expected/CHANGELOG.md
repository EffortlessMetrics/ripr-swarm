# Golden Output Changes

## Pending — rust_cfg_attr_no_std_constant_tail (1)

Reason:
RIPR-SPEC-0001 #15274: a lint/doc/no_std-only cfg_attr is no base-owner gate, so the replaced constant tail reaches the returned value

Command:
`cargo xtask goldens bless rust_cfg_attr_no_std_constant_tail --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_cfg_attr_no_std_constant_tail (2)

Reason:
RIPR-SPEC-0001: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless rust_cfg_attr_no_std_constant_tail --reason "..."`

Updated:
- `expected/human.txt`
