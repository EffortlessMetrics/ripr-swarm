<!-- section: Fixed -->
- Rust: a changed line that reads a field (`self.size + self.cap`) no longer
  reads `exposed` because the assertion spells the field's name for another
  reason: a local that holds something else
  (`let size = item.total().to_string().len(); assert_eq!(size, 2)`), or the
  value the changed function is called on
  (`Item { size: 9, cap: 5 }.total().to_string().len()`). An assertion that
  reads the field (`item.size`), or compares the whole result of
  `Item::new(size, 5).total()`, counts as before (#23146).
