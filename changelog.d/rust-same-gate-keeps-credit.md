<!-- section: Fixed -->
- Rust: a test behind the same feature or platform gate as the changed code
  now gets credit. No build without the gate holds that code, so the gate
  cannot be what keeps the test from checking it. The finding names the gate,
  so you know which feature a test run must switch on (#22553).
