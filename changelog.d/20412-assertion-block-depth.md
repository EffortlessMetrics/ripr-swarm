<!-- section: Fixed -->
- Rust: a test whose assertion compares against thousands of nested statement blocks (`assert_eq!(f(1), {{{ .. }}})`) no longer ends `ripr check` with a stack overflow after a long stall. The assertion reader unwraps at most 256 nested blocks and reads a deeper operand as it is written (#20412).
