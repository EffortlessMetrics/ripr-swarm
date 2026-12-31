<!-- section: Fixed -->

- Rust reveal now withholds constructor names spelled only in what a test passes a helper-chain entry, such as `Version::new(..)` in `assert_eq!(Version::new(1, u64::MAX).step(), None)`, from confirming a changed `Some(Version::new(..))` tail inside the owner (#22270).