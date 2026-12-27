<!-- section: Fixed -->
- Rust: for a function whose whole body is `out.push(x / x)` on a `&mut
  Vec<f64>` parameter, a test that compares that vector with a copy of
  itself counts again when the call before it passes a divisor for which `x
  / x` is not equal to itself (zero, NaN or infinite). Other self-copy
  comparisons stay weak (#16227, #19877).
