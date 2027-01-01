# Golden Output Changes

## Pending — rust_module_qualified_hop_test_module_glob (1)

Reason:
RIPR-SPEC-0159: a test in the wrapper's own file reaches a helper called by module path (#21087)

Command:
`cargo xtask goldens bless rust_module_qualified_hop_test_module_glob --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
