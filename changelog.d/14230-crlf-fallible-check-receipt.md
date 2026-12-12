<!-- section: Fixed -->
- Rust: a CRLF checkout (for example Windows with `core.autocrlf`) no longer turns an owner value pinned by `anyhow::ensure!` from `exposed` into `weakly_exposed`; it now reads the same as the LF checkout (#14230).
