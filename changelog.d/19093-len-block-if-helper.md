<!-- section: Fixed -->
- Rust checks no longer credit a field-collection `.len()` comparison that is the test's last assertion when the expected side reaches a helper that runs the changed method inside a block, `if` or `match` (`assert_eq!(c.items.len(), { make_bag(20).items.len() })`, or the same with `(if true { make_bag(20).items.len() } else { 0 })`) (#19093).
