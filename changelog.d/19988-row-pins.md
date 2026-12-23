<!-- section: Fixed -->
- Rust row pins bound through a `let` or held in a tuple (`let a = over(q); assert_eq!(a, e)`, `assert_eq!((0u32, over(q)), e)`) now read `exposed` for the return value when they tell the changed owner from the original, instead of staying `weakly_exposed` (#19988).
