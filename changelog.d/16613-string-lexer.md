<!-- section: Fixed -->
- Skip the string lexer’s per-byte walk when Rust source contains no double
  quote, reducing repeated work on large numeric match arms (#16613).
