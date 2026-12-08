<!-- section: Fixed -->
- When ripr ran before the first `cargo build`, its `target/ripr` cache created `target/` and cargo then wrote no `CACHEDIR.TAG`, so `ripr check` listed cargo build output such as `target/debug/build/*/out/*.rs` as gitignored source and advised `git add -f -N`. Cargo's `.rustc_info.json` now marks `target/` as build output too (#17333).
