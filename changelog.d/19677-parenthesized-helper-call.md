<!-- section: Fixed -->
- Rust: a twin built with a parenthesized helper call, such as `d.items.extend((make_bag)(20).items)` where `make_bag` runs the changed method, no longer reads `exposed`. It is now judged like the plain `make_bag(20)` call and withholds credit when the helper reaches the owner (#19677).
