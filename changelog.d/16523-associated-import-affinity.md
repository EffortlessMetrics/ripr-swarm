<!-- section: Fixed -->
- Import-path affinity no longer relates an associated function to every test
  that calls any `X::<name>(..)`. For an owner inside an impl, the test line
  that spells `::<name>` must also name the owner's type or trait, so
  `Beta::new(..)` is not evidence for `Alpha::new`. Free functions keep the
  module-path rule. A call through a renamed import (`use a::Alpha as Z;
  Z::new()`) is not read as naming the type (#16523).
