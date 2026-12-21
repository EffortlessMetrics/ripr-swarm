<!-- section: Fixed -->
- Rust checks credit a wrapped field comparison in a same-file test helper again when its expected side is a helper parameter that every call in the test fills with literals (`check(&c, &[21])` with `fn check(b: &Bag, want: &[u32])`); a non-literal argument such as `&make_bag(20).items` stays withheld (#20007).
