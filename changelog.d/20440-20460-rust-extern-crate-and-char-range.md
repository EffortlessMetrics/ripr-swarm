<!-- section: Fixed -->
- A Rust integration test that starts with `extern crate <your crate>;` keeps its `exposed` reading for a crate-qualified call, as without the line (#20440).
- A changed `match` arm with a char range (`'a'..='f' => ..`) reads `exposed` when an exact test passes a char inside the range, as integer and byte ranges already do (#20460).
