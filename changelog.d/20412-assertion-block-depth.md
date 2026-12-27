<!-- section: Fixed -->
- Rust: a test whose assertion is nested thousands of levels deep (`assert_eq!(f(1), {{{ .. }}})`, or a long run of `!` or parentheses) no longer stalls `ripr check` for minutes or ends it with a stack overflow. An assertion past the Rust nesting budget is left unread, with no oracle kind or strength claimed for it (#20412).
