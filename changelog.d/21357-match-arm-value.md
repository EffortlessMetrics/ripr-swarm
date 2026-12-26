<!-- section: Fixed -->
- Rust: the value of a new or changed `match` arm (`"m" => Some(1000000)`) in an existing function now reads `exposed` when an exact test of that input would fail with the old line. Before, the value stayed `weakly_exposed` whatever the test asserted (#21357).
