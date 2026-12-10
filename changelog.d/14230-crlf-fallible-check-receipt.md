<!-- section: Fixed -->
- Rust: a CRLF checkout (for example Windows with `core.autocrlf`) no longer turns an `anyhow::ensure!`-pinned owner value from `exposed` into `weakly_exposed`; the fallible-check receipt now re-reads sources the way the index does (#14230).
