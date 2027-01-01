# Golden Output Changes

## Pending — python_method_replaced_by_test_no_same_stem (1)

Reason:
RIPR-SPEC-0028 / #19506: new fixture; a test that only stores to the changed method gets no name-proximity relation (native pytest passes on old and new source)

Command:
`cargo xtask goldens bless python_method_replaced_by_test_no_same_stem --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_method_replaced_by_test_no_same_stem (2)

Reason:
RIPR-SPEC-0108 / #19506: add the full human classification projection the honesty corpus reads; class and JSON unchanged

Command:
`cargo xtask goldens bless python_method_replaced_by_test_no_same_stem --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_method_replaced_by_test_no_same_stem (3)

Reason:
RIPR-SPEC-0026: unplaced and compound Python boundaries name the analyzer limit and a conditional manual step instead of a test edit (#10985, #14345)

Command:
`cargo xtask goldens bless python_method_replaced_by_test_no_same_stem --reason "..."`

Updated:
- `expected/human.txt`
