<!-- section: Fixed -->
- Rust boundary-literal credit: a test that calls a helper whose every path exits or calls itself again (`fn halt(n: u32) { if n == 0 { std::process::exit(0) } else { halt(n - 1) } }`) no longer credits the assertions after that call. A recursive helper with a path that returns stays credited (#19988).
