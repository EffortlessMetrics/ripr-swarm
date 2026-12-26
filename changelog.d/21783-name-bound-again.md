<!-- section: Fixed -->
- Rust: a test that binds the name of its result again (`let v = f(4); assert_eq!(v, 12); let v = f(5); assert_eq!(v, 15);`) keeps the credit of each exact check (#21783).
