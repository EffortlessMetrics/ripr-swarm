<!-- section: Fixed -->
- Rust: another assertion on the same local (`assert!(v > 0); assert_eq!(v, 12);`) no longer takes the credit of the exact check away, and `r.unwrap()` on a bound result reads as `f().unwrap()` (#21782).
