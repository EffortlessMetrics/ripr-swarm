<!-- section: Fixed -->
- Rust: a twin test type behind a custom `cfg` is no longer read as compiled out when a cargo config or workspace manifest above a narrowed `--root`, inside the same git checkout, can set that `cfg`; the test then stays unrelated instead of being related to the library's type (#19993).
