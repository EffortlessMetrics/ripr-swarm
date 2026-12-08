# Golden Output Changes

## Pending — unwrap_or_tail_receiver_exact_pin (1)

Reason:
RIPR-SPEC-0197: a changed receiver of an unwrap_or tail reaches the returned value; a changed fallback does not (#17345)

Command:
`cargo xtask goldens bless unwrap_or_tail_receiver_exact_pin --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
