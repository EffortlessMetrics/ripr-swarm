<!-- section: Fixed -->
- A Rust assertion on an error payload can miss a change that another input
  reaches in the same error arm. The analyzer now recognizes that case (#17309).
