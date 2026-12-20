<!-- section: Fixed -->
- Rust checks no longer credit a wrapped field comparison whose expected side is a local bound once to the same wrapper around a helper that runs the changed method (`let exp = format!("{:?}", make_bag(20).items);` then `assert_eq!(format!("{:?}", c.items), exp)`) (#19658).
