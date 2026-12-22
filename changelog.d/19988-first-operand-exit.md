<!-- section: Fixed -->
- Rust boundary-literal credit: a helper whose process exit sits on the left of `&&` or `||`, in an `if`, `while` or `if let` condition, a `match` scrutinee or a `for` range now ends the test run, so the assertions after its call no longer earn credit (#19988).
