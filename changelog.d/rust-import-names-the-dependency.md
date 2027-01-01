<!-- section: Fixed -->
- Rust: a test that imports the changed function from another workspace crate (`use a::f;`) is found when its own crate, or another dependency, declares the same name. ripr reported "no test path" for such changes. (#22638)
