<!-- section: Fixed -->
- A changed payload line of a multi-line `return Err(..)` or
  `return Err::<T, E>(..)` no longer reads as a returned value that reaches the
  owner's later `Ok(..)` tail. Its return-value finding now traces to the
  constructed error variant, as the error-path finding on the same line does,
  so a test that pins that exact variant reads `exposed` instead of
  `weakly_exposed` (#7100).
