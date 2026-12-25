<!-- section: Fixed -->
- Rust: whether a changed file that no target compiles (such as `src/main.rs` under `autobins = false`) is left out no longer depends on unrelated packages. A file that is not UTF-8, which rustc refuses, no longer makes the whole tree unknown, and in a `--committed` check a tracked Rust file or manifest deleted from the working tree is read from `HEAD` instead (#20777).
