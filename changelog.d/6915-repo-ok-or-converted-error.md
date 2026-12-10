<!-- section: Fixed -->
- Rust: in repo mode, an `ok_or(Inner::Bad)?` whose owner returns a different
  error type (converted through `From`) no longer names `Inner::Bad` as the
  error variant a test must pin. The owner can never return that variant, so
  the seam now keeps the expression as an opaque identity and stops offering
  an assertion shape for it, using the owner error-type check diff mode has
  applied since #6786 (#6915). Closure-local `?` scope stays tracked in #6904.
