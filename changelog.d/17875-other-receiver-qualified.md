<!-- section: Fixed -->
- The same reading now covers a receiver spelled through the crate name or
  built inline (`assert_eq!(mk::Flag::new(1).discount(100), 100);`): an
  assertion on another type's same-named method is not read as observing
  the changed method, whichever way the other value is constructed (#17875).
