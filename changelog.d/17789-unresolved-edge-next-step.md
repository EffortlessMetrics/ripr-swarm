<!-- section: Fixed -->
- The next step for a Rust change ripr cannot trace through a helper or
  public-API path now says tests through the public API cannot close the
  limitation, instead of saying no test can; it no longer contradicts the
  limitation's own recovery (call the changed owner directly when a test can
  name it) or the repair gate's hand-written-test route (#17789).
