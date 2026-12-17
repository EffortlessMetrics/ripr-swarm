<!-- section: Fixed -->
- Method-shaped `.expect(..)` inside untrusted macro arguments no longer blocks verified inline `expect_test::expect!` owner pins when the wrapper is a known binding-free pass-through; opaque captures such as `define!(load().expect("ok"))` stay uncertain. The file-fact cache schema moves to `1.73` (#7901).
