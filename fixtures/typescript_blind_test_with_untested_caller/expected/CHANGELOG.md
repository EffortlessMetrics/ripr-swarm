# Golden Output Changes

## Pending — typescript_blind_test_with_untested_caller (1)

Reason:
RIPR-SPEC-0243: a blind direct test beside a tested caller reads unknown and beside an untested one stays a gap (#21048)

Command:
`cargo xtask goldens bless typescript_blind_test_with_untested_caller --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
