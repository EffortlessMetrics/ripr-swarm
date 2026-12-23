<!-- section: Fixed -->
- Rust: a call of the changed function's name no longer reads `exposed` when
  the macro argument around it declares its own function of that name or
  imports another item under it
  (`assert_eq!({ fn owner() -> i32 { 777 } owner() }, 777)`) (#20180).
