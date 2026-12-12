<!-- section: Fixed -->
- Rust analysis now substitutes a propagated test-local check helper's
  arguments when the whole call statement is `check(..)?`, so a fallible helper
  that directly compares those arguments can pin the changed owner result
  instead of reporting a missing discriminator (#14116). Boolean literal
  arguments stay literals rather than being mistaken for test-local bindings.
