<!-- section: Fixed -->
- A Rust integration test in one workspace member that calls a method on a value built through another member's crate name (`mk::Meta::new(1).is_event()` in `crates/app/tests/`, where `app` depends on `mk`) now reaches the changed method. A test whose package has no dependency on that crate, or binds it under another name, stays a name-only match (#17528).
