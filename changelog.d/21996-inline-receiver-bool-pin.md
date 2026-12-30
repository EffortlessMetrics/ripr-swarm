<!-- section: Fixed -->
- Rust: `assert!(V { name: "".to_string() }.is_blank())` now clears a changed `bool` method, as `let v = V { .. }; assert!(v.is_blank());` already did. A dot inside the value written in place was read as the method call (#21996).
