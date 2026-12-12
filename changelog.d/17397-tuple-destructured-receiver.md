<!-- section: Fixed -->
- A Rust method call on a receiver bound by a tuple pattern
  (`let (s, _r) = bounded::<i32>(1); assert_eq!(s.room(), 1);`) now links
  to the impl method as a direct owner call and reads the same as
  `let s: Sender<i32> = ..`. The element's type comes from the binding's own
  tuple annotation or from the declared tuple return type of the workspace's
  only free function of that name. Rest patterns, nested tuples, qualified
  or chained initializers and a same-named local function still type
  nothing (#17397).
