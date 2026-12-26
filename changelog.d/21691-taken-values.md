<!-- section: Fixed -->
- Rust: a changed line that takes a value out of its place with `Option::take`, `std::mem::take` or `std::mem::replace` no longer reads `exposed` when every related test passes on both versions. A test that fills a struct's field with `into()` is read too (#21691).
