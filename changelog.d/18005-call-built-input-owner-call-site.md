<!-- section: Fixed -->
- Rust: the call-built boundary input reading now locates the owner call at an identifier boundary and reads the right argument slot, so `rescore(big())` no longer stands in for owner `score`, and `Type::score(&recv, big())` reads `big()` as the first declared parameter after the receiver; an unparsable call stays unresolved (#18005).
