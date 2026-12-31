<!-- section: Fixed -->
- Rust: `ripr check` and `ripr agent stub` no longer offer a return-value test for a changed line that holds only command-line help text (clap's `.help("..")`, `.long_help("..")`, `.about("..")`); they say why, and suggest checking the printed help only if the words matter (#22540).
