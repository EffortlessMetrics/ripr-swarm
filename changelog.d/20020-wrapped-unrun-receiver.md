<!-- section: Fixed -->
- Rust checks no longer credit a wrapped field comparison against literals on a receiver the owner never ran on (`format!("{:?}", other.items)` against `format!("{:?}", vec![20])` where only `c` ran `add`), in the test itself or in a same-file helper called with that receiver (`check(&other)`); a receiver that ran the owner keeps its credit (#20020).
