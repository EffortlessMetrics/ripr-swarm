<!-- section: Fixed -->
- Rust: `extern crate demo;` at the top of an integration test no longer lowers an exact test of `demo::f(8)` to `weakly_exposed`. A renamed `extern crate other as demo;` still earns no credit (#20440).
