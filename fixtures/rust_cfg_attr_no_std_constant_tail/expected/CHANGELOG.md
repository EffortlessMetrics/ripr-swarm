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
