<!-- section: Fixed -->
- Rust: an exact pin on a method that returns a one-field integer tuple struct (`assert_eq!(Money(2).add(Money(3)), Money(99))`) no longer reads `exposed` when the pinned integer is a value neither the old nor the new owner returns for that call (#19592).
