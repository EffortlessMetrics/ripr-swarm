<!-- section: Fixed -->
- A helper chain now climbs through inherent methods whose names other types' methods share (`self.unit()` inside `impl A`, `A { .. }.go()`), so a depth-2 chain behind same-named methods reads reach `yes` instead of `no_static_path`; calls bound to another type's method stay unlinked, and an untypable production caller keeps the uniqueness stop (#18010).
- The transitive-reach limitation text names the first failing edge of the helper chain, not only `entry -> owner` (#18010).
