<!-- section: Fixed -->
- `ripr agent stub` attaches the boundary condition (``choose `x` so that ...``) only to a parameter that the parsed boundary reads. A word in a string, a path segment (`Kind::x`), a struct field (`C { x: base }`) and a local with the parameter's name no longer attach it, and a raw parameter (`r#val`) read as `val` now gets it (#21565).
