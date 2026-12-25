<!-- section: Fixed -->
- `ripr check` now credits a test that separates the two versions of a string condition (`starts_with`, `ends_with`, `contains`, `==`), of a returned one such as `v.len() > 3`, and of `v.iter().filter(..).collect()`. (#21440)
