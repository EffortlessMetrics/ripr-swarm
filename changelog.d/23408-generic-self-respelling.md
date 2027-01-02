<!-- section: Fixed -->
- Rust: writing `Self` for the name of a generic type inside its own `impl` or
  definition (`-> Pair<A, B>` to `-> Self`, the `clippy::use_self` cleanup) is no
  longer reported as changed behavior (#23408).
