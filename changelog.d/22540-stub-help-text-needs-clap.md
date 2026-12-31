<!-- section: Fixed -->
- Rust: `ripr check` and `ripr agent stub` treat `.help("..")` and `.about("..")` as command-line help text only in a file that uses `clap`. Another builder with a method of that name, such as a metric's `.help("Requests served")`, keeps its test stub (#22540).
