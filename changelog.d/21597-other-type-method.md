<!-- section: Fixed -->
- Rust: a changed condition no longer reads `exposed` when every related test also passes on the old version, for example because its assertion calls a method of the same name on another type (#21597).
