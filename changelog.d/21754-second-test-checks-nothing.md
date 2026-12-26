<!-- section: Fixed -->
- Rust: a changed function whose only exact assertion holds on both versions no longer reads `exposed` because a second test calls it without checking the result, for example with `let _ = area(5);`, `drop`, `black_box` or `catch_unwind` (#21754).
