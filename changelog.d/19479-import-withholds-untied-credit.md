<!-- section: Changed -->
- Rust findings credit an exact assertion only when ripr can tie the asserted
  value to the changed function. Some tests that do notice a change therefore
  read `weakly_exposed` or a named limit instead of `exposed`, mostly where the
  value passes through a helper, a trait or generic method, a derive or a macro.
  Read such a row as "ripr could not follow the value", not as a missing test
  (#17712).
