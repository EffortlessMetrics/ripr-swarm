<!-- section: Changed -->
- `ripr check` in a Rust workspace whose library file sits beside its `Cargo.toml` finds the library's module files faster: they are parsed on several cores instead of one (#11613).
