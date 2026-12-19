<!-- section: Fixed -->
- A Rust match arm whose one-line body branches, such as `Kind::A => if strict { 10 } else { 20 }`, no longer reads `exposed` for a change inside one branch just because a test selects the arm: a test that takes the other branch passes on both versions, so the finding now reads `weakly_exposed` (#17871).
