# Golden Output Changes

## Pending — typescript_rtl_screen_query_helper_arm (1)

Reason:
RIPR-SPEC-0243: #17571 screen-query credit needs the test props to select the literal arm (review 6280290294 of #18729)

Command:
`cargo xtask goldens bless typescript_rtl_screen_query_helper_arm --reason "..."`

Updated:
- `expected/check.json`
- `expected/human-full.txt`

## Pending — typescript_rtl_screen_query_helper_arm (2)

Reason:
RIPR-SPEC-0243: re-bless after main merge; main's next-step wording for an owner call reached through an imported helper replaces the import-path hint (1 line, class unchanged)

Command:
`cargo xtask goldens bless typescript_rtl_screen_query_helper_arm --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — typescript_rtl_screen_query_helper_arm (3)

Reason:
RIPR-SPEC-0243 rule 7a: main's static-limit wording for missing_import_graph (#17571)

Command:
`cargo xtask goldens bless typescript_rtl_screen_query_helper_arm --reason "..."`

Updated:
- `expected/check.json`
- `expected/human-full.txt`
