<!-- section: Fixed -->
- Rust boundary-literal credit: a root `println!`, `format!`, `write!`, `vec!` or `dbg!` whose argument calls a process exit (`println!("{}", ::std::process::exit(0));`) now ends the test run, so the assertions after it no longer earn credit. An exit in an assertion message, a branch or the right side of `&&` stays optional (#19988).
