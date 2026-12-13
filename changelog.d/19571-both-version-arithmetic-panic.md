<!-- section: Fixed -->
- Rust: an exact pin on a call that panics on both the old and the new owner (`rem(i32::MIN, -1)`, `div(5, 0)`) no longer reads `exposed`. The closed integer reader evaluated `MIN % -1` as `0`, where Rust panics, and read a zero divisor as no evidence; the same arithmetic panic on both versions now withholds the pin (#19571).
