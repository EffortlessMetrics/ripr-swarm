<!-- section: Fixed -->
- `ripr check` no longer reads swapped `format!` arguments as `exposed` when every test passes values that give the same text on both versions, such as `assert_eq!(f(0, 0), "0-0")`. (#21459)
