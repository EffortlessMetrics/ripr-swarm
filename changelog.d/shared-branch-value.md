<!-- section: Fixed -->
- Rust: a changed condition no longer reads as noticed when both branches give the value that the test checks, such as `Some(n)` and `Some(50)` at `n = 50`, or when the test reads only the length of a returned array or the square of the result (#22524).
