<!-- section: Fixed -->
- Rust: a clamp such as `if min > 20 { return 20; } min` no longer reads `exposed` because a test passes 20, and `ripr repair` no longer asks for that test. Both sides return 20 there, so the test passes with or without the clamp. When the limit moved, ripr asks for an input between the old and the new one (#21839).
