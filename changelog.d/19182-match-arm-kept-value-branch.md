<!-- section: Fixed -->
- A Rust match arm whose one-line body is rewritten to a branch that keeps the old value on one side, such as `Kind::A => 7` to `Kind::A => if strict { 7 } else { 21 }`, no longer reads `exposed` just because a test selects the arm: a test that takes the kept branch passes on both versions, so the finding now reads `weakly_exposed` (#19182).
