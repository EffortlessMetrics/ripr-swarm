<!-- section: Fixed -->
- Rust: when every bare mention of the changed function's name in a test
  sits in a nested block that declares a `const`, `static` or tuple struct
  of that name, those calls no longer count as calls of the function. A call
  spelled `r#render(..)` or through a raw path segment reads as the plain
  spelling (#14087, #19589).
