<!-- section: Fixed -->
- A stray or empty `.rs` file under a crate's `src/` that no `mod` or `#[path]` mounts no longer turns a cross-crate `exposed` owner pin into `weakly_exposed`. A file any readable or unreadable mount (`cfg_attr` path, macro-emitted `mod`, `include!`) could reach stays a possible owner (#18314).
