# Golden Output Changes

## Pending — python_doctest_glob_skipped_text (1)

Reason:
RIPR-SPEC-0238: a skipped text doctest supplies no reach to later prompts (#18140)

Command:
`cargo xtask goldens bless python_doctest_glob_skipped_text --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_doctest_glob_skipped_text (2)

Reason:
RIPR-SPEC-0238: main's no_static_path next-step wording change applied to the new skipped-text control; class unchanged

Command:
`cargo xtask goldens bless python_doctest_glob_skipped_text --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_doctest_glob_skipped_text (3)

Reason:
RIPR-SPEC-0238: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless python_doctest_glob_skipped_text --reason "..."`

Updated:
- `expected/human.txt`
