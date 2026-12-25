<!-- section: Fixed -->
- A changed Rust comparison keeps its boundary credit when the call takes an earlier return and something it creates re-enters the function behind a name collision: a generic parameter named like a primitive, an item declared by a statement macro, or a `use super::*` inside the function body (#19630).
