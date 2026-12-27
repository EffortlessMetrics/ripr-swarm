<!-- section: Fixed -->
- Rust: when a changed comparison such as `digit >= b'9'` is tested with a text that already holds the character (`digits("192a")`), `ripr check` no longer says that no boundary input was detected. It names the text and says that it does not follow which characters reach the comparison. The finding stays unknown (#5305).
