<!-- section: Fixed -->
- Rust: a test that calls only another module's same-named type through its full path (`demo::b::C::check(..)` while `a::C::check` changed) no longer counts as a direct call of the changed function, so it no longer makes the change read `exposed` (#19641).
