<!-- section: Fixed -->

- Rust literal-row tables and plain pins no longer read the word `as` inside a string, raw string or character literal of an owner-call argument (`over("sold as is")`) as an unresolved cast, so such a test keeps its credit. A real cast beside such text keeps its refusal, and a test body holding a comment is read as before (#19606).
