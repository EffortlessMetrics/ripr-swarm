<!-- section: Fixed -->
- Rust: a doc example that calls the function through the crate name
  (`mycrate::half(4)`) now supplies its input to the boundary and activation
  readings, as the same call in an integration test does. Before, such
  findings said no detected value matched instead of naming the observed
  input (#19478).
