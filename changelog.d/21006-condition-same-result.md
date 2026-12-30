<!-- section: Fixed -->
- Rust: a changed comparison in a method no longer reads `exposed` from an
  assertion at its boundary on a receiver for which both versions return the
  same value. For example, `if n > 5 || self.k > 0` changed to
  `if n >= 5 || self.k > 0` and asserted at 5 on `C { k: 1 }` reads
  `weakly_exposed`, because the test passes on both versions. A receiver that
  lets the comparison decide keeps `exposed` (#21006).
