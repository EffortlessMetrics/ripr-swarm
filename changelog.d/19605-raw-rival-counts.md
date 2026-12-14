<!-- section: Fixed -->
- A Rust function declared with `r#` and named like a changed function now withholds credit wherever a same-named function is counted: a test file's own module, a renaming import, a masked-cast pointer pin, a returned binding and a tuple-match arm (#19605).
