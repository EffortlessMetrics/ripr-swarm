<!-- section: Fixed -->
- A changed Rust `match` arm body no longer reads `exposed` through the arm's selection when the change sits inside a call that can give one value for both versions, such as `Kind::A => cap.min(10)` edited to `cap.min(11)`: the finding now reads `weakly_exposed` (#17871).
