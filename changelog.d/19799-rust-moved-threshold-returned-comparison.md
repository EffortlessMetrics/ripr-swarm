<!-- section: Fixed -->
- Rust: when a function returns a comparison whose number moved (`score >= 70` to `score >= 71`), the return-value finding now needs an assertion on the input the two lines treat differently, as the condition finding already did. Asserting only calls on either side of the new number no longer reads `exposed` (#19799).
