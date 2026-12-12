<!-- section: Fixed -->
- The effect-carrier written-field type gate no longer trusts a std-looking
  type name the workspace redefines or imports from a non-std path
  (`type Vec<T> = ..`, `struct Vec`, `use my::HashMap`); such a field keeps
  the conservative whole-object reading, as does a gate that cannot resolve
  names because a workspace file was read by the lexical fallback. An
  `Option<BufWriter<File>>` field refusal is now pinned by a test (#18001).
