<!-- section: Fixed -->
- Rust checks no longer credit an identically wrapped field comparison that sits in a same-file test helper the test calls with its receiver (`check(&c)` with `fn check(b: &Bag) { assert_eq!(format!("{:?}", b.items), format!("{:?}", make_bag(20).items)) }`); a comparison against literals only, such as `vec![21]`, keeps its credit (#19658).
