<!-- section: Fixed -->
- Rust: a test of one type no longer credits a change in another type that has the
  same name and the same method in a different file (`lamp::State` and
  `door::State`) (#22947).
- Rust: a test that never enters a changed `match` arm is no longer credited because
  another type or function in the crate has the method's name (#22961).
