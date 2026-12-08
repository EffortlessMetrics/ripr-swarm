<!-- section: Fixed -->
- An exact Rust assertion on an owner whose returned tail is `f(..).unwrap_or(..)` or `.unwrap_or_default()` now confirms a change inside the receiver, as it already did for `.unwrap()`, so `ripr check` no longer reports a test gap and offers a stub for a change the assertion pins. A change in the fallback argument stays unconfirmed (#17345).
