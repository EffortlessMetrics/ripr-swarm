<!-- section: Fixed -->
- Rust: a `#[cfg_attr(windows, path = "windows.rs")] mod imp;` anywhere in a workspace no longer takes the credit from the tests of every package. Only the files it may load stay in doubt. (#23237)
