<!-- section: Fixed -->
- A Rust change inside a parenthesized cast operand, such as `(b - 48) as u64` changed to `((b - 48) % 9) as u64`, no longer reads `exposed` when every related test asserts the owner only at inputs where both versions compute the same value. The finding stays `weakly_exposed`; a test input where they differ keeps its credit (#17347).
