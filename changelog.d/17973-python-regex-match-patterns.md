<!-- section: Fixed -->
- Python: a `match=` or `assertRaisesRegex` pattern with regex syntax
  (`match=r"size \(n\)"`, `re.escape("size (n)")`, `"bad.*value"`) that fits
  the old and the new error message alike no longer reads `exposed` (#17973,
  #20809).
