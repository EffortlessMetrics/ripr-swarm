<!-- section: Fixed -->
- TypeScript preview no longer stops with an internal error, losing every TypeScript finding, when a changed line has non-ASCII text such as `"日本"` before a changed default value or `??` operand. The same mistake is fixed in 16 more Rust, Python and TypeScript readers, which could stop at a non-ASCII character next to a name or cut a long line inside one (#17514).
