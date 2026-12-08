<!-- section: Fixed -->
- A Rust change passed through another function, such as `level(n)` to `level(n.min(4))`, no longer reads `exposed` when every related test asserts the owner only at inputs where both versions pass that function the same argument. The finding stays `weakly_exposed`; a test input where the arguments differ keeps its credit (#17347).
