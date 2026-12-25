<!-- section: Fixed -->
- Rust: arithmetic whose change cannot show at the asserted receiver no longer reads `exposed` when a `let` names that receiver (`let z = ByteSize(0); assert_eq!(z.part(), 0)`), or when it comes from a derived `Default`, a `From` impl or a constructor with an early return (#20423).
