<!-- section: Fixed -->

- Rust literal-row tables and plain pins no longer read `exposed` when the test cannot tell the changed owner from the original: a `use` or other item in a `for` row body or block that may rebind the owner, an asserted value folded to a constant (`over(q) as u32 * 0`), an earlier `panic!`, `unreachable!`, `Err(..)?` or call to a same-file function that reaches `process::exit`, a zero table cell both versions return alike, a cast argument ripr does not resolve, and a boundary row where the other `&&`/`||` operand decides the result (#19523).
