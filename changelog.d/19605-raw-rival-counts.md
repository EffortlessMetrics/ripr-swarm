<!-- section: Fixed -->
- A Rust function declared with `r#` and named like a changed function now withholds credit at five more places that count a same-named function, as a plain-spelled one does: a test file's own module, a renaming import, a masked-cast pointer pin, a returned binding, and a tuple-match arm read directly or through a derived value (#19605).
