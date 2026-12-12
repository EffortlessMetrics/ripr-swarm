<!-- section: Fixed -->
- A JavaScript or TypeScript edit that only wraps a returned value in
  `Math.trunc`, `Math.floor`, `Math.ceil` or `Math.round` (or removes such a
  call) no longer reads `exposed` when every related test passes inputs whose
  value is already whole. It reads `weakly_exposed` and asks for a fractional
  input; a tested fractional input keeps the credit (#17778).
