<!-- section: Fixed -->
- Rust: a table loop that reads its rows as `row.0`, takes them apart with `let (input, want) = row`, rebinds a column (`let input = *input`), nests its pattern or stops after a row is judged by the rows it runs. It no longer reads `exposed` when none of them shows the change (#23002).
