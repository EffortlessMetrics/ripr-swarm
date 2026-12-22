<!-- section: Fixed -->
- Rust: an assertion after a statement whose always-run operand exits or panics no longer earns credit. Examples are `let _s = (1, std::process::exit(0));`, `g(std::process::exit(0));` and `S { a: panic!("x") }`. Before, the assertion read `exposed` although the test ends before it runs. (#19988)
