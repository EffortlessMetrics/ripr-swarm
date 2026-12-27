<!-- section: Fixed -->
- Rust: `assert_eq!(Size::mib(4).get(), Size::mib(4).0)` no longer reads as a pin of a changed `Size::mib`: both sides read the same changed value in the same way. It reads `weakly_exposed`; two different readings, `Deg::new(370).norm()` against `Deg::new(370)`, keep `exposed` (#20712).
