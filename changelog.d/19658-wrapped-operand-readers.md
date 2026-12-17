<!-- section: Fixed -->
- Rust checks no longer credit a field comparison that is the test's last assertion when both sides are wrapped alike more than two deep, or in `.len()`, `[N]` or `.iter().collect::<Vec<_>>()`, and the expected side reaches a helper that runs the same changed method. For example, `assert_eq!(c.items.len(), make_bag(20).items.len())` now reads `weakly_exposed` (#19658).
