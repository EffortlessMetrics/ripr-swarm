<!-- section: Fixed -->
- A changed Rust match arm no longer reads as exposed from a test whose file declares its own item named like the enum (`type Kind = Other;` with a `const Beta`), where `Kind::Beta` is a constant rather than the variant (#20056).
