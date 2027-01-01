<!-- section: Fixed -->
- Rust: a `#[macro_use]` module inside a macro call (`cfg_trace! { #[macro_use] mod trace; }`) no longer makes every `assert_eq!` of the workspace unreadable. Only tests in the same file, or in files that only the macro compiles, keep the doubt. (#23181)
