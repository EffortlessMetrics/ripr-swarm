# Golden Output Changes

## Pending — python_returned_closure_factory_test_names_limitation (1)

Reason:
RIPR-SPEC-0201: #17437 a closure returned by its factory names the enclosing-factory reach limitation when a test relates to the factory

Command:
`cargo xtask goldens bless python_returned_closure_factory_test_names_limitation --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
