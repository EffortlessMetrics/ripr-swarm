<!-- section: Fixed -->

- Rust findings no longer read `exposed` on a changed function when the same diff also redirects the test's import, `#[path]`, `Cargo.toml` `[lib] path`, or a deleted module file (#22119).