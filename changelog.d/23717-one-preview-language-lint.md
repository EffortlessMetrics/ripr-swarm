<!-- section: Internal / CI -->

- The required Rust gates now lint the `ripr` library built with Rust plus
  Python only and with Rust plus TypeScript only, so a change that breaks a
  build without one preview language stops in the queue (#23717).
