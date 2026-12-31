<!-- section: Fixed -->
- Rust: an exact assertion that both versions satisfy no longer reads
  `exposed` when its integer input goes through a shadowed `let` chain
  (`let total = 20; let total = total - 8;`) or a tuple destructure
  (`let (total, extra) = (12, 0);`) (#23445).
