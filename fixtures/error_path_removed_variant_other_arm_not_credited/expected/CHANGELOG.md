# Golden Output Changes

## Pending — error_path_removed_variant_other_arm_not_credited (1)

Reason:
RIPR-SPEC-0106: new fixture for #12110; a pin of the removed variant through an input that selects another arm does not discriminate the change

Command:
`cargo xtask goldens bless error_path_removed_variant_other_arm_not_credited --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — error_path_removed_variant_other_arm_not_credited (2)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; human rendering unchanged

Command:
`cargo xtask goldens bless error_path_removed_variant_other_arm_not_credited --reason "..."`

Updated:
- `expected/check.json`

## Pending — error_path_removed_variant_other_arm_not_credited (3)

Reason:
RIPR-SPEC-0423: additive evidence_stages rows and agent stages= line; no test attribution; human rendering unchanged

Command:
`cargo xtask goldens bless error_path_removed_variant_other_arm_not_credited --reason "..."`

Updated:
- `expected/check.json`

## Pending — error_path_removed_variant_other_arm_not_credited (4)

Reason:
RIPR-SPEC-0108: #16609 discriminate summary says assertions exist but none is established as observing the change, instead of no assertion found

Command:
`cargo xtask goldens bless error_path_removed_variant_other_arm_not_credited --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
